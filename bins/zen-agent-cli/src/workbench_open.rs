//! `zen workbench open` / `zen ops workbench open` browser handoff helper.
//!
//! Reads the local `<profile>/runtime/workbench.json` discovery file (launching
//! `zen-personal` via `crate::daemon` if needed), constructs the `#zen_bootstrap`
//! fragment URL strictly in memory (`Zeroizing`), and spawns the OS browser
//! launcher directly without shell interpolation.

use std::fs::{self, OpenOptions};
use std::io::Read;
use std::net::SocketAddr;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use anyhow::{anyhow, bail, Context, Result};
use zeroize::Zeroizing;

const MAX_CONFIG_BYTES: u64 = 1024 * 1024;
const MAX_RUNTIME_FILE_BYTES: u64 = 16 * 1024;
const WORKBENCH_POLL_TIMEOUT: Duration = Duration::from_secs(10);
const WORKBENCH_POLL_INTERVAL: Duration = Duration::from_millis(100);

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct WorkbenchOpenReport {
    pub ui_url: String,
    pub static_ui_enabled: bool,
    pub pid: u32,
    pub opened_browser: bool,
}

#[derive(Debug, Default, serde::Deserialize)]
struct WorkbenchProfileSnippet {
    #[serde(default)]
    bind_address: Option<String>,
    #[serde(default)]
    auth: Option<WorkbenchAuthSnippet>,
    #[serde(default)]
    mobile_http: Option<WorkbenchMobileSnippet>,
    #[serde(default)]
    local_workbench: Option<zen_agent_domain::LocalWorkbenchProfileConfig>,
}

fn default_auth_mode() -> zen_agent_domain::AuthMode {
    zen_agent_domain::AuthMode::TeamEnforced
}

#[derive(Debug, serde::Deserialize)]
struct WorkbenchAuthSnippet {
    #[serde(default = "default_auth_mode")]
    mode: zen_agent_domain::AuthMode,
}

#[derive(Debug, Default, serde::Deserialize)]
struct WorkbenchMobileSnippet {
    #[serde(default)]
    enabled: bool,
    #[serde(default)]
    listen_address: Option<String>,
}

struct LiveWorkbenchRuntime {
    pid: u32,
    ui_url: String,
    bootstrap_token: Zeroizing<String>,
}

fn validate_loopback_ui_url(ui_url: &str) -> Result<()> {
    if ui_url.is_empty()
        || ui_url.len() > 256
        || ui_url
            .chars()
            .any(|ch| ch.is_control() || ch.is_whitespace())
        || ui_url.contains(['?', '#', '@', '\\'])
    {
        bail!("workbench.invalid_ui_url");
    }
    let Some(rest) = ui_url.strip_prefix("http://") else {
        bail!("workbench.invalid_ui_url");
    };
    let Some(authority) = rest.strip_suffix('/') else {
        bail!("workbench.invalid_ui_url");
    };
    let addr: SocketAddr = authority
        .parse()
        .map_err(|_| anyhow!("workbench.invalid_ui_url"))?;
    if !addr.ip().is_loopback() || addr.port() == 0 {
        bail!("workbench.invalid_ui_url");
    }
    Ok(())
}

fn validate_bootstrap_token(token: &str) -> Result<()> {
    if token.len() != 64 || !token.bytes().all(|b| b.is_ascii_hexdigit()) {
        bail!("workbench.invalid_bootstrap_token");
    }
    Ok(())
}

fn build_browser_launch_spec_zeroizing(
    ui_url: &str,
    bootstrap_token: &str,
) -> Result<(String, Vec<Zeroizing<String>>)> {
    validate_loopback_ui_url(ui_url)?;
    validate_bootstrap_token(bootstrap_token)?;
    let handoff_url = Zeroizing::new(format!("{ui_url}#zen_bootstrap={bootstrap_token}"));

    #[cfg(target_os = "windows")]
    {
        Ok((
            "rundll32.exe".to_owned(),
            vec![
                Zeroizing::new("url.dll,FileProtocolHandler".to_owned()),
                handoff_url,
            ],
        ))
    }
    #[cfg(target_os = "macos")]
    {
        Ok(("open".to_owned(), vec![handoff_url]))
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        Ok(("xdg-open".to_owned(), vec![handoff_url]))
    }
}

/// Validates a loopback `ui_url` and 64-hex `bootstrap_token`, returning the
/// direct non-shell `(program, argv)` pair for launching the OS browser.
pub fn build_browser_launch_spec(
    ui_url: &str,
    bootstrap_token: &str,
) -> Result<(String, Vec<String>)> {
    let (program, args) = build_browser_launch_spec_zeroizing(ui_url, bootstrap_token)?;
    Ok((program, args.into_iter().map(|a| a.to_string()).collect()))
}

fn launch_browser_url(ui_url: &str, bootstrap_token: &str) -> Result<()> {
    let (program, args) = build_browser_launch_spec_zeroizing(ui_url, bootstrap_token)?;
    let mut command = Command::new(&program);
    for arg in &args {
        command.arg(arg.as_str());
    }
    command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    command.spawn().context("workbench.browser_launch_failed")?;
    Ok(())
}

fn read_bounded_regular(
    path: &Path,
    max_bytes: u64,
) -> Result<Option<(Zeroizing<Vec<u8>>, fs::Metadata)>> {
    let metadata = match fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.into()),
    };
    if zen_agent_adapters::is_symlink_or_reparse_metadata(&metadata) {
        bail!("workbench.symlink_rejected");
    }
    if !metadata.is_file() {
        bail!("workbench.not_regular_file");
    }
    if metadata.len() > max_bytes {
        bail!("workbench.file_too_large");
    }
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC);
    }
    let file = options.open(path)?;
    let opened = file.metadata()?;
    if zen_agent_adapters::is_symlink_or_reparse_metadata(&opened) || !opened.is_file() {
        bail!("workbench.symlink_rejected");
    }
    if opened.len() > max_bytes {
        bail!("workbench.file_too_large");
    }
    let mut bytes = Zeroizing::new(Vec::new());
    file.take(max_bytes + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > max_bytes {
        bail!("workbench.file_too_large");
    }
    Ok(Some((bytes, opened)))
}

fn pid_is_alive(pid: u32) -> bool {
    if pid <= 1 {
        return false;
    }
    #[cfg(unix)]
    {
        unsafe { libc::kill(pid as libc::pid_t, 0) == 0 }
    }
    #[cfg(not(unix))]
    {
        crate::daemon::process_is_alive(pid)
    }
}

fn try_read_live_workbench_runtime(profile_dir: &Path) -> Result<Option<LiveWorkbenchRuntime>> {
    let runtime_dir = profile_dir.join("runtime");
    let dir_meta = match fs::symlink_metadata(&runtime_dir) {
        Ok(meta) => meta,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.into()),
    };
    if zen_agent_adapters::is_symlink_or_reparse_metadata(&dir_meta) || !dir_meta.is_dir() {
        bail!("workbench.runtime_dir_symlink_rejected");
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if dir_meta.permissions().mode() & 0o777 != 0o700 {
            bail!("workbench.runtime_dir_permissions_insecure");
        }
    }

    let runtime_path = runtime_dir.join("workbench.json");
    let Some((bytes, file_meta)) = read_bounded_regular(&runtime_path, MAX_RUNTIME_FILE_BYTES)?
    else {
        return Ok(None);
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if file_meta.permissions().mode() & 0o777 != 0o600 {
            bail!("workbench.runtime_file_permissions_insecure");
        }
    }
    #[cfg(not(unix))]
    {
        let _ = file_meta;
    }

    let doc: serde_json::Value =
        serde_json::from_slice(&bytes).map_err(|_| anyhow!("workbench.runtime_file_invalid"))?;
    let obj = doc
        .as_object()
        .ok_or_else(|| anyhow!("workbench.runtime_file_invalid"))?;
    if obj.get("schema_version").and_then(|v| v.as_str()) != Some("zen.workbench.runtime/v1") {
        bail!("workbench.runtime_schema_unsupported");
    }
    let pid = obj
        .get("pid")
        .and_then(|v| v.as_u64())
        .filter(|pid| *pid >= 1 && *pid <= u32::MAX as u64)
        .ok_or_else(|| anyhow!("workbench.runtime_file_invalid"))? as u32;
    if !pid_is_alive(pid) {
        return Ok(None);
    }
    let listen_address: SocketAddr = obj
        .get("listen_address")
        .and_then(|v| v.as_str())
        .ok_or_else(|| anyhow!("workbench.runtime_file_invalid"))?
        .parse()
        .map_err(|_| anyhow!("workbench.runtime_file_invalid"))?;
    if !listen_address.ip().is_loopback() || listen_address.port() == 0 {
        bail!("workbench.non_loopback_listen_forbidden");
    }
    let static_ui_enabled = obj
        .get("static_ui_enabled")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    if !static_ui_enabled {
        bail!("workbench.static_ui_disabled");
    }
    let expected_ui_url = format!("http://{listen_address}/");
    let ui_url = obj
        .get("ui_url")
        .and_then(|v| v.as_str())
        .unwrap_or(&expected_ui_url);
    if ui_url != expected_ui_url {
        bail!("workbench.invalid_ui_url");
    }
    validate_loopback_ui_url(ui_url)?;
    let token = obj
        .get("bootstrap_token")
        .and_then(|v| v.as_str())
        .ok_or_else(|| anyhow!("workbench.missing_bootstrap_token"))?;
    validate_bootstrap_token(token)?;

    Ok(Some(LiveWorkbenchRuntime {
        pid,
        ui_url: ui_url.to_owned(),
        bootstrap_token: Zeroizing::new(token.to_owned()),
    }))
}

fn validate_profile_for_workbench_open(profile_dir: &Path) -> Result<()> {
    let layout = zen_agent_client::LocalProfileLayout::from_profile_dir(profile_dir);
    let Some((bytes, _)) = read_bounded_regular(&layout.service_config_path, MAX_CONFIG_BYTES)?
    else {
        bail!("workbench.not_configured: configure local_workbench.enabled=true and static_dir in service.json");
    };
    let raw = String::from_utf8(bytes.to_vec()).map_err(|_| anyhow!("workbench.config_invalid"))?;
    let profile: WorkbenchProfileSnippet =
        serde_json::from_str(&raw).map_err(|_| anyhow!("workbench.config_invalid"))?;
    if profile
        .auth
        .as_ref()
        .is_some_and(|a| a.mode == zen_agent_domain::AuthMode::TeamEnforced)
    {
        bail!("workbench.team_edition_denied");
    }
    let Some(wb) = profile.local_workbench.as_ref().filter(|wb| wb.enabled) else {
        bail!(
            "workbench.disabled: set local_workbench.enabled=true and static_dir in service.json"
        );
    };
    let bind = profile
        .bind_address
        .as_deref()
        .and_then(|raw| raw.parse::<SocketAddr>().ok());
    let mobile = profile
        .mobile_http
        .as_ref()
        .filter(|m| m.enabled)
        .and_then(|m| m.listen_address.as_deref())
        .and_then(|raw| raw.parse::<SocketAddr>().ok());
    let (_, _, static_dir) =
        zen_agent_client::validate_local_workbench_profile(wb, bind, mobile, Some(profile_dir))?;
    if static_dir.is_none() {
        bail!("workbench.static_ui_not_configured: set local_workbench.static_dir in service.json");
    }
    Ok(())
}

pub fn open_workbench(
    profile_dir: &Path,
    endpoint: Option<String>,
    no_browser: bool,
) -> Result<WorkbenchOpenReport> {
    validate_profile_for_workbench_open(profile_dir)?;

    let live = match try_read_live_workbench_runtime(profile_dir)? {
        Some(live) => live,
        None => {
            let resolved_ep = crate::config::service_endpoint_with_profile(
                endpoint,
                Some(profile_dir.to_path_buf()),
            )?;
            let _ = crate::daemon::ensure_local_personal_daemon(
                &resolved_ep,
                false,
                Some(profile_dir),
                false,
            )?;
            let deadline = Instant::now() + WORKBENCH_POLL_TIMEOUT;
            loop {
                if let Some(live) = try_read_live_workbench_runtime(profile_dir)? {
                    break live;
                }
                if Instant::now() >= deadline {
                    bail!("workbench.runtime_unavailable: timed out waiting for workbench.json");
                }
                std::thread::sleep(WORKBENCH_POLL_INTERVAL);
            }
        }
    };

    if !no_browser {
        launch_browser_url(&live.ui_url, live.bootstrap_token.as_str())?;
    }

    Ok(WorkbenchOpenReport {
        ui_url: live.ui_url,
        static_ui_enabled: true,
        pid: live.pid,
        opened_browser: !no_browser,
    })
}
