use anyhow::Result;
use axum::{routing::post, Json, Router};
use serde_json::{json, Value};
use std::sync::{Arc, OnceLock};
use tokio::net::TcpListener;
use zen_agent_proto::control::{
    approval_control_client::ApprovalControlClient, resolve_turn_interaction_request::Decision,
    session_control_client::SessionControlClient, AnswerInteractionText, ApproveInteractionPlan,
    GetPendingTurnInteractionRequest, GetSessionRequest, InteractionCapability,
    PendingTurnInteraction, ResolveTurnInteractionRequest, RespondApprovalRequest,
    ReturnInteractionPlan, SetSessionPlanModeRequest, StartSessionRequest, SubmitPromptRequest,
};

type ScriptedWrite = Arc<OnceLock<(&'static str, Value)>>;

async fn scripted_provider(
    question_count: usize,
    plan_count: usize,
    write: ScriptedWrite,
) -> Result<(
    String,
    tokio::sync::mpsc::UnboundedReceiver<Value>,
    tokio::task::JoinHandle<std::io::Result<()>>,
)> {
    let provider = TcpListener::bind("127.0.0.1:0").await?;
    let provider_url = format!("http://{}/v1", provider.local_addr()?);
    let (seen, requests) = tokio::sync::mpsc::unbounded_channel::<Value>();
    let provider_routes = Router::new().route("/v1/chat/completions", post(move |Json(request): Json<Value>| {
        let seen = seen.clone();
        let write = write.clone();
        async move {
            let wire_name = |canonical, prefix: &str| {
                request["tools"].as_array().and_then(|tools| {
                    tools.iter().filter_map(|tool| tool["function"]["name"].as_str())
                        .find(|name| *name == canonical || name.starts_with(prefix))
                }).map(str::to_owned)
            };
            let question = wire_name("ask_user_question", "ask_user_question__");
            let plan = wire_name("plan.submit", "plan_submit__");
            let write_tool = write.get().and_then(|(canonical, arguments)| {
                wire_name(*canonical, &format!("{}__", canonical.replace('.', "_")))
                    .map(|wire| (wire, arguments.to_string()))
            });
            let answered = request["messages"].as_array().map_or(0, |messages| messages.iter().filter(|message| message["role"] == "tool").count());
            let _ = seen.send(request);
            let choice = if let Some(name) = question.filter(|_| answered < question_count) {
                let id = if answered == 0 { "call_question" } else { "call_second" };
                json!({"message":{"role":"assistant","tool_calls":[{"id":id,"type":"function","function":{"name":name,"arguments":"{\"question\":\"Which format?\"}"}}]},"finish_reason":"tool_calls"})
            } else if let Some(name) = plan.filter(|_| (question_count..question_count + plan_count).contains(&answered)) {
                let revision = answered - question_count;
                let id = format!("call_plan_{revision}");
                let arguments = json!({"markdown":format!("Plan revision {}", revision + 1),"expected_revision":revision}).to_string();
                json!({"message":{"role":"assistant","tool_calls":[{"id":id,"type":"function","function":{"name":name,"arguments":arguments}}]},"finish_reason":"tool_calls"})
            } else if let Some((name, arguments)) = write_tool.filter(|_| answered == question_count + plan_count) {
                json!({"message":{"role":"assistant","tool_calls":[{"id":"call_write","type":"function","function":{"name":name,"arguments":arguments}}]},"finish_reason":"tool_calls"})
            } else {
                json!({"message":{"role":"assistant","content":"Finished"},"finish_reason":"stop"})
            };
            Json(json!({"choices":[choice]}))
        }
    }));
    let provider_task = tokio::spawn(async move { axum::serve(provider, provider_routes).await });
    Ok((provider_url, requests, provider_task))
}

#[cfg(feature = "edition-team")]
#[path = "../../../crates/zen-agent-app/tests/support/session_workspace.rs"]
#[allow(dead_code)]
mod session_workspace;

#[cfg(feature = "edition-team")]
mod team {
    use super::*;
    use axum::body::{to_bytes, Body};
    use http::{Request, StatusCode};
    use std::{sync::Arc, time::Duration};
    use tower::ServiceExt;
    use zen_agent_adapters::{
        mobile_access::sqlite::SqliteAccessStore, OpenAiCompatibleChatModel,
        SqliteRuntimeStateStore,
    };
    use zen_agent_app::{
        team_auth::{LoginPoll, TeamAuthService},
        workspace::WorkspaceService,
    };
    use zen_agent_domain::{
        ActorContext, ApprovalTtlPolicy, ExecutionOrigin, ExternalIdentity, OrgRole, TeamUser,
        UserId,
    };
    use zen_agent_ports::{IdentityProviderPort, TeamGovernanceChange, TeamIdentityStorePort};
    use zen_agent_service::{
        config::{ResolvedChatModelConfig, ResolvedProviderCapability},
        grpc::{ConfiguredChatModel, SwitchableChatModel},
        team_auth::{self, TeamIngress},
    };

    struct IdentityProvider;

    #[async_trait::async_trait]
    impl IdentityProviderPort for IdentityProvider {
        fn authorization_url(&self, state: &str) -> Result<String> {
            Ok(format!("https://provider.example?state={state}"))
        }
        async fn exchange_code(&self, code: &str) -> Result<ExternalIdentity> {
            ExternalIdentity::feishu("app", "tenant", code)
        }
    }

    async fn user(
        store: &SqliteRuntimeStateStore,
        auth: &TeamAuthService,
        name: &str,
        org_role: OrgRole,
    ) -> Result<(ActorContext, String)> {
        let user = TeamUser {
            user_id: UserId(uuid::Uuid::new_v4()),
            display_name: name.into(),
            org_role,
            enabled: true,
        };
        store.create_user(&user).await?;
        let external = ExternalIdentity::feishu("app", "tenant", name)?;
        store
            .link_identity(
                &user.user_id,
                external.provider(),
                external.external_user_id(),
            )
            .await?;
        let login = auth.start("web", name).await?;
        let browser = auth.browser_binding()?;
        let href = auth
            .begin_oauth(&login.user_code, &browser.csrf, &browser.cookie)
            .await?;
        auth.callback(href.split("state=").nth(1).unwrap(), &browser.cookie, name)
            .await?;
        let LoginPoll::Token { token, .. } = auth.poll(&login.device_secret).await? else {
            anyhow::bail!("missing test identity token")
        };
        Ok((
            ActorContext::from_verified(&user, ExecutionOrigin::RemoteHttp),
            token,
        ))
    }

    async fn call(
        router: &Router,
        method: &str,
        uri: &str,
        token: &str,
        body: Option<Value>,
    ) -> Result<(StatusCode, Value)> {
        let data = body.map(|body| body.to_string()).unwrap_or_default();
        let request = Request::builder()
            .method(method)
            .uri(uri)
            .header("host", "zen.example")
            .header("authorization", format!("Bearer {token}"))
            .header("content-type", "application/json")
            .header("content-length", data.len())
            .body(Body::from(data))?;
        let response = router.clone().oneshot(request).await?;
        let status = response.status();
        let body = to_bytes(response.into_body(), 64 * 1024).await?;
        Ok((
            status,
            if body.is_empty() {
                Value::Null
            } else {
                serde_json::from_slice(&body)?
            },
        ))
    }

    #[tokio::test]
    async fn team_http_keeps_the_selected_profile_and_question_capability_after_rebuild(
    ) -> Result<()> {
        team_turn(false).await
    }

    #[tokio::test]
    async fn interaction_to_plan_and_write_approval_team_http() -> Result<()> {
        let _ = tracing_subscriber::fmt().with_test_writer().try_init();
        team_turn(true).await
    }

    async fn team_turn(write: bool) -> Result<()> {
        let write_action = ScriptedWrite::default();
        let (provider_url, mut requests, provider_task) =
            scripted_provider(2, 2, write_action.clone()).await?;
        let directory = tempfile::tempdir()?;
        let root = directory.path();
        let database = root.join("state.db");
        let workspace_root = root.join("users");
        let policy = root.join("risk-policy.toml");
        std::fs::copy(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../packaging/policies/team-risk-policy.toml"),
            &policy,
        )?;
        let ttl = ApprovalTtlPolicy::new(
            zen_agent_domain::DEFAULT_APPROVAL_REQUEST_TTL_SECONDS,
            zen_agent_domain::MAX_SESSION_GRANT_TTL_SECONDS,
            zen_agent_domain::MAX_EXACT_RULE_GRANT_TTL_SECONDS,
        )?;
        let state_path = zen_agent_adapters::migrate_approval_authority_v0200(&database)
            .await?
            .database_path;
        let store = Arc::new(SqliteRuntimeStateStore::connect_v0200_fenced(&database, ttl).await?);
        let access = Arc::new(SqliteAccessStore::connect(&root.join("access.db")).await?);
        let auth = Arc::new(
            TeamAuthService::new(
                store.clone(),
                store.clone(),
                Some(Arc::new(IdentityProvider)),
            )
            .await?,
        );
        let (owner, token) = user(&store, &auth, "owner", OrgRole::Member).await?;
        let (_, foreign) = user(&store, &auth, "foreign", OrgRole::Member).await?;
        let containers = Arc::new(session_workspace::FakeContainer::default());
        let workspace = Arc::new(
            WorkspaceService::new(store.clone(), workspace_root.clone())?
                .with_session_containers(containers.clone()),
        );
        let config = ResolvedChatModelConfig::openai_compatible(
            provider_url.clone(),
            "selected-profile-model".to_owned(),
            "UNUSED_FIXTURE_KEY".to_owned(),
            5,
            ResolvedProviderCapability {
                streaming: false,
                tool_calls: true,
                max_context_units: Some(16_000),
                unsupported_feature_reason: None,
            },
            Vec::new(),
        );
        let build = || async {
            let model = SwitchableChatModel::new(
                ConfiguredChatModel::Stub(zen_agent_adapters::StubChatModel),
                ResolvedChatModelConfig::stub_default().provider_status(),
                Default::default(),
            );
            model.set_scoped_model(
                "profile:selected",
                ConfiguredChatModel::OpenAiCompatible(OpenAiCompatibleChatModel::new(
                    provider_url.clone(),
                    "selected-profile-model".to_owned(),
                    "fixture-key".to_owned(),
                    Duration::from_secs(5),
                )?),
                config.provider_status(),
            )?;
            let app = zen_agent_app::RuntimeBuilder::sqlite_defaults()
                .with_team_enforced(true)
                .with_team_risk_policy_path(policy.clone())
                .with_sqlite_runtime_state_store(store.as_ref().clone())
                .with_database_url(format!(
                    "sqlite://{}",
                    database.to_string_lossy().replace('\\', "/")
                ))
                .with_workspace_root(workspace_root.clone())
                .with_session_workspace(workspace.clone())
                .build_with_chat_model(model.clone())
                .await?;
            let router = team_auth::router(
                TeamIngress::new(auth.clone(), "https://zen.example", None)?
                    .with_resources(store.clone(), access.clone())
                    .with_workspace_files(store.clone(), workspace_root.clone())?
                    .with_session_containers(containers.clone())?
                    .with_provider_state(model)
                    .with_governance_app(app.clone()),
            );
            Ok::<_, anyhow::Error>((app, router))
        };
        let selected = workspace.ensure_default(&owner).await?;
        let session = workspace
            .create_session(&owner, Some(&selected.workspace_id), None)
            .await?;
        workspace
            .prepare_session(&owner, &session.session_id, &[])
            .await?;
        let publish_path = "published/p0-approved-write.txt";
        let publication = if write {
            use zen_agent_domain::{ProjectId, ProjectRole};
            let (maintainer, maintainer_token) =
                user(&store, &auth, "maintainer", OrgRole::Admin).await?;
            let project = ProjectId(uuid::Uuid::new_v4());
            store
                .apply_team_governance(
                    &maintainer,
                    &TeamGovernanceChange::CreateProject {
                        project_id: project,
                        name: "Publication fixture".into(),
                    },
                )
                .await?;
            for (actor, role) in [
                (&owner, ProjectRole::Developer),
                (&maintainer, ProjectRole::Maintainer),
            ] {
                store
                    .apply_team_governance(
                        &maintainer,
                        &TeamGovernanceChange::ProjectMember {
                            project_id: project,
                            user_id: actor.user_id(),
                            role: Some(role),
                        },
                    )
                    .await?;
            }
            std::fs::write(
                session.authorization_root.join("workspace/outputs/p0.txt"),
                b"Approved body",
            )?;
            let artifact = workspace
                .deliver_artifact(&owner, &session.session_id, "p0.txt")
                .await?;
            write_action.set(("workspace.publish_document", json!({
                "artifact_id":artifact.artifact_id,"project_id": project,"document_path": publish_path,
            }))).unwrap();
            Some((project, maintainer_token))
        } else {
            None
        };
        let prefix = format!("/api/v1/sessions/{}", session.session_id.0);
        let pending_path = format!("{prefix}/interactions/pending");
        let (app, router) = build().await?;
        if !write {
            use zen_agent_ports::TurnInteractionStorePort;
            store.write_execution_todo(&session.session_id, serde_json::from_value(json!({
                "expected_revision":0,"items":[{"id":"fixture","text":"Verify","status":"in_progress"}]
            }))?, false).await?;
            let detail = call(
                &router,
                "GET",
                &format!("{prefix}?message_limit=1"),
                &token,
                None,
            )
            .await?;
            assert_eq!(detail.0, StatusCode::OK);
            assert_eq!(detail.1["execution_todo"]["revision"], 1);
            assert_eq!(detail.1["execution_todo"]["items"][0]["id"], "fixture");
            assert_eq!(
                call(&router, "GET", &prefix, &foreign, None).await?.0,
                StatusCode::NOT_FOUND
            );
            let stream = router
                .clone()
                .oneshot(
                    Request::builder()
                        .uri(format!("{prefix}/events"))
                        .header("host", "zen.example")
                        .header("authorization", format!("Bearer {token}"))
                        .body(Body::empty())?,
                )
                .await?;
            assert_eq!(stream.status(), StatusCode::OK);
            let mut stream = stream.into_body().into_data_stream();
            let chunk = tokio::time::timeout(
                Duration::from_secs(2),
                tokio_stream::StreamExt::next(&mut stream),
            )
            .await?
            .unwrap()?;
            assert!(std::str::from_utf8(&chunk)?.contains("ExecutionTodoChanged"));
        }
        assert_eq!(
            call(
                &router,
                "POST",
                &format!("{prefix}/plan-mode"),
                &token,
                Some(json!({"enabled":true}))
            )
            .await?
            .0,
            StatusCode::OK
        );
        let reply = call(&router, "POST", &format!("{prefix}/prompts"), &token, Some(json!({
            "prompt_text":"Choose a format", "model_profile_id":"selected", "interaction_capabilities":["QUESTION","PLAN_REVIEW"]
        }))).await?;
        assert_eq!(reply.0, StatusCode::OK, "{}", reply.1);
        let first_request = requests.try_recv().ok();
        assert_eq!(
            reply.1["task_lifecycle_state"],
            "WAITING_INTERACTION",
            "reply: {}; provider tools: {:?}",
            reply.1,
            first_request
                .as_ref()
                .and_then(|request| request["tools"].as_array())
                .map(|tools| tools
                    .iter()
                    .map(|tool| &tool["function"]["name"])
                    .collect::<Vec<_>>())
        );
        assert_eq!(
            call(&router, "GET", &pending_path, &foreign, None).await?.0,
            StatusCode::NOT_FOUND
        );
        drop(router);
        drop(app);
        let (app, router) = build().await?;
        let pending =
            call(&router, "GET", &pending_path, &token, None).await?.1["interaction"].clone();
        assert_eq!(pending["tool_call_id"], "call_question");
        let resolve_path = format!(
            "{prefix}/interactions/{}/resolve",
            pending["interaction_id"].as_str().unwrap()
        );
        let body = json!({"expected_revision":pending["revision"],"decision":{"kind":"answer_text","text":"Markdown"}});
        assert_eq!(
            call(&router, "POST", &resolve_path, &foreign, Some(body.clone()))
                .await?
                .0,
            StatusCode::NOT_FOUND
        );
        assert_eq!(
            call(&router, "POST", &resolve_path, &token, Some(body))
                .await?
                .0,
            StatusCode::NO_CONTENT
        );
        assert!(app.resume_one_turn_interaction().await?);
        let second =
            call(&router, "GET", &pending_path, &token, None).await?.1["interaction"].clone();
        assert_eq!(second["turn_id"], pending["turn_id"]);
        assert_eq!(second["tool_call_id"], "call_second");
        assert_eq!(first_request.unwrap()["model"], "selected-profile-model");
        assert_eq!(requests.try_recv()?["model"], "selected-profile-model");

        let resolve = |id: &str| format!("{prefix}/interactions/{id}/resolve");
        let path = resolve(second["interaction_id"].as_str().unwrap());
        let body = json!({"expected_revision":second["revision"],"decision":{"kind":"answer_text","text":"Text"}});
        assert_eq!(
            call(&router, "POST", &path, &token, Some(body)).await?.0,
            StatusCode::NO_CONTENT
        );
        assert!(app.resume_one_turn_interaction().await?);
        let mut review_id = String::new();
        for (index, decision) in ["return_plan", "approve_plan"].into_iter().enumerate() {
            let review =
                call(&router, "GET", &pending_path, &token, None).await?.1["interaction"].clone();
            assert_eq!(review["kind"], "plan_review");
            assert_eq!(review["turn_id"], pending["turn_id"]);
            assert_eq!(review["tool_call_id"], format!("call_plan_{index}"));
            assert_eq!(review["payload"]["plan_revision"], index + 1);
            let version = &review["payload"];
            let mut body = json!({"expected_revision":review["revision"],"decision":{
                "kind":decision, "plan_id":version["plan_id"],"plan_revision":version["plan_revision"],"digest":version["digest"]
            }});
            if decision == "return_plan" {
                body["decision"]["feedback"] = json!("Revise it");
            }
            review_id = review["interaction_id"].as_str().unwrap().to_owned();
            let path = resolve(&review_id);
            let mut stale = body.clone();
            stale["decision"]["digest"] = json!("stale");
            assert_eq!(
                call(&router, "POST", &path, &token, Some(stale)).await?.0,
                StatusCode::CONFLICT
            );
            assert_eq!(
                call(&router, "POST", &path, &token, Some(body)).await?.0,
                StatusCode::NO_CONTENT
            );
            assert!(app.resume_one_turn_interaction().await?);
        }
        assert!(!app.is_session_plan_mode(&session.session_id).await?);
        assert_eq!(
            call(&router, "GET", &pending_path, &token, None).await?.1["interaction"],
            Value::Null
        );
        if let Some((project, maintainer_token)) = publication {
            let document_versions = async || -> Result<i64> {
                use sqlx::Connection;
                let options = sqlx::sqlite::SqliteConnectOptions::new()
                    .filename(&state_path)
                    .read_only(true);
                let mut reader = sqlx::SqliteConnection::connect_with(&options).await?;
                Ok(sqlx::query_scalar(
                    "SELECT COUNT(*) FROM project_document_versions v
                    JOIN project_documents d ON d.document_id = v.document_id
                    WHERE d.project_id = ? AND d.document_path = ?",
                )
                .bind(project.0.to_string())
                .bind(publish_path)
                .fetch_one(&mut reader)
                .await?)
            };
            assert_eq!(document_versions().await?, 0);
            let detail = call(&router, "GET", &prefix, &token, None).await?.1;
            let approval = &detail["pending_approvals"][0];
            let approval_id = approval["request_id"]
                .as_str()
                .unwrap_or_else(|| panic!("{detail}"));
            assert_ne!(approval_id, review_id);
            assert_eq!(approval["turn_id"], pending["turn_id"]);
            assert_eq!(detail["tasks"][0]["lifecycle_state"], "WAITING_APPROVAL");
            let competing = call(
                &router,
                "POST",
                &format!("{prefix}/prompts"),
                &token,
                Some(json!({
                    "prompt_text":"A competing prompt", "async_mode":true
                })),
            )
            .await?;
            assert_eq!(competing.0, StatusCode::CONFLICT, "{}", competing.1);
            assert_eq!(competing.1["error"], "turn.session_busy");
            let decide_path = format!("{prefix}/approvals/{approval_id}/decide");
            let body = json!({"decision":"approve","scope":"once"});
            let accepted = call(
                &router,
                "POST",
                &decide_path,
                &maintainer_token,
                Some(body.clone()),
            )
            .await?;
            assert_eq!(accepted.0, StatusCode::OK, "{}", accepted.1);
            assert_eq!(accepted.1["approval_state"], "APPROVED", "{}", accepted.1);
            assert_eq!(accepted.1["approval_request_id"], approval_id);
            let detail = call(&router, "GET", &prefix, &token, None).await?.1;
            assert_eq!(
                detail["tasks"][0]["lifecycle_state"], "COMPLETED",
                "{detail}"
            );
            assert_eq!(document_versions().await?, 1);
            let retry = call(&router, "POST", &decide_path, &maintainer_token, Some(body)).await?;
            assert_eq!(retry.0, StatusCode::CONFLICT, "{}", retry.1);
            assert_eq!(document_versions().await?, 1);
        } else {
            use zen_agent_ports::RuntimeEventStorePort;
            for index in 0..201 {
                store
                    .append_event(zen_agent_domain::RuntimeEventRecord {
                        event_id: zen_agent_domain::RuntimeEventId(uuid::Uuid::new_v4()),
                        session_id: session.session_id.clone(),
                        sequence_no: 0,
                        event_kind: zen_agent_domain::RuntimeEventKind::UserPromptSubmitted,
                        payload_json: json!({"prompt_text":format!("Recent message {index}")})
                            .to_string(),
                        recorded_at: time::OffsetDateTime::now_utc(),
                    })
                    .await?;
            }
            let window = store
                .list_team_session_live_events(&owner.user_id(), &session.session_id, 200)
                .await?;
            assert_eq!(window.len(), 200);
            assert!(window.iter().all(|event| event.event_kind
                != zen_agent_domain::RuntimeEventKind::ExecutionTodoChanged));
            let detail = call(&router, "GET", &prefix, &token, None).await?;
            assert_eq!(detail.1["execution_todo"]["revision"], 1);
        }
        provider_task.abort();
        Ok(())
    }
}

#[tokio::test]
async fn personal_grpc_answers_the_original_question_after_reconnecting() -> Result<()> {
    personal_turn(false).await
}

#[tokio::test]
async fn interaction_to_plan_and_write_approval_personal_grpc() -> Result<()> {
    personal_turn(true).await
}

async fn personal_turn(write: bool) -> Result<()> {
    let write_action = ScriptedWrite::default();
    if write {
        write_action
            .set((
                "native.fs.write",
                json!({"path":"p0-approved-write.txt","content":"Approved body"}),
            ))
            .unwrap();
    }
    let (provider_url, mut requests, provider_task) = scripted_provider(1, 2, write_action).await?;
    let directory = tempfile::tempdir()?;
    std::fs::write(
        directory.path().join("service.json"),
        r#"{"bind_address":"127.0.0.1:0","auth":{"mode":"local_dev_single_user"},"chat_model":{"provider":"stub"}}"#,
    )?;
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let address = listener.local_addr()?;
    let database = directory.path().join("runtime.db");
    let mut config = zen_agent_service::config::resolve_service_config(
        Some(address),
        Some(format!(
            "sqlite://{}",
            database.to_string_lossy().replace('\\', "/")
        )),
        Some(directory.path().to_path_buf()),
    )?;
    config.workspace_root = directory.path().join("workspace");
    std::fs::create_dir_all(&config.workspace_root)?;
    let workspace = config.workspace_root.clone();
    let key = format!(
        "ZEN_AGENT_INTERACTION_TEST_KEY_{}",
        uuid::Uuid::new_v4().simple()
    );
    std::env::set_var(&key, "fixture-key");
    config.chat_model = zen_agent_service::config::ResolvedChatModelConfig::openai_compatible(
        provider_url,
        "scripted-interaction".into(),
        key.clone(),
        5,
        zen_agent_service::config::ResolvedProviderCapability {
            streaming: false,
            tool_calls: true,
            max_context_units: Some(16_000),
            unsupported_feature_reason: None,
        },
        vec![zen_agent_service::config::ResolvedModelEntry {
            model: "scripted-interaction".to_owned(),
            display_name: "Scripted interaction".to_owned(),
            max_context_units: Some(16_000),
            supports_tools: true,
            supports_streaming: false,
            timeout_secs: None,
            stream_idle_timeout_secs: None,
            tool_calls_state: "supported".to_owned(),
            tool_calls_unsupported_reason: None,
            streaming_state: "unsupported".to_owned(),
            streaming_unsupported_reason: Some("provider_unsupported".to_owned()),
        }],
    );
    let (shutdown, stop) = tokio::sync::oneshot::channel();
    let mut service = tokio::spawn(
        zen_agent_service::grpc::serve_with_listener_shutdown_and_config(
            listener,
            config,
            async move {
                let _ = stop.await;
            },
        ),
    );
    let endpoint = format!("http://{address}");
    let mut client = tokio::select! {
        result = &mut service => {
            result??;
            anyhow::bail!("test service stopped before becoming ready");
        }
        client = async {
            loop {
                if let Ok(mut client) = SessionControlClient::connect(endpoint.clone()).await {
                    if client.list_sessions(zen_agent_proto::control::ListSessionsRequest::default()).await.is_ok() {
                        break client;
                    }
                }
                tokio::time::sleep(std::time::Duration::from_millis(50)).await;
            }
        } => client,
        _ = tokio::time::sleep(std::time::Duration::from_secs(10)) => {
            anyhow::bail!("test service readiness timed out");
        }
    };
    let session = client
        .start_session(StartSessionRequest {
            working_directory: workspace.to_string_lossy().into_owned(),
        })
        .await?
        .into_inner();
    let legacy = client
        .submit_prompt(SubmitPromptRequest {
            subagent_preset: None,
            session_id: session.session_id.clone(),
            prompt_text: "Former client".into(),
            ..Default::default()
        })
        .await?
        .into_inner();
    assert_eq!(legacy.task_lifecycle_state, "COMPLETED");
    let pending = client
        .get_pending_turn_interaction(GetPendingTurnInteractionRequest {
            session_id: session.session_id.clone(),
        })
        .await?
        .into_inner();
    assert!(pending.interaction.is_none());
    assert!(
        client
            .set_session_plan_mode(SetSessionPlanModeRequest {
                session_id: session.session_id.clone(),
                enabled: true,
            })
            .await?
            .into_inner()
            .enabled
    );
    let paused = client
        .submit_prompt(SubmitPromptRequest {
            subagent_preset: None,
            session_id: session.session_id.clone(),
            prompt_text: "New client".into(),
            interaction_capabilities: vec![
                InteractionCapability::Question as i32,
                InteractionCapability::PlanReview as i32,
            ],
            ..Default::default()
        })
        .await?
        .into_inner();
    assert_eq!(paused.task_lifecycle_state, "WAITING_INTERACTION");
    let _ = requests.recv().await.unwrap();
    let _ = requests.recv().await.unwrap();
    drop(client);
    let mut client = SessionControlClient::connect(endpoint.clone()).await?;
    let pending = client
        .get_pending_turn_interaction(GetPendingTurnInteractionRequest {
            session_id: session.session_id.clone(),
        })
        .await?
        .into_inner()
        .interaction
        .unwrap();
    assert_eq!(pending.turn_id, paused.turn_id);
    assert_eq!(pending.task_id, paused.task_id);
    assert_eq!(pending.tool_call_id, "call_question");
    let answer = ResolveTurnInteractionRequest {
        session_id: session.session_id.clone(),
        interaction_id: pending.interaction_id,
        expected_revision: pending.revision,
        decision: Some(Decision::AnswerText(AnswerInteractionText {
            text: "Markdown".into(),
        })),
    };
    client.resolve_turn_interaction(answer.clone()).await?;
    assert_eq!(
        client
            .resolve_turn_interaction(answer)
            .await
            .unwrap_err()
            .code(),
        tonic::Code::Aborted
    );
    let resumed = tokio::time::timeout(std::time::Duration::from_secs(10), requests.recv())
        .await?
        .unwrap();
    let answer = resumed["messages"]
        .as_array()
        .unwrap()
        .iter()
        .find(|message| message["tool_call_id"] == "call_question")
        .unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(answer["content"].as_str().unwrap())?["text"],
        "Markdown"
    );
    let mut review_id = String::new();
    for index in 0..2 {
        let review = wait_pending_plan(&mut client, &session.session_id).await?;
        assert_eq!(review.turn_id, paused.turn_id);
        assert_eq!(review.tool_call_id, format!("call_plan_{index}"));
        let version: Value = serde_json::from_str(&review.payload_json)?;
        let plan_id = version["plan_id"].as_str().unwrap().to_owned();
        let plan_revision = version["plan_revision"].as_u64().unwrap();
        let digest = version["digest"].as_str().unwrap().to_owned();
        assert_eq!(plan_revision, index + 1);
        review_id = review.interaction_id.clone();
        let decision = if index == 0 {
            Decision::ReturnPlan(ReturnInteractionPlan {
                plan_id,
                plan_revision,
                digest,
                feedback: "Revise it".to_owned(),
            })
        } else {
            Decision::ApprovePlan(ApproveInteractionPlan {
                plan_id,
                plan_revision,
                digest,
            })
        };
        client
            .resolve_turn_interaction(ResolveTurnInteractionRequest {
                session_id: session.session_id.clone(),
                interaction_id: review.interaction_id,
                expected_revision: review.revision,
                decision: Some(decision),
            })
            .await?;
        let resent = tokio::time::timeout(std::time::Duration::from_secs(10), requests.recv())
            .await?
            .unwrap();
        let message = resent["messages"]
            .as_array()
            .unwrap()
            .iter()
            .find(|message| message["tool_call_id"] == review.tool_call_id)
            .unwrap();
        let result: Value = serde_json::from_str(message["content"].as_str().unwrap())?;
        assert_eq!(
            result["status"],
            if index == 0 { "returned" } else { "approved" }
        );
    }
    if write {
        let path = workspace.join("p0-approved-write.txt");
        let approval_id = tokio::time::timeout(std::time::Duration::from_secs(10), async {
            loop {
                let snapshot = client
                    .get_session(GetSessionRequest {
                        session_id: session.session_id.clone(),
                    })
                    .await?
                    .into_inner();
                if !snapshot.latest_approval_request_id.is_empty() {
                    break Ok::<_, tonic::Status>(snapshot.latest_approval_request_id);
                }
                tokio::time::sleep(std::time::Duration::from_millis(50)).await;
            }
        })
        .await??;
        assert_ne!(approval_id, review_id);
        assert!(!path.exists());
        assert!(client
            .submit_prompt(SubmitPromptRequest {
                subagent_preset: None,
                session_id: session.session_id.clone(),
                prompt_text: "A competing prompt".to_owned(),
                ..Default::default()
            })
            .await
            .is_err());
        let mut approvals = ApprovalControlClient::connect(endpoint).await?;
        let request = RespondApprovalRequest {
            approval_request_id: approval_id,
            decision: "approve".to_owned(),
            note: "Apply the approved plan".to_owned(),
            ..Default::default()
        };
        let reply = approvals
            .respond_approval(request.clone())
            .await?
            .into_inner();
        assert_eq!(reply.turn_id, paused.turn_id);
        assert_eq!(reply.task_lifecycle_state, "COMPLETED");
        assert_eq!(std::fs::read_to_string(path)?, "Approved body");
        assert!(approvals.respond_approval(request).await.is_err());
    }
    drop(client);
    let _ = shutdown.send(());
    service.await??;
    provider_task.abort();
    std::env::remove_var(key);
    Ok(())
}

async fn wait_pending_plan(
    client: &mut SessionControlClient<tonic::transport::Channel>,
    session: &str,
) -> Result<PendingTurnInteraction> {
    Ok(
        tokio::time::timeout(std::time::Duration::from_secs(10), async {
            loop {
                let pending = client
                    .get_pending_turn_interaction(GetPendingTurnInteractionRequest {
                        session_id: session.to_owned(),
                    })
                    .await?
                    .into_inner()
                    .interaction;
                if let Some(pending) =
                    pending.filter(|item| item.kind == InteractionCapability::PlanReview as i32)
                {
                    break Ok::<_, tonic::Status>(pending);
                }
                tokio::time::sleep(std::time::Duration::from_millis(50)).await;
            }
        })
        .await??,
    )
}
