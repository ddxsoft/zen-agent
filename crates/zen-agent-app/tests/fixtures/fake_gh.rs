//! Zero-dependency fake `gh` CLI used by the v0.30.2 second-CLI
//! (`FixedProgram` zero-Rust-code generalization) end-to-end suite.
//!
//! The fixture speaks the **`raw` envelope contract** described by
//! `docs/superpowers/specs/2026-12-13-v0.30.2-managed-cli-async-platform-design.md`
//! §5: stdout is plain text (list/table/URL style), progress and errors go to
//! stderr, and the process exit code carries the failure class:
//!
//! | exit | meaning (see `[programs.gh.exit_codes]`) |
//! |------|-------------------------------------------|
//! | `0`  | `succeeded`                                |
//! | `1`  | `failed` (`--fail` or `FAKE_GH_FAIL`)      |
//! | `2`  | `invalid` (bad/unknown flag or subcommand) |
//! | `4`  | `auth_denied` (`GH_TOKEN` missing/empty)   |
//!
//! It is a single file with no external crate dependencies, so a test can
//! compile it directly with `rustc --edition 2021 -O` on Windows and Unix.
//!
//! # Argument placement
//!
//! The kernel subcommand matcher (`match_subcommand_for_program`) scans
//! leading tokens as `--flag [value]` pairs, so the subcommand must be the
//! first non-flag token and fixture switches belong *after* it:
//!
//! ```text
//! fake_gh issue list --hang-ms 8000      # good: matched as "issue list"
//! fake_gh --hang-ms 8000 issue list      # bad: "issue" + "list" look ambiguous
//! ```
//!
//! # Accepted switches
//!
//! * `--emit-bytes <N>`: append exactly `N` bytes of deterministic,
//!   greppable `gh-bulk-line-<n>` text to stdout (large-output offload tests).
//! * `--hang-ms <N>`: sleep `N` ms before emitting output (async/cancel tests);
//!   emits `progress:` heartbeat lines on stderr.
//! * `--fail`: force exit `1` after a simulated failure.
//! * `--invalid`: force exit `2` (invalid-argument mapping).
//! * `--unknown-flag-sentinel`: accepted no-op reserved for `denied_flags`
//!   probes. `--hostname` / `-H` are deliberately *not* implemented: a kernel
//!   bypass of `denied_flags` therefore surfaces as exit `2`, and the fixture
//!   never contacts a network.
//! * `--json`: accepted pure no-op (the `raw` contract never emits JSON).
//! * `--title <t>`, `--body <b>`: `issue create` text (echoed to stderr only).
//! * `--limit <n>`, `--state <s>`, `--repo <owner/name>`: accepted no-ops so
//!   realistic read argv stays runnable.
//!
//! `GH_TOKEN` is read as an in-process secret: a missing or empty value exits
//! `4` and prints `error: authentication required` on stdout. The token value
//! is never written to stdout or stderr ([REDACTED] / length only).

use std::env;
use std::fs;
use std::io::{self, Write};
use std::path::Path;
use std::process;
use std::thread;
use std::time::Duration;

/// Fixed large-output line marker (`gh-bulk-line-000001 ...`).
const BULK_MARKER: &str = "gh-bulk-line";
/// `raw`-mode auth failure line required by the v0.30.2 E2E suite.
const AUTH_REQUIRED_LINE: &str = "error: authentication required";
/// Payload chunk repeated inside each bulk line.
const BULK_PAYLOAD: &str = "payload=0123456789abcdef0123456789abcdef";

#[derive(Debug, Default)]
struct Options {
    positional: Vec<String>,
    emit_bytes: u64,
    hang_ms: u64,
    fail: bool,
    invalid: bool,
    trace_probe: bool,
    link_check: bool,
    title: Option<String>,
    body: Option<String>,
}

fn parse_args(raw: &[String]) -> Result<Options, String> {
    let mut opts = Options::default();
    let mut idx = 0usize;
    while idx < raw.len() {
        let arg = raw[idx].as_str();
        if let Some(val) = arg.strip_prefix("--emit-bytes=") {
            opts.emit_bytes = parse_u64("--emit-bytes", val)?;
            idx += 1;
        } else if arg == "--emit-bytes" {
            let val = raw
                .get(idx + 1)
                .ok_or_else(|| "--emit-bytes requires a value".to_owned())?;
            opts.emit_bytes = parse_u64("--emit-bytes", val)?;
            idx += 2;
        } else if let Some(val) = arg.strip_prefix("--hang-ms=") {
            opts.hang_ms = parse_u64("--hang-ms", val)?;
            idx += 1;
        } else if arg == "--hang-ms" {
            let val = raw
                .get(idx + 1)
                .ok_or_else(|| "--hang-ms requires a value".to_owned())?;
            opts.hang_ms = parse_u64("--hang-ms", val)?;
            idx += 2;
        } else if arg == "--fail" {
            opts.fail = true;
            idx += 1;
        } else if arg == "--invalid" {
            opts.invalid = true;
            idx += 1;
        } else if arg == "--unknown-flag-sentinel" || arg == "--json" {
            // Accepted no-ops: see the module docs.
            idx += 1;
        } else if arg == "--trace-probe" {
            opts.trace_probe = true;
            idx += 1;
        } else if arg == "--link-check" {
            opts.link_check = true;
            idx += 1;
        } else if let Some(val) = arg.strip_prefix("--title=") {
            opts.title = Some(val.to_owned());
            idx += 1;
        } else if arg == "--title" {
            let val = raw
                .get(idx + 1)
                .ok_or_else(|| "--title requires a value".to_owned())?;
            opts.title = Some(val.clone());
            idx += 2;
        } else if let Some(val) = arg.strip_prefix("--body=") {
            opts.body = Some(val.to_owned());
            idx += 1;
        } else if arg == "--body" {
            let val = raw
                .get(idx + 1)
                .ok_or_else(|| "--body requires a value".to_owned())?;
            opts.body = Some(val.clone());
            idx += 2;
        } else if let Some(val) = arg.strip_prefix("--limit=") {
            parse_u64("--limit", val)?;
            idx += 1;
        } else if arg == "--limit" || arg == "--state" || arg == "--repo" {
            if raw.get(idx + 1).is_none() {
                return Err(format!("{arg} requires a value"));
            }
            idx += 2;
        } else if arg.starts_with('-') && arg != "-" {
            // `--hostname` / `-H` intentionally land here: the kernel must deny
            // them via `denied_flags` before the fixture is ever spawned.
            return Err(format!("unknown flag: {arg}"));
        } else {
            opts.positional.push(arg.to_owned());
            idx += 1;
        }
    }
    Ok(opts)
}

fn parse_u64(flag: &str, raw: &str) -> Result<u64, String> {
    raw.parse::<u64>()
        .map_err(|_| format!("{flag} expects a non-negative integer, got {raw:?}"))
}

fn env_truthy(name: &str) -> bool {
    env::var(name)
        .map(|value| {
            let value = value.trim();
            value == "1"
                || value.eq_ignore_ascii_case("true")
                || value.eq_ignore_ascii_case("yes")
        })
        .unwrap_or(false)
}

fn write_stdout(text: &str) {
    let stdout = io::stdout();
    let mut lock = stdout.lock();
    // A closed consumer (broken pipe) is a normal early exit for a CLI
    // fixture: never panic on a failed write.
    let _ = lock.write_all(text.as_bytes());
    let _ = lock.flush();
}

fn write_stderr(text: &str) {
    let stderr = io::stderr();
    let mut lock = stderr.lock();
    let _ = lock.write_all(text.as_bytes());
    let _ = lock.flush();
}

/// Appends exactly `total` bytes of deterministic `gh-bulk-line-<n>` text.
fn write_bulk(total: u64) {
    if total == 0 {
        return;
    }
    let stdout = io::stdout();
    let mut lock = stdout.lock();
    let mut written = 0u64;
    let mut idx = 0u64;
    while written < total {
        let line = format!("{BULK_MARKER}-{idx:06} {BULK_PAYLOAD}\n");
        let bytes = line.as_bytes();
        let remaining = total - written;
        if (bytes.len() as u64) <= remaining {
            if lock.write_all(bytes).is_err() {
                return;
            }
            written += bytes.len() as u64;
        } else {
            // Tail: keep the exact byte budget and terminate the last line.
            if remaining > 1 && lock.write_all(&bytes[..(remaining - 1) as usize]).is_err() {
                return;
            }
            if lock.write_all(b"\n").is_err() {
                return;
            }
            written = total;
        }
        idx += 1;
    }
    let _ = lock.flush();
}

fn require_number(subcommand: &str, positional: &[String]) -> Result<u64, String> {
    let raw = positional
        .get(2)
        .ok_or_else(|| format!("{subcommand} requires a number, e.g. `{subcommand} 101`"))?;
    raw.parse::<u64>()
        .map_err(|_| format!("{subcommand} expects a numeric argument, got {raw:?}"))
}

fn render(subcommand: &str, positional: &[String]) -> Result<String, String> {
    match subcommand {
        "issue list" => Ok(
            "Showing 3 of 3 open issues in fake-org/fake-repo\n\
             \n\
             #101\tOPEN\tCrash on startup\tbug, p1\n\
             #102\tOPEN\tAdd offline mode\tenhancement\n\
             #103\tOPEN\tDocs typo\tdocs\n"
                .to_owned(),
        ),
        "issue view" => {
            let number = require_number("issue view", positional)?;
            Ok(format!(
                "title:\tCrash on startup (#{number})\n\
                 state:\tOPEN\n\
                 author:\toctocat\n\
                 labels:\tbug, p1\n\
                 --\n\
                 Steps to reproduce:\n\
                 1. run fake gh\n\
                 2. observe the crash\n"
            ))
        }
        "issue create" => Ok("https://github.com/fake-org/fake-repo/issues/104\n".to_owned()),
        "pr list" => Ok(
            "Showing 2 of 2 open pull requests in fake-org/fake-repo\n\
             \n\
             #7\tOPEN\tFix startup crash\tfix/startup\n\
             #8\tOPEN\tAdd offline mode\tfeat/offline\n"
                .to_owned(),
        ),
        "pr view" => {
            let number = require_number("pr view", positional)?;
            Ok(format!(
                "title:\tFix startup crash (#{number})\n\
                 state:\tOPEN\n\
                 author:\toctocat\n\
                 base:\tmain\n\
                 head:\tfix/startup\n\
                 --\n\
                 Fixes #101\n"
            ))
        }
        "pr checks" => {
            let number = require_number("pr checks", positional)?;
            Ok(format!(
                "Some checks were not successful\n\
                 0 failing, 1 successful, 0 skipped, and 1 pending check\n\
                 \n\
                 X  build\tfail\t1m2s\thttps://example.invalid/checks/{number}-1\n\
                 OK lint\tpass\t13s\thttps://example.invalid/checks/{number}-2\n\
                 *  e2e\tpending\t0\thttps://example.invalid/checks/{number}-3\n"
            ))
        }
        other => Err(format!("unknown subcommand: {other}")),
    }
}

fn main() {
    let raw: Vec<String> = env::args().skip(1).collect();
    let opts = match parse_args(&raw) {
        Ok(opts) => opts,
        Err(message) => {
            write_stderr(&format!("error: {message}\n"));
            write_stderr(
                "usage: fake_gh <issue list|issue view|issue create|pr list|pr view|pr checks> [flags]\n",
            );
            process::exit(2);
        }
    };

    let sub0 = opts.positional.first().map(String::as_str).unwrap_or_default();
    let sub1 = opts.positional.get(1).map(String::as_str).unwrap_or_default();
    let subcommand = match (sub0, sub1) {
        ("issue", "list") => "issue list",
        ("issue", "view") => "issue view",
        ("issue", "create") => "issue create",
        ("pr", "list") => "pr list",
        ("pr", "view") => "pr view",
        ("pr", "checks") => "pr checks",
        _ => {
            write_stderr(&format!(
                "error: unknown subcommand `{} {}`\n",
                sub0, sub1
            ));
            write_stderr(
                "usage: fake_gh <issue list|issue view|issue create|pr list|pr view|pr checks> [flags]\n",
            );
            process::exit(2);
        }
    };

    // Validate the subcommand shape before touching auth so exit `2` stays
    // deterministic for argv-mapping tests.
    let body = match render(subcommand, &opts.positional) {
        Ok(body) => body,
        Err(message) => {
            write_stderr(&format!("error: {message}\n"));
            process::exit(2);
        }
    };

    if opts.invalid {
        write_stderr("error: invalid arguments (simulated via --invalid)\n");
        process::exit(2);
    }

    if opts.fail || env_truthy("FAKE_GH_FAIL") {
        write_stderr("error: simulated gh failure (exit code 1)\n");
        process::exit(1);
    }

    // `GH_TOKEN` is the only credential this fixture understands. It is never
    // echoed: only a redaction marker and its length reach stderr.
    let token = env::var("GH_TOKEN").unwrap_or_default();
    if token.trim().is_empty() {
        write_stdout(&format!("{AUTH_REQUIRED_LINE}\n"));
        write_stderr("error: GH_TOKEN is missing or empty; run `gh auth login` in the real CLI\n");
        process::exit(4);
    }
    write_stderr(&format!(
        "auth: GH_TOKEN accepted ([REDACTED], len={})\n",
        token.len()
    ));

    if opts.hang_ms > 0 {
        write_stderr(&format!("progress: sleeping {}ms before output\n", opts.hang_ms));
        let mut remaining = opts.hang_ms;
        while remaining > 0 {
            let step = remaining.min(1_000);
            thread::sleep(Duration::from_millis(step));
            remaining -= step;
            if remaining > 0 {
                write_stderr(&format!("progress: {remaining}ms remaining\n"));
            }
        }
    }

    if subcommand == "issue create" {
        if let Some(title) = opts.title.as_deref() {
            write_stderr(&format!("created issue #104 title={title}\n"));
        }
        if let Some(body) = opts.body.as_deref() {
            write_stderr(&format!("created issue #104 body_bytes={}\n", body.len()));
        }
    }

    let probe = if opts.trace_probe || opts.link_check {
        let mut lines = String::new();
        if opts.trace_probe {
            lines.push_str(&format!(
                "trace_probe intent_id={} action_id={} run_id={} selector={}\n",
                env::var("ZEN_INTENT_ID").unwrap_or_default(),
                env::var("ZEN_ACTION_ID").unwrap_or_default(),
                env::var("ZEN_RUN_ID").unwrap_or_default(),
                env::var("GH_ACTION_RUN_ID").unwrap_or_default(),
            ));
        }
        if opts.link_check {
            let selector = env::var("GH_ACTION_RUN_ID").unwrap_or_default();
            let config_dir = env::var("GH_CONFIG_DIR").unwrap_or_default();
            let path = Path::new(&config_dir)
                .join("action-links")
                .join(format!("{selector}.json"));
            match fs::read_to_string(&path) {
                Ok(raw) => lines.push_str(&format!(
                    "link_check=ok selector_len={} raw={}\n",
                    selector.len(),
                    raw.replace('\n', " ")
                )),
                Err(_) => lines.push_str("link_check=missing\n"),
            }
        }
        lines
    } else {
        String::new()
    };

    write_stdout(&format!("{body}{probe}"));
    write_bulk(opts.emit_bytes);
    process::exit(0);
}
