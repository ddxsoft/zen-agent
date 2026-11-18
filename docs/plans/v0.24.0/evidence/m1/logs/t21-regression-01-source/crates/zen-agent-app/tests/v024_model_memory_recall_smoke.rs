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
