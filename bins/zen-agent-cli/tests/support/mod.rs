#![allow(dead_code)]

use anyhow::{Context, Result};
use std::net::{SocketAddr, TcpListener as StdTcpListener};
use tokio::net::TcpListener;
use tokio::sync::oneshot;
use uuid::Uuid;

#[allow(dead_code)]
pub mod command;
#[allow(dead_code)]
pub mod pty;
#[allow(dead_code)]
pub mod removal;

pub async fn spawn_test_server() -> Result<(
    String,
    oneshot::Sender<()>,
    tokio::task::JoinHandle<Result<()>>,
)> {
    spawn_skill_test_server(false, false).await
}

pub async fn spawn_daily_skill_test_server() -> Result<(
    String,
    oneshot::Sender<()>,
    tokio::task::JoinHandle<Result<()>>,
)> {
    spawn_skill_test_server(true, false).await
}

pub async fn spawn_unified_skill_test_server() -> Result<(
    String,
    oneshot::Sender<()>,
    tokio::task::JoinHandle<Result<()>>,
)> {
    spawn_skill_test_server(true, true).await
}

async fn spawn_skill_test_server(
    daily_use_enabled: bool,
    unified_only: bool,
) -> Result<(
    String,
    oneshot::Sender<()>,
    tokio::task::JoinHandle<Result<()>>,
)> {
    let temp_root = std::env::temp_dir().join(format!("zen-agent-cli-m4-{}", Uuid::new_v4()));
    std::fs::create_dir_all(&temp_root)?;
    let layout = zen_agent_core::initialize_workspace_local_profile(&temp_root)?;
    let skill_dir = layout.profile_dir.join("skills").join("cli-e2e");
    std::fs::create_dir_all(&skill_dir)?;
    std::fs::write(
        skill_dir.join("SKILL.md"),
        "---\nname: skill.cli-e2e\ndescription: Review rust code with CLI catalog integration fixture.\nversion: 1.0.0\ncategory: test\n---\nUse this fixture for CLI integration coverage.\n",
    )?;
    let second_skill_dir = layout.profile_dir.join("skills").join("cli-second");
    std::fs::create_dir_all(&second_skill_dir)?;
    std::fs::write(
        second_skill_dir.join("SKILL.md"),
        "---\nname: skill.cli-second\ndescription: Review rust code with a secondary CLI fixture.\nversion: 1.0.0\ncategory: test\n---\nUse this fixture for CLI recommendation coverage.\n",
    )?;
    let listener = StdTcpListener::bind("127.0.0.1:0")?;
    listener.set_nonblocking(true)?;
    let addr = listener.local_addr()?;
    write_profile_endpoints(&layout, addr)?;
    let mut config = zen_agent_service::config::resolve_service_config(
        None,
        None,
        Some(layout.profile_dir.clone()),
    )?;
    config.skill_daily_use_ui_enabled = daily_use_enabled;
    let (shutdown_tx, shutdown_rx) = oneshot::channel();
    let mut server_task = tokio::task::spawn_blocking(move || {
        zen_agent_service::run_on_service_thread("zen-cli-test-service", move || {
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()?
                .block_on(serve_skill_test_server(
                    listener,
                    config,
                    shutdown_rx,
                    unified_only,
                ))
        })
    });
    let endpoint = profile_endpoint(&layout)?;
    let ready = async {
        if unified_only {
            tokio::time::timeout(std::time::Duration::from_secs(15), async {
                while zen_agent_client::probe_service(
                    &endpoint,
                    std::time::Duration::from_millis(100),
                )
                .await
                .is_err()
                {
                    tokio::time::sleep(std::time::Duration::from_millis(20)).await;
                }
            })
            .await
            .context("waiting for unified skill test server")
        } else {
            wait_for_service(endpoint.clone()).await
        }
    };
    tokio::select! {
        result = &mut server_task => {
            result??;
            anyhow::bail!("CLI test server stopped before readiness");
        }
        result = ready => result?,
    }
    Ok((endpoint, shutdown_tx, server_task))
}

async fn serve_skill_test_server(
    listener: StdTcpListener,
    config: zen_agent_service::config::ResolvedServiceConfig,
    shutdown_rx: oneshot::Receiver<()>,
    unified_only: bool,
) -> Result<()> {
    use zen_agent_proto::control::{
        diagnostics_control_server::DiagnosticsControlServer,
        health_control_server::HealthControlServer, session_control_server::SessionControlServer,
        skill_control_server::SkillControlServer,
    };

    let listener = TcpListener::from_std(listener)?;
    let shutdown = async move {
        let _ = shutdown_rx.await;
    };
    if !unified_only {
        return zen_agent_service::run_with_listener_config_shutdown(listener, config, shutdown)
            .await;
    }

    let service = zen_agent_service::grpc::ControlPlaneGrpc::new(&config).await?;
    tonic::transport::Server::builder()
        .add_service(HealthControlServer::new(service.clone()))
        .add_service(DiagnosticsControlServer::new(service.clone()))
        .add_service(SessionControlServer::new(service.clone()))
        .add_service(SkillControlServer::new(service))
        .serve_with_incoming_shutdown(
            tokio_stream::wrappers::TcpListenerStream::new(listener),
            shutdown,
        )
        .await?;
    Ok(())
}

pub async fn spawn_test_server_with_active_skill(
    skill_name: &str,
) -> Result<(
    String,
    oneshot::Sender<()>,
    tokio::task::JoinHandle<Result<()>>,
)> {
    let (endpoint, shutdown_tx, server_task) = spawn_daily_skill_test_server().await?;
    let entry = zen_agent_client::import_skill_package(
        endpoint.clone(),
        skill_name.to_owned(),
        "activate CLI integration fixture".to_owned(),
    )
    .await?
    .ok_or_else(|| anyhow::anyhow!("fixture skill package was not imported"))?;
    let version_id = entry
        .versions
        .first()
        .map(|version| version.skill_version_id.clone())
        .ok_or_else(|| anyhow::anyhow!("fixture skill package has no imported version"))?;
    zen_agent_client::activate_skill_version(
        endpoint.clone(),
        entry.skill_registry_entry_id,
        version_id,
    )
    .await?
    .ok_or_else(|| anyhow::anyhow!("fixture skill version was not activated"))?;
    Ok((endpoint, shutdown_tx, server_task))
}

pub async fn shutdown_test_server(
    shutdown_tx: oneshot::Sender<()>,
    server_task: tokio::task::JoinHandle<Result<()>>,
) -> Result<()> {
    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

pub async fn start_session(endpoint: String) -> Result<String> {
    let started = zen_agent_cli::run_start_session_command(endpoint).await?;
    Ok(parse_field(&started, "session_id").to_owned())
}

pub async fn submit_prompt(endpoint: String, session_id: String, prompt_text: &str) -> Result<()> {
    zen_agent_cli::run_prompt_command(endpoint, session_id, prompt_text.to_owned()).await?;
    Ok(())
}

pub async fn submit_prompt_and_return_task(
    endpoint: String,
    session_id: String,
    prompt_text: &str,
) -> Result<String> {
    let output =
        zen_agent_cli::run_prompt_command(endpoint, session_id, prompt_text.to_owned()).await?;
    Ok(parse_field(&output, "task_id").to_owned())
}

pub fn assert_ok_json(rendered: &str) -> serde_json::Value {
    let value: serde_json::Value = serde_json::from_str(rendered).expect("valid JSON");
    assert_eq!(value["ok"], true);
    assert!(
        value.get("data").is_some(),
        "missing data envelope: {value}"
    );
    value
}

pub fn parse_field<'a>(rendered: &'a str, field: &str) -> &'a str {
    rendered
        .lines()
        .find_map(|line| line.strip_prefix(&format!("{field}: ")))
        .expect("field should be present")
}

fn write_profile_endpoints(
    layout: &zen_agent_core::LocalProfileLayout,
    addr: SocketAddr,
) -> Result<()> {
    std::fs::create_dir_all(&layout.profile_dir)?;
    std::fs::write(
        &layout.service_config_path,
        format!(
            r#"{{
  "bind_address":"{addr}",
  "database_url":"{}",
  "auth": {{
    "mode":"local_dev_single_user"
  }},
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

fn profile_endpoint(layout: &zen_agent_core::LocalProfileLayout) -> Result<String> {
    Ok(zen_agent_client::config::service_endpoint_with_profile(
        None,
        Some(layout.profile_dir.clone()),
    )?)
}

async fn wait_for_service(endpoint: String) -> Result<()> {
    let mut last_error = None;
    for _ in 0..50 {
        match zen_agent_cli::run_status_command(endpoint.clone()).await {
            Ok(_) => return Ok(()),
            Err(err) => {
                last_error = Some(err);
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            }
        }
    }
    Err(last_error.unwrap_or_else(|| anyhow::anyhow!("service did not become ready")))
}
