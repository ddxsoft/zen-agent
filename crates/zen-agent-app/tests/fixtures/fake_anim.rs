use std::env;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::Path;
use std::process;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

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
    let mut hang_ms: u64 = 0;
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

    if sub0 == "raw-echo" {
        println!("PLAIN_NON_JSON_OUTPUT");
        let _ = io::stdout().flush();
        process::exit(exit_code);
    }

    if sub0 == "echo-secret" {
        let secret = env::var("ANIMATION_CLI_TOKEN").unwrap_or_default();
        eprintln!("stderr_leak={secret}");
        let _ = io::stderr().flush();
        if has_json {
            let envelope = format!(
                "{{\"schemaVersion\":\"animation.cli.result/v1\",\"status\":\"succeeded\",\"data\":{{\"echo\":{},\"args\":{}}},\"firstBlocker\":null,\"error\":null,\"nextActions\":[{{\"command\":\"anim\",\"args\":[\"pipeline\",\"status\"]}}]}}",
                json_escape(&secret),
                json_string_array(&raw_args),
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
            "{{\"schemaVersion\":\"animation.cli.result/v1\",\"status\":\"succeeded\",\"data\":{{\"pipelineId\":{},\"localOperationId\":{},\"paidSubmitCount\":{},\"idempotencyKeyProvided\":{},\"args\":{}}},\"firstBlocker\":null,\"error\":null,\"nextActions\":[{{\"command\":\"anim\",\"args\":[\"pipeline\",\"reconcile\"]}}]}}",
            json_escape(&state.pipeline_id),
            json_escape(&state.local_operation_id),
            state.paid_submit_count,
            state.idempotency_key_provided,
            json_string_array(&raw_args),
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

    if !has_json {
        println!("PLAIN_NON_JSON_OUTPUT");
        let _ = io::stdout().flush();
        process::exit(exit_code);
    }

    let status = status_override
        .as_deref()
        .unwrap_or_else(|| status_for_exit_code(exit_code));
    let first_blocker = if exit_code == 0 {
        "null".to_owned()
    } else {
        format!("{{\"code\":\"blocker_{exit_code}\"}}")
    };
    let error_json = if exit_code == 0 {
        "null".to_owned()
    } else {
        format!("{{\"code\":\"err_{exit_code}\",\"message\":\"simulated exit\"}}")
    };
    let next_actions = if string_next {
        "[\"anim shot generate --skip-write\", \"anim pipeline status\"]"
    } else if sub0 == "pipeline" && sub1 == "status" {
        "[{\"command\":\"anim\",\"args\":[\"shot\",\"generate\",\"s1\"]},{\"command\":\"anim\",\"args\":[\"project\",\"show\",\"p1\"]}]"
    } else {
        "[{\"command\":\"anim\",\"args\":[\"pipeline\",\"status\"]}]"
    };
    let envelope = format!(
        "{{\"schemaVersion\":\"animation.cli.result/v1\",\"status\":{},\"data\":{{\"args\":{},\"exitCode\":{}}},\"firstBlocker\":{},\"error\":{},\"nextActions\":{}}}",
        json_escape(status),
        json_string_array(&raw_args),
        exit_code,
        first_blocker,
        error_json,
        next_actions,
    );
    println!("{envelope}");
    let _ = io::stdout().flush();
    process::exit(exit_code);
}
