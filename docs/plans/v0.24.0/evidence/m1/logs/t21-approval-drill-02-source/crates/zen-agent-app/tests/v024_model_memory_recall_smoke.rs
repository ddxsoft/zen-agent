use anyhow::Result;
use async_trait::async_trait;
use serde_json::{json, Value};
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc, Mutex,
};
use zen_agent_adapters::SqliteRuntimeStateStore;
use zen_agent_app::{MemoryOnDemandRecallInput, RuntimeBuilder};
use zen_agent_domain::*;
use zen_agent_ports::{ChatModelPort, TeamIdentityStorePort};

#[path = "support/session_workspace.rs"]
mod container_fixture;

#[test]
fn v024_t21_approval_wait_rechecks_revocation_and_deleted_memory() -> Result<()> {
    run(|| async {
        use zen_agent_ports::{ApprovalAuthorityStorePort, RuntimeEventStorePort, TaskStorePort};
        for fault in ["disabled_user", "removed_project_member", "deleted_memory"] {
            let dir=tempfile::tempdir()?;
            let configured=dir.path().join("state.db");
            let ttl=ApprovalTtlPolicy::new(600,28800,86400)?;
            let store=Arc::new(SqliteRuntimeStateStore::connect_v0200_fenced(&configured,ttl.clone()).await?);
            let authority=zen_agent_adapters::SqliteApprovalAuthorityStore::connect_v0200_fenced(&configured,ttl).await?;
            let user=TeamUser {user_id:UserId(uuid::Uuid::new_v4()),display_name:"approval owner".into(),org_role:OrgRole::Member,enabled:true};
            store.create_user(&user).await?;
            let actor=ActorContext::from_verified(&user,ExecutionOrigin::LocalInteractive);
            let project=TeamProject {project_id:ProjectId(uuid::Uuid::new_v4()),name:"approval project".into(),enabled:true};
            store.create_project(&project).await?;
            store.set_project_member(&project.project_id,&user.user_id,ProjectRole::Maintainer).await?;
            let containers=Arc::new(container_fixture::FakeContainer::default());
            let workspace=Arc::new(zen_agent_app::workspace::WorkspaceService::new(store.clone(),dir.path().join("users"))?.with_session_containers(containers));
            let owned=workspace.create_owned_workspace(&actor,"approval workspace",Some(&project.project_id)).await?;
            let session=workspace.create_session(&actor,Some(&owned.workspace_id),None).await?;
            let retrieval=zen_agent_app::team_retrieval::TeamRetrievalService::new(store.clone());
            let memory=retrieval.create_memory(&actor,&session.session_id,
                MemoryRecord::new_user("P314".into(),"P314 WAITING_PRIVATE_NONCE".into(),time::OffsetDateTime::now_utc())).await?;
            let policy=dir.path().join("risk-policy.toml");
            std::fs::write(&policy,concat!(include_str!("../../../packaging/policies/team-risk-policy.toml"),
                "\n[tools.\"memory.recall_on_demand\"]\nrisk_class=\"read_workspace\"\ndecision=\"approve_once\"\n"))?;
            let model=RecallModel {calls:Arc::new(AtomicUsize::new(1)),requests:Arc::new(Mutex::new(Vec::new())),args:json!({})};
            let app=RuntimeBuilder::sqlite_defaults().with_team_enforced(true).with_team_risk_policy_path(policy)
                .with_database_url(format!("sqlite://{}",configured.display()).replace('\\',"/"))
                .with_sqlite_runtime_state_store((*store).clone()).with_workspace_root(dir.path().join("users"))
                .with_session_workspace(workspace).build_with_chat_model(model.clone()).await?;
            let ingress=|| -> Result<zen_agent_app::TrustedIngressContext> {
                zen_agent_app::TrustedIngressContext::local_loopback_control_plane("127.0.0.1:10001".parse()?,
                    Some("127.0.0.1:10002".parse()?))?.with_actor(actor.clone())
            };
            let reply=app.session().submit_prompt_from_ingress(zen_agent_app::SubmitPromptInput {
                session_id:session.session_id.0.to_string(),turn_id:None,
                prompt_text:r#"tool:memory.recall_on_demand {"query_text":"P314","scopes":["USER"],"limit":5,"char_budget":4096}"#.into(),skill_names:vec![]
            },ingress()?).await?;
            let task_id=TaskId(uuid::Uuid::parse_str(&reply.task_id)?);
            let task=tokio::time::timeout(std::time::Duration::from_secs(10),async {
                loop {
                    let task=store.get_task(&task_id).await?.expect("admitted task");
                    if matches!(task.lifecycle_state,TaskLifecycleState::WaitingApproval|TaskLifecycleState::Completed|TaskLifecycleState::Failed|TaskLifecycleState::Canceled) {return Ok::<_,anyhow::Error>(task)}
                    tokio::time::sleep(std::time::Duration::from_millis(20)).await;
                }
            }).await??;
            assert_eq!(task.lifecycle_state,TaskLifecycleState::WaitingApproval,"fault scene did not reach approval: {fault}");
            let request=authority.get_latest_scoped_request_for_task(&task_id).await?.expect("Once request");
            match fault {
                "disabled_user"=>store.set_user_enabled(&user.user_id,false).await?,
                "removed_project_member"=>store.remove_project_member(&project.project_id,&user.user_id).await?,
                "deleted_memory"=>{
                    let layout=zen_agent_adapters::migrate_approval_authority_v0200(&configured).await?;
                    let raw=sqlx::SqlitePool::connect(&format!("sqlite://{}",layout.database_path.display()).replace('\\',"/")).await?;
                    sqlx::query("DELETE FROM memories WHERE memory_id=?").bind(memory.memory_id.0.to_string()).execute(&raw).await?;
                    raw.close().await;
                },_=>unreachable!()
            }
            let response=app.task().respond_approval_from_ingress(request.request_id.to_string(),"approve".into(),"synthetic scope drill".into(),
                zen_agent_app::RespondApprovalOptions {requested_scope:Some(ApprovalScope::Once),..Default::default()},ingress()?).await;
            if fault != "deleted_memory" {
                assert!(response.is_err(),"revoked approval must fail: {fault}");
                let error=response.unwrap_err().to_string();
                assert!(!error.contains("unavailable"),"denial must stay explicit: {error}");
            } else { response?; }
            let events=store.list_session_events(&session.session_id).await?;
            for event in events.iter().filter(|e|e.event_kind==RuntimeEventKind::ToolCallCompleted) {
                assert!(!event.payload_json.contains("WAITING_PRIVATE_NONCE"),"deleted/revoked body returned: {fault}");
            }
            let requests=model.requests.lock().unwrap();
            assert!(requests.iter().flat_map(|r|&r.messages).all(|m|!m.content.contains("WAITING_PRIVATE_NONCE")));
            println!("approval_wait fault={fault} task={:?}",store.get_task(&task_id).await?.unwrap().lifecycle_state);
        }
        Ok(())
    })
}

struct DeniedChannelStore {
    resolved: AtomicUsize,
}
#[async_trait]
impl zen_agent_ports::MemoryStorePort for DeniedChannelStore {
    async fn create_memory(&self, _: MemoryRecord) -> Result<MemoryRecord> {
        unreachable!()
    }
    async fn update_memory(&self, _: MemoryRecord) -> Result<MemoryRecord> {
        unreachable!()
    }
    async fn get_memory(&self, _: &MemoryId) -> Result<Option<MemoryRecord>> {
        unreachable!()
    }
    async fn load_fts_recall_channel(&self, _: RecallChannelRequest) -> Result<RecallChannelBatch> {
        anyhow::bail!("team.retrieval.denied")
    }
    async fn load_keyword_recall_channel(
        &self,
        _: RecallChannelRequest,
    ) -> Result<RecallChannelBatch> {
        Ok(RecallChannelBatch {
            channel: RecallChannel::Keyword,
            hits: vec![],
            scanned_count: 0,
            truncated: false,
            degraded_reason: None,
        })
    }
    async fn resolve_recall_records(
        &self,
        _: &MemoryRecallQuery,
        _: &[MemoryIdentity],
    ) -> Result<Vec<MemoryRecord>> {
        self.resolved.fetch_add(1, Ordering::SeqCst);
        Ok(vec![])
    }
    async fn recall_memories_for_context(
        &self,
        _: MemoryRecallQuery,
    ) -> Result<Vec<MemoryRecallResult>> {
        unreachable!()
    }
    async fn recall_memories_for_context_with_diagnostics(
        &self,
        _: MemoryRecallQuery,
    ) -> Result<MemoryRecallOutcome> {
        unreachable!()
    }
    async fn list_memories_for_context(
        &self,
        _: &str,
        _: Option<&SessionId>,
    ) -> Result<Vec<MemoryRecord>> {
        unreachable!()
    }
    async fn list_memory_quality_recall_events(
        &self,
        _: &str,
        _: time::OffsetDateTime,
        _: time::OffsetDateTime,
        _: u32,
    ) -> Result<Vec<zen_agent_ports::MemoryQualityRecallEvent>> {
        unreachable!()
    }
    async fn count_committed_memories(&self, _: &str) -> Result<u32> {
        unreachable!()
    }
}

#[tokio::test]
async fn v024_t21_channel_denial_prevents_authoritative_resolution() -> Result<()> {
    let store = DeniedChannelStore {
        resolved: AtomicUsize::new(0),
    };
    let query = MemoryRecallQuery {
        owner_id: UserId::local_single_user(),
        workspace_id: "default".into(),
        session_id: None,
        scopes: vec![MemoryScope::User],
        prompt: "P314".into(),
        limit: 5,
        char_budget: 4096,
        min_score: None,
        now: time::OffsetDateTime::now_utc(),
    };
    let fusion = zen_agent_app::execute_recall_fusion(&store, None, query.clone(), false).await;
    assert_eq!(
        store.resolved.load(Ordering::SeqCst),
        0,
        "denied channel must stop authoritative reads"
    );
    let result = zen_agent_app::plan_normalized_memory_recall(
        &query,
        fusion,
        &[],
        &[],
        &RecallScoringPolicyV1::release_default(),
    );
    assert!(
        result.is_err(),
        "authorization denial must not become an empty/unavailable success"
    );
    assert!(result
        .unwrap_err()
        .to_string()
        .contains("team.retrieval.denied"));
    Ok(())
}

#[derive(Clone)]
struct RecallModel {
    calls: Arc<AtomicUsize>,
    requests: Arc<Mutex<Vec<ChatCompletionRequest>>>,
    args: Value,
}
#[async_trait]
impl ChatModelPort for RecallModel {
    async fn complete(&self, request: ChatCompletionRequest) -> Result<ChatCompletionResult> {
        self.requests.lock().unwrap().push(request);
        Ok(ChatCompletionResult {
            outcome: if self.calls.fetch_add(1, Ordering::SeqCst) == 0 {
                ChatCompletionOutcome::ToolCalls {
                    tool_calls: vec![ModelToolCall {
                        tool_call_id: "m1-recall".into(),
                        tool_name: "memory.recall_on_demand".into(),
                        arguments_json: self.args.to_string(),
                    }],
                }
            } else {
                ChatCompletionOutcome::FinalAssistantMessage {
                    assistant_message: ModelMessage::assistant("synthetic ack"),
                }
            },
        })
    }
    fn max_context_units(&self) -> Option<u32> {
        Some(32000)
    }
}
fn run<F: std::future::Future<Output = Result<()>>>(
    body: impl FnOnce() -> F + Send + 'static,
) -> Result<()> {
    std::thread::Builder::new()
        .stack_size(16 * 1024 * 1024)
        .spawn(move || -> Result<()> {
            tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .thread_stack_size(16 * 1024 * 1024)
                .build()?
                .block_on(Box::pin(body()))
        })?
        .join()
        .expect("recall observer panicked")
}

#[test]
fn v024_t21_forged_scope_or_missing_actor_is_denied() -> Result<()> {
    run(|| async {
        for forged in ["owner_id", "workspace_id", "session_id", "valid"] {
            let dir = tempfile::tempdir()?;
            let store = SqliteRuntimeStateStore::connect_v0200_fenced(
                &dir.path().join("state.db"),
                ApprovalTtlPolicy::new(600, 28800, 86400)?,
            )
            .await?;
            let mut args =
                json!({"query_text":"P314", "scopes":["USER"], "limit":5, "char_budget":4096});
            if forged != "valid" {
                args[forged] = json!("forged-identity");
            }
            let model = RecallModel {
                calls: Arc::new(AtomicUsize::new(0)),
                requests: Arc::new(Mutex::new(Vec::new())),
                args,
            };
            let app = RuntimeBuilder::sqlite_defaults()
                .with_database_url(
                    format!("sqlite://{}", dir.path().join("state.db").display())
                        .replace('\\', "/"),
                )
                .with_sqlite_runtime_state_store(store)
                .with_workspace_root(dir.path().join("workspace"))
                .build_with_chat_model(model.clone())
                .await?;
            app.memory()
                .remember_user_memory("P314".into(), "P314 ALLOWED314159BODY".into())
                .await?;
            let session = app.session().start_session().await?;
            let result = app
                .session()
                .submit_prompt(session.session_id, "zxqvbn".into())
                .await?;
            if let Some(approval) = result.approval_request_id {
                app.task()
                    .respond_approval(
                        approval,
                        "approve".into(),
                        "synthetic recall regression".into(),
                    )
                    .await?;
            }
            let requests = model.requests.lock().unwrap();
            let tools = requests
                .iter()
                .flat_map(|r| &r.messages)
                .filter(|m| m.role == ModelMessageRole::Tool)
                .collect::<Vec<_>>();
            assert!(
                !tools.is_empty(),
                "actual tool continuation must be captured"
            );
            for tool in tools {
                let payload: Value = serde_json::from_str(&tool.content)?;
                if forged == "valid" {
                    assert_eq!(
                        payload["reason"], "matched",
                        "legitimate bound model recall must remain available"
                    );
                    assert!(!payload["citations"].as_array().unwrap().is_empty());
                    continue;
                }
                assert!(
                    matches!(
                        payload["reason"].as_str(),
                        Some("validation_failed" | "team.retrieval.denied")
                    ),
                    "forged field {forged} was accepted: {payload}"
                );
                assert!(payload["citations"].as_array().is_none_or(|v| v.is_empty()));
                assert!(!tool.content.contains("ALLOWED314159BODY"));
            }
        }
        Ok(())
    })
}

#[test]
fn v024_t21_revocation_and_denial_are_not_unavailable() -> Result<()> {
    run(|| async {
        let dir = tempfile::tempdir()?;
        let store = Arc::new(
            SqliteRuntimeStateStore::connect_v0200_fenced(
                &dir.path().join("state.db"),
                ApprovalTtlPolicy::new(600, 28800, 86400)?,
            )
            .await?,
        );
        let user = TeamUser {
            user_id: UserId(uuid::Uuid::new_v4()),
            display_name: "private owner".into(),
            org_role: OrgRole::Member,
            enabled: true,
        };
        store.create_user(&user).await?;
        let actor = ActorContext::from_verified(&user, ExecutionOrigin::RemoteHttp);
        let workspace = zen_agent_app::workspace::WorkspaceService::new(
            store.clone(),
            dir.path().join("users"),
        )?;
        let session = workspace.create_session(&actor, None, None).await?;
        let retrieval = zen_agent_app::team_retrieval::TeamRetrievalService::new(store.clone());
        retrieval
            .create_memory(
                &actor,
                &session.session_id,
                MemoryRecord::new_user(
                    "P314".into(),
                    "P314 PRIVATE_TEAM_BODY".into(),
                    time::OffsetDateTime::now_utc(),
                ),
            )
            .await?;
        let app = RuntimeBuilder::sqlite_defaults()
            .with_database_url(
                format!("sqlite://{}", dir.path().join("state.db").display()).replace('\\', "/"),
            )
            .with_sqlite_runtime_state_store((*store).clone())
            .with_workspace_root(dir.path().join("workspace"))
            .build()
            .await?;
        let result = app
            .memory()
            .recall_memory_on_demand(MemoryOnDemandRecallInput {
                workspace_id: session.workspace_id.clone(),
                session_id: Some(session.session_id.0.to_string()),
                query_text: "P314".into(),
                scopes: vec!["USER".into()],
                limit: 5,
                min_score: None,
                char_budget: 4096,
            })
            .await;
        assert!(
            result.is_err(),
            "operator metadata recall without trusted Team actor must be denied"
        );
        assert!(result
            .unwrap_err()
            .to_string()
            .contains("team.retrieval.denied"));
        let denied = app
            .session()
            .submit_prompt(session.session_id.0.to_string(), "P314".into())
            .await;
        assert!(
            denied.is_err(),
            "Team model ingress without actor must reject"
        );
        store.set_user_enabled(&user.user_id, false).await?;
        let revoked = retrieval
            .recall(&actor, &session.session_id, "P314", 5)
            .await;
        assert!(
            revoked.is_err(),
            "stale actor must not survive disabling its user"
        );
        let reason = revoked.unwrap_err().to_string();
        assert!(reason.contains("denied"));
        assert!(!reason.contains("unavailable") && !reason.contains("PRIVATE_TEAM_BODY"));
        Ok(())
    })
}
