use anyhow::Result;
use std::path::PathBuf;
use tokio::net::TcpListener;
use tokio::sync::oneshot;
use uuid::Uuid;

#[tokio::test]
async fn status_command_reports_runtime_snapshot() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;

    let output = zen_agent_cli::run_status_command(endpoint.clone()).await?;

    assert!(output.contains("zen-agent-service"));
    assert!(output.contains("SERVING"));
    assert!(output.contains("zenagent.control.v1"));
    assert!(output.contains("GetSessionShell"));
    assert!(output.contains("StartSession"));
    assert!(output.contains("GetSession"));
    assert!(output.contains("SubmitPrompt"));
    assert!(output.contains("p2-m2"));

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn cli_disconnect_does_not_stop_service() -> Result<()> {
    use zen_agent_proto::control::{
        health_control_client::HealthControlClient, HealthCheckRequest,
    };

    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;

    let _ = zen_agent_cli::run_status_command(endpoint.clone()).await?;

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
            temp_sqlite_database_url("cli-smoke"),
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
