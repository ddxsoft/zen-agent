use std::io::Write;
use std::process::{Command, Stdio};

fn invalid_stdin(mode: &str) -> std::process::Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_zen"))
        .args(["--output", mode, "ask"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("start zen");
    child
        .stdin
        .take()
        .expect("stdin")
        .write_all(&[0xff])
        .expect("write invalid input");
    child.wait_with_output().expect("wait for zen")
}

#[test]
fn input_capture_failure_preserves_json_output_mode() {
    let result = invalid_stdin("json");
    assert_eq!(result.status.code(), Some(2));
    let value: serde_json::Value = serde_json::from_slice(&result.stdout)
        .expect("input failure must be a JSON envelope on stdout");
    assert_eq!(value["schema_version"], 1);
    assert_eq!(value["ok"], false);
    assert_eq!(value["error"]["code"], "STDIN_NOT_UTF8");
    assert!(result.stderr.is_empty());
}

#[test]
fn input_capture_failure_preserves_jsonl_output_mode() {
    let result = invalid_stdin("jsonl");
    assert_eq!(result.status.code(), Some(2));
    let text = String::from_utf8(result.stdout).expect("utf8 output");
    assert_eq!(text.lines().count(), 1);
    let value: serde_json::Value = serde_json::from_str(text.trim()).expect("JSONL error");
    assert_eq!(value["type"], "command.failed");
    assert_eq!(value["sequence"], 0);
    assert_eq!(value["error"]["code"], "STDIN_NOT_UTF8");
    assert!(result.stderr.is_empty());
}
