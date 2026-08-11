use serde_json::{json, Value};
use zen_agent_cli::dispatch::{CommandOutcome, CommandPayload, CommandResult};
use zen_agent_cli::output::{CliError, ColorMode, OutputMode, OutputSink};

fn success() -> CommandResult {
    Ok(CommandOutcome::success(CommandPayload {
        data: json!({"message": "hello"}),
        human: "hello human\n".to_owned(),
        plain: "hello plain\n".to_owned(),
    }))
}

fn capture(result: &CommandResult, mode: OutputMode, color: ColorMode) -> (u8, Vec<u8>, Vec<u8>) {
    let mut stdout = Vec::new();
    let mut stderr = Vec::new();
    let mut sink = OutputSink::new(&mut stdout, &mut stderr, mode, color, true);
    let exit = sink.write_result(result).expect("write result");
    (exit, stdout, stderr)
}

#[test]
fn human_and_plain_match_frozen_fixtures() {
    let (exit, stdout, stderr) = capture(&success(), OutputMode::Human, ColorMode::Auto);
    assert_eq!(exit, 0);
    assert_eq!(
        stdout,
        include_bytes!("fixtures/cli_v0_18_3/output/human_success.stdout")
    );
    assert!(stderr.is_empty());

    let (exit, stdout, stderr) = capture(&success(), OutputMode::Plain, ColorMode::Always);
    assert_eq!(exit, 0);
    assert_eq!(
        stdout,
        include_bytes!("fixtures/cli_v0_18_3/output/plain_success.stdout")
    );
    assert!(!stdout.contains(&0x1b));
    assert!(stderr.is_empty());
}

#[test]
fn json_success_and_failure_are_single_versioned_documents() {
    let (exit, stdout, stderr) = capture(&success(), OutputMode::Json, ColorMode::Always);
    assert_eq!(exit, 0);
    assert_eq!(
        stdout,
        include_bytes!("fixtures/cli_v0_18_3/output/json_success.stdout")
    );
    assert!(!stdout.contains(&0x1b));
    assert!(stderr.is_empty());
    let value: Value = serde_json::from_slice(&stdout).expect("success json");
    assert_eq!(value["schema_version"], 1);
    assert_eq!(value["ok"], true);
    assert!(value.get("data").is_some());
    assert!(value.get("error").is_none());

    let failure = Err(CliError::usage("BAD_INPUT", "bad input"));
    let (exit, stdout, stderr) = capture(&failure, OutputMode::Json, ColorMode::Always);
    assert_eq!(exit, 2);
    assert_eq!(
        stdout,
        include_bytes!("fixtures/cli_v0_18_3/output/json_failure.stdout")
    );
    assert!(stderr.is_empty());
    let value: Value = serde_json::from_slice(&stdout).expect("failure json");
    assert_eq!(value["ok"], false);
    assert!(value.get("data").is_none());
    assert!(value.get("error").is_some());
}

#[test]
fn quiet_success_is_empty_and_quiet_error_uses_stderr() {
    let (exit, stdout, stderr) = capture(&success(), OutputMode::Quiet, ColorMode::Always);
    assert_eq!(exit, 0);
    assert!(stdout.is_empty());
    assert!(stderr.is_empty());

    let failure = Err(CliError::usage("BAD_INPUT", "bad input"));
    let (exit, stdout, stderr) = capture(&failure, OutputMode::Quiet, ColorMode::Always);
    assert_eq!(exit, 2);
    assert!(stdout.is_empty());
    assert_eq!(
        String::from_utf8(stderr).unwrap(),
        "usage[BAD_INPUT]: bad input\n"
    );
}

#[test]
fn human_and_plain_errors_never_pollute_stdout() {
    let failure = Err(CliError::usage("BAD_INPUT", "bad input"));
    for mode in [OutputMode::Human, OutputMode::Plain] {
        let (exit, stdout, stderr) = capture(&failure, mode, ColorMode::Always);
        assert_eq!(exit, 2);
        assert!(stdout.is_empty());
        assert_eq!(
            String::from_utf8(stderr).unwrap(),
            "usage[BAD_INPUT]: bad input\n"
        );
    }
}
