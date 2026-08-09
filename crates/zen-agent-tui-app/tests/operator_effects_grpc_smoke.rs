use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use tokio::net::TcpListener;
use tokio::sync::{mpsc, oneshot};
use zen_agent_tui_app::app::{
    OperatorMutation, PendingOperatorMutation, TaskMutationIntent, TaskOperatorReason,
};
use zen_agent_tui_app::effect::{
    Effect, EffectHandler, EffectId, EffectKind, EffectResult, EffectScope,
    TypedClientEffectHandler,
};

#[tokio::test]
async fn status_effects_use_real_typed_grpc_and_return_safe_blocks() {
    let (endpoint, shutdown, server) = spawn_service().await;
    let handler = TypedClientEffectHandler::new(endpoint);
    let (service_tx, _service_rx) = mpsc::channel(1);

    let control = handler
        .run(
            Effect::new(
                EffectId(1),
                EffectScope::root(),
                EffectKind::FetchStatusSnapshot,
            ),
            service_tx.clone(),
            None,
        )
        .await
        .expect("bounded status completion");
    let catalog = handler
        .run(
            Effect::new(
                EffectId(2),
                EffectScope::root(),
                EffectKind::FetchStatusSkillCatalog,
            ),
            service_tx,
            None,
        )
        .await
        .expect("bounded catalog completion");

    match control.result {
        EffectResult::StatusSnapshotFetched(blocks) => {
            assert!(!blocks.is_empty());
            assert!(blocks.iter().all(|block| block.category == "status"));
        }
        other => panic!("unexpected control-plane result: {other:?}"),
    }
    match catalog.result {
        EffectResult::StatusSkillCatalogFetched(blocks) => {
            assert!(blocks
                .iter()
                .all(|block| matches!(block.category, "skill_catalog" | "skill_catalog_summary")));
            let rendered = format!("{blocks:?}");
            assert!(!rendered.contains("SKILL.md"));
            assert!(!rendered.contains("human_summary"));
        }
        other => panic!("unexpected skill-catalog result: {other:?}"),
    }

    let _ = shutdown.send(());
    server
        .await
        .expect("service task join")
        .expect("service stop");
}

async fn spawn_service() -> (
    String,
    oneshot::Sender<()>,
    tokio::task::JoinHandle<anyhow::Result<()>>,
) {
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind test service");
    let endpoint = format!("http://{}", listener.local_addr().expect("local addr"));
    let (shutdown_tx, shutdown_rx) = oneshot::channel();
    let suffix = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock")
        .as_nanos();
    let mut workspace = std::env::temp_dir();
    workspace.push(format!(
        "zen-agent-m5-status-{}-{suffix}",
        std::process::id()
    ));
    std::fs::create_dir_all(&workspace).expect("create test workspace");
    let database_url = sqlite_url(workspace.join("status.sqlite3"));
    let task = tokio::spawn(async move {
        zen_agent_service::run_with_listener_shutdown_database_url_workspace_root(
            listener,
            database_url,
            workspace,
            async move {
                let _ = shutdown_rx.await;
            },
        )
        .await
    });
    (endpoint, shutdown_tx, task)
}

fn sqlite_url(path: PathBuf) -> String {
    format!("sqlite://{}", path.to_string_lossy().replace('\\', "/"))
}

#[tokio::test]
async fn tasks_fetch_and_cancel_effect_use_typed_task_id_and_fixed_note() {
    let (endpoint, shutdown, server) = spawn_service().await;
    let session = zen_agent_client::session::start_session(endpoint.clone())
        .await
        .expect("start session");
    let submitted = zen_agent_client::session::submit_prompt(
        endpoint.clone(),
        session.session_id,
        "approval:deploy prod".to_owned(),
    )
    .await
    .expect("create cancellable task");
    assert!(!submitted.task_id.is_empty());

    let handler = TypedClientEffectHandler::new(endpoint.clone());
    let (service_tx, _service_rx) = mpsc::channel(1);
    let fetched = handler
        .run(
            Effect::new(EffectId(10), EffectScope::root(), EffectKind::FetchTasks),
            service_tx.clone(),
            None,
        )
        .await
        .expect("tasks completion");
    match fetched.result {
        EffectResult::TasksFetched(tasks) => {
            assert!(tasks.iter().any(|task| task.task_id == submitted.task_id));
        }
        other => panic!("unexpected tasks result: {other:?}"),
    }

    let intent = OperatorMutation::Task(TaskMutationIntent::Cancel {
        task_id: submitted.task_id.clone(),
        reason: TaskOperatorReason::Cancel,
    });
    let cancelled = handler
        .run(
            Effect::new(
                EffectId(11),
                EffectScope::root(),
                EffectKind::ExecuteOperatorMutation {
                    pending: PendingOperatorMutation {
                        intent: intent.clone(),
                        summary_code: "operator.task.cancel",
                    },
                },
            ),
            service_tx,
            None,
        )
        .await
        .expect("cancel completion");
    assert_eq!(
        cancelled.result,
        EffectResult::OperatorMutationApplied { intent }
    );
    assert_eq!(
        TaskOperatorReason::Cancel.as_service_note(),
        "canceled from tui dashboard"
    );
    let task = zen_agent_client::task::get_task(endpoint, submitted.task_id)
        .await
        .expect("fetch cancelled task")
        .expect("task exists");
    assert_eq!(task.lifecycle_state, "CANCELED");

    let _ = shutdown.send(());
    server
        .await
        .expect("service task join")
        .expect("service stop");
}

#[tokio::test]
async fn skills_effect_uses_real_typed_grpc_and_returns_safe_rows() {
    let (endpoint, shutdown, server) = spawn_service().await;
    let session = zen_agent_client::session::start_session(endpoint.clone())
        .await
        .expect("start skills session");
    let handler = TypedClientEffectHandler::new(endpoint);
    let (service_tx, _service_rx) = mpsc::channel(1);
    let completion = handler
        .run(
            Effect::new(
                EffectId(20),
                EffectScope {
                    generation: 0,
                    session_id: Some(session.session_id),
                },
                EffectKind::FetchSkills {
                    refresh_catalog: true,
                },
            ),
            service_tx,
            None,
        )
        .await
        .expect("bounded skills completion");
    match completion.result {
        EffectResult::SkillsFetched(data) => {
            assert!(!data.summary.is_empty());
            let rendered = format!("{data:?}");
            assert!(!rendered.contains("SKILL.md"));
            assert!(!rendered.contains("human_summary"));
            assert!(!rendered.contains("source_root_identity"));
        }
        other => panic!("unexpected skills result: {other:?}"),
    }
    let _ = shutdown.send(());
    server
        .await
        .expect("service task join")
        .expect("service stop");
}

#[tokio::test]
async fn mcp_effect_uses_real_typed_grpc_and_safe_projection() {
    let (endpoint, shutdown, server) = spawn_service().await;
    let handler = TypedClientEffectHandler::new(endpoint);
    let (service_tx, _service_rx) = mpsc::channel(1);
    let completion = handler
        .run(
            Effect::new(EffectId(30), EffectScope::root(), EffectKind::FetchMcp),
            service_tx,
            None,
        )
        .await
        .expect("mcp completion");
    match completion.result {
        EffectResult::McpFetched(data) => assert!(!format!("{data:?}").contains("credential_refs")),
        other => panic!("unexpected mcp result: {other:?}"),
    }
    let _ = shutdown.send(());
    server
        .await
        .expect("service task join")
        .expect("service stop");
}

#[tokio::test]
async fn channels_effect_uses_real_typed_grpc_and_returns_safe_rows() {
    let (endpoint, shutdown, server) = spawn_service().await;
    let handler = TypedClientEffectHandler::new(endpoint);
    let (service_tx, _service_rx) = mpsc::channel(1);
    let completion = handler
        .run(
            Effect::new(
                EffectId(40),
                EffectScope::root(),
                EffectKind::FetchChannels {
                    filter: String::new(),
                },
            ),
            service_tx,
            None,
        )
        .await
        .expect("channels completion");
    match completion.result {
        EffectResult::ChannelsFetched(data) => {
            let rendered = format!("{data:?}");
            assert!(!rendered.contains("payload_hash"));
            assert!(!rendered.contains("cursor"));
            assert!(!rendered.contains("Bearer "));
            assert!(!rendered.chars().any(char::is_control));
        }
        other => panic!("unexpected channels result: {other:?}"),
    }
    let _ = shutdown.send(());
    server
        .await
        .expect("service task join")
        .expect("service stop");
}

#[tokio::test]
async fn diagnostics_effect_uses_real_typed_grpc_and_e1_safe_projection() {
    let (endpoint, shutdown, server) = spawn_service().await;
    let session = zen_agent_client::session::start_session(endpoint.clone())
        .await
        .expect("start diagnostics session");
    let handler = TypedClientEffectHandler::new(endpoint);
    let (service_tx, _service_rx) = mpsc::channel(1);
    let completion = handler
        .run(
            Effect::new(
                EffectId(50),
                EffectScope::root(),
                EffectKind::FetchDiagnostics {
                    session_id: Some(session.session_id),
                    goal_id: None,
                    channel_adapter_id: None,
                    limit: 24,
                },
            ),
            service_tx,
            None,
        )
        .await
        .expect("diagnostics completion");
    match completion.result {
        EffectResult::DiagnosticsFetched(data) => {
            let rendered = format!("{data:?}");
            assert!(!data.blocks.is_empty());
            assert!(!rendered.contains("toolsets"));
            assert!(!rendered.contains("source_description"));
            assert!(!rendered.contains("Bearer "));
            assert!(!rendered.chars().any(char::is_control));
        }
        other => panic!("unexpected diagnostics result: {other:?}"),
    }
    let _ = shutdown.send(());
    server
        .await
        .expect("service task join")
        .expect("service stop");
}
