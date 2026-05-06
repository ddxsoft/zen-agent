use anyhow::Result;
use std::net::SocketAddr;
use std::path::Path;
use tokio::net::TcpListener;
use tokio::sync::oneshot;
use zen_agent_proto::control::{
    session_control_client::SessionControlClient, StartSessionRequest, SubmitPromptRequest,
};

#[tokio::test]
async fn local_profile_release_validation_covers_status_extensions_compatibility_and_diagnostics()
-> Result<()> {
    let temp = tempfile::tempdir()?;
    let layout = zen_agent_core::initialize_workspace_local_profile(temp.path())?;
    seed_default_skill_descriptors(&layout)?;
    let addr = reserve_local_addr().await?;
    write_profile_endpoints(&layout, addr)?;
    let endpoint = format!("http://{addr}");
    let (shutdown_tx, server) = spawn_profile_service(&layout.profile_dir).await?;

    let status =
        zen_agent_cli::run_status_command_with_profile(None, Some(layout.profile_dir.clone())).await?;
    let extensions = zen_agent_cli::run_extensions_command_with_profile(
        None,
        Some(layout.profile_dir.clone()),
    )
    .await?;
    let compatibility = zen_agent_cli::run_compatibility_command_with_profile(
        None,
        Some(layout.profile_dir.clone()),
    )
    .await?;
    let tui = zen_agent_tui::run_dashboard_once_with_profile_for_test(
        None,
        Some(layout.profile_dir.clone()),
        120,
        24,
    )
    .await?;

    let session_id = start_session(endpoint.clone()).await?;
    submit_prompt(
        endpoint,
        session_id.clone(),
        "tool:native.echo {\"text\":\"release diagnostics\"}",
    )
    .await?;

    let diagnostics = zen_agent_cli::run_inspect_session_command_with_profile(
        None,
        Some(layout.profile_dir.clone()),
        session_id,
        0,
        12,
    )
    .await?;

    assert!(status.contains("p5-m5"));
    assert!(extensions.contains("gateway.loopback"));
    assert!(compatibility.contains("tool.echo_alias"));
    assert!(tui.contains("SERVING"));
    assert!(diagnostics.contains("consumed_tool_units"));
    assert!(diagnostics.contains("ToolCallCompleted"));

    let _ = shutdown_tx.send(());
    server.await??;
    Ok(())
}

#[tokio::test]
async fn local_profile_release_validation_covers_filesystem_skills_and_direct_prompt_injection()
-> Result<()> {
    let temp = tempfile::tempdir()?;
    let layout = zen_agent_core::initialize_workspace_local_profile(temp.path())?;
    seed_default_skill_descriptors(&layout)?;
    let addr = reserve_local_addr().await?;
    write_profile_endpoints(&layout, addr)?;
    let endpoint = format!("http://{addr}");
    let (shutdown_tx, server) = spawn_profile_service(&layout.profile_dir).await?;

    let extensions = zen_agent_cli::run_extensions_command_with_profile(
        None,
        Some(layout.profile_dir.clone()),
    )
    .await?;
    let session_id = start_session(endpoint).await?;
    let prompt = zen_agent_cli::run_prompt_command_with_profile(
        None,
        Some(layout.profile_dir.clone()),
        session_id.clone(),
        "summarize".to_owned(),
        vec!["skill.safe-execution".to_owned()],
    )
    .await?;
    let diagnostics = zen_agent_cli::run_inspect_session_command_with_profile(
        None,
        Some(layout.profile_dir.clone()),
        session_id,
        0,
        12,
    )
    .await?;

    assert!(extensions.contains("skill.safe-execution"));
    assert!(prompt.contains("skills: skill.safe-execution"));
    assert!(diagnostics.contains("SkillContextAttached"));

    let _ = shutdown_tx.send(());
    server.await??;
    Ok(())
}

async fn start_session(endpoint: String) -> Result<String> {
    let mut client = SessionControlClient::connect(endpoint).await?;
    let started = client
        .start_session(StartSessionRequest {})
        .await?
        .into_inner();
    Ok(started.session_id)
}

async fn submit_prompt(endpoint: String, session_id: String, prompt_text: &str) -> Result<()> {
    let mut client = SessionControlClient::connect(endpoint).await?;
    client
        .submit_prompt(SubmitPromptRequest {
            session_id,
            prompt_text: prompt_text.to_owned(),
            skill_names: vec![],
        })
        .await?;
    Ok(())
}

async fn spawn_profile_service(
    profile_dir: &Path,
) -> Result<(oneshot::Sender<()>, tokio::task::JoinHandle<Result<()>>)> {
    let config =
        zen_agent_service::config::resolve_service_config(None, None, Some(profile_dir.to_path_buf()))?;
    let (shutdown_tx, shutdown_rx) = oneshot::channel();
    let server = tokio::spawn(async move {
        let listener = TcpListener::bind(config.bind_address).await?;
        zen_agent_service::run_with_listener_config_shutdown(
            listener,
            config,
            async move {
                let _ = shutdown_rx.await;
            },
        )
        .await
    });
    Ok((shutdown_tx, server))
}

async fn reserve_local_addr() -> Result<SocketAddr> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    Ok(listener.local_addr()?)
}

fn write_profile_endpoints(layout: &zen_agent_core::LocalProfileLayout, addr: SocketAddr) -> Result<()> {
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

fn seed_default_skill_descriptors(layout: &zen_agent_core::LocalProfileLayout) -> Result<()> {
    std::fs::write(
        layout.profile_dir.join("skills").join("safe-execution.json"),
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
