use anyhow::Result;
use tokio::net::TcpListener;
use tokio::sync::oneshot;
use zen_agent_proto::control::{
    health_control_client::HealthControlClient, runtime_control_client::RuntimeControlClient,
    session_control_client::SessionControlClient, GetSessionShellRequest, GetVersionRequest,
    HealthCheckRequest,
};

#[tokio::test]
async fn grpc_health_check_responds_serving() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let mut client = HealthControlClient::connect(endpoint.clone()).await?;
    let reply = client.check(HealthCheckRequest {}).await?.into_inner();
    assert_eq!(reply.status, "SERVING");
    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn grpc_version_reports_workspace_version() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let mut client = RuntimeControlClient::connect(endpoint.clone()).await?;
    let reply = client.get_version(GetVersionRequest {}).await?.into_inner();
    assert_eq!(reply.phase, "p1-m2");
    assert_eq!(reply.protocol_version, "zenagent.control.v1");
    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn grpc_session_shell_reports_placeholder_capability() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let mut client = SessionControlClient::connect(endpoint.clone()).await?;
    let reply = client
        .get_session_shell(GetSessionShellRequest {})
        .await?
        .into_inner();
    assert!(!reply.session_store_ready);
    assert_eq!(reply.supported_rpcs, vec!["GetSessionShell".to_owned()]);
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
        zen_agent_service::run_with_listener_shutdown(listener, async move {
            let _ = shutdown_rx.await;
        })
        .await
    });

    Ok((endpoint, shutdown_tx, server_task))
}
