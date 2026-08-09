use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use tokio::net::TcpListener;
use tokio::sync::{mpsc, oneshot};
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
