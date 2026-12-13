use std::env;
use std::fs::File;
use std::io::{self, Write};
use std::process;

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

fn main() {
    let raw_args: Vec<String> = env::args().skip(1).collect();
    let mut has_json = false;
    let mut exit_code: i32 = 0;
    let mut status_override: Option<String> = None;
    let mut string_next = false;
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
