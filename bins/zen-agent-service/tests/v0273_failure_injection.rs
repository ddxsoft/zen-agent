#![cfg(all(
    feature = "edition-personal",
    feature = "edition-team",
    feature = "test-support"
))]

use anyhow::{Context, Result};
use async_trait::async_trait;
use sqlx::{sqlite::SqliteConnectOptions, Connection, SqliteConnection};
use std::{sync::Arc, time::Duration};
use tokio::{
    net::TcpListener,
    sync::{mpsc, Semaphore},
};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;
use zen_agent_domain::{
    ChatCompletionOutcome, ChatCompletionRequest, ChatCompletionResult, EffectiveToolNamePolicy,
    ModelMessage, ModelMessageRole, ModelToolCall, SessionId, SubagentResourceLimit, TaskId,
    TaskLifecycleState, TaskRecord, ToolNameProjectionSnapshot,
};
use zen_agent_ports::{
    ChatCompletionWithUsage, ChatModelPort, CreateDelegatedPlan, DelegatedExecutionLimits,
    DelegationParent, ModelAttemptContext, ModelRouteDescriptor, TaskDelegationPlanStorePort,
    TaskStorePort,
};
use zen_agent_proto::control::{
    task_control_client::TaskControlClient, task_control_server::TaskControlServer,
    CancelChildTaskRequest, CancelTaskGraphRequest, ReviewDelegatedTaskPlanRequest,
};
use zen_agent_service::{config::resolve_service_config, grpc::ControlPlaneGrpc};

struct ScriptedChildren {
    reached: mpsc::UnboundedSender<Uuid>,
    release: Semaphore,
}

#[async_trait]
impl ChatModelPort for ScriptedChildren {
    async fn complete(&self, _: ChatCompletionRequest) -> Result<ChatCompletionResult> {
        anyhow::bail!("fixture expected a bounded child model call")
    }

    fn max_context_units(&self) -> Option<u32> {
        Some(32_768)
    }

    fn supports_bounded_attempts(&self) -> bool {
        true
    }

    fn fallback_routes(&self) -> Vec<ModelRouteDescriptor> {
        vec![ModelRouteDescriptor {
            route_id: "fixture-fallback".into(),
            ..self.primary_route()
        }]
    }

    fn fallback_tool_name_policy(&self, _: usize) -> EffectiveToolNamePolicy {
        EffectiveToolNamePolicy::ProviderSafeV1
    }

    async fn complete_bounded_attempt(
        &self,
        request: ChatCompletionRequest,
        attempt: &ModelAttemptContext,
        max_output_tokens: u32,
    ) -> Result<ChatCompletionWithUsage> {
        assert_eq!(max_output_tokens, 512);
        let fallback = request.messages.iter().any(|message| {
            message.role == ModelMessageRole::User && message.content.contains("Read via fallback")
        });
        assert_eq!(attempt.fallback_route_index, fallback.then_some(0));
        let policy = if fallback {
            assert_eq!(attempt.route, self.fallback_routes()[0]);
            self.fallback_tool_name_policy(0)
        } else {
            assert_eq!(attempt.route, self.primary_route());
            self.tool_name_policy()
        };
        let names = ToolNameProjectionSnapshot::build(policy, &["native.fs.read".to_owned()])?;
        let read_name = names.wire_for_canonical("native.fs.read").unwrap();
        assert!(request.tools.iter().all(|tool| tool.name == read_name));
        assert!(!request
            .messages
            .iter()
            .any(|message| message.content.contains("PARENT_PRIVATE")));
        let outcome = if let Some(read) = request.messages.iter().find(|message| message.role == ModelMessageRole::Tool) {
            assert_eq!(read.tool_name.as_deref(), Some(read_name));
            assert!(read.content.contains("READONLY_FIXTURE_VALUE"), "unexpected child read output: {}", read.content);
            let page: serde_json::Value = serde_json::from_str(&read.content)?;
            assert_eq!(page["truncated"], true);
            assert_eq!(page["next_offset_bytes"], page["returned_bytes"]);
            assert_eq!(page["content"].as_str().unwrap().len(), page["returned_bytes"].as_u64().unwrap() as usize);
            ChatCompletionOutcome::FinalAssistantMessage {
                assistant_message: ModelMessage::assistant("Scripted child result"),
            }
        } else {
            self.reached.send(Uuid::parse_str(&attempt.identity.turn_id)?)?;
            self.release.acquire().await?.forget();
            assert!(request.tools.iter().any(|tool| tool.name == read_name));
            ChatCompletionOutcome::ToolCalls {
                tool_calls: vec![ModelToolCall {
                    tool_call_id: "child-read".into(),
                    tool_name: read_name.into(),
                    arguments_json: r#"{"path":"fixture.txt"}"#.into(),
                }],
            }
        };
        Ok(ChatCompletionWithUsage {
            completion: ChatCompletionResult { outcome },
            usage: None,
        })
    }
}

#[tokio::test]
async fn v0273_verified_review_and_parallel_consumer() -> Result<()> {
    let _ = tracing_subscriber::fmt()
        .with_env_filter("warn,zen_agent_app::app::runtime=debug")
        .with_test_writer()
        .try_init();
    let temporary = tempfile::tempdir()?;
    let layout = zen_agent_core::initialize_workspace_local_profile(temporary.path())?;
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let address = listener.local_addr()?;
    let database = format!(
        "sqlite://{}/runtime.sqlite",
        temporary.path().to_string_lossy().replace('\\', "/"),
    );
    let mut config = resolve_service_config(
        Some(address),
        Some(database),
        Some(layout.profile_dir),
    )?;
    let fenced = zen_agent_adapters::migrate_approval_authority_v0200(
        &temporary.path().join("runtime.sqlite"),
    ).await?;
    config.workspace_root = temporary.path().to_path_buf();
    std::fs::write(
        temporary.path().join("fixture.txt"),
        format!("READONLY_FIXTURE_VALUE\n{}", "plain text\n".repeat(4_000)),
    )?;
    config.sandbox = None;
    config.approval = None;
    let (reached, mut observed) = mpsc::unbounded_channel();
    let script = Arc::new(ScriptedChildren {
        reached,
        release: Semaphore::new(0),
    });
    let disabled =
        ControlPlaneGrpc::new_with_retrieval_for_test(&config, None, script.clone()).await?;
    assert!(disabled
        .start_subagent_supervisor(CancellationToken::new())
        .await?
        .is_none());
    drop(disabled);
    config.subagents.enabled = true;
    config.subagents.lease_renew_secs = 1;
    let grpc = ControlPlaneGrpc::new_with_retrieval_for_test(&config, None, script.clone()).await?;
    let app = grpc.shared_app();
    let store = grpc.retrieval_store_for_test();
    let stop = CancellationToken::new();
    let guard = stop.clone().drop_guard();
    let worker = grpc
        .start_subagent_supervisor(stop.clone())
        .await?
        .expect("enabled worker");
    let server = tokio::spawn(
        tonic::transport::Server::builder()
            .add_service(TaskControlServer::new(grpc))
            .serve_with_incoming_shutdown(
                tokio_stream::wrappers::TcpListenerStream::new(listener),
                stop.clone().cancelled_owned(),
            ),
    );
    let mut operator = TaskControlClient::connect(format!("http://{address}")).await?;
    let session = app.session().start_session().await?;
    let parent = DelegationParent {
        task_id: TaskId(Uuid::new_v4()),
        session_id: SessionId(Uuid::parse_str(&session.session_id)?),
        turn_id: Uuid::new_v4(),
        owner_id: Uuid::nil(),
    };
    let now = time::OffsetDateTime::now_utc();
    let expires = now.unix_timestamp() * 1_000_000 + 120_000_000;
    store
        .create_task(TaskRecord {
            task_id: parent.task_id.clone(),
            session_id: parent.session_id.clone(),
            turn_id: parent.turn_id.to_string(),
            workspace_id: session.workspace_id.clone(),
            input_text: "PARENT_PRIVATE".into(),
            lifecycle_state: TaskLifecycleState::Executing,
            created_at: now,
            updated_at: now,
        })
        .await?;
    let mut db = SqliteConnection::connect_with(
        &SqliteConnectOptions::new().filename(fenced.database_path).busy_timeout(Duration::from_secs(5)),
    ).await?;
    sqlx::query("UPDATE tasks SET subagent_preset = 'readonly' WHERE task_id = ?")
        .bind(parent.task_id.0.to_string())
        .execute(&mut db)
        .await?;
    let plan = |index: u32| -> Result<CreateDelegatedPlan> {
        Ok(CreateDelegatedPlan {
            parent: parent.clone(),
            tool_call_id: format!("call-{index}"),
            title: format!("Read-only child {index}"),
            task: if index == 1 { "Read via fallback" } else { "Read the fixture" }.into(),
            context: String::new(),
            allowed_tools: vec!["native.fs.read".into(), "native.fs.write".into()],
            execution: DelegatedExecutionLimits {
                model_route_json: serde_json::to_string(&if index == 1 {
                    script.fallback_routes().remove(0)
                } else {
                    script.primary_route()
                })?,
                policy_digest: "builtin".into(),
                parent_deadline_us: expires + 30_000_000,
                parent_limit: SubagentResourceLimit {
                    model_steps: 8,
                    input_tokens: 262_144,
                    output_tokens: 4096,
                },
                child_limit: SubagentResourceLimit {
                    model_steps: 2,
                    input_tokens: 65_536,
                    output_tokens: 1024,
                },
                root_limit: None,
                child_wall_clock_secs: 60,
            },
            now,
            expires_at_us: expires,
            max_children: 4,
            research: None,
        })
    };
    let mut pending = Vec::new();
    for index in 0..2 {
        pending.push(store.create_delegated_plan_atomically(plan(index)?).await?);
    }
    let counts: (i64, i64, i64, i64) = sqlx::query_as(
        "SELECT (SELECT COUNT(*) FROM sessions WHERE session_kind = 'subagent'),
                (SELECT COUNT(*) FROM tasks WHERE session_id != ?),
                (SELECT COUNT(*) FROM subagent_runs),
                (SELECT COUNT(*) FROM subagent_budget_reservations)",
    )
    .bind(&session.session_id)
    .fetch_one(&mut db)
    .await?;
    assert_eq!(counts, (0, 0, 0, 0));
    assert!(observed.try_recv().is_err());
    let mut accepted = Vec::new();
    for plan in pending {
        let reviewed = operator
            .review_delegated_task_plan(ReviewDelegatedTaskPlanRequest {
                plan_id: plan.plan_id.0.to_string(),
                decision: "approve".into(),
                operator_reason: "fixture operator approved readonly".into(),
            })
            .await?
            .into_inner()
            .plan
            .expect("reviewed plan");
        assert!(reviewed.state.eq_ignore_ascii_case("approved"), "{reviewed:?}");
        accepted.push(reviewed.child_task_id);
    }
    let first = match tokio::time::timeout(Duration::from_secs(15), observed.recv()).await {
        Ok(Some(turn)) => turn,
        unexpected => {
            let rows: Vec<(String, Option<String>, i64)> = sqlx::query_as(
                "SELECT r.state, r.state_reason, (SELECT COUNT(*) FROM task_events e
                    WHERE e.task_id = t.task_id)
                 FROM subagent_runs r JOIN tasks t ON t.task_id = r.child_task_id",
            ).fetch_all(&mut db).await?;
            anyhow::bail!("first child did not reach the bounded model: {unexpected:?}, queue={rows:?}");
        }
    };
    let second = tokio::time::timeout(Duration::from_secs(5), observed.recv())
        .await.context("second child did not reach the bounded model")?
        .unwrap();
    assert_ne!(first, second);
    let calls: Vec<(String, String, String, String)> = sqlx::query_as(
        "SELECT t.task_id, t.session_id, t.turn_id, r.state FROM subagent_runs r
         JOIN tasks t ON t.task_id = r.child_task_id ORDER BY t.task_id",
    )
    .fetch_all(&mut db)
    .await.context("children did not publish their results")?;
    assert_eq!(calls.len(), 2);
    assert_ne!(calls[0].1, calls[1].1);
    for (id, sid, turn, state) in &calls {
        assert!(accepted.contains(id));
        assert_ne!(sid, &session.session_id);
        assert!([first, second].contains(&Uuid::parse_str(turn)?));
        assert_eq!(state, "RUNNING");
    }
    script.release.add_permits(2);
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let complete: i64 = sqlx::query_scalar(
                "SELECT COUNT(*) FROM subagent_results WHERE summary = 'Scripted child result'",
            )
            .fetch_one(&mut db)
            .await
            .unwrap();
            if complete == 2 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await?;
    for index in 2..4 {
        let pending = store.create_delegated_plan_atomically(plan(index)?).await?;
        let canceled = operator
            .review_delegated_task_plan(ReviewDelegatedTaskPlanRequest {
                plan_id: pending.plan_id.0.to_string(),
                decision: "approve".into(),
                operator_reason: "cancel fixture".into(),
            })
            .await?
            .into_inner()
            .plan
            .expect("reviewed plan");
        tokio::time::timeout(Duration::from_secs(5), observed.recv())
            .await.context("cancel fixture did not start")?
            .unwrap();
        if index == 2 {
            operator.cancel_child_task(CancelChildTaskRequest {
                child_task_id: canceled.child_task_id.clone(),
                note: "cancel one child".into(),
            }).await?;
        } else {
            operator.cancel_task_graph(CancelTaskGraphRequest {
                root_task_id: parent.task_id.0.to_string(),
                note: "cancel remaining children".into(),
            }).await?;
        }
        tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                let state: String =
                    sqlx::query_scalar("SELECT state FROM subagent_runs WHERE child_task_id = ?")
                        .bind(&canceled.child_task_id)
                        .fetch_one(&mut db)
                        .await
                        .unwrap();
                if state == "CANCELED" {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        })
        .await.context("cancel fixture did not stop")?;
    }
    drop(guard);
    worker.await?;
    server.await??;
    Ok(())
}
