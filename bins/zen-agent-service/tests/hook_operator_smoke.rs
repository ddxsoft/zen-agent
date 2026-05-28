use anyhow::Result;
use tokio::net::TcpListener;
use tokio::sync::oneshot;
use tokio::time::{sleep, Duration};
use uuid::Uuid;
use zen_agent_proto::control::{
    diagnostics_control_client::DiagnosticsControlClient,
    health_control_client::HealthControlClient, GetReadinessRequest, HealthCheckRequest,
};

#[tokio::test]
async fn grpc_hook_readiness_surfaces_hook_lifecycle_check() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let mut diagnostics = DiagnosticsControlClient::connect(endpoint.clone()).await?;

    let reply = diagnostics
        .get_readiness(GetReadinessRequest {
            session_id: None,
            prompt_text: String::new(),
            skill_names: vec![],
            shell_command: String::new(),
            path: String::new(),
        })
        .await?
        .into_inner();

    let snapshot = reply.snapshot.expect("readiness snapshot");
    let hook = snapshot
        .checks
        .iter()
        .find(|check| check.check_id == "hook.lifecycle")
        .expect("hook lifecycle readiness check");

    assert_eq!(hook.category, "hook");
    assert_eq!(snapshot.side_effects, "none");
    assert!(
        hook.reason_code == "readiness.hook.none_configured"
            || hook.reason_code == "readiness.hook.ready"
            || hook.reason_code == "readiness.hook.external_execution_deferred"
    );
    assert!(hook.evidence_json.contains("side_effects"));

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

async fn spawn_test_server() -> Result<(
    String,
    oneshot::Sender<()>,
    tokio::task::JoinHandle<Result<()>>,
)> {
    let temp_root = std::env::temp_dir().join(format!("zen-agent-hook-smoke-{}", Uuid::new_v4()));
    std::fs::create_dir_all(&temp_root)?;
    let layout = zen_agent_core::initialize_workspace_local_profile(&temp_root)?;
    seed_default_skill_descriptors(&layout)?;
    spawn_profile_service(&layout.profile_dir).await
}

async fn spawn_profile_service(
    profile_dir: &std::path::Path,
) -> Result<(
    String,
    oneshot::Sender<()>,
    tokio::task::JoinHandle<Result<()>>,
)> {
    let config = zen_agent_service::config::resolve_service_config(
        None,
        None,
        Some(profile_dir.to_path_buf()),
    )?;
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let endpoint = format!("http://{}", listener.local_addr()?);
    let (shutdown_tx, shutdown_rx) = oneshot::channel();
    let server_task = tokio::spawn(async move {
        zen_agent_service::run_with_listener_config_shutdown(listener, config, async move {
            let _ = shutdown_rx.await;
        })
        .await
    });
    wait_for_health(endpoint.clone()).await?;

    Ok((endpoint, shutdown_tx, server_task))
}

async fn wait_for_health(endpoint: String) -> Result<()> {
    for _ in 0..40 {
        if let Ok(mut client) = HealthControlClient::connect(endpoint.clone()).await {
            if client.check(HealthCheckRequest {}).await.is_ok() {
                return Ok(());
            }
        }
        sleep(Duration::from_millis(50)).await;
    }
    Err(anyhow::anyhow!(
        "hook smoke test server did not become healthy in time"
    ))
}

fn seed_default_skill_descriptors(layout: &zen_agent_core::LocalProfileLayout) -> Result<()> {
    std::fs::write(
        layout
            .profile_dir
            .join("skills")
            .join("safe-execution.json"),
        r#"{
  "name":"skill.safe-execution",
  "description":"Keep work aligned with policy, approval, and sandbox boundaries.",
  "access_mode":"PromptContext",
  "context_blocks":[{"title":"skill.safe-execution","content":"Prefer approved, budget-safe actions and surface blockers explicitly."}],
  "may_be_runtime_owner":false
}"#,
    )?;
    Ok(())
}
