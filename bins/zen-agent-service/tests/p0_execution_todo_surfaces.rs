use anyhow::{Context, Result};
use serde_json::json;
use std::path::Path;
use std::time::Duration;
use tokio::net::TcpListener;
use tokio::sync::oneshot;
use tokio::task::JoinHandle;
use zen_agent_domain::SessionId;
use zen_agent_ports::TurnInteractionStorePort;
use zen_agent_proto::control::{
    session_control_client::SessionControlClient, ListSessionsRequest, StartSessionRequest,
};

#[tokio::test]
async fn personal_reconnect_reads_empty_checklist_without_replaying_events() -> Result<()> {
    let temp = tempfile::tempdir()?;
    std::fs::write(
        temp.path().join("service.json"),
        r#"{"bind_address":"127.0.0.1:0","auth":{"mode":"local_dev_single_user"},"chat_model":{"provider":"stub"}}"#,
    )?;
    let database = temp.path().join("runtime.db");
    let workspace = temp.path().join("workspace");
    std::fs::create_dir_all(&workspace)?;
    let (_, stop, service, mut client) = start_personal_service(temp.path(), &database).await?;
    let reply = client
        .start_session(StartSessionRequest {
            working_directory: workspace.to_string_lossy().into_owned(),
        })
        .await?
        .into_inner();
    drop(client);
    let _ = stop.send(());
    service.await??;

    let session = SessionId(uuid::Uuid::parse_str(&reply.session_id)?);
    let ttl = zen_agent_domain::ApprovalTtlPolicy::new(
        zen_agent_domain::DEFAULT_APPROVAL_REQUEST_TTL_SECONDS,
        zen_agent_domain::MAX_SESSION_GRANT_TTL_SECONDS,
        zen_agent_domain::MAX_EXACT_RULE_GRANT_TTL_SECONDS,
    )?;
    let store = zen_agent_adapters::SqliteRuntimeStateStore::connect_v0200_fenced(&database, ttl)
        .await
        .context("open the stopped service database to seed checklist revisions")?;
    store.write_execution_todo(&session, serde_json::from_value(json!({
        "expected_revision": 0, "items": [{"id":"first","text":"Do work","status":"completed"}]
    }))?, false).await?;
    store
        .write_execution_todo(
            &session,
            serde_json::from_value(json!({"expected_revision":1,"items":[]}))?,
            false,
        )
        .await?;
    drop(store);

    let (endpoint, stop, service, _) = start_personal_service(temp.path(), &database).await?;
    let driver = zen_agent_client::ChatSessionDriver::new(endpoint, reply.session_id);
    let snapshot = driver.execution_todo().await?.unwrap();
    assert_eq!(snapshot.revision, 2);
    assert!(snapshot.items.is_empty());
    let _ = stop.send(());
    service.await??;
    Ok(())
}

async fn start_personal_service(
    directory: &Path,
    database: &Path,
) -> Result<(
    String,
    oneshot::Sender<()>,
    JoinHandle<Result<()>>,
    SessionControlClient<tonic::transport::Channel>,
)> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let address = listener.local_addr()?;
    let endpoint = format!("http://{address}");
    let url = format!("sqlite://{}", database.to_string_lossy().replace('\\', "/"));
    let mut config = zen_agent_service::config::resolve_service_config(
        Some(address),
        Some(url),
        Some(directory.to_path_buf()),
    )?;
    config.workspace_root = directory.join("workspace");
    let (stop, shutdown) = oneshot::channel();
    let mut service = tokio::spawn(
        zen_agent_service::grpc::serve_with_listener_shutdown_and_config(
            listener,
            config,
            async move {
                let _ = shutdown.await;
            },
        ),
    );
    let client = tokio::select! {
        result = &mut service => { result??; anyhow::bail!("test service stopped at startup") }
        connected = tokio::time::timeout(Duration::from_secs(10), async {
            loop {
                if let Ok(mut client) = SessionControlClient::connect(endpoint.clone()).await {
                    if client.list_sessions(ListSessionsRequest::default()).await.is_ok() { break client; }
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        }) => connected.context("wait for the Personal gRPC service")?,
    };
    Ok((endpoint, stop, service, client))
}
