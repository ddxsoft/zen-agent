mod support;

use std::io::Write;
use std::process::{Command, Stdio};

use clap::Parser;
use zen_agent_cli::{
    args::Cli,
    dispatch::{run_cli_typed, RootOutcome},
    input::InvocationInput,
    launch::TerminalFacts,
};

async fn run_each_line(endpoint: &str, input: &str) -> zen_agent_cli::dispatch::RootExecution {
    let cli = Cli::try_parse_from(["zen", "--endpoint", endpoint, "ask", "--each-line"])
        .expect("each-line arguments should parse");
    run_cli_typed(
        cli,
        InvocationInput::for_test(TerminalFacts::non_terminal(), Some(input.to_owned())),
    )
    .await
}

fn run_binary(endpoint: &str, input: &str) -> std::process::Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_zen"))
        .args([
            "--endpoint",
            endpoint,
            "--output",
            "jsonl",
            "ask",
            "--each-line",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn zen each-line");
    child
        .stdin
        .take()
        .expect("child stdin")
        .write_all(input.as_bytes())
        .expect("write each-line stdin");
    child.wait_with_output().expect("wait for zen each-line")
}

#[tokio::test]
async fn each_line_uses_one_session_and_contiguous_nonblank_indices() -> anyhow::Result<()> {
    let (endpoint, shutdown_tx, server_task) = support::spawn_test_server().await?;
    let execution = run_each_line(&endpoint, "first\n\nsecond\nthird\n").await;
    let RootOutcome::Batch(batch) = execution.outcome else {
        panic!("each-line must produce a batch outcome")
    };
    assert_eq!(batch.summary.total, 3);
    assert_eq!(batch.summary.succeeded, 3);
    assert_eq!(batch.summary.failed, 0);
    assert_eq!(
        batch
            .items
            .iter()
            .map(|item| item.input_index)
            .collect::<Vec<_>>(),
        vec![0, 1, 2]
    );
    let session_ids = batch
        .items
        .iter()
        .map(|item| {
            item.result
                .as_ref()
                .expect("batch item should succeed")
                .payload
                .data["session_id"]
                .as_str()
                .expect("session id")
                .to_owned()
        })
        .collect::<Vec<_>>();
    assert!(session_ids.windows(2).all(|pair| pair[0] == pair[1]));
    let transcript =
        zen_agent_client::fetch_session_transcript(endpoint.clone(), session_ids[0].clone())
            .await?;
    assert_eq!(
        transcript
            .items
            .iter()
            .filter(|item| item.role == "user")
            .map(|item| item.text.as_str())
            .collect::<Vec<_>>(),
        vec!["first", "second", "third"]
    );

    support::shutdown_test_server(shutdown_tx, server_task).await?;
    Ok(())
}

#[tokio::test]
async fn whitespace_only_batch_returns_usage() -> anyhow::Result<()> {
    let (endpoint, shutdown_tx, server_task) = support::spawn_test_server().await?;
    let execution = run_each_line(&endpoint, " \n\t\n").await;
    let RootOutcome::Batch(batch) = execution.outcome else {
        panic!("blank each-line must still produce a batch outcome")
    };
    assert!(batch.items.is_empty());
    let error = batch.final_error.expect("blank batch must fail");
    assert_eq!(error.code, "EMPTY_BATCH");
    assert_eq!(error.exit_code(), 2);

    support::shutdown_test_server(shutdown_tx, server_task).await?;
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn entry_writes_batch_jsonl_and_uses_batch_exit_code() -> anyhow::Result<()> {
    let (endpoint, shutdown_tx, server_task) = support::spawn_test_server().await?;
    let child_endpoint = endpoint.clone();
    let output = tokio::task::spawn_blocking(move || {
        run_binary(&child_endpoint, "first\n\nsecond\nthird\n")
    })
    .await?;
    assert_eq!(output.status.code(), Some(0));
    assert!(output.stderr.is_empty());
    let types = String::from_utf8(output.stdout)?
        .lines()
        .map(|line| serde_json::from_str::<serde_json::Value>(line))
        .collect::<Result<Vec<_>, _>>()?
        .into_iter()
        .map(|line| line["type"].as_str().unwrap().to_owned())
        .collect::<Vec<_>>();
    assert_eq!(
        types,
        vec![
            "batch.item.completed",
            "batch.item.completed",
            "batch.item.completed",
            "batch.completed",
        ]
    );

    let child_endpoint = endpoint.clone();
    let blank = tokio::task::spawn_blocking(move || run_binary(&child_endpoint, " \n\t\n")).await?;
    assert_eq!(blank.status.code(), Some(2));
    assert!(blank.stderr.is_empty());
    let completed: serde_json::Value = serde_json::from_str(
        String::from_utf8(blank.stdout)?
            .lines()
            .last()
            .expect("batch completed line"),
    )?;
    assert_eq!(completed["type"], "batch.completed");
    assert_eq!(completed["error"]["code"], "EMPTY_BATCH");

    support::shutdown_test_server(shutdown_tx, server_task).await?;
    Ok(())
}

#[test]
fn root_owns_batch_output_dispatch() {
    let dispatch = include_str!("../src/dispatch/mod.rs");
    let entry = include_str!("../src/entry.rs");
    assert!(dispatch.contains("pub enum RootOutcome"));
    assert!(dispatch.contains("RootOutcome::Batch"));
    assert!(dispatch.contains("dispatch_ask_batch"));
    assert!(entry.contains("RootOutcome::Batch(batch) => sink.write_batch(batch)"));
}
