use anyhow::Result;
use tokio::net::TcpListener;
use tokio::sync::oneshot;
use tokio::time::{sleep, Duration};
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
    assert!(output.contains("GetSessionTranscript"));
    assert!(output.contains("WatchSessionEvents"));
    assert!(output.contains("InterruptSession"));
    assert!(output.contains("ResumeSession"));
    assert!(output.contains("p5-m5"));
    assert!(output.contains("ListExtensions"));
    assert!(output.contains("SubmitGatewayPrompt"));
    assert!(output.contains("ListCompatibility"));
    assert!(output.contains("ListTasks"));
    assert!(output.contains("GetTask"));
    assert!(output.contains("CancelTask"));
    assert!(output.contains("WatchTaskEvents"));
    assert!(output.contains("GetSessionDiagnostics"));
    assert!(output.contains("GetTaskDiagnostics"));

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn extensions_command_lists_gateway_plugin_skill_catalog() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;

    let output = zen_agent_cli::run_extensions_command(endpoint.clone()).await?;

    assert!(output.contains("gateway.loopback"));
    assert!(output.contains("plugin.control-plane-observer"));
    assert!(output.contains("skill.safe-execution"));

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn compatibility_command_renders_retirement_guidance() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;

    let output = zen_agent_cli::run_compatibility_command(endpoint.clone()).await?;

    assert!(output.contains("tool.echo_alias"));
    assert!(output.contains("RETIRED"));
    assert!(output.contains("tool:native.echo"));
    assert!(output.contains("module.tui_gateway"));

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn gateway_send_command_reports_session_and_task_state() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;

    let output = zen_agent_cli::run_gateway_send_command(
        endpoint.clone(),
        "gateway.loopback".to_owned(),
        "thread-1".to_owned(),
        "hello from gateway".to_owned(),
        vec!["skill.safe-execution".to_owned()],
    )
    .await?;

    assert!(output.contains("gateway: gateway.loopback"));
    assert!(output.contains("created_session: true"));
    assert!(output.contains("task_state: COMPLETED"));

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn start_session_command_reports_created_session() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;

    let output = zen_agent_cli::run_start_session_command(endpoint.clone()).await?;

    assert!(output.contains("session_id:"));
    assert!(output.contains("state: IDLE"));
    assert!(output.contains("last_event_type: SessionStarted"));

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn prompt_command_submits_user_prompt_and_prints_assistant_reply() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let session_id = start_session(endpoint.clone()).await?;

    let output =
        zen_agent_cli::run_prompt_command(endpoint.clone(), session_id, "hello cli".to_owned())
            .await?;

    assert!(output.contains("task_id:"));
    assert!(output.contains("task_state: COMPLETED"));
    assert!(output.contains("assistant: stub-echo: hello cli"));

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn approve_command_resolves_waiting_approval_task() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let session_id = start_session(endpoint.clone()).await?;

    let waiting = zen_agent_cli::run_prompt_command(
        endpoint.clone(),
        session_id.clone(),
        "tool:native.fs.write {\"path\":\"note.txt\",\"content\":\"updated\"}".to_owned(),
    )
    .await?;
    let approval_id = extract_field(&waiting, "approval_request_id");

    let approved = zen_agent_cli::run_approve_command(
        endpoint.clone(),
        approval_id,
        "approved by cli smoke".to_owned(),
    )
    .await?;

    assert!(approved.contains("approval_state: APPROVED"));
    assert!(approved.contains("task_state: COMPLETED"));

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn deny_command_resolves_waiting_approval_task_without_execution() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let session_id = start_session(endpoint.clone()).await?;

    let waiting = zen_agent_cli::run_prompt_command(
        endpoint.clone(),
        session_id,
        "approval:deploy prod".to_owned(),
    )
    .await?;
    let approval_id = extract_field(&waiting, "approval_request_id");

    let denied =
        zen_agent_cli::run_deny_command(endpoint.clone(), approval_id, "not safe".to_owned())
            .await?;

    assert!(denied.contains("approval_state: DENIED"));
    assert!(denied.contains("task_state:"));

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn cli_chat_workflow_covers_prompt_approval_and_transcript() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;

    let started = zen_agent_cli::run_start_session_command(endpoint.clone()).await?;
    let session_id = extract_field(&started, "session_id");

    let prompt = zen_agent_cli::run_prompt_command(
        endpoint.clone(),
        session_id.clone(),
        "hello workflow".to_owned(),
    )
    .await?;
    assert!(prompt.contains("assistant: stub-echo: hello workflow"));

    let waiting = zen_agent_cli::run_prompt_command(
        endpoint.clone(),
        session_id.clone(),
        "tool:native.fs.write {\"path\":\"workflow.txt\",\"content\":\"ok\"}".to_owned(),
    )
    .await?;
    assert!(waiting.contains("approval_state: PENDING"));

    let approval_id = extract_field(&waiting, "approval_request_id");
    let approved =
        zen_agent_cli::run_approve_command(endpoint.clone(), approval_id, "ok".to_owned()).await?;
    assert!(approved.contains("APPROVED"));

    let transcript = zen_agent_cli::run_transcript_command(endpoint.clone(), session_id).await?;
    assert!(transcript.contains("hello workflow"));
    assert!(transcript.contains("assistant:"));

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

#[tokio::test]
async fn transcript_command_prints_backend_owned_transcript() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let session_id = seed_single_turn(endpoint.clone()).await?;

    let output = zen_agent_cli::run_transcript_command(endpoint.clone(), session_id).await?;

    assert!(output.contains("user: hello world"));
    assert!(output.contains("assistant: stub-echo: hello world"));
    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn watch_events_command_prints_streamed_runtime_events() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let session_id = start_session(endpoint.clone()).await?;

    let watch_task = tokio::spawn(zen_agent_cli::run_watch_events_command(
        endpoint.clone(),
        session_id.clone(),
        2,
    ));
    submit_prompt(endpoint.clone(), session_id.clone(), "hello world").await?;
    let output = watch_task.await??;

    assert!(output.contains("UserPromptSubmitted"));
    assert!(
        output.contains("TaskStateChanged")
            || output.contains("AssistantDelta")
            || output.contains("AssistantTurnCompleted")
    );
    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn interrupt_and_resume_commands_roundtrip_session_lifecycle() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let session_id = start_session(endpoint.clone()).await?;

    let interrupted =
        zen_agent_cli::run_interrupt_session_command(endpoint.clone(), session_id.clone()).await?;
    assert!(interrupted.contains("INTERRUPTED"));
    assert!(interrupted.contains("SessionInterrupted"));

    let resumed =
        zen_agent_cli::run_resume_session_command(endpoint.clone(), session_id.clone()).await?;
    assert!(resumed.contains("IDLE"));
    assert!(resumed.contains("SessionResumed"));

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn tasks_command_lists_cross_session_task_states() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let first = start_session(endpoint.clone()).await?;
    let second = start_session(endpoint.clone()).await?;
    submit_prompt(endpoint.clone(), first, "hello world").await?;
    submit_prompt(endpoint.clone(), second, "approval:deploy prod").await?;

    let output = zen_agent_cli::run_tasks_command(endpoint.clone()).await?;

    assert!(output.contains("WAITING_APPROVAL"));
    assert!(output.contains("COMPLETED"));

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn watch_task_command_prints_task_transition_deltas() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let session_id = start_session(endpoint.clone()).await?;
    let submitted =
        submit_prompt_and_return_task(endpoint.clone(), session_id, "hello world").await?;

    let output = zen_agent_cli::run_watch_task_command(endpoint.clone(), submitted, 3).await?;

    assert!(output.contains("TaskTransitioned"));

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn task_command_recovers_background_completion_after_reconnect() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let session_id = start_session(endpoint.clone()).await?;
    let task_id =
        submit_prompt_and_return_task(endpoint.clone(), session_id, "background:echo hello world")
            .await?;

    let mut output = String::new();
    for _ in 0..10 {
        output = zen_agent_cli::run_task_command(endpoint.clone(), task_id.clone()).await?;
        if output.contains("state: COMPLETED") {
            break;
        }
        sleep(Duration::from_millis(100)).await;
    }

    assert!(output.contains("state: COMPLETED"));
    assert!(output.contains("latest_background_job_state: SUCCEEDED"));

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn prompt_command_applies_selected_skill_and_prints_applied_skills() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let layout = zen_agent_core::initialize_workspace_local_profile(temp.path())?;
    let addr = reserve_local_addr().await?;
    write_profile_endpoints(&layout, addr)?;
    write_default_skill_descriptors(&layout)?;
    let (shutdown_tx, server_task) = spawn_profile_service(&layout.profile_dir).await?;
    let session_id = start_session(profile_endpoint(&layout)?).await?;

    let output = zen_agent_cli::run_prompt_command_with_profile(
        None,
        Some(layout.profile_dir.clone()),
        session_id,
        "summarize".to_owned(),
        vec!["skill.safe-execution".to_owned()],
    )
    .await?;

    assert!(output.contains("skills: skill.safe-execution"));

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn cli_operational_workflow_surfaces_resume_and_background_state() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let session_id = start_session(endpoint.clone()).await?;

    let interrupted =
        zen_agent_cli::run_interrupt_session_command(endpoint.clone(), session_id.clone()).await?;
    assert!(interrupted.contains("state: INTERRUPTED"));

    let resumed =
        zen_agent_cli::run_resume_session_command(endpoint.clone(), session_id.clone()).await?;
    assert!(resumed.contains("state: IDLE"));

    let task_id = submit_prompt_and_return_task(
        endpoint.clone(),
        session_id.clone(),
        "background:echo operational",
    )
    .await?;
    sleep(Duration::from_millis(400)).await;

    let task_output = zen_agent_cli::run_task_command(endpoint.clone(), task_id).await?;
    assert!(task_output.contains("background_job_id:"));
    assert!(task_output.contains("latest_background_job_state: SUCCEEDED"));

    let session_output =
        zen_agent_cli::run_inspect_session_command(endpoint.clone(), session_id, 0, 12).await?;
    assert!(session_output.contains("latest_background_job_id:"));
    assert!(session_output.contains("latest_background_job_state: SUCCEEDED"));

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn inspect_session_command_renders_budget_and_recent_events() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let session_id = start_session(endpoint.clone()).await?;
    submit_prompt(
        endpoint.clone(),
        session_id.clone(),
        "tool:native.echo {\"text\":\"hello diagnostics\"}",
    )
    .await?;

    let output = zen_agent_cli::run_inspect_session_command(endpoint.clone(), session_id, 1, 8)
        .await?;

    assert!(output.contains("consumed_tool_units"));
    assert!(output.contains("ToolCallCompleted"));

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn inspect_session_command_prints_approval_id_state_and_note() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let session_id = start_session(endpoint.clone()).await?;

    let waiting = zen_agent_cli::run_prompt_command(
        endpoint.clone(),
        session_id.clone(),
        "approval:deploy prod".to_owned(),
    )
    .await?;
    let approval_id = extract_field(&waiting, "approval_request_id");
    zen_agent_cli::run_deny_command(endpoint.clone(), approval_id.clone(), "not safe".to_owned())
        .await?;

    let output =
        zen_agent_cli::run_inspect_session_command(endpoint.clone(), session_id, 0, 12).await?;

    assert!(output.contains(&format!("latest_approval_id: {approval_id}")));
    assert!(output.contains("latest_approval_state: DENIED"));
    assert!(output.contains("latest_approval_note: not safe"));
    assert!(output.contains("latest_task_state: CANCELED"));

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn inspect_task_command_renders_tool_calls_and_task_events() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let session_id = start_session(endpoint.clone()).await?;
    let task_id = submit_prompt_and_return_task(
        endpoint.clone(),
        session_id,
        "tool:native.echo {\"text\":\"hello diagnostics\"}",
    )
    .await?;

    let output = zen_agent_cli::run_inspect_task_command(endpoint.clone(), task_id, 0, 8).await?;

    assert!(output.contains("tool_calls"));
    assert!(output.contains("native.echo"));
    assert!(output.contains("task_events"));
    assert!(output.contains("TaskTransitioned"));

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn status_command_can_boot_from_profile_config_without_explicit_endpoint() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let layout = zen_agent_core::initialize_workspace_local_profile(temp.path())?;
    let addr = reserve_local_addr().await?;
    write_profile_endpoints(&layout, addr)?;
    let (shutdown_tx, server_task) = spawn_profile_service(&layout.profile_dir).await?;

    let output =
        zen_agent_cli::run_status_command_with_profile(None, Some(layout.profile_dir.clone())).await?;

    assert!(output.contains("zen-agent-service"));
    assert!(output.contains("SERVING"));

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
            skill_names: vec![],
        })
        .await?;
    Ok(())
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
            skill_names: vec![],
        })
        .await?
        .into_inner();
    Ok(reply.task_id)
}

async fn seed_single_turn(endpoint: String) -> Result<String> {
    let session_id = start_session(endpoint.clone()).await?;
    submit_prompt(endpoint, session_id.clone(), "hello world").await?;
    Ok(session_id)
}

async fn spawn_test_server() -> Result<(
    String,
    oneshot::Sender<()>,
    tokio::task::JoinHandle<Result<()>>,
)> {
    let temp_root = std::env::temp_dir().join(format!("zen-agent-cli-smoke-{}", Uuid::new_v4()));
    std::fs::create_dir_all(&temp_root)?;
    let layout = zen_agent_core::initialize_workspace_local_profile(&temp_root)?;
    let addr = reserve_local_addr().await?;
    write_profile_endpoints(&layout, addr)?;
    write_default_skill_descriptors(&layout)?;
    let (shutdown_tx, server_task) = spawn_profile_service(&layout.profile_dir).await?;
    Ok((profile_endpoint(&layout)?, shutdown_tx, server_task))
}

async fn spawn_profile_service(
    profile_dir: &std::path::Path,
) -> Result<(oneshot::Sender<()>, tokio::task::JoinHandle<Result<()>>)> {
    let config =
        zen_agent_service::config::resolve_service_config(None, None, Some(profile_dir.to_path_buf()))?;
    let (shutdown_tx, shutdown_rx) = oneshot::channel();
    let server_task = tokio::spawn(async move {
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

fn write_default_skill_descriptors(layout: &zen_agent_core::LocalProfileLayout) -> Result<()> {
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

fn profile_endpoint(layout: &zen_agent_core::LocalProfileLayout) -> Result<String> {
    let client = zen_agent_core::load_client_profile_config(&layout.client_config_path)?
        .expect("client config");
    Ok(client.service_endpoint)
}

fn extract_field(output: &str, field: &str) -> String {
    output
        .lines()
        .find_map(|line| line.strip_prefix(&format!("{field}: ")))
        .expect(field)
        .trim()
        .to_owned()
}

