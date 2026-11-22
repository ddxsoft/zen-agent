use std::io::Read;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const STACK_OVERFLOW_CODE_I32: i32 = -1073741571; // 0xc00000fd (STATUS_STACK_OVERFLOW)
const PROFILE: &str = if cfg!(debug_assertions) {
    "debug"
} else {
    "release"
};

struct RunOutput {
    code: Option<i32>,
    stdout: String,
    stderr: String,
    overflowed: bool,
}

fn spawn_zen(args: &[&str], probe_path: Option<&str>, probe_bytes: Option<&str>) -> RunOutput {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_zen"));
    cmd.args(args)
        .env_remove("ZEN_STACK_PROBE_PATH")
        .env_remove("ZEN_STACK_PROBE_BYTES")
        .env_remove("RUST_MIN_STACK")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(path) = probe_path {
        cmd.env("ZEN_STACK_PROBE_PATH", path);
    }
    if let Some(bytes) = probe_bytes {
        cmd.env("ZEN_STACK_PROBE_BYTES", bytes);
    }
    let mut child = cmd.spawn().expect("spawn zen binary");
    let mut stdout_pipe = child.stdout.take().expect("stdout pipe");
    let mut stderr_pipe = child.stderr.take().expect("stderr pipe");
    let stdout_thread = std::thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = stdout_pipe.read_to_end(&mut buf);
        String::from_utf8_lossy(&buf).into_owned()
    });
    let stderr_thread = std::thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = stderr_pipe.read_to_end(&mut buf);
        String::from_utf8_lossy(&buf).into_owned()
    });

    let deadline = Instant::now() + Duration::from_secs(20);
    let status = loop {
        if let Some(status) = child.try_wait().expect("poll zen child") {
            break status;
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            panic!("zen subprocess timed out for args={args:?} probe=({probe_path:?},{probe_bytes:?})");
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    let stdout = stdout_thread.join().unwrap_or_default();
    let stderr = stderr_thread.join().unwrap_or_default();
    let code = status.code();
    let overflowed = code == Some(STACK_OVERFLOW_CODE_I32);
    RunOutput {
        code,
        stdout,
        stderr,
        overflowed,
    }
}

#[cfg(feature = "stack-probe")]
#[derive(Debug)]
struct ProbeHandshake {
    path: String,
    requested: String,
    thread_id: String,
    thread_name: String,
    native_stack_bytes: Option<usize>,
    status: String,
}

#[cfg(feature = "stack-probe")]
fn parse_handshakes(stderr: &str) -> Vec<ProbeHandshake> {
    stderr
        .lines()
        .filter_map(|line| {
            let rest = line.strip_prefix("ZEN_STACK_PROBE ")?;
            let mut path = String::new();
            let mut requested = String::new();
            let mut thread_id = String::new();
            let mut thread_name = String::new();
            let mut native_stack_bytes = None;
            let mut status = String::new();
            for token in rest.split_whitespace() {
                if let Some((k, v)) = token.split_once('=') {
                    match k {
                        "path" => path = v.to_owned(),
                        "requested" => requested = v.to_owned(),
                        "thread_id" => thread_id = v.to_owned(),
                        "thread_name" => thread_name = v.to_owned(),
                        "native_stack_bytes" => native_stack_bytes = v.parse::<usize>().ok(),
                        "status" => status = v.to_owned(),
                        _ => {}
                    }
                }
            }
            Some(ProbeHandshake {
                path,
                requested,
                thread_id,
                thread_name,
                native_stack_bytes,
                status,
            })
        })
        .collect()
}

#[cfg(feature = "stack-probe")]
fn assert_native_bounds_match(requested: &str, handshake: &ProbeHandshake, context: &str) {
    assert_eq!(
        handshake.requested, requested,
        "handshake requested field mismatch for {context}"
    );
    #[cfg(windows)]
    {
        let actual = handshake.native_stack_bytes.unwrap_or_else(|| {
            panic!("Windows probe must report numeric native_stack_bytes ({context})")
        });
        if requested != "default" {
            let req = requested.parse::<usize>().expect("numeric requested bytes");
            assert!(
                actual >= req && actual <= req + 512 * 1024,
                "native stack reserve mismatch for {context}: requested={req}, actual={actual}"
            );
        } else {
            assert!(
                actual > 0 && actual < 16 * 1024 * 1024,
                "default stack should differ from explicit 16MiB ({context}): actual={actual}"
            );
        }
    }
    #[cfg(not(windows))]
    {
        let _ = (requested, handshake, context);
    }
}

#[cfg(not(feature = "stack-probe"))]
#[test]
fn default_cli_build_ignores_probe_env_and_runs_all_paths() {
    let dir = tempfile::tempdir().expect("tempdir");
    let profile_dir = dir.path().join("profile");
    let profile_str = profile_dir.to_string_lossy().into_owned();

    // 1. Parser: --help, deep nested subcommands, invalid flag; probe env vars must be ignored.
    for args in [
        vec!["--help"],
        vec!["ops", "stewardship", "--help"],
        vec!["channel", "--help"],
        vec!["mcp", "--help"],
        vec!["scheduler", "--help"],
        vec!["team", "--help"],
    ] {
        let out = spawn_zen(&args, Some("bogus-invalid-path"), Some("not-a-number"));
        assert_eq!(out.code, Some(0), "args={args:?} stderr={}", out.stderr);
        assert!(
            !out.stderr.contains("ZEN_STACK_PROBE"),
            "default build must never emit handshake"
        );
    }

    let invalid = spawn_zen(
        &["--definitely-unknown-flag"],
        Some("cli-parser"),
        Some("1048576"),
    );
    assert_ne!(invalid.code, Some(0));
    assert!(!invalid.overflowed);
    assert!(!invalid.stderr.contains("ZEN_STACK_PROBE"));

    // 2. Completions: bash, powershell, zsh
    for shell in ["bash", "powershell", "zsh"] {
        let out = spawn_zen(
            &["completions", shell],
            Some("cli-completions"),
            Some("1048576"),
        );
        assert_eq!(out.code, Some(0), "completions {shell} failed: {}", out.stderr);
        assert!(!out.stdout.trim().is_empty(), "empty completions for {shell}");
        assert!(!out.stderr.contains("ZEN_STACK_PROBE"));
    }

    // 3. Runtime: config error diagnostic and ops doctor
    let out = spawn_zen(
        &[
            "--profile-dir",
            &profile_str,
            "--endpoint",
            "ftp://invalid-endpoint",
            "ops",
            "doctor",
            "--json",
        ],
        Some("cli-runtime"),
        Some("1048576"),
    );
    assert!(!out.overflowed);
    assert!(!out.stderr.contains("ZEN_STACK_PROBE"));

    let out_blocking = spawn_zen(
        &[
            "--profile-dir",
            &profile_str,
            "--endpoint",
            "ftp://invalid-endpoint",
            "ops",
            "doctor",
            "--json",
        ],
        Some("cli-tokio-blocking"),
        Some("1048576"),
    );
    assert!(!out_blocking.overflowed);
    assert!(!out_blocking.stderr.contains("ZEN_STACK_PROBE"));

    println!(
        "STACK_DEFAULT_ISOLATION bin=zen profile={} status=ok",
        PROFILE
    );
}

#[cfg(feature = "stack-probe")]
#[test]
fn stack_probe_cli_rejects_invalid_env_and_measures_all_four_cli_paths() {
    let dir = tempfile::tempdir().expect("tempdir");
    let profile_dir = dir.path().join("profile");
    let profile_str = profile_dir.to_string_lossy().into_owned();

    // 1. Invalid path and invalid bytes must be rejected explicitly.
    let bad_path = spawn_zen(&["--help"], Some("unknown-path"), Some("16777216"));
    assert_ne!(
        bad_path.code,
        Some(0),
        "invalid ZEN_STACK_PROBE_PATH must be rejected"
    );
    let bad_bytes = spawn_zen(&["--help"], Some("cli-parser"), Some("0"));
    assert_ne!(
        bad_bytes.code,
        Some(0),
        "zero ZEN_STACK_PROBE_BYTES must be rejected"
    );
    let bad_str = spawn_zen(&["--help"], Some("cli-parser"), Some("abc"));
    assert_ne!(
        bad_str.code,
        Some(0),
        "non-numeric ZEN_STACK_PROBE_BYTES must be rejected"
    );

    let candidates = [
        "16777216",
        "8388608",
        "4194304",
        "2097152",
        "1048576",
        "default",
    ];

    // 2. Measure cli-parser on deep nested command & invalid flag & --help.
    for size in candidates {
        for (label, args, expect_zero_if_no_overflow) in [
            ("help", vec!["--help"], true),
            ("ops-stewardship-help", vec!["ops", "stewardship", "--help"], true),
            ("channel-help", vec!["channel", "--help"], true),
            ("mcp-help", vec!["mcp", "--help"], true),
            ("scheduler-help", vec!["scheduler", "--help"], true),
            ("team-help", vec!["team", "--help"], true),
            ("invalid-arg", vec!["--definitely-unknown-flag"], false),
        ] {
            let out = spawn_zen(&args, Some("cli-parser"), Some(size));
            let hs = parse_handshakes(&out.stderr);
            let matched = hs.iter().find(|h| h.path == "cli-parser");
            println!(
                "STACK_MATRIX bin=zen profile={} path=cli-parser case={} requested={} code={:?} overflow={} actual_bytes={:?} thread={:?}",
                PROFILE,
                label,
                size,
                out.code,
                out.overflowed,
                matched.and_then(|h| h.native_stack_bytes),
                matched.map(|h| (&h.thread_name, &h.thread_id))
            );
            if !out.overflowed {
                let h = matched.unwrap_or_else(|| {
                    panic!(
                        "missing cli-parser handshake for size={size} case={label} stderr={}",
                        out.stderr
                    )
                });
                assert_eq!(h.thread_name, "zen-cli-parser");
                assert_native_bounds_match(size, h, &format!("cli-parser/{label}/{size}"));
                if expect_zero_if_no_overflow {
                    assert_eq!(out.code, Some(0), "case={label} size={size} stderr={}", out.stderr);
                } else {
                    assert_ne!(out.code, Some(0));
                }
            } else {
                assert_ne!(size, "16777216", "16MiB baseline must not overflow on cli-parser/{label}");
            }
        }
    }

    // 3. Measure cli-completions on bash, powershell, zsh.
    for size in candidates {
        for shell in ["bash", "powershell", "zsh"] {
            let out = spawn_zen(&["completions", shell], Some("cli-completions"), Some(size));
            let hs = parse_handshakes(&out.stderr);
            let matched = hs.iter().find(|h| h.path == "cli-completions");
            println!(
                "STACK_MATRIX bin=zen profile={} path=cli-completions case={} requested={} code={:?} overflow={} stdout_bytes={} actual_bytes={:?}",
                PROFILE,
                shell,
                size,
                out.code,
                out.overflowed,
                out.stdout.len(),
                matched.and_then(|h| h.native_stack_bytes),
            );
            if !out.overflowed {
                let h = matched.unwrap_or_else(|| {
                    panic!("missing cli-completions handshake for {shell}/{size} stderr={}", out.stderr)
                });
                assert_eq!(h.thread_name, "zen-cli-completions");
                assert_native_bounds_match(size, h, &format!("cli-completions/{shell}/{size}"));
                assert_eq!(out.code, Some(0));
                assert!(!out.stdout.trim().is_empty());
            } else {
                assert_ne!(size, "16777216", "16MiB baseline must not overflow on cli-completions/{shell}");
            }
        }
    }

    // 4. Measure cli-runtime on config error diagnostic & doctor.
    let mut runtime_thread_id_16m = String::new();
    for size in candidates {
        let out = spawn_zen(
            &[
                "--profile-dir",
                &profile_str,
                "--endpoint",
                "ftp://invalid-endpoint",
                "ops",
                "doctor",
                "--json",
            ],
            Some("cli-runtime"),
            Some(size),
        );
        let hs = parse_handshakes(&out.stderr);
        let matched = hs.iter().find(|h| h.path == "cli-runtime");
        println!(
            "STACK_MATRIX bin=zen profile={} path=cli-runtime case=doctor-invalid-endpoint requested={} code={:?} overflow={} actual_bytes={:?} thread={:?}",
            PROFILE,
            size,
            out.code,
            out.overflowed,
            matched.and_then(|h| h.native_stack_bytes),
            matched.map(|h| (&h.thread_name, &h.thread_id))
        );
        if !out.overflowed {
            let h = matched.unwrap_or_else(|| {
                panic!("missing cli-runtime handshake for size={size} stderr={}", out.stderr)
            });
            assert_eq!(h.thread_name, "zen-cli-runtime");
            assert_native_bounds_match(size, h, &format!("cli-runtime/{size}"));
            if size == "16777216" {
                runtime_thread_id_16m = h.thread_id.clone();
            }
        } else {
            assert_ne!(size, "16777216", "16MiB baseline must not overflow on cli-runtime");
        }
    }

    // 5. Measure cli-tokio-blocking explicitly via real tokio::task::spawn_blocking handshake.
    for size in candidates {
        let out = spawn_zen(
            &[
                "--profile-dir",
                &profile_str,
                "--endpoint",
                "ftp://invalid-endpoint",
                "ops",
                "doctor",
                "--json",
            ],
            Some("cli-tokio-blocking"),
            Some(size),
        );
        let hs = parse_handshakes(&out.stderr);
        let matched = hs.iter().find(|h| h.path == "cli-tokio-blocking");
        println!(
            "STACK_MATRIX bin=zen profile={} path=cli-tokio-blocking case=spawn-blocking requested={} code={:?} overflow={} status={:?} actual_bytes={:?} thread={:?}",
            PROFILE,
            size,
            out.code,
            out.overflowed,
            matched.map(|h| h.status.as_str()),
            matched.and_then(|h| h.native_stack_bytes),
            matched.map(|h| (&h.thread_name, &h.thread_id))
        );
        if !out.overflowed {
            let h = matched.unwrap_or_else(|| {
                panic!("missing cli-tokio-blocking handshake for size={size} stderr={}", out.stderr)
            });
            assert_eq!(h.status, "completed", "spawn_blocking probe must complete");
            assert_ne!(
                h.thread_name, "zen-cli-runtime",
                "blocking probe must run on a Tokio blocking pool thread, not zen-cli-runtime"
            );
            if !runtime_thread_id_16m.is_empty() && size == "16777216" {
                assert_ne!(h.thread_id, runtime_thread_id_16m);
            }
            assert_native_bounds_match(size, h, &format!("cli-tokio-blocking/{size}"));
        } else {
            assert_ne!(size, "16777216", "16MiB baseline must not overflow on cli-tokio-blocking");
        }
    }
}
