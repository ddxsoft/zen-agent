#[cfg(unix)]
use std::net::TcpListener;
use std::path::PathBuf;
#[cfg(unix)]
use std::sync::Mutex;

use zen_agent_cli::daemon::{
    ensure_local_personal_daemon, is_local_loopback_endpoint, pid_file_path, DaemonEnsureOutcome,
};

#[cfg(unix)]
use zen_agent_cli::daemon::{daemon_status, daemon_stop};

#[cfg(unix)]
static ENV_LOCK: Mutex<()> = Mutex::new(());

#[cfg(unix)]
fn free_loopback_port() -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind ephemeral port");
    listener.local_addr().unwrap().port()
}

#[test]
fn remote_and_explicit_endpoints_never_trigger_local_auto_launch() {
    assert!(is_local_loopback_endpoint("http://127.0.0.1:50051"));
    assert!(is_local_loopback_endpoint("http://localhost:50051"));
    assert!(is_local_loopback_endpoint("http://[::1]:50051"));
    assert!(!is_local_loopback_endpoint("https://zen.example.com"));
    assert!(!is_local_loopback_endpoint("http://10.0.0.5:50051"));
    assert!(!is_local_loopback_endpoint("https://127.0.0.1:50051"));
    assert!(!is_local_loopback_endpoint("https://localhost:50051"));
    assert!(!is_local_loopback_endpoint("http://127.0.0.1:0"));
    assert!(!is_local_loopback_endpoint("http://localhost:0"));
    assert!(!is_local_loopback_endpoint("http://127.0.0.1:50051/api"));
    assert!(!is_local_loopback_endpoint("http://user@127.0.0.1:50051"));
    assert!(!is_local_loopback_endpoint("http://127.0.0.1:50051?foo=1"));

    let temp = tempfile::tempdir().unwrap();
    assert_eq!(
        ensure_local_personal_daemon("https://zen.example.com", false, Some(temp.path()), false)
            .unwrap(),
        DaemonEnsureOutcome::Skipped("remote_endpoint")
    );
    assert_eq!(
        ensure_local_personal_daemon("http://127.0.0.1:59999", true, Some(temp.path()), false)
            .unwrap(),
        DaemonEnsureOutcome::Skipped("explicit_endpoint")
    );
}

#[cfg(unix)]
#[test]
fn local_auto_launch_starts_monitors_and_stops_managed_daemon_and_surfaces_early_crash() {
    use std::os::unix::fs::PermissionsExt;

    let _guard = ENV_LOCK.lock().unwrap();
    let temp = tempfile::tempdir().unwrap();
    let profile_dir = temp.path().join(".zen-agent");
    std::fs::create_dir_all(&profile_dir).unwrap();
    std::fs::write(
        profile_dir.join("service.json"),
        r#"{"bind_address":"127.0.0.1:50051","auth":{"mode":"local_dev_single_user"},"chat_model":{"provider":"stub"}}"#,
    )
    .unwrap();

    // 1. Happy path: fake zen-personal listens on requested --bind-address until SIGTERM
    let good_bin = temp.path().join("fake-zen-personal");
    std::fs::write(
        &good_bin,
        r#"#!/usr/bin/env python3
import signal, socket, sys, time
if len(sys.argv) >= 2 and sys.argv[1] == "serve":
    bind = sys.argv[sys.argv.index("--bind-address") + 1]
    host, port = bind.rsplit(":", 1)
    srv = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
    srv.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
    srv.bind((host, int(port)))
    srv.listen(5)
    running = True
    def stop(_sig, _frame):
        global running
        running = False
    signal.signal(signal.SIGTERM, stop)
    print("fake zen-personal listening", flush=True)
    srv.settimeout(0.2)
    while running:
        try:
            conn, _ = srv.accept()
            conn.close()
        except socket.timeout:
            pass
    srv.close()
"#,
    )
    .unwrap();
    std::fs::set_permissions(&good_bin, std::fs::Permissions::from_mode(0o755)).unwrap();

    let port = free_loopback_port();
    let endpoint = format!("http://127.0.0.1:{port}");
    std::env::set_var("ZEN_PERSONAL_BIN", &good_bin);
    std::env::set_var("ZEN_PERSONAL_START_TIMEOUT_MS", "5000");
    std::env::remove_var("ZEN_AGENT_NO_AUTO_LAUNCH");

    let outcome =
        ensure_local_personal_daemon(&endpoint, false, Some(&profile_dir), false).unwrap();
    let started_pid = match outcome {
        DaemonEnsureOutcome::Started(rec) => {
            assert_eq!(rec.endpoint, endpoint);
            assert_eq!(rec.profile_dir, profile_dir.canonicalize().unwrap());
            assert!(rec.log_path.is_file());
            #[cfg(target_os = "macos")]
            {
                use zen_agent_cli::daemon::process_matches_record;

                let ticks = rec.process_start_ticks.expect("record macOS process start");
                assert!(process_matches_record(&rec));
                let mut stale = rec.clone();
                stale.process_start_ticks = None;
                assert!(!process_matches_record(&stale));
                stale.process_start_ticks = Some(ticks + 1);
                assert!(!process_matches_record(&stale));
                stale.process_start_ticks = Some(ticks);
                stale.binary_name = Some("unrelated".to_owned());
                assert!(!process_matches_record(&stale));
                stale = rec.clone();
                stale.profile_dir.push("unrelated");
                assert!(!process_matches_record(&stale));
                stale = rec.clone();
                stale.endpoint = "http://127.0.0.1:1".to_owned();
                assert!(!process_matches_record(&stale));
            }
            rec.pid
        }
        other => panic!("expected Started, got {other:?}"),
    };

    // Second invocation detects running daemon without double-spawning
    assert_eq!(
        ensure_local_personal_daemon(&endpoint, false, Some(&profile_dir), false).unwrap(),
        DaemonEnsureOutcome::AlreadyRunning
    );

    let status = daemon_status(&endpoint, Some(&profile_dir));
    assert!(status.running);
    assert!(status.endpoint_reachable);
    assert_eq!(status.pid, Some(started_pid));

    // A copy of the profile must not own or stop the original process.
    let copy = temp.path().join("copy");
    std::fs::create_dir(&copy).unwrap();
    std::fs::copy(pid_file_path(&profile_dir), pid_file_path(&copy)).unwrap();
    assert_eq!(daemon_status(&endpoint, Some(&copy)).pid, None);
    let message = daemon_stop(Some(&copy)).unwrap();
    assert!(message.contains("no managed"), "{message}");
    assert!(daemon_status(&endpoint, Some(&profile_dir)).running);

    // Graceful stop terminates process and cleans up PID file
    let stop_msg = daemon_stop(Some(&profile_dir)).unwrap();
    assert!(stop_msg.contains("stopped"), "stop_msg={stop_msg}");
    let after_stop = daemon_status(&endpoint, Some(&profile_dir));
    assert!(!after_stop.running);
    assert_eq!(after_stop.pid, None);

    // 2. Crash diagnostics path: early exit surfaces child stderr in error message
    let bad_bin = temp.path().join("bad-zen-personal");
    std::fs::write(
        &bad_bin,
        "#!/bin/sh\necho 'simulated config failure: team_enforced rejected' >&2\nexit 17\n",
    )
    .unwrap();
    std::fs::set_permissions(&bad_bin, std::fs::Permissions::from_mode(0o755)).unwrap();
    std::env::set_var("ZEN_PERSONAL_BIN", &bad_bin);

    let crash_port = free_loopback_port();
    let crash_ep = format!("http://127.0.0.1:{crash_port}");
    let err = ensure_local_personal_daemon(&crash_ep, false, Some(&profile_dir), false)
        .expect_err("early exit must surface error");
    let msg = err.to_string();
    assert!(
        msg.contains("simulated config failure: team_enforced rejected"),
        "expected child stderr in error, got: {msg}"
    );

    std::env::remove_var("ZEN_PERSONAL_BIN");
    std::env::remove_var("ZEN_PERSONAL_START_TIMEOUT_MS");
    let _ = PathBuf::from(&profile_dir);
}

#[test]
fn chat_repl_parses_model_and_profile_quick_switch_commands() {
    use zen_agent_cli::chat_repl::{parse_chat_slash_command, ChatSlashCommand};

    assert_eq!(
        parse_chat_slash_command("/model"),
        Some(ChatSlashCommand::Model(None))
    );
    assert_eq!(
        parse_chat_slash_command("/model gpt-5.1"),
        Some(ChatSlashCommand::Model(Some("gpt-5.1".to_owned())))
    );
    assert_eq!(
        parse_chat_slash_command("/profile"),
        Some(ChatSlashCommand::Profile(None))
    );
    assert_eq!(
        parse_chat_slash_command("/profile deepseek-local"),
        Some(ChatSlashCommand::Profile(Some("deepseek-local".to_owned())))
    );
}

#[test]
fn pid_records_are_bound_to_the_original_profile_directory() {
    use zen_agent_cli::daemon::{read_pid_record, PersonalDaemonPidRecord};

    let temp = tempfile::tempdir().unwrap();
    let original = temp.path().join("original");
    let copy = temp.path().join("copy");
    std::fs::create_dir(&original).unwrap();
    std::fs::create_dir(&copy).unwrap();
    let mut record = PersonalDaemonPidRecord {
        pid: std::process::id(),
        endpoint: "http://127.0.0.1:50051".to_owned(),
        profile_dir: original.canonicalize().unwrap(),
        log_path: original.join("zen-personal.log"),
        started_at: "2026-11-28T00:00:00Z".to_owned(),
        process_start_ticks: Some(123),
        binary_name: Some("zen-personal".to_owned()),
    };
    let write = |dir: &std::path::Path, rec: &PersonalDaemonPidRecord| {
        std::fs::write(pid_file_path(dir), serde_json::to_vec(rec).unwrap()).unwrap()
    };
    write(&original, &record);
    assert_eq!(
        read_pid_record(&copy.join("../original")),
        Some(record.clone())
    );
    write(&copy, &record);
    assert!(read_pid_record(&copy).is_none());
    record.profile_dir = PathBuf::from(".");
    write(&copy, &record);
    assert!(read_pid_record(&copy).is_none());
}

#[test]
fn daemon_identity_never_accepts_the_calling_process() {
    use zen_agent_cli::daemon::{process_matches_record, PersonalDaemonPidRecord};

    let record = PersonalDaemonPidRecord {
        pid: std::process::id(),
        endpoint: "http://127.0.0.1:50051".to_owned(),
        profile_dir: PathBuf::from(".zen-agent"),
        log_path: PathBuf::from(".zen-agent/zen-personal.log"),
        started_at: "2026-11-28T00:00:00Z".to_owned(),
        process_start_ticks: Some(u64::MAX),
        binary_name: Some("zen-personal".to_owned()),
    };
    assert!(!process_matches_record(&record));
}

#[cfg(unix)]
#[test]
fn daemon_stop_refuses_pid_1_and_reused_unrelated_pid_without_signaling() {
    use zen_agent_cli::daemon::PersonalDaemonPidRecord;

    let temp = tempfile::tempdir().unwrap();
    let profile_dir = temp.path().join(".zen-agent");
    std::fs::create_dir_all(&profile_dir).unwrap();

    // 1. PID 1 must never be signaled; stale/invalid record is cleaned safely.
    let pid1_rec = PersonalDaemonPidRecord {
        pid: 1,
        endpoint: "http://127.0.0.1:50051".to_owned(),
        profile_dir: profile_dir.clone(),
        log_path: profile_dir.join("zen-personal.log"),
        started_at: "2026-11-28T00:00:00Z".to_owned(),
        process_start_ticks: None,
        binary_name: Some("zen-personal".to_owned()),
    };
    std::fs::write(
        pid_file_path(&profile_dir),
        serde_json::to_vec_pretty(&pid1_rec).unwrap(),
    )
    .unwrap();
    let msg = daemon_stop(Some(&profile_dir)).unwrap();
    assert!(msg.contains("invalid PID"), "msg={msg}");
    assert!(!pid_file_path(&profile_dir).exists());

    // 2. Live unrelated process (this test binary's own PID) with mismatched identity must NOT be signaled.
    let self_pid = std::process::id();
    let reused_rec = PersonalDaemonPidRecord {
        pid: self_pid,
        endpoint: "http://127.0.0.1:50051".to_owned(),
        profile_dir: profile_dir.clone(),
        log_path: profile_dir.join("zen-personal.log"),
        started_at: "2026-11-28T00:00:00Z".to_owned(),
        process_start_ticks: Some(u64::MAX),
        binary_name: Some("zen-personal".to_owned()),
    };
    std::fs::write(
        pid_file_path(&profile_dir),
        serde_json::to_vec_pretty(&reused_rec).unwrap(),
    )
    .unwrap();
    let msg = daemon_stop(Some(&profile_dir)).unwrap();
    assert!(
        msg.contains("no longer a managed zen-personal process"),
        "expected stale PID mismatch cleanup, got: {msg}"
    );
    assert!(!pid_file_path(&profile_dir).exists());

    // 3. Stale unlocked lock file left behind on disk must not block startup.
    std::fs::write(profile_dir.join("zen-personal.lock"), "999999\n").unwrap();
    let status = daemon_status("http://127.0.0.1:59998", Some(&profile_dir));
    assert!(!status.running);
}
