use anyhow::Result;
use std::path::PathBuf;
use tokio::net::TcpListener;
use tokio::sync::oneshot;
use uuid::Uuid;

#[test]
fn status_screen_renders_control_plane_snapshot() {
    let snapshot = zen_agent_tui::client::ControlPlaneStatusSnapshot {
        service_name: "zen-agent-service".to_owned(),
        status: "SERVING".to_owned(),
        crate_version: "0.1.0".to_owned(),
        protocol_version: "zenagent.control.v1".to_owned(),
        phase: "p2-m2".to_owned(),
        session_store_ready: true,
        supported_rpcs: vec![
            "GetSessionShell".to_owned(),
            "StartSession".to_owned(),
            "GetSession".to_owned(),
            "SubmitPrompt".to_owned(),
        ],
    };

    let rendered = zen_agent_tui::ui::render_status_to_string(&snapshot, 72, 16);

    assert!(rendered.contains("zen-agent-service"));
    assert!(rendered.contains("SERVING"));
    assert!(rendered.contains("GetSessionShell"));
    assert!(rendered.contains("StartSession"));
    assert!(rendered.contains("GetSession"));
    assert!(rendered.contains("SubmitPrompt"));
    assert!(rendered.contains("p2-m2"));
}

#[tokio::test]
async fn tui_dashboard_reports_runtime_snapshot() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;

    let rendered = zen_agent_tui::run_dashboard_once_for_test(endpoint.clone(), 72, 16).await?;

    assert!(rendered.contains("zen-agent-service"));
    assert!(rendered.contains("SERVING"));
    assert!(rendered.contains("zenagent.control.v1"));
    assert!(rendered.contains("SubmitPrompt"));
    assert!(rendered.contains("p2-m2"));

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn tui_disconnect_does_not_stop_service() -> Result<()> {
    use zen_agent_proto::control::{
        health_control_client::HealthControlClient, HealthCheckRequest,
    };

    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;

    let _ = zen_agent_tui::run_dashboard_once_for_test(endpoint.clone(), 72, 16).await?;

    let mut client = HealthControlClient::connect(endpoint.clone()).await?;
    let reply = client.check(HealthCheckRequest {}).await?.into_inner();
    assert_eq!(reply.status, "SERVING");

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

async fn spawn_test_server() -> Result<(
    String,
    oneshot::Sender<()>,
    tokio::task::JoinHandle<Result<()>>,
)> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let addr = listener.local_addr()?;
    let endpoint = format!("http://{}", addr);
    let (shutdown_tx, shutdown_rx) = oneshot::channel();

    let server_task = tokio::spawn(async move {
        zen_agent_service::run_with_listener_shutdown_and_database_url(
            listener,
            temp_sqlite_database_url("tui-smoke"),
            async move {
                let _ = shutdown_rx.await;
            },
        )
        .await
    });

    Ok((endpoint, shutdown_tx, server_task))
}

fn temp_sqlite_database_url(name: &str) -> String {
    let mut path = std::env::temp_dir();
    path.push(format!("zen-agent-{name}-{}.sqlite3", Uuid::new_v4()));
    sqlite_url_from_path(path)
}

fn sqlite_url_from_path(path: PathBuf) -> String {
    let normalized = path.to_string_lossy().replace('\\', "/");
    format!("sqlite://{normalized}")
}
