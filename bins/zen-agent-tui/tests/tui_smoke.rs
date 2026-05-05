use anyhow::Result;
use std::path::PathBuf;
use tokio::net::TcpListener;
use tokio::sync::oneshot;
use tokio::time::{sleep, Duration};
use uuid::Uuid;

#[test]
fn status_screen_renders_control_plane_snapshot() {
    let snapshot = zen_agent_tui::client::ControlPlaneStatusSnapshot {
        service_name: "zen-agent-service".to_owned(),
        status: "SERVING".to_owned(),
        crate_version: "0.1.0".to_owned(),
        protocol_version: "zenagent.control.v1".to_owned(),
        phase: "p5-m5".to_owned(),
        session_store_ready: true,
        supported_rpcs: vec![
            "GetSessionShell".to_owned(),
            "ListExtensions".to_owned(),
            "SubmitGatewayPrompt".to_owned(),
            "ListCompatibility".to_owned(),
            "StartSession".to_owned(),
            "GetSession".to_owned(),
            "SubmitPrompt".to_owned(),
            "GetSessionTranscript".to_owned(),
            "WatchSessionEvents".to_owned(),
            "InterruptSession".to_owned(),
            "ResumeSession".to_owned(),
            "ListTasks".to_owned(),
            "GetTask".to_owned(),
            "CancelTask".to_owned(),
            "WatchTaskEvents".to_owned(),
            "GetSessionDiagnostics".to_owned(),
            "GetTaskDiagnostics".to_owned(),
        ],
    };

    let rendered = zen_agent_tui::ui::render_status_to_string(&snapshot, 120, 24);

    assert!(rendered.contains("zen-agent-service"));
    assert!(rendered.contains("SERVING"));
    assert!(rendered.contains("GetSessionShell"));
    assert!(rendered.contains("StartSession"));
    assert!(rendered.contains("GetSession"));
    assert!(rendered.contains("SubmitPrompt"));
    assert!(rendered.contains("GetSessionTranscript"));
    assert!(rendered.contains("WatchSessionEvents"));
    assert!(rendered.contains("InterruptSession"));
    assert!(rendered.contains("ResumeSession"));
    assert!(rendered.contains("p5-m5"));
    assert!(rendered.contains("ListExtensions"));
    assert!(rendered.contains("SubmitGatewayPrompt"));
    assert!(rendered.contains("ListCompatibility"));
    assert!(rendered.contains("ListTasks"));
    assert!(rendered.contains("GetTask"));
    assert!(rendered.contains("CancelTask"));
    assert!(rendered.contains("WatchTaskEvents"));
    assert!(rendered.contains("GetSessionDiagnostics"));
    assert!(rendered.contains("GetTaskDiagnostics"));
}

#[tokio::test]
async fn tui_dashboard_reports_runtime_snapshot() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;

    let rendered = zen_agent_tui::run_dashboard_once_for_test(endpoint.clone(), 120, 24).await?;

    assert!(rendered.contains("zen-agent-service"));
    assert!(rendered.contains("SERVING"));
    assert!(rendered.contains("zenagent.control.v1"));
    assert!(rendered.contains("SubmitPrompt"));
    assert!(rendered.contains("GetSessionTranscript"));
    assert!(rendered.contains("WatchSessionEvents"));
    assert!(rendered.contains("InterruptSession"));
    assert!(rendered.contains("ResumeSession"));
    assert!(rendered.contains("p5-m5"));
    assert!(rendered.contains("ListExtensions"));
    assert!(rendered.contains("SubmitGatewayPrompt"));
    assert!(rendered.contains("ListCompatibility"));
    assert!(rendered.contains("ListTasks"));
    assert!(rendered.contains("GetTask"));
    assert!(rendered.contains("CancelTask"));
    assert!(rendered.contains("WatchTaskEvents"));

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

#[tokio::test]
async fn tui_transcript_screen_renders_backend_owned_messages() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let session_id = seed_single_turn(endpoint.clone()).await?;

    let rendered =
        zen_agent_tui::run_transcript_once_for_test(endpoint.clone(), session_id, 72, 16).await?;

    assert!(rendered.contains("hello world"));
    assert!(rendered.contains("stub-echo: hello world"));
    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn reconnecting_tui_session_panel_reads_interrupted_state_from_backend() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let session_id = start_session(endpoint.clone()).await?;
    interrupt_session(endpoint.clone(), session_id.clone()).await?;

    let rendered =
        zen_agent_tui::run_session_once_for_test(endpoint.clone(), session_id, 72, 16).await?;

    assert!(rendered.contains("INTERRUPTED"));
    assert!(rendered.contains("SessionInterrupted"));
    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn tui_task_board_renders_multi_task_states() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let first = start_session(endpoint.clone()).await?;
    let second = start_session(endpoint.clone()).await?;
    submit_prompt(endpoint.clone(), first, "background:echo queued work").await?;
    submit_prompt(endpoint.clone(), second, "approval:deploy prod").await?;

    let rendered = zen_agent_tui::run_tasks_once_for_test(endpoint.clone(), 120, 24).await?;

    assert!(rendered.contains("WAITING_APPROVAL"));
    assert!(rendered.contains("PLANNED") || rendered.contains("COMPLETED"));

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn reconnecting_tui_task_board_reads_background_completion_from_backend() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let session_id = start_session(endpoint.clone()).await?;
    submit_prompt(endpoint.clone(), session_id, "background:echo hello world").await?;

    sleep(Duration::from_millis(400)).await;

    let rendered = zen_agent_tui::run_tasks_once_for_test(endpoint.clone(), 240, 24).await?;

    assert!(rendered.contains("COMPLETED"));
    assert!(rendered.contains("SUCCEEDED"));

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn tui_session_view_renders_diagnostics_snapshot() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let session_id = start_session(endpoint.clone()).await?;
    submit_prompt(
        endpoint.clone(),
        session_id.clone(),
        "tool:native.echo {\"text\":\"hello diagnostics\"}",
    )
    .await?;

    let rendered =
        zen_agent_tui::run_session_diagnostics_once_for_test(endpoint.clone(), session_id, 120, 30)
            .await?;

    assert!(rendered.contains("ToolCallCompleted"));
    assert!(rendered.contains("consumed_tool_units"));

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn tui_task_view_renders_diagnostics_snapshot() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let session_id = start_session(endpoint.clone()).await?;
    let task_id = submit_prompt_and_return_task(
        endpoint.clone(),
        session_id,
        "tool:native.echo {\"text\":\"hello diagnostics\"}",
    )
    .await?;

    let rendered =
        zen_agent_tui::run_task_diagnostics_once_for_test(endpoint.clone(), task_id, 120, 30)
            .await?;

    assert!(rendered.contains("native.echo"));
    assert!(rendered.contains("TaskTransitioned"));

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn dashboard_can_boot_from_profile_config_without_explicit_endpoint() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let layout = zen_agent_core::initialize_workspace_local_profile(temp.path())?;
    let addr = reserve_local_addr().await?;
    write_profile_endpoints(&layout, addr)?;
    let (shutdown_tx, server_task) = spawn_profile_service(&layout.profile_dir).await?;

    let rendered = zen_agent_tui::run_dashboard_once_with_profile_for_test(
        None,
        Some(layout.profile_dir.clone()),
        120,
        24,
    )
    .await?;

    assert!(rendered.contains("zen-agent-service"));
    assert!(rendered.contains("SERVING"));

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

async fn start_session(endpoint: String) -> Result<String> {
    use zen_agent_proto::control::{
        session_control_client::SessionControlClient, StartSessionRequest,
    };

    let mut client = SessionControlClient::connect(endpoint).await?;
    let started = client
        .start_session(StartSessionRequest {})
        .await?
        .into_inner();
    Ok(started.session_id)
}

async fn submit_prompt(endpoint: String, session_id: String, prompt_text: &str) -> Result<()> {
    use zen_agent_proto::control::{
        session_control_client::SessionControlClient, SubmitPromptRequest,
    };

    let mut client = SessionControlClient::connect(endpoint).await?;
    client
        .submit_prompt(SubmitPromptRequest {
            session_id,
            prompt_text: prompt_text.to_owned(),
        })
        .await?;
    Ok(())
}

async fn interrupt_session(endpoint: String, session_id: String) -> Result<()> {
    use zen_agent_proto::control::{
        session_control_client::SessionControlClient, InterruptSessionRequest,
    };

    let mut client = SessionControlClient::connect(endpoint).await?;
    client
        .interrupt_session(InterruptSessionRequest { session_id })
        .await?;
    Ok(())
}

async fn seed_single_turn(endpoint: String) -> Result<String> {
    let session_id = start_session(endpoint.clone()).await?;
    submit_prompt(endpoint, session_id.clone(), "hello world").await?;
    Ok(session_id)
}

async fn submit_prompt_and_return_task(
    endpoint: String,
    session_id: String,
    prompt_text: &str,
) -> Result<String> {
    use zen_agent_proto::control::{
        session_control_client::SessionControlClient, SubmitPromptRequest,
    };

    let mut client = SessionControlClient::connect(endpoint).await?;
    let reply = client
        .submit_prompt(SubmitPromptRequest {
            session_id,
            prompt_text: prompt_text.to_owned(),
        })
        .await?
        .into_inner();
    Ok(reply.task_id)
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

async fn spawn_profile_service(
    profile_dir: &std::path::Path,
) -> Result<(oneshot::Sender<()>, tokio::task::JoinHandle<Result<()>>)> {
    let config =
        zen_agent_service::config::resolve_service_config(None, None, Some(profile_dir.to_path_buf()))?;
    let (shutdown_tx, shutdown_rx) = oneshot::channel();
    let server_task = tokio::spawn(async move {
        let listener = TcpListener::bind(config.bind_address).await?;
        zen_agent_service::run_with_listener_shutdown_and_database_url(
            listener,
            config.database_url,
            async move {
                let _ = shutdown_rx.await;
            },
        )
        .await
    });
    Ok((shutdown_tx, server_task))
}

async fn reserve_local_addr() -> Result<std::net::SocketAddr> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    Ok(listener.local_addr()?)
}

fn write_profile_endpoints(layout: &zen_agent_core::LocalProfileLayout, addr: std::net::SocketAddr) -> Result<()> {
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

fn temp_sqlite_database_url(name: &str) -> String {
    let mut path = std::env::temp_dir();
    path.push(format!("zen-agent-{name}-{}.sqlite3", Uuid::new_v4()));
    sqlite_url_from_path(path)
}

fn sqlite_url_from_path(path: PathBuf) -> String {
    let normalized = path.to_string_lossy().replace('\\', "/");
    format!("sqlite://{normalized}")
}
