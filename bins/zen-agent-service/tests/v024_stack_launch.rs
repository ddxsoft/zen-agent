#[allow(dead_code)]
#[path = "support/v024_owned_service.rs"]
mod owned_process;
use owned_process::OwnedService;
use std::io::Read;
use std::net::TcpListener;
use std::process::{Command, ExitStatus, Stdio};
use std::time::{Duration, Instant};

#[cfg(not(target_os = "linux"))]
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

fn stack_overflowed(status: ExitStatus, stderr: &str) -> bool {
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::process::ExitStatusExt;

        const SIGABRT: i32 = 6;
        status.signal() == Some(SIGABRT)
            && stderr.contains("fatal runtime error: stack overflow, aborting")
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = stderr;
        status.code() == Some(STACK_OVERFLOW_CODE_I32)
    }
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
    RunOutput {
        code: status.code(),
        stdout,
        overflowed: stack_overflowed(status, &stderr),
        stderr,
    }
}

async fn run_serve_ready_and_stop(probe: (&str, &str)) -> (bool, RunOutput) {
    use zen_agent_proto::control::{
        health_control_client::HealthControlClient, HealthCheckRequest,
    };

    let dir = tempfile::tempdir().expect("tempdir");
    let layout =
        zen_agent_core::initialize_workspace_local_profile(dir.path()).expect("init local profile");
    let address = TcpListener::bind("127.0.0.1:0")
        .expect("bind free loopback port")
        .local_addr()
        .expect("local addr");
    let endpoint = format!("http://{address}");
    let logs = dir.path().join("logs");
    let mut child = OwnedService::start_with_stack_probe(
        &layout.profile_dir,
        &address.to_string(),
        &logs,
        Some(probe),
    )
    .expect("start owned service child");

    let ready = tokio::time::timeout(Duration::from_secs(12), async {
        while child.running().expect("poll owned service child") {
            if let Ok(mut client) = HealthControlClient::connect(endpoint.clone()).await {
                if let Ok(reply) = client.check(HealthCheckRequest {}).await {
                    let health = reply.into_inner();
                    if health.service_name == "zen-agent-service" && health.status == "SERVING" {
                        return true;
                    }
                }
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        false
    })
    .await
    .unwrap_or_else(|_| {
        panic!(
            "service readiness timed out at {probe:?}: {}",
            child.diagnostics()
        )
    });
    if ready {
        child.shutdown().await.unwrap_or_else(|error| {
            panic!(
                "graceful service shutdown failed at {probe:?}: {error}; {}",
                child.diagnostics()
            )
        });
    }
    let status = child.exit_status().expect("read owned service exit status");
    let stderr = std::fs::read_to_string(logs.join("stderr.log")).expect("service stderr");
    (
        ready,
        RunOutput {
            code: status.code(),
            stdout: std::fs::read_to_string(logs.join("stdout.log")).expect("service stdout"),
            overflowed: stack_overflowed(status, &stderr),
            stderr,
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
    assert_eq!(
        handshake.thread_name, "zen-agent-service",
        "wrong thread for {context}"
    );
    assert!(
        !handshake.thread_id.is_empty(),
        "missing thread_id for {context}"
    );
    assert_eq!(
        handshake.status, "entered",
        "unexpected status for {context}"
    );
    #[cfg(windows)]
    {
        let actual = handshake.native_stack_bytes.unwrap_or_else(|| {
            panic!("Windows probe must report numeric native_stack_bytes ({context})")
        });
        let expected = if requested == "default" {
            2 * 1024 * 1024
        } else {
            requested.parse::<usize>().expect("numeric requested bytes")
        };
        assert_eq!(
            actual, expected,
            "native stack reserve mismatch for {context}"
        );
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
    let missing_db = format!(
        "sqlite://{}",
        dir.path().join("missing-gate.sqlite3").display()
    );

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
        &["check-team-open-gate", "--database-url", &missing_db],
        Some("service"),
        Some("1048576"),
    );
    assert_ne!(bad_gate.code, Some(0));
    assert!(!bad_gate.overflowed);
    assert!(!bad_gate.stderr.contains("ZEN_STACK_PROBE"));

    let (ready, serve_out) = run_serve_ready_and_stop(("service", "1048576")).await;
    assert!(!serve_out.overflowed);
    assert!(!serve_out.stderr.contains("ZEN_STACK_PROBE"));
    assert!(
        ready,
        "default service serve must become healthy; stdout={} stderr={}",
        serve_out.stdout, serve_out.stderr
    );
    assert_eq!(
        serve_out.code,
        Some(0),
        "ready service must exit gracefully"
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
        "16777216", "8388608", "4194304", "2097152", "1048576", "default",
    ];

    let dir = tempfile::tempdir().expect("tempdir");
    let missing_db = format!(
        "sqlite://{}",
        dir.path().join("missing-gate.sqlite3").display()
    );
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
        let handshake = matched.unwrap_or_else(|| {
            panic!(
                "missing service handshake for help/{size} stderr={}",
                help.stderr
            )
        });
        assert_native_bounds_match(size, handshake, &format!("service/help/{size}"));
        assert_eq!(help.code, Some(0));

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
        let handshake = matched.unwrap_or_else(|| {
            panic!(
                "missing service handshake for init-profile/{size} stderr={}",
                init.stderr
            )
        });
        assert_native_bounds_match(size, handshake, &format!("service/init-profile/{size}"));
        assert_eq!(init.code, Some(0));
        assert!(init.stdout.contains("profile_dir:"));

        // 3. check-team-open-gate (invalid DB fast reject)
        let gate = spawn_service_short(
            &["check-team-open-gate", "--database-url", &missing_db],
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
        let handshake = matched.unwrap_or_else(|| {
            panic!(
                "missing service handshake for check-team-open-gate/{size} stderr={}",
                gate.stderr
            )
        });
        assert_native_bounds_match(
            size,
            handshake,
            &format!("service/check-team-open-gate/{size}"),
        );
        assert_eq!(gate.code, Some(1));

        // 4. serve startup + health ready + clean termination
        let (ready, serve_out) = run_serve_ready_and_stop(("service", size)).await;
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
        let handshake = matched.unwrap_or_else(|| {
            panic!(
                "missing service handshake for serve/{size} stderr={}",
                serve_out.stderr
            )
        });
        assert_native_bounds_match(size, handshake, &format!("service/serve/{size}"));
        if cfg!(all(windows, debug_assertions)) && size == "1048576" {
            assert!(
                !ready,
                "1 MiB Windows debug service must fail before readiness"
            );
            assert!(serve_out.overflowed, "exit code: {:?}", serve_out.code);
        } else if cfg!(all(target_os = "linux", debug_assertions)) && size == "1048576" && !ready {
            assert!(
                serve_out.overflowed,
                "1 MiB Linux debug service failed before readiness; stderr={}",
                serve_out.stderr
            );
        } else {
            assert!(
                ready,
                "serve failed to become ready at size={size}; stderr={}",
                serve_out.stderr
            );
            assert_eq!(
                serve_out.code,
                Some(0),
                "ready service must exit gracefully"
            );
        }
    }
}
