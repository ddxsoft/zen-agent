mod support;

use std::cell::Cell;
use std::io::{self, Write};
use std::rc::Rc;

use zen_agent_cli::compatibility::DeprecationNotice;
use zen_agent_cli::output::{ColorMode, OutputMode, OutputSink};

const ENDPOINT_QUERY_SECRET: &str = "ENDPOINT_QUERY_SECRET";

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn legacy_warning_is_once_on_stderr_and_json_stdout_stays_parseable() -> anyhow::Result<()> {
    let (endpoint, shutdown, server) = support::spawn_test_server().await?;
    let output = support::command::zen_command(&endpoint)
        .args(["--output", "json", "status"])
        .output()
        .expect("run legacy status");
    let stdout: serde_json::Value =
        serde_json::from_slice(&output.stdout).expect("stdout is one JSON document");
    assert_eq!(stdout["schema_version"], 1);
    let stderr = String::from_utf8(output.stderr).expect("stderr utf8");
    assert_eq!(stderr.matches("ZEN0183_DEPRECATED_COMMAND").count(), 1);
    assert!(!stderr.contains(ENDPOINT_QUERY_SECRET));
    assert!(!String::from_utf8_lossy(&output.stdout).contains("ZEN0183_DEPRECATED_COMMAND"));
    support::shutdown_test_server(shutdown, server).await?;
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn canonical_status_emits_no_deprecation_warning() -> anyhow::Result<()> {
    let (endpoint, shutdown, server) = support::spawn_test_server().await?;
    let output = support::command::zen_command(&endpoint)
        .args(["--output", "jsonl", "ops", "status"])
        .output()
        .expect("run canonical status");
    assert!(!String::from_utf8_lossy(&output.stderr).contains("ZEN0183_DEPRECATED_COMMAND"));
    for line in String::from_utf8_lossy(&output.stdout).lines() {
        serde_json::from_str::<serde_json::Value>(line).expect("each stdout line is JSON");
    }
    support::shutdown_test_server(shutdown, server).await?;
    Ok(())
}

#[test]
fn legacy_warning_survives_structured_config_failure_without_pollution() {
    let endpoint = format!("not a uri?token={ENDPOINT_QUERY_SECRET}");
    for mode in ["json", "jsonl"] {
        let output = support::command::zen_command(&endpoint)
            .args(["--output", mode, "status"])
            .output()
            .expect("run legacy config failure");
        assert_eq!(output.status.code(), Some(3));
        let stderr = String::from_utf8(output.stderr).expect("stderr utf8");
        assert_eq!(stderr.matches("ZEN0183_DEPRECATED_COMMAND").count(), 1);
        assert!(!stderr.contains(ENDPOINT_QUERY_SECRET));
        if mode == "json" {
            serde_json::from_slice::<serde_json::Value>(&output.stdout)
                .expect("JSON error document");
        } else {
            for line in String::from_utf8_lossy(&output.stdout).lines() {
                serde_json::from_str::<serde_json::Value>(line).expect("JSONL error line");
            }
        }
        assert!(!String::from_utf8_lossy(&output.stdout).contains("ZEN0183_DEPRECATED_COMMAND"));
    }
}

struct BrokenWriter {
    writes: Rc<Cell<usize>>,
}

impl Write for BrokenWriter {
    fn write(&mut self, _bytes: &[u8]) -> io::Result<usize> {
        self.writes.set(self.writes.get() + 1);
        Err(io::Error::new(io::ErrorKind::BrokenPipe, "closed"))
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[test]
fn broken_stderr_notice_maps_once_to_output_write_failed() {
    let writes = Rc::new(Cell::new(0));
    let mut stdout = Vec::new();
    let mut stderr = BrokenWriter {
        writes: writes.clone(),
    };
    let mut sink = OutputSink::new(
        &mut stdout,
        &mut stderr,
        OutputMode::Json,
        ColorMode::Never,
        false,
    );
    let error = sink
        .write_notice(DeprecationNotice {
            code: "ZEN0183_DEPRECATED_COMMAND",
            legacy_path: "status",
            canonical_path: "ops status",
            removal: "v0.18.4",
        })
        .expect_err("broken stderr");
    assert_eq!(error.code, "OUTPUT_WRITE_FAILED");
    assert_eq!(error.exit_code(), 5);
    assert_eq!(writes.get(), 1);
    assert!(stdout.is_empty());
}
