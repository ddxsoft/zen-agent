use std::sync::{Arc, Mutex};

use serde_json::{json, Value};
use tokio_util::sync::CancellationToken;
use zen_agent_cli::dispatch::{
    run_ordered_batch, CommandOutcome, CommandPayload, CommandResult, CompletionKind, ErrorCategory,
};
use zen_agent_cli::output::{CliError, ColorMode, OutputMode, OutputSink};

fn success(value: &str) -> CommandResult {
    Ok(CommandOutcome::success(CommandPayload {
        data: json!({"value": value}),
        human: format!("{value}\n"),
        plain: format!("{value}\n"),
    }))
}

fn duplicate(value: &str) -> CommandResult {
    Ok(CommandOutcome::duplicate(CommandPayload {
        data: json!({"value": value}),
        human: format!("{value}\n"),
        plain: format!("{value}\n"),
    }))
}

#[tokio::test]
async fn ordered_batch_skips_blank_lines_and_uses_first_failure() {
    let calls = Arc::new(Mutex::new(Vec::new()));
    let recorded = Arc::clone(&calls);
    let outcome = run_ordered_batch(
        ["ok", "  ", "reject", "duplicate", "timeout"].map(str::to_owned),
        &CancellationToken::new(),
        move |index, input| {
            recorded.lock().unwrap().push((index, input.clone()));
            async move {
                match input.as_str() {
                    "ok" => success("ok"),
                    "reject" => Err(CliError::rejected("REJECTED", "rejected")),
                    "duplicate" => duplicate("duplicate"),
                    "timeout" => Err(CliError::timeout("TIMEOUT", "timed out")),
                    _ => unreachable!(),
                }
            }
        },
    )
    .await;

    assert_eq!(
        *calls.lock().unwrap(),
        vec![
            (0, "ok".to_owned()),
            (1, "reject".to_owned()),
            (2, "duplicate".to_owned()),
            (3, "timeout".to_owned()),
        ]
    );
    assert_eq!(outcome.items.len(), 4);
    assert_eq!(outcome.summary.total, 4);
    assert_eq!(outcome.summary.succeeded, 2);
    assert_eq!(outcome.summary.failed, 2);
    assert_eq!(outcome.summary.first_failure_index, Some(1));
    assert_eq!(
        outcome.summary.first_failure_category,
        Some(ErrorCategory::OperationRejected)
    );
    assert_eq!(outcome.final_error.as_ref().unwrap().exit_code(), 6);
    assert_eq!(
        outcome.items[2].result.as_ref().unwrap().completion,
        CompletionKind::Duplicate
    );
}

#[tokio::test]
async fn all_whitespace_is_usage_without_executor_calls() {
    let calls = Arc::new(Mutex::new(0usize));
    let recorded = Arc::clone(&calls);
    let outcome = run_ordered_batch(
        ["", " \t", "\r\n"].map(str::to_owned),
        &CancellationToken::new(),
        move |_, _| {
            *recorded.lock().unwrap() += 1;
            async { success("unexpected") }
        },
    )
    .await;
    assert_eq!(*calls.lock().unwrap(), 0);
    assert_eq!(outcome.final_error.as_ref().unwrap().code, "EMPTY_BATCH");
    assert_eq!(outcome.final_error.as_ref().unwrap().exit_code(), 2);
}

#[tokio::test]
async fn cancellation_overrides_prior_failure_and_stops_remaining_inputs() {
    let cancellation = CancellationToken::new();
    let signal = cancellation.clone();
    let outcome = run_ordered_batch(
        ["reject", "later", "last"].map(str::to_owned),
        &cancellation,
        move |index, _| {
            if index == 0 {
                signal.cancel();
            }
            async move { Err(CliError::timeout("FIRST_FAILURE", "first")) }
        },
    )
    .await;
    assert_eq!(outcome.items.len(), 1);
    assert!(outcome.summary.aborted);
    assert_eq!(outcome.summary.remaining, 2);
    assert_eq!(
        outcome.final_error.as_ref().unwrap().code,
        "CLIENT_CANCELLED"
    );
    assert_eq!(outcome.final_error.as_ref().unwrap().exit_code(), 6);
}

fn capture_batch(
    outcome: &zen_agent_cli::dispatch::BatchOutcome,
    mode: OutputMode,
) -> (u8, Vec<Value>) {
    let mut stdout = Vec::new();
    let mut stderr = Vec::new();
    let mut sink = OutputSink::new(&mut stdout, &mut stderr, mode, ColorMode::Never, false);
    let exit = sink.write_batch(outcome).expect("batch output");
    assert!(stderr.is_empty());
    let values = match mode {
        OutputMode::Json => vec![serde_json::from_slice(&stdout).unwrap()],
        OutputMode::Jsonl => String::from_utf8(stdout)
            .unwrap()
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect(),
        _ => unreachable!(),
    };
    (exit, values)
}

#[tokio::test]
async fn mixed_batch_json_and_jsonl_preserve_items_and_summary() {
    let outcome = run_ordered_batch(
        ["ok", "bad", "duplicate"].map(str::to_owned),
        &CancellationToken::new(),
        |_, input| async move {
            match input.as_str() {
                "ok" => success("ok"),
                "bad" => Err(CliError::rejected("BAD", "bad")),
                "duplicate" => duplicate("duplicate"),
                _ => unreachable!(),
            }
        },
    )
    .await;

    let (json_exit, document) = capture_batch(&outcome, OutputMode::Json);
    assert_eq!(json_exit, 6);
    assert_eq!(document[0]["ok"], false);
    assert_eq!(document[0]["data"]["items"].as_array().unwrap().len(), 3);
    assert_eq!(document[0]["data"]["summary"]["first_failure_index"], 1);
    assert_eq!(document[0]["error"]["code"], "BAD");

    let (jsonl_exit, lines) = capture_batch(&outcome, OutputMode::Jsonl);
    assert_eq!(jsonl_exit, 6);
    assert_eq!(
        lines
            .iter()
            .map(|line| line["type"].as_str().unwrap())
            .collect::<Vec<_>>(),
        vec![
            "batch.item.completed",
            "batch.item.failed",
            "batch.item.completed",
            "batch.completed",
        ]
    );
    assert_eq!(lines.last().unwrap()["data"]["failed"], 1);
}
