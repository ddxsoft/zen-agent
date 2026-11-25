//! Managed lifecycle for local `zen-personal serve` instances invoked by `zen`.
//!
//! Keeps `zen` decoupled from server crates (zero compile-time dependency on
//! `zen-agent-service` or `zen-personal`) while providing one-command local
//! personal UX: auto-detect, lock-serialized launch, health wait with stderr
//! diagnostics, and `zen daemon status|start|stop`.

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::net::{SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use anyhow::{anyhow, bail, Context, Result};
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;

const PID_FILE_NAME: &str = "zen-personal.pid";
const LOCK_FILE_NAME: &str = "zen-personal.lock";
const LOG_FILE_NAME: &str = "zen-personal.log";
const DEFAULT_START_TIMEOUT_MS: u64 = 10_000;
const STALE_LOCK_AGE_SECS: u64 = 20;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PersonalDaemonPidRecord {
    pub pid: u32,
    pub endpoint: String,
    pub profile_dir: PathBuf,
    pub log_path: PathBuf,
    pub started_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PersonalDaemonStatus {
    pub running: bool,
    pub endpoint_reachable: bool,
    pub endpoint: String,
    pub pid: Option<u32>,
    pub profile_dir: PathBuf,
    pub log_path: PathBuf,
    pub started_at: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DaemonEnsureOutcome {
    Skipped(&'static str),
    AlreadyRunning,
    Started(PersonalDaemonPidRecord),
    BinaryNotFound,
}

/// Returns `true` only when `endpoint` targets a local loopback HTTP address
/// (`127.0.0.1`, `localhost`, or `[::1]`). Remote team endpoints always return `false`.
pub fn is_local_loopback_endpoint(endpoint: &str) -> bool {
    parse_loopback_socket_addr(endpoint).is_some()
}

pub fn parse_loopback_socket_addr(endpoint: &str) -> Option<SocketAddr> {
    let trimmed = endpoint.trim();
    let rest = trimmed
        .strip_prefix("http://")
        .or_else(|| trimmed.strip_prefix("https://"))
        .unwrap_or(trimmed);
    let authority = rest.split('/').next()?;
    if let Ok(addr) = authority.parse::<SocketAddr>() {
        return addr.ip().is_loopback().then_some(addr);
    }
    let (host, port_str) = authority.rsplit_once(':')?;
    if host.eq_ignore_ascii_case("localhost") {
        let port = port_str.parse::<u16>().ok()?;
        return Some(SocketAddr::from(([127, 0, 0, 1], port)));
    }
    None
}

pub fn auto_launch_disabled() -> bool {
    std::env::var("ZEN_AGENT_NO_AUTO_LAUNCH")
        .ok()
        .is_some_and(|val| {
            let v = val.trim();
            v == "1" || v.eq_ignore_ascii_case("true") || v.eq_ignore_ascii_case("yes")
        })
}

pub fn resolve_personal_binary() -> Option<PathBuf> {
    if let Ok(override_path) = std::env::var("ZEN_PERSONAL_BIN") {
        let candidate = PathBuf::from(override_path.trim());
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    let bin_name = if cfg!(windows) {
        "zen-personal.exe"
    } else {
        "zen-personal"
    };
    if let Ok(current) = std::env::current_exe() {
        if let Some(dir) = current.parent() {
            let sibling = dir.join(bin_name);
            if sibling.is_file() {
                return Some(sibling);
            }
        }
    }
    if let Some(path_var) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path_var) {
            let candidate = dir.join(bin_name);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

pub fn tcp_endpoint_reachable(addr: SocketAddr) -> bool {
    TcpStream::connect_timeout(&addr, Duration::from_millis(150)).is_ok()
}

pub fn resolve_daemon_profile_dir(profile_dir: Option<&Path>) -> PathBuf {
    profile_dir
        .map(Path::to_path_buf)
        .unwrap_or_else(crate::config::default_profile_dir)
}

pub fn pid_file_path(profile_dir: &Path) -> PathBuf {
    profile_dir.join(PID_FILE_NAME)
}

pub fn log_file_path(profile_dir: &Path) -> PathBuf {
    profile_dir.join(LOG_FILE_NAME)
}

pub fn read_pid_record(profile_dir: &Path) -> Option<PersonalDaemonPidRecord> {
    let raw = fs::read_to_string(pid_file_path(profile_dir)).ok()?;
    serde_json::from_str(&raw).ok()
}

pub fn process_is_alive(pid: u32) -> bool {
    if pid == 0 {
        return false;
    }
    #[cfg(unix)]
    {
        Command::new("kill")
            .args(["-0", &pid.to_string()])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|status| status.success())
    }
    #[cfg(windows)]
    {
        Command::new("tasklist")
            .args(["/FI", &format!("PID eq {pid}"), "/NH"])
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .output()
            .ok()
            .is_some_and(|out| {
                out.status.success()
                    && String::from_utf8_lossy(&out.stdout).contains(&pid.to_string())
            })
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = pid;
        false
    }
}

struct StartupLockGuard {
    path: PathBuf,
}

impl StartupLockGuard {
    fn acquire(profile_dir: &Path, timeout: Duration) -> Result<Self> {
        fs::create_dir_all(profile_dir)?;
        let path = profile_dir.join(LOCK_FILE_NAME);
        let deadline = Instant::now() + timeout;
        loop {
            match OpenOptions::new().write(true).create_new(true).open(&path) {
                Ok(mut file) => {
                    let _ = writeln!(file, "{}", std::process::id());
                    return Ok(Self { path });
                }
                Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => {
                    if let Ok(meta) = fs::metadata(&path) {
                        if let Ok(modified) = meta.modified() {
                            if modified.elapsed().unwrap_or_default()
                                > Duration::from_secs(STALE_LOCK_AGE_SECS)
                            {
                                let _ = fs::remove_file(&path);
                                continue;
                            }
                        }
                    }
                    if Instant::now() >= deadline {
                        bail!(
                            "timed out waiting for local zen-personal startup lock at {}",
                            path.display()
                        );
                    }
                    std::thread::sleep(Duration::from_millis(50));
                }
                Err(err) => return Err(err).context("create zen-personal startup lock"),
            }
        }
    }
}

impl Drop for StartupLockGuard {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

fn start_timeout() -> Duration {
    std::env::var("ZEN_PERSONAL_START_TIMEOUT_MS")
        .ok()
        .and_then(|v| v.parse::<u64>().ok())
        .filter(|&ms| ms >= 100 && ms <= 60_000)
        .map(Duration::from_millis)
        .unwrap_or_else(|| Duration::from_millis(DEFAULT_START_TIMEOUT_MS))
}

fn read_log_tail(log_path: &Path, max_bytes: usize) -> String {
    let Ok(bytes) = fs::read(log_path) else {
        return String::new();
    };
    let slice = if bytes.len() > max_bytes {
        &bytes[bytes.len() - max_bytes..]
    } else {
        &bytes
    };
    String::from_utf8_lossy(slice).trim().to_owned()
}

/// Ensures a local `zen-personal serve` instance is reachable when the user targets
/// a local loopback endpoint without an explicit remote override.
pub fn ensure_local_personal_daemon(
    endpoint: &str,
    explicit_endpoint: bool,
    profile_dir: Option<&Path>,
    force_start: bool,
) -> Result<DaemonEnsureOutcome> {
    if !force_start {
        if auto_launch_disabled() {
            return Ok(DaemonEnsureOutcome::Skipped("auto_launch_disabled"));
        }
        if explicit_endpoint {
            return Ok(DaemonEnsureOutcome::Skipped("explicit_endpoint"));
        }
    }
    let Some(addr) = parse_loopback_socket_addr(endpoint) else {
        if force_start {
            bail!(
                "refusing to start local zen-personal daemon for non-loopback endpoint `{endpoint}`"
            );
        }
        return Ok(DaemonEnsureOutcome::Skipped("remote_endpoint"));
    };
    if tcp_endpoint_reachable(addr) {
        return Ok(DaemonEnsureOutcome::AlreadyRunning);
    }
    let Some(binary) = resolve_personal_binary() else {
        if force_start {
            bail!("could not locate `zen-personal` binary beside `zen` or in PATH");
        }
        return Ok(DaemonEnsureOutcome::BinaryNotFound);
    };

    let resolved_profile_dir = resolve_daemon_profile_dir(profile_dir);
    let timeout = start_timeout();
    let _lock = StartupLockGuard::acquire(&resolved_profile_dir, timeout)?;

    // Re-check after acquiring the startup lock in case a sibling `zen` finished starting it.
    if tcp_endpoint_reachable(addr) {
        return Ok(DaemonEnsureOutcome::AlreadyRunning);
    }

    // Auto-initialize workspace-local `.zen-agent/service.json` when absent.
    let service_json = resolved_profile_dir.join("service.json");
    if !service_json.exists() {
        if let Some(root_dir) = resolved_profile_dir.parent() {
            if resolved_profile_dir
                .file_name()
                .is_some_and(|name| name == ".zen-agent")
            {
                let init_status = Command::new(&binary)
                    .args(["init-profile", "--root-dir"])
                    .arg(root_dir)
                    .stdout(Stdio::null())
                    .stderr(Stdio::piped())
                    .output()
                    .with_context(|| {
                        format!(
                            "failed to run `{} init-profile` for {}",
                            binary.display(),
                            root_dir.display()
                        )
                    })?;
                if !init_status.status.success() {
                    let stderr = String::from_utf8_lossy(&init_status.stderr);
                    bail!(
                        "failed to initialize local zen-personal profile: {}",
                        stderr.trim()
                    );
                }
            }
        }
    }

    let log_path = log_file_path(&resolved_profile_dir);
    let log_file = OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(true)
        .open(&log_path)
        .with_context(|| format!("open daemon log {}", log_path.display()))?;
    let log_err = log_file.try_clone()?;

    let mut cmd = Command::new(&binary);
    cmd.args([
        "serve",
        "--bind-address",
        &addr.to_string(),
        "--profile-dir",
    ])
    .arg(&resolved_profile_dir)
    .stdin(Stdio::null())
    .stdout(Stdio::from(log_file))
    .stderr(Stdio::from(log_err));

    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        extern "C" {
            fn setsid() -> i32;
        }
        unsafe {
            cmd.pre_exec(|| {
                let _ = setsid();
                Ok(())
            });
        }
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP | CREATE_NO_WINDOW
        cmd.creation_flags(0x0000_0008 | 0x0000_0200 | 0x0800_0000);
    }

    let mut child = cmd.spawn().with_context(|| {
        format!(
            "failed to spawn local personal daemon `{}`",
            binary.display()
        )
    })?;
    let pid = child.id();
    let deadline = Instant::now() + timeout;
    loop {
        if tcp_endpoint_reachable(addr) {
            let record = PersonalDaemonPidRecord {
                pid,
                endpoint: endpoint.to_owned(),
                profile_dir: resolved_profile_dir.clone(),
                log_path: log_path.clone(),
                started_at: OffsetDateTime::now_utc()
                    .format(&time::format_description::well_known::Rfc3339)
                    .unwrap_or_else(|_| "unknown".to_owned()),
            };
            let tmp = resolved_profile_dir.join(format!("{PID_FILE_NAME}.tmp"));
            fs::write(&tmp, serde_json::to_vec_pretty(&record)?)?;
            fs::rename(&tmp, pid_file_path(&resolved_profile_dir))?;
            return Ok(DaemonEnsureOutcome::Started(record));
        }
        if let Some(status) = child.try_wait()? {
            let tail = read_log_tail(&log_path, 2048);
            bail!(
                "local zen-personal daemon exited early (status={status}) before listening on {addr}; log ({}):\n{tail}",
                log_path.display()
            );
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            let tail = read_log_tail(&log_path, 2048);
            bail!(
                "timed out waiting {}ms for local zen-personal daemon on {addr}; log ({}):\n{tail}",
                timeout.as_millis(),
                log_path.display()
            );
        }
        std::thread::sleep(Duration::from_millis(75));
    }
}

pub fn daemon_status(endpoint: &str, profile_dir: Option<&Path>) -> PersonalDaemonStatus {
    let resolved_profile_dir = resolve_daemon_profile_dir(profile_dir);
    let record = read_pid_record(&resolved_profile_dir);
    let reachable = parse_loopback_socket_addr(endpoint).is_some_and(tcp_endpoint_reachable);
    let (pid, running, started_at) = match record {
        Some(rec) => {
            let alive = process_is_alive(rec.pid);
            (Some(rec.pid), alive, Some(rec.started_at))
        }
        None => (None, false, None),
    };
    PersonalDaemonStatus {
        running,
        endpoint_reachable: reachable,
        endpoint: endpoint.to_owned(),
        log_path: log_file_path(&resolved_profile_dir),
        profile_dir: resolved_profile_dir,
        pid,
        started_at,
    }
}

pub fn daemon_stop(profile_dir: Option<&Path>) -> Result<String> {
    let resolved_profile_dir = resolve_daemon_profile_dir(profile_dir);
    let pid_path = pid_file_path(&resolved_profile_dir);
    let Some(record) = read_pid_record(&resolved_profile_dir) else {
        return Ok("no managed local zen-personal daemon is recorded".to_owned());
    };
    if !process_is_alive(record.pid) {
        let _ = fs::remove_file(&pid_path);
        return Ok(format!(
            "cleaned up stale PID file for zen-personal (pid={})",
            record.pid
        ));
    }
    #[cfg(unix)]
    {
        let status = Command::new("kill")
            .args(["-TERM", &record.pid.to_string()])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .with_context(|| {
                format!(
                    "failed to send SIGTERM to zen-personal (pid={})",
                    record.pid
                )
            })?;
        if !status.success() && process_is_alive(record.pid) {
            return Err(anyhow!(
                "failed to signal zen-personal (pid={}) with SIGTERM",
                record.pid
            ));
        }
    }
    #[cfg(windows)]
    {
        let _ = Command::new("taskkill")
            .args(["/PID", &record.pid.to_string(), "/T", "/F"])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        if !process_is_alive(record.pid) {
            let _ = fs::remove_file(&pid_path);
            return Ok(format!(
                "stopped local zen-personal daemon (pid={})",
                record.pid
            ));
        }
        std::thread::sleep(Duration::from_millis(75));
    }
    #[cfg(unix)]
    {
        let _ = Command::new("kill")
            .args(["-KILL", &record.pid.to_string()])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
    let _ = fs::remove_file(&pid_path);
    Ok(format!(
        "force-stopped local zen-personal daemon (pid={})",
        record.pid
    ))
}
