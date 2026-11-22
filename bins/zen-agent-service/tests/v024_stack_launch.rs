use std::io::Read;
use std::net::TcpListener;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const STACK_OVERFLOW_CODE_I32: i32 = -1073741571; // 0xc00000fd (STATUS_STACK_OVERFLOW)
const PROFILE: &str = if cfg!(debug_assertions) {
    "debug"
} else {
    "release"
};

#[allow(dead_code)]
struct RunOutput {
    code: Option<i32>,
    stdout: String,
    stderr: String,
    overflowed: bool,
}

fn spawn_service_short(
    args: &[&str],
    probe_path: Option<&str>,
    probe_bytes: Option<&str>,
) -> RunOutput {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_zen-agent-service"));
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
    let mut child = cmd.spawn().expect("spawn zen-agent-service");
    let mut stdout_pipe = child.stdout.take().expect("stdout");
    let mut stderr_pipe = child.stderr.take().expect("stderr");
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
        if let Some(status) = child.try_wait().expect("poll service child") {
            break status;
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            panic!("zen-agent-service timed out for args={args:?} probe=({probe_path:?},{probe_bytes:?})");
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

async fn run_serve_ready_and_stop(
    probe_path: Option<&str>,
    probe_bytes: Option<&str>,
) -> (bool, RunOutput) {
    let dir = tempfile::tempdir().expect("tempdir");
    let layout = zen_agent_core::initialize_workspace_local_profile(dir.path())
        .expect("init local profile");
    let free_addr = TcpListener::bind("127.0.0.1:0")
        .expect("bind free loopback port")
        .local_addr()
        .expect("local addr")
        .to_string();
    let db_path = dir.path().join("stack-probe-state");
    let db_url = format!("sqlite://{}", db_path.display()).replace('\\', "/");

    let mut cmd = Command::new(env!("CARGO_BIN_EXE_zen-agent-service"));
    cmd.args([
        "serve",
        "--bind-address",
        &free_addr,
        "--database-url",
        &db_url,
        "--profile-dir",
    ])
    .arg(&layout.profile_dir)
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

    let mut child = cmd.spawn().expect("spawn zen-agent-service serve");
    let mut stdout_pipe = child.stdout.take().expect("stdout");
    let mut stderr_pipe = child.stderr.take().expect("stderr");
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

    let endpoint = format!("http://{free_addr}");
    let deadline = Instant::now() + Duration::from_secs(12);
    let mut became_ready = false;
    let mut early_status = None;
    while Instant::now() < deadline {
        if let Some(status) = child.try_wait().expect("poll serve child") {
            early_status = Some(status);
            break;
        }
        if let Ok(mut client) =
            zen_agent_proto::control::health_control_client::HealthControlClient::connect(
                endpoint.clone(),
            )
            .await
        {
            if client
                .check(zen_agent_proto::control::HealthCheckRequest {})
                .await
                .is_ok()
            {
                became_ready = true;
                break;
            }
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }

    let status = if let Some(s) = early_status {
        s
    } else {
        let _ = child.kill();
        child.wait().expect("wait killed serve child")
    };
    let stdout = stdout_thread.join().unwrap_or_default();
    let stderr = stderr_thread.join().unwrap_or_default();
    let code = status.code();
    let overflowed = code == Some(STACK_OVERFLOW_CODE_I32);
    (
        became_ready,
        RunOutput {
            code,
            stdout,
            stderr,
            overflowed,
        },
    )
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
    assert!(!handshake.thread_id.is_empty(), "missing thread_id for {context}");
    assert_eq!(handshake.status, "entered", "unexpected status for {context}");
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
#[tokio::test]
async fn default_service_build_ignores_probe_env_and_runs_all_paths() {
    let dir = tempfile::tempdir().expect("tempdir");
    let init_root = dir.path().join("init-root");
    let init_str = init_root.to_string_lossy().into_owned();

    let help = spawn_service_short(&["--help"], Some("bogus-path"), Some("not-a-number"));
    assert_eq!(help.code, Some(0), "stderr={}", help.stderr);
    assert!(!help.stderr.contains("ZEN_STACK_PROBE"));

    let init = spawn_service_short(
        &["init-profile", "--root-dir", &init_str],
        Some("service"),
        Some("1048576"),
    );
    assert_eq!(init.code, Some(0), "stderr={}", init.stderr);
    assert!(init.stdout.contains("profile_dir:"));
    assert!(!init.stderr.contains("ZEN_STACK_PROBE"));

    let bad_gate = spawn_service_short(
        &[
            "check-team-open-gate",
            "--database-url",
            "sqlite://definitely-missing-gate-db.sqlite3",
        ],
        Some("service"),
        Some("1048576"),
    );
    assert_ne!(bad_gate.code, Some(0));
    assert!(!bad_gate.overflowed);
    assert!(!bad_gate.stderr.contains("ZEN_STACK_PROBE"));

    let (ready, serve_out) = run_serve_ready_and_stop(Some("service"), Some("1048576")).await;
    assert!(!serve_out.overflowed);
    assert!(!serve_out.stderr.contains("ZEN_STACK_PROBE"));
    assert!(
        ready,
        "default service serve must become healthy; stdout={} stderr={}",
        serve_out.stdout, serve_out.stderr
    );
    println!(
        "STACK_DEFAULT_ISOLATION bin=zen-agent-service profile={} ready={} status=ok",
        PROFILE, ready
    );
}

#[cfg(feature = "stack-probe")]
#[tokio::test]
async fn stack_probe_service_rejects_invalid_env_and_measures_service_path() {
    let bad_path = spawn_service_short(&["--help"], Some("invalid-path"), Some("16777216"));
    assert_ne!(
        bad_path.code,
        Some(0),
        "invalid ZEN_STACK_PROBE_PATH must be rejected"
    );
    let bad_bytes = spawn_service_short(&["--help"], Some("service"), Some("0"));
    assert_ne!(
        bad_bytes.code,
        Some(0),
        "zero ZEN_STACK_PROBE_BYTES must be rejected"
    );

    let candidates = [
        "16777216",
        "8388608",
        "4194304",
        "2097152",
        "1048576",
        "default",
    ];

    let dir = tempfile::tempdir().expect("tempdir");
    for size in candidates {
        let init_root = dir.path().join(format!("init-{size}"));
        let init_str = init_root.to_string_lossy().into_owned();

        // 1. --help
        let help = spawn_service_short(&["--help"], Some("service"), Some(size));
        let hs = parse_handshakes(&help.stderr);
        let matched = hs.iter().find(|h| h.path == "service");
        println!(
            "STACK_MATRIX bin=zen-agent-service profile={} path=service case=help requested={} code={:?} overflow={} actual_bytes={:?}",
            PROFILE,
            size,
            help.code,
            help.overflowed,
            matched.and_then(|h| h.native_stack_bytes)
        );
        if !help.overflowed {
            let h = matched.unwrap_or_else(|| {
                panic!("missing service handshake for help/{size} stderr={}", help.stderr)
            });
            assert_eq!(h.thread_name, "zen-agent-service");
            assert_native_bounds_match(size, h, &format!("service/help/{size}"));
            assert_eq!(help.code, Some(0));
        } else {
            assert_ne!(size, "16777216");
        }

        // 2. init-profile
        let init = spawn_service_short(
            &["init-profile", "--root-dir", &init_str],
            Some("service"),
            Some(size),
        );
        let hs = parse_handshakes(&init.stderr);
        let matched = hs.iter().find(|h| h.path == "service");
        println!(
            "STACK_MATRIX bin=zen-agent-service profile={} path=service case=init-profile requested={} code={:?} overflow={} actual_bytes={:?}",
            PROFILE,
            size,
            init.code,
            init.overflowed,
            matched.and_then(|h| h.native_stack_bytes)
        );
        if !init.overflowed {
            let h = matched.unwrap_or_else(|| {
                panic!("missing service handshake for init-profile/{size} stderr={}", init.stderr)
            });
            assert_native_bounds_match(size, h, &format!("service/init-profile/{size}"));
            assert_eq!(init.code, Some(0));
        } else {
            assert_ne!(size, "16777216");
        }

        // 3. check-team-open-gate (invalid DB fast reject)
        let gate = spawn_service_short(
            &[
                "check-team-open-gate",
                "--database-url",
                "sqlite://definitely-missing-gate-db.sqlite3",
            ],
            Some("service"),
            Some(size),
        );
        let hs = parse_handshakes(&gate.stderr);
        let matched = hs.iter().find(|h| h.path == "service");
        println!(
            "STACK_MATRIX bin=zen-agent-service profile={} path=service case=check-team-open-gate requested={} code={:?} overflow={} actual_bytes={:?}",
            PROFILE,
            size,
            gate.code,
            gate.overflowed,
            matched.and_then(|h| h.native_stack_bytes)
        );
        if !gate.overflowed {
            let h = matched.unwrap_or_else(|| {
                panic!("missing service handshake for check-team-open-gate/{size} stderr={}", gate.stderr)
            });
            assert_native_bounds_match(size, h, &format!("service/gate/{size}"));
            assert_ne!(gate.code, Some(0));
        } else {
            assert_ne!(size, "16777216");
        }

        // 4. serve startup + health ready + clean termination
        let (ready, serve_out) = run_serve_ready_and_stop(Some("service"), Some(size)).await;
        let hs = parse_handshakes(&serve_out.stderr);
        let matched = hs.iter().find(|h| h.path == "service");
        println!(
            "STACK_MATRIX bin=zen-agent-service profile={} path=service case=serve requested={} ready={} code={:?} overflow={} actual_bytes={:?}",
            PROFILE,
            size,
            ready,
            serve_out.code,
            serve_out.overflowed,
            matched.and_then(|h| h.native_stack_bytes)
        );
        if !serve_out.overflowed {
            let h = matched.unwrap_or_else(|| {
                panic!("missing service handshake for serve/{size} stderr={}", serve_out.stderr)
            });
            assert_native_bounds_match(size, h, &format!("service/serve/{size}"));
            assert!(
                ready,
                "serve failed to become ready at size={size} without overflow; stderr={}",
                serve_out.stderr
            );
        } else {
            assert_ne!(size, "16777216", "16MiB baseline must not overflow on service/serve");
        }
    }
}
