#![cfg(all(
    feature = "edition-personal",
    feature = "edition-team",
    feature = "test-support"
))]

use anyhow::{Context, Result};
use async_trait::async_trait;
use serde_json::{json, Value};
use std::{sync::Arc, time::Duration};
use tokio::{
    net::TcpListener,
    sync::{mpsc, Semaphore},
};
use tokio_util::sync::CancellationToken;
use zen_agent_domain::{
    ChatCompletionOutcome, ChatCompletionRequest, ChatCompletionResult, ModelMessage,
    ModelMessageRole, ModelToolCall,
};
use zen_agent_ports::{ChatCompletionWithUsage, ChatModelPort, ModelAttemptContext};
use zen_agent_proto::control::{
    session_control_client::SessionControlClient, session_control_server::SessionControlServer,
    task_control_client::TaskControlClient, task_control_server::TaskControlServer,
    ListSubagentsRequest, ReviewDelegatedTaskPlanRequest, StartSessionRequest, SubmitPromptRequest,
    WatchSessionEventsRequest,
};
use zen_agent_service::{config::resolve_service_config, grpc::ControlPlaneGrpc};

#[path = "../../../crates/zen-agent-app/tests/support/session_workspace.rs"]
#[allow(dead_code)]
mod session_workspace;

struct TeamLoginProvider;

#[async_trait]
impl zen_agent_ports::IdentityProviderPort for TeamLoginProvider {
    fn authorization_url(&self, state: &str) -> Result<String> {
        Ok(format!("https://feishu.example/auth?state={state}"))
    }

    async fn exchange_code(&self, code: &str) -> Result<zen_agent_domain::ExternalIdentity> {
        zen_agent_domain::ExternalIdentity::feishu("app", "tenant", code)
    }
}

#[derive(Clone)]
struct Script {
    reached: mpsc::UnboundedSender<String>,
    children: Arc<Semaphore>,
    parent: Arc<Semaphore>,
}

fn final_text(text: &str) -> ChatCompletionResult {
    ChatCompletionResult {
        outcome: ChatCompletionOutcome::FinalAssistantMessage {
            assistant_message: ModelMessage::assistant(text),
        },
    }
}

fn call(id: &str, tool: &str, input: Value) -> ModelToolCall {
    ModelToolCall {
        tool_call_id: id.into(),
        tool_name: format!("native.agent.{tool}"),
        arguments_json: input.to_string(),
    }
}

#[async_trait]
impl ChatModelPort for Script {
    fn max_context_units(&self) -> Option<u32> {
        Some(32_768)
    }
    fn supports_bounded_attempts(&self) -> bool {
        true
    }

    async fn complete(&self, request: ChatCompletionRequest) -> Result<ChatCompletionResult> {
        let tools: Vec<_> = request
            .tools
            .iter()
            .filter(|spec| spec.name.starts_with("native.agent."))
            .collect();
        if request
            .messages
            .iter()
            .any(|m| m.content == "ordinary prompt")
        {
            anyhow::ensure!(tools.is_empty(), "ordinary prompt gained subagent tools");
            return Ok(final_text("ordinary"));
        }
        anyhow::ensure!(
            tools.len() == 5,
            "expected five subagent tools, saw {tools:?}"
        );
        let tool_messages: Vec<_> = request
            .messages
            .iter()
            .filter(|m| m.role == ModelMessageRole::Tool)
            .map(|m| serde_json::from_str::<Value>(&m.content))
            .collect::<serde_json::Result<_>>()?;
        let rejected = request
            .messages
            .iter()
            .any(|m| m.content == "reject delegation");
        let spawn = |id| {
            call(
                id,
                "spawn",
                json!({"title":format!("Read {id}"),"task":"Read fixture",
            "context":"Only this context is delegated","preset":"readonly"}),
            )
        };
        let calls = if tool_messages.is_empty() {
            if rejected {
                vec![spawn("first")]
            } else {
                vec![spawn("first"), spawn("second")]
            }
        } else if rejected {
            anyhow::ensure!(tool_messages[0]["reason_code"] == "subagent.plan_rejected");
            return Ok(final_text("delegation rejected"));
        } else if tool_messages.len() == 2 {
            anyhow::ensure!(
                tool_messages.iter().all(|m| m["child_id"].is_string()),
                "missing children {tool_messages:?}"
            );
            self.parent.acquire().await?.forget();
            vec![call(
                "wait",
                "wait",
                json!({"after_cursor":tool_messages[1]["next_cursor"],"timeout_ms":5000}),
            )]
        } else if tool_messages.len() == 3 {
            anyhow::ensure!(tool_messages[2]["changes"]
                .as_array()
                .is_some_and(|changes| !changes.is_empty()));
            vec![
                call(
                    "result1",
                    "result",
                    json!({"child_id":tool_messages[0]["child_id"]}),
                ),
                call(
                    "result2",
                    "result",
                    json!({"child_id":tool_messages[1]["child_id"]}),
                ),
            ]
        } else {
            anyhow::ensure!(
                tool_messages[3..]
                    .iter()
                    .all(|m| m["untrusted_result"]["body"] == "independent finding"),
                "result was not provided as tool data {tool_messages:?}"
            );
            return Ok(final_text("merged two findings"));
        };
        Ok(ChatCompletionResult {
            outcome: ChatCompletionOutcome::ToolCalls { tool_calls: calls },
        })
    }

    async fn complete_bounded_attempt(
        &self,
        request: ChatCompletionRequest,
        attempt: &ModelAttemptContext,
        _: u32,
    ) -> Result<ChatCompletionWithUsage> {
        if request
            .tools
            .iter()
            .any(|tool| tool.name.starts_with("native.agent."))
        {
            return Ok(ChatCompletionWithUsage {
                completion: self.complete(request).await?,
                usage: None,
            });
        }
        anyhow::ensure!(request
            .tools
            .iter()
            .all(|t| zen_agent_domain::SUBAGENT_READONLY_TOOLS.contains(&t.name.as_str())));
        anyhow::ensure!(request
            .messages
            .iter()
            .all(|m| !m.content.contains("parallel delegation")));
        self.reached.send(attempt.identity.turn_id.clone())?;
        self.children.acquire().await?.forget();
        Ok(ChatCompletionWithUsage {
            completion: final_text("independent finding"),
            usage: None,
        })
    }
}

async fn review_next(
    stream: &mut tonic::Streaming<zen_agent_proto::control::WatchSessionEventsReply>,
    operator: &mut TaskControlClient<tonic::transport::Channel>,
    decision: &str,
) -> Result<zen_agent_proto::control::DelegatedTaskPlanSnapshot> {
    let plan_id = tokio::time::timeout(Duration::from_secs(10), async {
        while let Some(event) = stream.message().await? {
            if event.event_type == "subagent.spawn.requested" {
                let payload: Value = serde_json::from_str(&event.payload_json)?;
                return Ok::<_, anyhow::Error>(
                    payload["plan_id"].as_str().context("plan id")?.to_owned(),
                );
            }
        }
        anyhow::bail!("session event stream closed")
    })
    .await
    .context("no subagent plan on parent stream")??;
    operator
        .review_delegated_task_plan(ReviewDelegatedTaskPlanRequest {
            plan_id,
            decision: decision.into(),
            operator_reason: "offline test operator".into(),
        })
        .await?
        .into_inner()
        .plan
        .context("review response")
}

#[tokio::test]
async fn v0273_personal_spawn_review() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let profile = zen_agent_core::initialize_workspace_local_profile(tmp.path())?;
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let addr = listener.local_addr()?;
    let db = format!(
        "sqlite://{}/runtime.sqlite",
        tmp.path().to_string_lossy().replace('\\', "/")
    );
    let mut config = resolve_service_config(Some(addr), Some(db), Some(profile.profile_dir))?;
    config.workspace_root = tmp.path().to_path_buf();
    config.sandbox = None;
    config.approval = None;
    config.subagents.enabled = true;
    let (reached, mut observed) = mpsc::unbounded_channel();
    let script = Arc::new(Script {
        reached,
        children: Arc::new(Semaphore::new(0)),
        parent: Arc::new(Semaphore::new(0)),
    });
    let grpc = ControlPlaneGrpc::new_with_retrieval_for_test(&config, None, script.clone()).await?;
    let stop = CancellationToken::new();
    let guard = stop.clone().drop_guard();
    let worker = grpc
        .start_subagent_supervisor(stop.clone())
        .await?
        .context("worker")?;
    let server = tokio::spawn(
        tonic::transport::Server::builder()
            .add_service(SessionControlServer::new(grpc.clone()))
            .add_service(TaskControlServer::new(grpc))
            .serve_with_incoming_shutdown(
                tokio_stream::wrappers::TcpListenerStream::new(listener),
                stop.clone().cancelled_owned(),
            ),
    );
    let endpoint = format!("http://{addr}");
    let mut sessions = SessionControlClient::connect(endpoint.clone()).await?;
    let mut operator = TaskControlClient::connect(endpoint).await?;

    for (prompt, decision) in [
        ("ordinary prompt", ""),
        ("parallel delegation", "approve"),
        ("reject delegation", "reject"),
    ] {
        let session_id = sessions
            .start_session(StartSessionRequest::default())
            .await?
            .into_inner()
            .session_id;
        let mut submit_client = sessions.clone();
        let request = SubmitPromptRequest {
            session_id: session_id.clone(),
            prompt_text: prompt.into(),
            subagent_preset: (!decision.is_empty()).then(|| "readonly".to_owned()),
            ..Default::default()
        };
        if decision.is_empty() {
            assert_eq!(
                submit_client
                    .submit_prompt(request)
                    .await?
                    .into_inner()
                    .assistant_text,
                "ordinary"
            );
            continue;
        }
        let mut events = sessions
            .watch_session_events(WatchSessionEventsRequest {
                session_id: session_id.clone(),
                after_sequence_no: 0,
                replay_limit: 32,
            })
            .await?
            .into_inner();
        let submission = tokio::spawn(async move { submit_client.submit_prompt(request).await });
        let first = review_next(&mut events, &mut operator, decision)
            .await
            .with_context(|| format!("submit finished before plan {}", submission.is_finished()))?;
        let expected = if decision == "approve" {
            let second = review_next(&mut events, &mut operator, decision).await?;
            assert_ne!(first.child_task_id, second.child_task_id);
            let a = tokio::time::timeout(Duration::from_secs(10), observed.recv())
                .await?
                .context("first child")?;
            let b = tokio::time::timeout(Duration::from_secs(5), observed.recv())
                .await?
                .context("second child")?;
            assert_ne!(a, b);
            let scoped = ListSubagentsRequest {
                session_id: session_id.clone(),
                task_id: first.parent_task_id,
            };
            let list = operator.list_subagents(scoped.clone()).await?.into_inner();
            assert_eq!(list.children.len(), 2);
            assert!(list.children.iter().all(|child| child.state == "RUNNING"));
            script.children.add_permits(2);
            tokio::time::timeout(Duration::from_secs(5), async {
                loop {
                    let states = operator
                        .list_subagents(scoped.clone())
                        .await?
                        .into_inner()
                        .children;
                    if states.iter().all(|child| child.result_available) {
                        return Ok::<_, anyhow::Error>(());
                    }
                    tokio::time::sleep(Duration::from_millis(25)).await;
                }
            })
            .await??;
            script.parent.add_permits(1);
            "merged two findings"
        } else {
            assert!(first.child_task_id.is_empty());
            "delegation rejected"
        };
        let reply = tokio::time::timeout(Duration::from_secs(10), submission)
            .await???
            .into_inner();
        assert_eq!(reply.assistant_text, expected);
    }
    drop(guard);
    worker.await?;
    server.await??;
    Ok(())
}

#[tokio::test]
async fn v0273_team_spawn_review_and_revocation() -> Result<()> {
    let _ = tracing_subscriber::fmt()
        .with_test_writer()
        .with_env_filter("warn,zen_agent_app=debug,zen_agent_service=info")
        .try_init();
    use axum::body::{to_bytes, Body};
    use http::{Request, StatusCode};
    use time::OffsetDateTime;
    use tokio_stream::StreamExt;
    use tower::ServiceExt;
    use zen_agent_adapters::{mobile_access::sqlite::SqliteAccessStore, SqliteRuntimeStateStore};
    use zen_agent_app::{
        team_auth::{LoginPoll, TeamAuthService},
        workspace::WorkspaceService,
        RuntimeBuilder,
    };
    use zen_agent_domain::{
        ActorContext, ApprovalTtlPolicy, ExecutionOrigin, ExternalIdentity, OrgRole, ProjectId,
        ProjectRole, TeamUser, UserId,
    };
    use zen_agent_ports::{
        ClaimChild, SubagentRunStorePort, TeamGovernanceChange, TeamIdentityStorePort,
    };
    use zen_agent_service::team_auth::{router, TeamIngress};

    async fn login(
        store: &SqliteRuntimeStateStore,
        auth: &TeamAuthService,
        name: &str,
        role: OrgRole,
    ) -> Result<(ActorContext, String)> {
        let user = TeamUser {
            user_id: UserId(uuid::Uuid::new_v4()),
            display_name: name.into(),
            org_role: role,
            enabled: true,
        };
        store.create_user(&user).await?;
        let identity = ExternalIdentity::feishu("app", "tenant", name)?;
        store
            .link_identity(
                &user.user_id,
                identity.provider(),
                identity.external_user_id(),
            )
            .await?;
        let start = auth.start("web", name).await?;
        let browser = auth.browser_binding()?;
        let url = auth
            .begin_oauth(&start.user_code, &browser.csrf, &browser.cookie)
            .await?;
        auth.callback(
            url.split_once("state=").context("OAuth state")?.1,
            &browser.cookie,
            name,
        )
        .await?;
        let LoginPoll::Token { token, .. } = auth.poll(&start.device_secret).await? else {
            anyhow::bail!("test user did not receive a token");
        };
        Ok((
            ActorContext::from_verified(&user, ExecutionOrigin::RemoteHttp),
            token,
        ))
    }

    fn request(method: &str, path: &str, token: &str, json: Option<Value>) -> Request<Body> {
        let body = json.map(|v| v.to_string()).unwrap_or_default();
        Request::builder()
            .method(method)
            .uri(path)
            .header("host", "zen.example")
            .header("authorization", format!("Bearer {token}"))
            .header("content-type", "application/json")
            .header("content-length", body.len())
            .body(Body::from(body))
            .unwrap()
    }

    let tmp = tempfile::tempdir()?;
    let db = tmp.path().join("state.db");
    let store = Arc::new(
        SqliteRuntimeStateStore::connect_v0200_fenced(
            &db,
            ApprovalTtlPolicy::new(600, 28_800, 86_400)?,
        )
        .await?,
    );
    let auth = Arc::new(
        TeamAuthService::new(
            store.clone(),
            store.clone(),
            Some(Arc::new(TeamLoginProvider)),
        )
        .await?,
    );
    let (admin, _) = login(&store, &auth, "admin", OrgRole::Admin).await?;
    let (owner, token) = login(&store, &auth, "owner", OrgRole::Member).await?;
    let (other, other_token) = login(&store, &auth, "other", OrgRole::Member).await?;
    let project_id = ProjectId(uuid::Uuid::new_v4());
    store
        .apply_team_governance(
            &admin,
            &TeamGovernanceChange::CreateProject {
                project_id,
                name: "Subagent test".into(),
            },
        )
        .await?;
    for member in [&owner, &other] {
        store
            .apply_team_governance(
                &admin,
                &TeamGovernanceChange::ProjectMember {
                    project_id,
                    user_id: member.user_id(),
                    role: Some(ProjectRole::Developer),
                },
            )
            .await?;
    }
    store
        .set_user_quotas(
            &admin,
            &owner.user_id(),
            &zen_agent_domain::TeamUserQuotaPatch {
                // Cover the full parent allocation and two simultaneous child allocations.
                daily_token_quota: Some(650_000),
                max_concurrent_sessions: Some(3),
                ..Default::default()
            },
            16,
        )
        .await?;
    let users = tmp.path().join("users");
    let containers = Arc::new(session_workspace::FakeContainer::default());
    let workspace = Arc::new(
        WorkspaceService::new(store.clone(), users.clone())?
            .with_session_containers(containers.clone()),
    );
    let project_workspace = workspace
        .create_owned_workspace(&owner, "Research", Some(&project_id))
        .await?;
    let policy = tmp.path().join("risk-policy.toml");
    std::fs::write(
        &policy,
        include_str!("../../../packaging/policies/team-risk-policy.toml"),
    )?;
    let config = zen_agent_core::SubagentProfileConfig {
        enabled: true,
        ..Default::default()
    };
    let (reached, mut arrivals) = mpsc::unbounded_channel();
    let model = Script {
        reached,
        children: Arc::new(Semaphore::new(0)),
        parent: Arc::new(Semaphore::new(0)),
    };
    let app = RuntimeBuilder::sqlite_defaults()
        .with_team_enforced(true)
        .with_team_risk_policy_path(policy)
        .with_subagents(config.clone())
        .with_database_url(format!(
            "sqlite://{}",
            db.to_string_lossy().replace('\\', "/")
        ))
        .with_sqlite_runtime_state_store(store.as_ref().clone())
        .with_workspace_root(users.clone())
        .with_session_workspace(workspace.clone())
        .build_with_chat_model(model.clone())
        .await?;
    let ingress = TeamIngress::new(auth, "https://zen.example", None)?
        .with_resources(
            store.clone(),
            Arc::new(SqliteAccessStore::connect(&tmp.path().join("access.db")).await?),
        )
        .with_workspace_files(store.clone(), users)?
        .with_session_containers(containers)?
        .with_governance_app(app.clone());
    ingress.set_data_ready(true);
    let router = router(ingress);
    let stop = CancellationToken::new();
    let _stop_guard = stop.clone().drop_guard();

    for (prompt, decision, revoke) in [
        ("parallel delegation", "approve", false),
        ("reject delegation", "reject", false),
        ("parallel delegation", "approve", true),
    ] {
        let session = workspace
            .create_session(&owner, Some(&project_workspace.workspace_id), None)
            .await?;
        workspace
            .prepare_session(&owner, &session.session_id, &[])
            .await?;
        let path = format!("/api/v1/sessions/{}", session.session_id.0);
        let events_path = format!("{path}/events");
        let foreign = router
            .clone()
            .oneshot(request("GET", &events_path, &other_token, None))
            .await?;
        assert_eq!(foreign.status(), StatusCode::NOT_FOUND);
        let response = router
            .clone()
            .oneshot(request("GET", &events_path, &token, None))
            .await?;
        assert_eq!(response.status(), StatusCode::OK);
        let mut events = response.into_body().into_data_stream();
        let submit = tokio::spawn(router.clone().oneshot(request(
            "POST",
            &format!("{path}/prompts"),
            &token,
            Some(json!({"prompt_text":prompt, "subagent_preset":"readonly"})),
        )));
        let mut approved = Vec::new();
        for _ in 0..if decision == "approve" && !revoke {
            2
        } else {
            1
        } {
            let payload = tokio::time::timeout(Duration::from_secs(10), async {
                while let Some(frame) = events.next().await {
                    let frame = frame?;
                    for line in std::str::from_utf8(&frame)?.lines() {
                        if let Some(data) = line.strip_prefix("data: ") {
                            let event: Value = serde_json::from_str(data)?;
                            if event["event_type"] == "subagent.spawn.requested" {
                                return Ok::<_, anyhow::Error>(serde_json::from_str::<Value>(
                                    event["payload_json"].as_str().context("event payload")?,
                                )?);
                            }
                        }
                    }
                }
                anyhow::bail!("Team SSE closed before delegation plan")
            })
            .await
            .context("Team plan did not reach SSE")??;
            let plan_id = payload["plan_id"].as_str().context("plan id")?;
            let review = format!("{path}/delegated-plans/{plan_id}/review");
            let body = json!({"decision":decision,"operator_reason":"test operator"});
            let forbidden = router
                .clone()
                .oneshot(request("POST", &review, &other_token, Some(body.clone())))
                .await?;
            assert_eq!(forbidden.status(), StatusCode::NOT_FOUND);
            let response = router
                .clone()
                .oneshot(request("POST", &review, &token, Some(body)))
                .await?;
            let status = response.status();
            let result: Value =
                serde_json::from_slice(&to_bytes(response.into_body(), 8192).await?)?;
            assert_eq!(status, StatusCode::OK, "{result}");
            approved.push(result);
        }
        if revoke {
            let lease = store
                .claim_child(ClaimChild {
                    worker: uuid::Uuid::new_v4(),
                    now: OffsetDateTime::now_utc(),
                    max_running: 2,
                    lease_secs: 30,
                })
                .await?
                .context("Team child pending revocation")?;
            let worker = {
                let (app, store, config, stop, lease) = (
                    app.clone(),
                    store.clone(),
                    config.clone(),
                    stop.clone(),
                    lease.clone(),
                );
                tokio::spawn(async move {
                    app.execute_delegated_child(store.as_ref(), lease, &config, stop)
                        .await
                })
            };
            tokio::time::timeout(Duration::from_secs(6), arrivals.recv())
                .await?
                .context("Team child did not start before revocation")?;
            store
                .apply_team_governance(
                    &admin,
                    &TeamGovernanceChange::ProjectMember {
                        project_id,
                        user_id: owner.user_id(),
                        role: None,
                    },
                )
                .await?;
            assert!(
                !store
                    .child_can_dispatch(&lease, OffsetDateTime::now_utc())
                    .await?
            );
            store
                .reconcile_children(OffsetDateTime::now_utc(), true, false, false)
                .await?;
            tokio::time::timeout(Duration::from_secs(6), async {
                while events.next().await.is_some() {}
            })
            .await
            .context("revoked Team SSE stayed open")?;
            let revoked = router
                .clone()
                .oneshot(request("GET", &events_path, &token, None))
                .await?;
            assert_eq!(revoked.status(), StatusCode::NOT_FOUND);
            let terminal = tokio::time::timeout(Duration::from_secs(15), worker).await???;
            assert_eq!(terminal, zen_agent_domain::SubagentState::Canceled);
            tokio::time::timeout(Duration::from_secs(5), submit).await???;
            continue;
        }
        let expected = if decision == "approve" {
            let list = format!(
                "{path}/tasks/{}/subagents",
                approved[0]["parent_task_id"]
                    .as_str()
                    .context("parent task")?
            );
            let foreign = router
                .clone()
                .oneshot(request("GET", &list, &other_token, None))
                .await?;
            assert_eq!(foreign.status(), StatusCode::NOT_FOUND);
            let cancel = format!(
                "{list}/{}/cancel",
                approved[0]["child_task_id"]
                    .as_str()
                    .context("child task")?
            );
            let foreign = router
                .clone()
                .oneshot(request("POST", &cancel, &other_token, None))
                .await?;
            assert_eq!(foreign.status(), StatusCode::NOT_FOUND);
            let mut workers = Vec::new();
            let worker_id = uuid::Uuid::new_v4();
            for _ in 0..2 {
                let lease = store
                    .claim_child(ClaimChild {
                        worker: worker_id,
                        now: OffsetDateTime::now_utc(),
                        max_running: 2,
                        lease_secs: 30,
                    })
                    .await?
                    .context("approved Team child was not queued")?;
                assert_ne!(lease.session_id, session.session_id);
                let (app, store, config, stop) =
                    (app.clone(), store.clone(), config.clone(), stop.clone());
                workers.push(tokio::spawn(async move {
                    app.execute_delegated_child(store.as_ref(), lease, &config, stop)
                        .await
                }));
            }
            let first = tokio::time::timeout(Duration::from_secs(6), arrivals.recv())
                .await
                .context("first Team child did not reach model")?
                .context("first Team child")?;
            let second = tokio::time::timeout(Duration::from_secs(6), arrivals.recv())
                .await
                .context("second Team child did not reach model")?
                .context("second Team child")?;
            assert_ne!(first, second);
            model.children.add_permits(2);
            for worker in workers {
                assert_eq!(
                    tokio::time::timeout(Duration::from_secs(6), worker).await???,
                    zen_agent_domain::SubagentState::Completed
                );
            }
            model.parent.add_permits(1);
            "merged two findings"
        } else {
            assert!(approved[0]["child_task_id"].is_null());
            "delegation rejected"
        };
        let response = tokio::time::timeout(Duration::from_secs(10), submit).await???;
        let status = response.status();
        let result: Value = serde_json::from_slice(&to_bytes(response.into_body(), 8192).await?)?;
        assert_eq!(status, StatusCode::OK, "{result}");
        assert_eq!(result["assistant_text"], expected);
        workspace
            .stop_session_container(&owner, &session.session_id)
            .await?;
    }
    Ok(())
}
