#[path = "support/stream_service.rs"]
mod stream_service;
use std::{process::Stdio, sync::atomic::Ordering, time::Duration};
use tokio::io::{AsyncBufReadExt, BufReader};

#[tokio::test]
async fn jsonl_delta_arrives_before_submit_returns_and_all_events_are_retained() {
    let (endpoint, done, server) = stream_service::server().await;
    let mut child = tokio::process::Command::new(env!("CARGO_BIN_EXE_zen"))
        .args([
            "--endpoint",
            &endpoint,
            "--output",
            "jsonl",
            "ask",
            "--session-id",
            "s",
            "--stream",
            "--stream-limit",
            "16",
            "-m",
            "hello",
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
    let first = tokio::time::timeout(Duration::from_millis(450), lines.next_line())
        .await
        .expect("live event before delayed submit response")
        .unwrap()
        .unwrap();
    assert!(!done.load(Ordering::SeqCst));
    let mut values = vec![serde_json::from_str::<serde_json::Value>(&first).unwrap()];
    while let Some(line) = tokio::time::timeout(Duration::from_secs(2), lines.next_line())
        .await
        .unwrap()
        .unwrap()
    {
        values.push(serde_json::from_str(&line).unwrap());
    }
    assert!(child.wait().await.unwrap().success());
    assert_eq!(
        values
            .iter()
            .filter(|v| v["type"] == "command.completed")
            .count(),
        1
    );
    assert!(values.len() > 22, "16 limits batch size, not lifecycle");
    for (index, value) in values.iter().enumerate() {
        assert_eq!(value["sequence"], index);
    }
    assert_eq!(
        values.last().unwrap()["data"]["assistant_text"],
        "delayed final"
    );
    server.abort();
}

#[tokio::test]
async fn cancellation_interrupts_active_stream_wait() {
    use zen_agent_cli::{
        args::{AskArgs, CanonicalCommand},
        dispatch::{dispatch_typed, CommandContext},
    };
    let (endpoint, _, server) = stream_service::server().await;
    let context = CommandContext::from_endpoint(endpoint).unwrap();
    let token = context.cancellation.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(40)).await;
        token.cancel();
    });
    let result = tokio::time::timeout(
        Duration::from_millis(250),
        dispatch_typed(
            &context,
            CanonicalCommand::Ask(AskArgs {
                session_id: Some("s".into()),
                message: Some("hello".into()),
                positional_message: None,
                each_line: false,
                skill_names: vec![],
                stream: true,
                subagent_preset: None,
                parallel_research: false,
                stream_limit: 16,
            }),
        ),
    )
    .await
    .expect("active stream cancellation");
    assert_eq!(result.unwrap_err().code, "CLIENT_CANCELLED");
    server.abort();
}

#[test]
fn live_output_owner_preserves_sequence_on_failure_and_sanitizes_controls() {
    use zen_agent_cli::{
        dispatch::{ColorMode, CommandEvent, OutputMode},
        output::{CliError, OutputSink},
    };
    let mut stdout = Vec::new();
    let mut stderr = Vec::new();
    let mut sink = OutputSink::new(
        &mut stdout,
        &mut stderr,
        OutputMode::Jsonl,
        ColorMode::Never,
        false,
    );
    sink.write_event(&CommandEvent {
        event_type: "assistant.delta",
        session_id: Some("s".into()),
        data: serde_json::json!({"text":"safe\u{001b}[31m"}),
    })
    .unwrap();
    sink.write_result(&Err(CliError::cancelled())).unwrap();
    let values = String::from_utf8(stdout)
        .unwrap()
        .lines()
        .map(|s| serde_json::from_str::<serde_json::Value>(s).unwrap())
        .collect::<Vec<_>>();
    assert_eq!(values[0]["sequence"], 0);
    assert!(!values[0]["data"]["text"]
        .as_str()
        .unwrap()
        .chars()
        .any(char::is_control));
    assert_eq!(values[1]["sequence"], 1);
    assert_eq!(values[1]["type"], "command.failed");
}

#[tokio::test]
async fn streaming_json_contains_final_assistant_answer() {
    let (endpoint, _, server) = stream_service::server().await;
    let output = tokio::process::Command::new(env!("CARGO_BIN_EXE_zen"))
        .args([
            "--endpoint",
            &endpoint,
            "--output",
            "json",
            "ask",
            "--session-id",
            "s",
            "--stream",
            "-m",
            "hello",
        ])
        .stdin(Stdio::null())
        .output()
        .await
        .unwrap();
    assert!(output.status.success());
    let value: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(value["data"]["assistant_text"], "delayed final");
    server.abort();
}

#[tokio::test]
async fn cancellation_interrupts_pending_batch_item() {
    let token = tokio_util::sync::CancellationToken::new();
    let cancel = token.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(20)).await;
        cancel.cancel();
    });
    let result = tokio::time::timeout(
        Duration::from_millis(200),
        zen_agent_cli::dispatch::run_ordered_batch(
            vec!["first".into(), "second".into()],
            &token,
            |_, _| std::future::pending(),
        ),
    )
    .await
    .expect("cancel active item");
    assert!(result.summary.aborted);
    assert_eq!(result.final_error.unwrap().code, "CLIENT_CANCELLED");
}
