mod support;

use anyhow::Result;

#[tokio::test]
async fn status_tasks_transcript_inspect_emit_valid_json() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = support::spawn_test_server().await?;
    let session_id = support::start_session(endpoint.clone()).await?;
    support::submit_prompt(endpoint.clone(), session_id.clone(), "hello world").await?;
    let task_id = support::submit_prompt_and_return_task(
        endpoint.clone(),
        session_id.clone(),
        "background:echo hello world",
    )
    .await?;

    let status =
        support::assert_ok_json(&zen_agent_cli::run_status_json_command(endpoint.clone()).await?);
    assert_eq!(status["data"]["service"]["name"], "zen-agent-service");

    let tasks =
        support::assert_ok_json(&zen_agent_cli::run_tasks_json_command(endpoint.clone()).await?);
    assert!(tasks["data"]["tasks"]
        .as_array()
        .unwrap()
        .iter()
        .any(|task| task["task_id"] == task_id));

    let transcript = support::assert_ok_json(
        &zen_agent_cli::run_transcript_json_command(endpoint.clone(), session_id.clone()).await?,
    );
    assert_eq!(transcript["data"]["session_id"], session_id);
    assert!(transcript["data"]["messages"]
        .as_array()
        .unwrap()
        .iter()
        .any(|message| message["role"] == "assistant" || message["role"] == "user"));

    let inspected_session = support::assert_ok_json(
        &zen_agent_cli::run_inspect_session_json_command(
            endpoint.clone(),
            session_id.clone(),
            0,
            32,
        )
        .await?,
    );
    assert_eq!(inspected_session["data"]["session_id"], session_id);
    assert!(inspected_session["data"]["events"].is_array());
    let inspected_session_rendered = serde_json::to_string(&inspected_session)?;
    assert!(
        !inspected_session_rendered.contains("payload_json"),
        "inspect session JSON should not expose raw event payloads: {inspected_session_rendered}"
    );

    let inspected_task = support::assert_ok_json(
        &zen_agent_cli::run_inspect_task_json_command(endpoint.clone(), task_id.clone(), 0, 32)
            .await?,
    );
    assert_eq!(inspected_task["data"]["task_id"], task_id);
    assert!(inspected_task["data"]["events"].is_array());
    let inspected_task_rendered = serde_json::to_string(&inspected_task)?;
    assert!(
        !inspected_task_rendered.contains("payload_json"),
        "inspect task JSON should not expose raw event payloads: {inspected_task_rendered}"
    );

    support::shutdown_test_server(shutdown_tx, server_task).await?;
    Ok(())
}

#[tokio::test]
async fn status_binary_json_goes_to_stdout() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = support::spawn_test_server().await?;
    let output = tokio::task::spawn_blocking(move || {
        std::process::Command::new(env!("CARGO_BIN_EXE_zen"))
            .arg("--endpoint")
            .arg(&endpoint)
            .arg("status")
            .arg("--json")
            .output()
            .expect("run zen status --json")
    })
    .await?;

    assert!(
        output.status.success(),
        "status={:?}\nstdout={}\nstderr={}",
        output.status.code(),
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        output.stderr.is_empty(),
        "json mode should not emit human text to stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let value: serde_json::Value = serde_json::from_slice(&output.stdout)?;
    assert_eq!(value["ok"], true);
    assert_eq!(value["data"]["service"]["name"], "zen-agent-service");

    support::shutdown_test_server(shutdown_tx, server_task).await?;
    Ok(())
}

#[tokio::test]
async fn status_binary_json_failure_goes_to_stdout_error_envelope() -> Result<()> {
    let output = tokio::task::spawn_blocking(move || {
        std::process::Command::new(env!("CARGO_BIN_EXE_zen"))
            .arg("--endpoint")
            .arg("http://127.0.0.1:1")
            .arg("status")
            .arg("--json")
            .output()
            .expect("run zen status --json against unreachable service")
    })
    .await?;

    assert!(
        !output.status.success(),
        "status={:?}\nstdout={}\nstderr={}",
        output.status.code(),
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        output.stderr.is_empty(),
        "json mode should not emit human text to stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let value: serde_json::Value = serde_json::from_slice(&output.stdout)?;
    assert_eq!(value["ok"], false);
    assert_eq!(value["error"]["code"], "UNREACHABLE");
    assert!(
        value["error"]["message"]
            .as_str()
            .is_some_and(|message| message.contains("zen-agent-service not reachable")),
        "unexpected error message: {value}"
    );

    Ok(())
}

#[tokio::test]
async fn start_session_binary_uses_runtime_wrapper() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = support::spawn_test_server().await?;
    let output = tokio::task::spawn_blocking(move || {
        std::process::Command::new(env!("CARGO_BIN_EXE_zen"))
            .arg("--endpoint")
            .arg(&endpoint)
            .arg("start-session")
            .output()
            .expect("run zen start-session")
    })
    .await?;

    assert!(
        output.status.success(),
        "status={:?}\nstdout={}\nstderr={}",
        output.status.code(),
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        stdout.contains("session_id:"),
        "unexpected start-session stdout: {stdout}"
    );

    support::shutdown_test_server(shutdown_tx, server_task).await?;
    Ok(())
}

#[tokio::test]
async fn text_output_remains_default_without_json_flag() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = support::spawn_test_server().await?;
    let output = tokio::task::spawn_blocking(move || {
        std::process::Command::new(env!("CARGO_BIN_EXE_zen"))
            .arg("--endpoint")
            .arg(&endpoint)
            .arg("status")
            .output()
            .expect("run zen status")
    })
    .await?;

    assert!(
        output.status.success(),
        "status={:?}\nstdout={}\nstderr={}",
        output.status.code(),
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        stdout.contains("zen-agent-service"),
        "unexpected text stdout: {stdout}"
    );
    assert!(serde_json::from_str::<serde_json::Value>(&stdout).is_err());

    support::shutdown_test_server(shutdown_tx, server_task).await?;
    Ok(())
}
