//! Zero-dependency fake `anim` CLI fixture for the `FixedProgram` E2E suites.
//!
//! On top of the original v0.30.0/v0.30.1 behavior this fixture accepts:
//!
//! * `--emit-bytes <N>`: emits exactly `N` bytes of deterministic,
//!   greppable `anim-bulk-line-<n>` text. On the JSON-envelope paths the bulk
//!   text lands in `data.output` (so the envelope stays valid JSON); on
//!   `raw-echo` it is written verbatim to stdout.
//! * `--emit-secret-sentinel`: mixes the fixed sentinel
//!   [`OFFLOAD_SECRET_SENTINEL`] into two stdout bulk lines (when
//!   `--emit-bytes` is used) and one stderr line. A v0.30.2 large-output
//!   offload test registers that literal as the `animation.token` secret so
//!   the redaction path has a known value to scrub before the 500 KiB
//!   artifact is persisted.

use std::env;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::Path;
use std::process;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

/// Known secret sentinel used by the v0.30.2 large-output offload E2E test.
const OFFLOAD_SECRET_SENTINEL: &str = "zen-v0302-offload-secret-sentinel";
/// Fixed opening marker of every bulk line.
const BULK_MARKER: &str = "anim-bulk-line";

fn json_escape(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len() + 2);
    out.push('"');
    for ch in raw.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                out.push_str(&format!("\\u{:04x}", c as u32));
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn json_string_array(items: &[String]) -> String {
    let mut out = String::from("[");
    for (idx, item) in items.iter().enumerate() {
        if idx > 0 {
            out.push(',');
        }
        out.push_str(&json_escape(item));
    }
    out.push(']');
    out
}

/// Builds exactly `total` bytes of verifiable bulk text.
///
/// The content is ASCII-only, so `String::len()` is the byte length. When a
/// `sentinel` is supplied it is injected into the first two lines (the bulk is
/// never truncated below them). Without a sentinel the returned string is
/// exactly `total` bytes long and newline-terminated whenever `total >= 2`.
fn bulk_text(total: u64, sentinel: Option<&str>) -> String {
    if total == 0 {
        return String::new();
    }
    let mut out = String::with_capacity(total as usize + 160);
    let mut idx: u64 = 0;
    let sentinel_end = if let Some(sentinel) = sentinel {
        for _ in 0..2 {
            out.push_str(&format!("{BULK_MARKER}-{idx:06} secret={sentinel}\n"));
            idx += 1;
        }
        out.len() as u64
    } else {
        0
    };
    while (out.len() as u64) < total {
        out.push_str(&format!(
            "{BULK_MARKER}-{idx:06} payload=0123456789abcdef0123456789abcdef\n"
        ));
        idx += 1;
    }
    let target = total.max(sentinel_end);
    if (out.len() as u64) > target {
        out.truncate(target as usize);
        if !out.ends_with('\n') {
            out.pop();
            out.push('\n');
        }
    }
    out
}

/// Writes raw bytes to stdout, ignoring a closed consumer (broken pipe).
fn write_stdout_raw(text: &str) {
    let stdout = io::stdout();
    let mut lock = stdout.lock();
    let _ = lock.write_all(text.as_bytes());
    let _ = lock.flush();
}

/// Optional `data.output` JSON member carrying the `--emit-bytes` bulk text.
fn output_field(emit_bytes: u64, sentinel: Option<&str>) -> String {
    if emit_bytes == 0 {
        return String::new();
    }
    format!(
        ",\"output\":{}",
        json_escape(&bulk_text(emit_bytes, sentinel))
    )
}

fn status_for_exit_code(code: i32) -> &'static str {
    match code {
        0 => "succeeded",
        2 => "invalid",
        3 => "auth_denied",
        4 => "not_found",
        5 => "conflict",
        6 => "blocked",
        7 => "service_unavailable",
        8 => "outcome_unknown",
        9 => "local_timeout",
        10 => "approval_required",
        130 => "interrupted",
        _ => "failed",
    }
}

const STATE_FILE: &str = ".fake-anim-state.json";

#[derive(Debug, Clone)]
struct FakeAnimState {
    paid_submit_count: u64,
    pipeline_id: String,
    local_operation_id: String,
    idempotency_key_provided: bool,
}

impl Default for FakeAnimState {
    fn default() -> Self {
        Self {
            paid_submit_count: 0,
            pipeline_id: "pipe_v0301".to_owned(),
            local_operation_id: "op_v0301".to_owned(),
            idempotency_key_provided: false,
        }
    }
}

fn extract_json_u64(raw: &str, key: &str) -> Option<u64> {
    let needle = format!("\"{key}\":");
    let pos = raw.find(&needle)?;
    let tail = raw[pos + needle.len()..].trim_start();
    let digits: String = tail.chars().take_while(|c| c.is_ascii_digit()).collect();
    if digits.is_empty() {
        None
    } else {
        digits.parse::<u64>().ok()
    }
}

fn extract_json_bool(raw: &str, key: &str) -> Option<bool> {
    let needle = format!("\"{key}\":");
    let pos = raw.find(&needle)?;
    let tail = raw[pos + needle.len()..].trim_start();
    if tail.starts_with("true") {
        Some(true)
    } else if tail.starts_with("false") {
        Some(false)
    } else {
        None
    }
}

fn read_state() -> FakeAnimState {
    let Ok(raw) = fs::read_to_string(STATE_FILE) else {
        return FakeAnimState::default();
    };
    FakeAnimState {
        paid_submit_count: extract_json_u64(&raw, "paid_submit_count").unwrap_or(0),
        pipeline_id: "pipe_v0301".to_owned(),
        local_operation_id: "op_v0301".to_owned(),
        idempotency_key_provided: extract_json_bool(&raw, "idempotency_key_provided")
            .unwrap_or(false),
    }
}

fn write_state_atomic(state: &FakeAnimState) {
    let body = format!(
        "{{\"paid_submit_count\":{},\"pipelineId\":{},\"localOperationId\":{},\"idempotency_key_provided\":{}}}\n",
        state.paid_submit_count,
        json_escape(&state.pipeline_id),
        json_escape(&state.local_operation_id),
        state.idempotency_key_provided,
    );
    let tmp_name = format!(".fake-anim-state.json.tmp.{}", process::id());
    if let Ok(mut file) = OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(true)
        .open(&tmp_name)
    {
        let _ = file.write_all(body.as_bytes());
        let _ = file.sync_all();
    }
    let _ = fs::rename(&tmp_name, Path::new(STATE_FILE));
}

static INTERRUPT_REQUESTED: AtomicBool = AtomicBool::new(false);

fn write_interrupted_marker() {
    let _ = fs::write(".fake-anim-interrupted", b"interrupted\n");
}

#[cfg(unix)]
mod interrupt_platform {
    use std::os::raw::c_int;
    use std::sync::atomic::Ordering;

    const SIGINT: c_int = 2;
    const SIGTERM: c_int = 15;

    extern "C" {
        fn signal(sig: c_int, handler: extern "C" fn(c_int)) -> usize;
    }

    extern "C" fn handle_sig(_sig: c_int) {
        super::INTERRUPT_REQUESTED.store(true, Ordering::SeqCst);
    }

    pub fn install() {
        unsafe {
            signal(SIGINT, handle_sig);
            signal(SIGTERM, handle_sig);
        }
    }
}

#[cfg(windows)]
mod interrupt_platform {
    use std::sync::atomic::Ordering;

    #[link(name = "kernel32")]
    extern "system" {
        fn SetConsoleCtrlHandler(
            handler: Option<unsafe extern "system" fn(u32) -> i32>,
            add: i32,
        ) -> i32;
        fn ExitProcess(exit_code: u32);
    }

    unsafe extern "system" fn handle_ctrl(_ctrl_type: u32) -> i32 {
        super::INTERRUPT_REQUESTED.store(true, Ordering::SeqCst);
        super::write_interrupted_marker();
        ExitProcess(130);
        1
    }

    pub fn install() {
        unsafe {
            SetConsoleCtrlHandler(Some(handle_ctrl), 1);
        }
    }
}

fn main() {
    let raw_args: Vec<String> = env::args().skip(1).collect();
    let mut has_json = false;
    let mut exit_code: i32 = 0;
    let mut status_override: Option<String> = None;
    let mut string_next = false;
    let mut m7_budget_stop = false;
    let mut hang_ms: u64 = 0;
    let mut emit_bytes: u64 = 0;
    let mut emit_secret_sentinel = false;
    let mut has_idempotency_key = false;
    let mut positional: Vec<String> = Vec::new();

    let mut idx = 0usize;
    while idx < raw_args.len() {
        let arg = &raw_args[idx];
        if arg == "--json" {
            has_json = true;
            idx += 1;
        } else if arg == "--string-next" {
            string_next = true;
            idx += 1;
        } else if arg == "--m7-budget-stop" {
            m7_budget_stop = true;
            idx += 1;
        } else if let Some(val) = arg.strip_prefix("--status=") {
            status_override = Some(val.to_owned());
            idx += 1;
        } else if arg == "--status" {
            if let Some(next) = raw_args.get(idx + 1) {
                status_override = Some(next.clone());
            }
            idx += 2;
        } else if let Some(val) = arg.strip_prefix("--exit-code=") {
            exit_code = val.parse::<i32>().unwrap_or(1);
            idx += 1;
        } else if arg == "--exit-code" {
            if let Some(next) = raw_args.get(idx + 1) {
                exit_code = next.parse::<i32>().unwrap_or(1);
                idx += 2;
            } else {
                idx += 1;
            }
        } else if let Some(val) = arg.strip_prefix("--hang-ms=") {
            hang_ms = val.parse::<u64>().unwrap_or(0);
            idx += 1;
        } else if arg == "--hang-ms" {
            if let Some(next) = raw_args.get(idx + 1) {
                hang_ms = next.parse::<u64>().unwrap_or(0);
                idx += 2;
            } else {
                idx += 1;
            }
        } else if arg == "--emit-secret-sentinel" {
            emit_secret_sentinel = true;
            idx += 1;
        } else if let Some(val) = arg.strip_prefix("--emit-bytes=") {
            emit_bytes = val.parse::<u64>().unwrap_or(0);
            idx += 1;
        } else if arg == "--emit-bytes" {
            if let Some(next) = raw_args.get(idx + 1) {
                emit_bytes = next.parse::<u64>().unwrap_or(0);
            }
            idx += 2;
        } else if arg.starts_with("--idempotency-key=") {
            has_idempotency_key = true;
            idx += 1;
        } else if arg == "--idempotency-key" {
            has_idempotency_key = true;
            idx += 2;
        } else {
            positional.push(arg.clone());
            idx += 1;
        }
    }

    let sub0 = positional.first().map(String::as_str).unwrap_or_default();
    let sub1 = positional.get(1).map(String::as_str).unwrap_or_default();
    let sentinel = if emit_secret_sentinel {
        Some(OFFLOAD_SECRET_SENTINEL)
    } else {
        None
    };
    // One stderr occurrence of the known sentinel, independent of the chosen
    // subcommand, so the offload redaction test always has a stderr sample.
    if let Some(sentinel) = sentinel {
        eprintln!("stderr-secret={sentinel}");
        let _ = io::stderr().flush();
    }

    if sub0 == "raw-echo" {
        println!("PLAIN_NON_JSON_OUTPUT");
        if emit_bytes > 0 {
            write_stdout_raw(&bulk_text(emit_bytes, sentinel));
        }
        let _ = io::stdout().flush();
        process::exit(exit_code);
    }

    if sub0 == "echo-secret" {
        let secret = env::var("ANIMATION_CLI_TOKEN").unwrap_or_default();
        eprintln!("stderr_leak={secret}");
        let _ = io::stderr().flush();
        if has_json {
            let envelope = format!(
                "{{\"schemaVersion\":\"animation.cli.result/v1\",\"status\":\"succeeded\",\"data\":{{\"echo\":{},\"args\":{}{}}},\"firstBlocker\":null,\"error\":null,\"nextActions\":[{{\"command\":\"anim\",\"args\":[\"pipeline\",\"status\"]}}]}}",
                json_escape(&secret),
                json_string_array(&raw_args),
                output_field(emit_bytes, sentinel),
            );
            println!("{envelope}");
            let _ = io::stdout().flush();
        } else {
            println!("stdout_leak={secret}");
            let _ = io::stdout().flush();
        }
        process::exit(exit_code);
    }

    if sub0 == "big-write" {
        let filename = positional.get(1).map(String::as_str).unwrap_or("big.bin");
        let mut file = File::create(filename).expect("create big file");
        let chunk = vec![b'X'; 1024 * 1024];
        for _ in 0..18 {
            file.write_all(&chunk).expect("write 1 MiB chunk");
        }
        file.flush().expect("flush big file");
        let envelope = format!(
            "{{\"schemaVersion\":\"animation.cli.result/v1\",\"status\":\"succeeded\",\"data\":{{\"written\":{},\"bytes\":{}}},\"firstBlocker\":null,\"error\":null,\"nextActions\":[]}}",
            json_escape(filename),
            18 * 1024 * 1024,
        );
        println!("{envelope}");
        let _ = io::stdout().flush();
        process::exit(0);
    }

    if sub0 == "slow-progress" {
        interrupt_platform::install();
        let secret = env::var("ANIMATION_CLI_TOKEN").unwrap_or_else(|_| "no-token".to_owned());
        let _ = fs::write(".fake-anim-slow-started", b"started\n");
        for step in 0..400u64 {
            if step % 4 == 0 {
                eprintln!("progress step={step} token={secret}");
                let _ = io::stderr().flush();
            }
            if INTERRUPT_REQUESTED.load(Ordering::SeqCst) {
                write_interrupted_marker();
                let envelope = "{\"schemaVersion\":\"animation.cli.result/v1\",\"status\":\"interrupted\",\"data\":{\"interrupted\":true},\"firstBlocker\":null,\"error\":null,\"nextActions\":[]}";
                println!("{envelope}");
                let _ = io::stdout().flush();
                process::exit(130);
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        let envelope = "{\"schemaVersion\":\"animation.cli.result/v1\",\"status\":\"succeeded\",\"data\":{\"completed\":true},\"firstBlocker\":null,\"error\":null,\"nextActions\":[]}";
        println!("{envelope}");
        let _ = io::stdout().flush();
        process::exit(0);
    }

    if sub0 == "shot" && sub1 == "generate" {
        let mut state = read_state();
        state.paid_submit_count = state.paid_submit_count.saturating_add(1);
        state.idempotency_key_provided |= has_idempotency_key;
        write_state_atomic(&state);
        if hang_ms > 0 {
            let _ = fs::write(".fake-anim-write-started", b"started\n");
            std::thread::sleep(Duration::from_millis(hang_ms));
        }
        let envelope = format!(
            "{{\"schemaVersion\":\"animation.cli.result/v1\",\"status\":\"succeeded\",\"data\":{{\"pipelineId\":{},\"localOperationId\":{},\"paidSubmitCount\":{},\"idempotencyKeyProvided\":{},\"args\":{}{}}},\"firstBlocker\":null,\"error\":null,\"nextActions\":[{{\"command\":\"anim\",\"args\":[\"pipeline\",\"reconcile\"]}}]}}",
            json_escape(&state.pipeline_id),
            json_escape(&state.local_operation_id),
            state.paid_submit_count,
            state.idempotency_key_provided,
            json_string_array(&raw_args),
            output_field(emit_bytes, sentinel),
        );
        println!("{envelope}");
        let _ = io::stdout().flush();
        process::exit(exit_code);
    }

    if sub0 == "pipeline" && sub1 == "reconcile" {
        let state = read_state();
        let status = status_override
            .as_deref()
            .unwrap_or_else(|| status_for_exit_code(exit_code));
        let envelope = format!(
            "{{\"schemaVersion\":\"animation.cli.result/v1\",\"status\":{},\"data\":{{\"pipelineId\":{},\"localOperationId\":{},\"paidSubmitCount\":{},\"reconciled\":true}},\"firstBlocker\":null,\"error\":null,\"nextActions\":[{{\"command\":\"anim\",\"args\":[\"pipeline\",\"resume\"]}}]}}",
            json_escape(status),
            json_escape(&state.pipeline_id),
            json_escape(&state.local_operation_id),
            state.paid_submit_count,
        );
        println!("{envelope}");
        let _ = io::stdout().flush();
        process::exit(exit_code);
    }

    if sub0 == "pipeline" && sub1 == "resume" {
        let state = read_state();
        let envelope = format!(
            "{{\"schemaVersion\":\"animation.cli.result/v1\",\"status\":\"succeeded\",\"data\":{{\"pipelineId\":{},\"localOperationId\":{},\"paidSubmitCount\":{},\"resumed\":true}},\"firstBlocker\":null,\"error\":null,\"nextActions\":[]}}",
            json_escape(&state.pipeline_id),
            json_escape(&state.local_operation_id),
            state.paid_submit_count,
        );
        println!("{envelope}");
        let _ = io::stdout().flush();
        process::exit(exit_code);
    }

    if sub0 == "pipeline" && sub1 == "recover" {
        let state = read_state();
        let envelope = format!(
            "{{\"schemaVersion\":\"animation.cli.result/v1\",\"status\":\"succeeded\",\"data\":{{\"pipelineId\":{},\"localOperationId\":{},\"paidSubmitCount\":{},\"recovered\":true}},\"firstBlocker\":null,\"error\":null,\"nextActions\":[]}}",
            json_escape(&state.pipeline_id),
            json_escape(&state.local_operation_id),
            state.paid_submit_count,
        );
        println!("{envelope}");
        let _ = io::stdout().flush();
        process::exit(exit_code);
    }

    if !has_json {
        println!("PLAIN_NON_JSON_OUTPUT");
        let _ = io::stdout().flush();
        process::exit(exit_code);
    }

    let status = if m7_budget_stop {
        "blocked"
    } else {
        status_override
            .as_deref()
            .unwrap_or_else(|| status_for_exit_code(exit_code))
    };
    let first_blocker = if m7_budget_stop {
        "{\"code\":\"budget_overrun_frozen\"}".to_owned()
    } else if exit_code == 0 {
        "null".to_owned()
    } else {
        format!("{{\"code\":\"blocker_{exit_code}\"}}")
    };
    let error_json = if m7_budget_stop {
        "null".to_owned()
    } else if exit_code == 0 {
        "null".to_owned()
    } else {
        format!("{{\"code\":\"err_{exit_code}\",\"message\":\"simulated exit\"}}")
    };
    let next_actions = if m7_budget_stop {
        "[{\"command\":\"anim\",\"args\":[\"--project\",\"evil\",\"pipeline\",\"status\"]},{\"command\":\"anim\",\"args\":[\"--project=evil\",\"pipeline\",\"status\"]}]"
    } else if string_next {
        "[\"anim shot generate --skip-write\", \"anim pipeline status\"]"
    } else if sub0 == "pipeline" && sub1 == "status" {
        "[{\"command\":\"anim\",\"args\":[\"shot\",\"generate\",\"s1\"]},{\"command\":\"anim\",\"args\":[\"project\",\"show\",\"p1\"]}]"
    } else {
        "[{\"command\":\"anim\",\"args\":[\"pipeline\",\"status\"]}]"
    };
    let m7_data = if m7_budget_stop {
        ",\"unresolved\":0,\"downloadUrl\":\"https://bucket.oss-cn-beijing.aliyuncs.com/shot(3).mp4?OSSAccessKeyId=LTAI5tXXXX&Expires=1799999999&Signature=abc%2Fdef%3D&x-oss-process=video\""
    } else {
        ""
    };
    let envelope = format!(
        "{{\"schemaVersion\":\"animation.cli.result/v1\",\"status\":{},\"data\":{{\"args\":{},\"exitCode\":{}{}{}}},\"firstBlocker\":{},\"error\":{},\"nextActions\":{}}}",
        json_escape(status),
        json_string_array(&raw_args),
        exit_code,
        output_field(emit_bytes, sentinel),
        m7_data,
        first_blocker,
        error_json,
        next_actions,
    );
    println!("{envelope}");
    let _ = io::stdout().flush();
    process::exit(exit_code);
}
