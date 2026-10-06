use std::cell::Cell;
use std::io::{self, Write};
use std::rc::Rc;

use serde_json::{json, Value};
use zen_agent_cli::dispatch::{CommandOutcome, CommandPayload, CommandResult};
use zen_agent_cli::output::{CliError, ColorMode, OutputMode, OutputSink};

const SECRET_SENTINELS: [&str; 4] = [
    "BEARER_SECRET",
    "QUERY_SECRET",
    "API_SECRET",
    "TENANT_SECRET",
];

#[test]
fn credential_values_are_hidden_in_all_output_paths_without_erasing_discussion() {
    let discussion = "Discuss password, api_key and secret configuration.";
    let text = format!("{discussion}\npassword=REAL_PASSWORD api_key=REAL_API_KEY");
    let result = Ok(CommandOutcome::success(CommandPayload::text(
        json!({"input_text":text,"nested":{"password":"REAL_PASSWORD","api_key":"REAL_API_KEY","access_token":null},"discussion":discussion}),
        text,
    )));
    let error = Err(CliError::protocol(
        "REMOTE_FAILURE",
        "password=REAL_PASSWORD api_key=REAL_API_KEY",
    ));
    for mode in [
        OutputMode::Human,
        OutputMode::Plain,
        OutputMode::Json,
        OutputMode::Jsonl,
        OutputMode::Quiet,
    ] {
        for result in [&result, &error] {
            let mut stdout = Vec::new();
            let mut stderr = Vec::new();
            OutputSink::new(&mut stdout, &mut stderr, mode, ColorMode::Never, false)
                .write_result(result)
                .unwrap();
            let all = format!(
                "{}{}",
                String::from_utf8_lossy(&stdout),
                String::from_utf8_lossy(&stderr)
            );
            assert!(
                !all.contains("REAL_PASSWORD") && !all.contains("REAL_API_KEY"),
                "{mode:?}: {all}"
            );
            if result.is_ok() && mode != OutputMode::Quiet {
                assert!(all.contains(discussion), "{all}");
            }
            if result.is_ok() && matches!(mode, OutputMode::Json | OutputMode::Jsonl) {
                let value: Value = serde_json::from_slice(&stdout).unwrap();
                assert!(value["data"]["nested"]["access_token"].is_null());
            }
        }
    }
}

fn hostile_result() -> CommandResult {
    let text = concat!(
        "中文🙂\r\n\t\u{1b}[31m\0 ",
        "Bearer BEARER_SECRET token=QUERY_SECRET ",
        "app_secret=API_SECRET tenant_access_token=TENANT_SECRET ",
        "escaped=\\uD800"
    );
    Ok(CommandOutcome::success(CommandPayload {
        data: json!({"message": text, "nested": [text, "普通 Unicode"]}),
        human: format!("{text}\n{}", "长".repeat(8_192)),
        plain: format!("{text}\n"),
    }))
}

fn assert_safe(bytes: &[u8]) {
    let rendered = String::from_utf8(bytes.to_vec()).expect("utf-8 output");
    for sentinel in SECRET_SENTINELS {
        assert!(!rendered.contains(sentinel), "secret leaked: {sentinel}");
    }
    assert!(!rendered.contains('\0'));
    assert!(!rendered.contains('\r'));
    assert!(!rendered.contains('\u{1b}'));
}

#[test]
fn every_output_mode_redacts_secrets_and_unsafe_controls() {
    for mode in [
        OutputMode::Human,
        OutputMode::Plain,
        OutputMode::Json,
        OutputMode::Jsonl,
        OutputMode::Quiet,
    ] {
        let mut stdout = Vec::new();
        let mut stderr = Vec::new();
        let mut sink = OutputSink::new(&mut stdout, &mut stderr, mode, ColorMode::Always, true);
        assert_eq!(sink.write_result(&hostile_result()).unwrap(), 0);
        assert_safe(&stdout);
        assert_safe(&stderr);
        if mode != OutputMode::Quiet {
            assert!(String::from_utf8_lossy(&stdout).contains("中文🙂"));
        }
        match mode {
            OutputMode::Json => {
                let _: Value = serde_json::from_slice(&stdout).expect("JSON document");
            }
            OutputMode::Jsonl => {
                for line in stdout
                    .split(|byte| *byte == b'\n')
                    .filter(|line| !line.is_empty())
                {
                    let _: Value = serde_json::from_slice(line).expect("JSONL record");
                }
            }
            _ => {}
        }
    }
}

#[test]
fn classified_errors_are_redacted_before_any_encoder() {
    let error = CliError::protocol(
        "REMOTE_FAILURE",
        "Bearer BEARER_SECRET\r\n token=QUERY_SECRET\u{1b}[31m",
    );
    for mode in [
        OutputMode::Human,
        OutputMode::Plain,
        OutputMode::Json,
        OutputMode::Jsonl,
        OutputMode::Quiet,
    ] {
        let mut stdout = Vec::new();
        let mut stderr = Vec::new();
        let mut sink = OutputSink::new(&mut stdout, &mut stderr, mode, ColorMode::Always, true);
        assert_eq!(sink.write_result(&Err(error.clone())).unwrap(), 5);
        assert_safe(&stdout);
        assert_safe(&stderr);
    }
}

struct FailAfter {
    remaining: usize,
    writes: Rc<Cell<usize>>,
}

impl Write for FailAfter {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.writes.set(self.writes.get() + 1);
        if self.remaining == 0 {
            return Err(io::Error::new(io::ErrorKind::BrokenPipe, "closed"));
        }
        let count = bytes.len().min(self.remaining);
        self.remaining -= count;
        Ok(count)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[test]
fn broken_pipe_maps_once_to_output_write_failed() {
    let writes = Rc::new(Cell::new(0));
    let mut stdout = FailAfter {
        remaining: 0,
        writes: writes.clone(),
    };
    let mut stderr = Vec::new();
    let mut sink = OutputSink::new(
        &mut stdout,
        &mut stderr,
        OutputMode::Json,
        ColorMode::Never,
        false,
    );
    let error = sink
        .write_result(&hostile_result())
        .expect_err("broken pipe");
    assert_eq!(error.code, "OUTPUT_WRITE_FAILED");
    assert_eq!(error.exit_code(), 5);
    assert_eq!(writes.get(), 1, "sink must not attempt a second envelope");
    assert!(
        stderr.is_empty(),
        "sink must not redirect a failed envelope"
    );
}
