use serde_json::{json, Value};
use zen_agent_cli::dispatch::{
    CommandEvent, CommandOutcome, CommandPayload, CommandResult, CompletionKind,
};
use zen_agent_cli::output::{CliError, ColorMode, OutputMode, OutputSink};

fn outcome(completion: CompletionKind) -> CommandOutcome {
    let payload = CommandPayload {
        data: json!({"answer": "done"}),
        human: "done\n".to_owned(),
        plain: "done\n".to_owned(),
    };
    let outcome = match completion {
        CompletionKind::Success => CommandOutcome::success(payload),
        CompletionKind::Duplicate => CommandOutcome::duplicate(payload),
    };
    outcome.with_events(vec![
        CommandEvent {
            event_type: "assistant.delta",
            session_id: Some("session-1".to_owned()),
            data: json!({"delta": "a", "service_sequence": 40}),
        },
        CommandEvent {
            event_type: "assistant.delta",
            session_id: Some("session-1".to_owned()),
            data: json!({"delta": "b", "service_sequence": 41}),
        },
        CommandEvent {
            event_type: "progress",
            session_id: None,
            data: json!({"state": "safe"}),
        },
    ])
}

fn capture(result: &CommandResult) -> Vec<Value> {
    let mut stdout = Vec::new();
    let mut stderr = Vec::new();
    let mut sink = OutputSink::new(
        &mut stdout,
        &mut stderr,
        OutputMode::Jsonl,
        ColorMode::Always,
        true,
    );
    sink.write_result(result).expect("jsonl sink");
    assert!(stderr.is_empty());
    assert!(!stdout.contains(&0x1b));
    String::from_utf8(stdout)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).expect("independent JSON line"))
        .collect()
}

#[test]
fn jsonl_events_are_monotonic_and_end_in_success_terminal() {
    let lines = capture(&Ok(outcome(CompletionKind::Success)));
    assert_eq!(lines.len(), 4);
    assert_eq!(
        lines
            .iter()
            .map(|line| line["sequence"].as_u64().unwrap())
            .collect::<Vec<_>>(),
        vec![0, 1, 2, 3]
    );
    assert_eq!(lines[0]["type"], "assistant.delta");
    assert_eq!(lines[0]["data"]["service_sequence"], 40);
    assert_eq!(lines[2]["session_id"], Value::Null);
    assert_eq!(lines[3]["type"], "command.completed");
    assert_eq!(lines[3]["schema_version"], 1);
}

#[test]
fn jsonl_failure_has_one_failed_terminal() {
    let lines = capture(&Err(CliError::usage("BAD_INPUT", "bad input")));
    assert_eq!(lines.len(), 1);
    assert_eq!(lines[0]["sequence"], 0);
    assert_eq!(lines[0]["type"], "command.failed");
    assert_eq!(lines[0]["session_id"], Value::Null);
    assert_eq!(lines[0]["error"]["category"], "usage");
}

#[test]
fn duplicate_uses_success_terminal_and_exit_zero() {
    let result = Ok(outcome(CompletionKind::Duplicate));
    let lines = capture(&result);
    assert_eq!(lines.last().unwrap()["type"], "command.completed");

    let mut stdout = Vec::new();
    let mut stderr = Vec::new();
    let mut sink = OutputSink::new(
        &mut stdout,
        &mut stderr,
        OutputMode::Jsonl,
        ColorMode::Never,
        false,
    );
    assert_eq!(sink.write_result(&result).unwrap(), 0);
}
