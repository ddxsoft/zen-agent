use anyhow::Result;
use std::net::SocketAddr;
use std::path::Path;
use tokio::net::TcpListener;
use tokio::sync::oneshot;
use tokio::time::{sleep, Duration};
use zen_agent_proto::control::{
    diagnostics_control_client::DiagnosticsControlClient,
    session_control_client::SessionControlClient, GetSessionDiagnosticsRequest,
    StartSessionRequest, SubmitPromptRequest,
};

#[tokio::test]
async fn local_profile_bootstrap_allows_service_cli_and_tui_to_share_one_deployment() -> Result<()>
{
    let temp = tempfile::tempdir()?;
    let layout = zen_agent_core::initialize_workspace_local_profile(temp.path())?;
    let profile_dir = layout.profile_dir.clone();

    let addr = reserve_local_addr().await?;
    write_profile_endpoints(&layout, addr)?;
    let (shutdown_tx, server) = spawn_profile_service(&layout.profile_dir).await?;
    wait_for_service_ready(addr).await?;

    let cli =
        zen_agent_cli::run_status_command_with_profile(None, Some(profile_dir.clone())).await?;
    let tui =
        zen_agent_tui::run_dashboard_once_with_profile_for_test(None, Some(profile_dir), 120, 24)
            .await?;

    assert!(cli.contains("zen-agent-service"));
    assert!(tui.contains("SERVING"));
    assert!(layout.state_db_path.parent().expect("state dir").exists());

    let _ = shutdown_tx.send(());
    server.await??;
    Ok(())
}

#[tokio::test]
async fn local_profile_database_persists_runtime_state_across_restart() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let layout = zen_agent_core::initialize_workspace_local_profile(temp.path())?;
    let session_id = {
        let addr = reserve_local_addr().await?;
        write_profile_endpoints(&layout, addr)?;
        let endpoint = format!("http://{addr}");
        let (shutdown_tx, server) = spawn_profile_service(&layout.profile_dir).await?;
        wait_for_service_ready(addr).await?;

        let mut session = SessionControlClient::connect(endpoint.clone()).await?;
        let started = session
            .start_session(StartSessionRequest {
                working_directory: String::new(),
            })
            .await?
            .into_inner();
        session
            .submit_prompt(SubmitPromptRequest {
                session_id: started.session_id.clone(),
                prompt_text: "hello persisted deployment".to_owned(),
                skill_names: vec![],
                turn_id: String::new(),
            })
            .await?;

        let cli = zen_agent_cli::run_transcript_command_with_profile(
            None,
            Some(layout.profile_dir.clone()),
            started.session_id.clone(),
        )
        .await?;
        assert!(cli.contains("assistant: stub-echo: hello persisted deployment"));

        let _ = shutdown_tx.send(());
        server.await??;
        started.session_id
    };

    let restart_addr = reserve_local_addr().await?;
    write_profile_endpoints(&layout, restart_addr)?;
    let restart_endpoint = format!("http://{restart_addr}");
    let (shutdown_tx, server) = spawn_profile_service(&layout.profile_dir).await?;
    wait_for_service_ready(restart_addr).await?;

    let cli = zen_agent_cli::run_transcript_command_with_profile(
        None,
        Some(layout.profile_dir.clone()),
        session_id.clone(),
    )
    .await?;
    let tui = zen_agent_tui::run_session_once_with_profile_for_test(
        None,
        Some(layout.profile_dir.clone()),
        session_id.clone(),
        120,
        24,
    )
    .await?;
    let mut diagnostics = DiagnosticsControlClient::connect(restart_endpoint).await?;
    let session_diagnostics = diagnostics
        .get_session_diagnostics(GetSessionDiagnosticsRequest {
            session_id,
            after_sequence_no: 0,
            limit: 12,
        })
        .await?
        .into_inner();

    assert!(layout.state_db_path.exists());
    assert!(cli.contains("assistant: stub-echo: hello persisted deployment"));
    assert!(
        tui.contains("AssistantTurnCompleted")
            || tui.contains("AssistantDelta")
            || tui.contains("TaskStateChanged")
    );
    assert!(session_diagnostics
        .runtime_events
        .iter()
        .any(|event| event.event_type == "AssistantTurnCompleted"
            || event.event_type == "AssistantDelta"));

    let _ = shutdown_tx.send(());
    server.await??;
    Ok(())
}

async fn spawn_profile_service(
    profile_dir: &Path,
) -> Result<(oneshot::Sender<()>, tokio::task::JoinHandle<Result<()>>)> {
    let config = zen_agent_service::config::resolve_service_config(
        None,
        None,
        Some(profile_dir.to_path_buf()),
    )?;
    let (shutdown_tx, shutdown_rx) = oneshot::channel();
    let server = tokio::spawn(async move {
        let listener = TcpListener::bind(config.bind_address).await?;
        zen_agent_service::run_with_listener_config_shutdown(listener, config, async move {
            let _ = shutdown_rx.await;
        })
        .await
    });
    Ok((shutdown_tx, server))
}

async fn reserve_local_addr() -> Result<SocketAddr> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    Ok(listener.local_addr()?)
}

async fn wait_for_service_ready(addr: SocketAddr) -> Result<()> {
    let endpoint = format!("http://{addr}");
    let mut last_error = None;
    for _ in 0..40 {
        match SessionControlClient::connect(endpoint.clone()).await {
            Ok(_) => return Ok(()),
            Err(error) => last_error = Some(error),
        }
        sleep(Duration::from_millis(100)).await;
    }

    Err(last_error
        .map(anyhow::Error::from)
        .unwrap_or_else(|| anyhow::anyhow!("service did not become ready")))
}

fn write_profile_endpoints(
    layout: &zen_agent_core::LocalProfileLayout,
    addr: SocketAddr,
) -> Result<()> {
    std::fs::write(
        &layout.service_config_path,
        format!(
            r#"{{
  "bind_address":"{addr}",
  "database_url":"{}",
  "chat_model": {{
    "provider":"stub",
    "base_url":null,
    "model":null,
    "api_key_env":"OPENAI_API_KEY",
    "timeout_secs":30
  }}
}}"#,
            layout.database_url()
        ),
    )?;
    std::fs::write(
        &layout.client_config_path,
        format!(r#"{{"service_endpoint":"http://{addr}"}}"#),
    )?;
    Ok(())
}
