use std::io::Read;
use std::net::SocketAddr;
use std::path::Path;

use anyhow::Result;

use crate::args::{OpsCommand, OpsExecpolicyCommand, OpsMetricsCommand, OpsWorkbenchCommand};

use super::{CommandContext, CommandResult, DispatchRoute};

pub(crate) fn route(command: &OpsCommand) -> DispatchRoute {
    let action = match command {
        OpsCommand::Status { .. } => "status",
        OpsCommand::Doctor { .. } => "doctor",
        OpsCommand::Compatibility => "compatibility",
        OpsCommand::CompatBundle { .. } => "compat_bundle",
        OpsCommand::Readiness { .. } => "readiness",
        OpsCommand::Diagnostics { .. } => "diagnostics",
        OpsCommand::Approval { .. } => "approval",
        OpsCommand::WebResultCache { .. } => "web-result-cache",
        OpsCommand::Stewardship { .. } => "stewardship",
        OpsCommand::MemoryEvidence { .. } => "memory-evidence",
        OpsCommand::Memory { .. } => "memory",
        OpsCommand::Metrics { .. } => "metrics",
        OpsCommand::Execpolicy { .. } => "execpolicy",
        OpsCommand::Workbench { .. } => "workbench",
    };
    DispatchRoute::new("ops", action)
}

pub(crate) async fn dispatch_typed(context: &CommandContext, command: OpsCommand) -> CommandResult {
    match command {
        OpsCommand::Status { .. } => {
            let snapshot =
                crate::client::fetch_status_snapshot(context.client.endpoint().to_owned())
                    .await
                    .map_err(|error| crate::output::CliError::from_client(&error))?;
            let mut session = zen_agent_presentation::ProjectionSession::new("cli:status");
            let document =
                zen_agent_presentation::project_control_plane_status(&snapshot, &mut session);
            let rendered = crate::output::presentation::format_control_plane_status(&document)
                .map_err(|message| {
                    crate::output::CliError::protocol("PRESENTATION_ERROR", message)
                })?;
            let data = crate::output::status_json_value(snapshot);
            Ok(super::CommandOutcome::success(super::CommandPayload::text(
                data, rendered,
            )))
        }
        OpsCommand::Doctor { .. } => {
            unreachable!("canonical doctor is handled before endpoint resolution")
        }
        OpsCommand::Compatibility => super::rendered_outcome(
            crate::run_compatibility_command(context.client.endpoint().to_owned()).await,
        ),
        OpsCommand::CompatBundle {
            program,
            skill,
            json,
        } => {
            let report = crate::compat_bundle::collect_compat_bundle(
                context.client.endpoint().to_owned(),
                program.as_deref(),
                skill.as_deref(),
            )
            .await
            .map_err(super::map_anyhow_error)?;
            let human = crate::compat_bundle::render_compat_bundle_human(&report);
            let legacy = if json {
                Some(
                    crate::compat_bundle::render_compat_bundle_json(&report)
                        .map_err(super::map_anyhow_error)?,
                )
            } else {
                None
            };
            super::snapshot_outcome(&report, human, legacy)
        }
        OpsCommand::Readiness {
            session_id,
            prompt_text,
            skill_names,
            shell_command,
            path,
            json,
        } => super::rendered_outcome(
            crate::run_readiness_command(
                context.client.endpoint().to_owned(),
                crate::client::ReadinessCommand {
                    session_id,
                    prompt_text,
                    skill_names,
                    shell_command,
                    path,
                },
                json,
            )
            .await,
        ),
        OpsCommand::Approval { command } => super::approval::dispatch_typed(context, command).await,
        OpsCommand::WebResultCache { session_id, clear } => {
            let reply =
                zen_agent_client::manage_web_result_cache(&context.client, session_id, clear)
                    .await
                    .map_err(|error| crate::output::CliError::from_client(&error))?;
            let data = serde_json::json!(&reply);
            let rendered = match reply.removed_entries {
                Some(removed) => format!(
                    "Web result cache for {}\nRemoved {removed} entries",
                    reply.workspace_id
                ),
                None => format!(
                    "Web result cache for {}\n{} entries, {} bytes",
                    reply.workspace_id, reply.entries, reply.bytes
                ),
            };
            Ok(super::CommandOutcome::success(super::CommandPayload::text(
                data, rendered,
            )))
        }
        OpsCommand::Diagnostics { command } => {
            super::diagnostics::dispatch_typed(context, command).await
        }
        OpsCommand::Stewardship { command } => {
            super::stewardship::dispatch_typed(context, command).await
        }
        OpsCommand::MemoryEvidence {
            workspace_id,
            goal_id,
            session_id,
            scope,
            limit,
        } => {
            super::memory::evidence(context, workspace_id, goal_id, session_id, scope, limit).await
        }
        OpsCommand::Memory { command } => super::memory::dispatch_typed(context, command).await,
        OpsCommand::Metrics { command } => match command {
            OpsMetricsCommand::Export {
                workspace,
                session,
                intent,
                since,
                until,
                json,
            } => {
                let report = zen_agent_client::export_ops_metrics(
                    context.client.endpoint().to_owned(),
                    zen_agent_client::OpsMetricsFilter {
                        workspace_id: workspace,
                        session_id: session,
                        intent_id: intent,
                        since,
                        until,
                    },
                )
                .await
                .map_err(|error| crate::output::CliError::from_client(&error))?;
                let human = crate::output::format_ops_metrics(&report);
                let legacy = if json {
                    Some(
                        crate::output::format_ops_metrics_json(&report)
                            .map_err(super::map_anyhow_error)?,
                    )
                } else {
                    None
                };
                super::snapshot_outcome(&report, human, legacy)
            }
        },
        OpsCommand::Execpolicy { command } => match command {
            OpsExecpolicyCommand::Inspect { json } => {
                let profile_dir = context
                    .profile_dir
                    .clone()
                    .unwrap_or_else(crate::config::default_profile_dir);
                dispatch_execpolicy_inspect(&profile_dir, json)
            }
        },
        OpsCommand::Workbench { command } => match command {
            OpsWorkbenchCommand::Status { json } => {
                let profile_dir = context
                    .profile_dir
                    .clone()
                    .unwrap_or_else(crate::config::default_profile_dir);
                dispatch_workbench_status(&profile_dir, json)
            }
            OpsWorkbenchCommand::Open { no_browser } => {
                let profile_dir = context
                    .profile_dir
                    .clone()
                    .unwrap_or_else(crate::config::default_profile_dir);
                dispatch_workbench_open(
                    profile_dir,
                    Some(context.client.endpoint().to_owned()),
                    no_browser,
                )
                .await
            }
        },
    }
}

pub(crate) async fn dispatch_local(
    profile_dir: &Path,
    endpoint: Option<String>,
    command: OpsCommand,
) -> CommandResult {
    match command {
        OpsCommand::Execpolicy { command: OpsExecpolicyCommand::Inspect { json } } => {
            dispatch_execpolicy_inspect(profile_dir, json)
        }
        OpsCommand::Workbench { command: OpsWorkbenchCommand::Status { json } } => {
            dispatch_workbench_status(profile_dir, json)
        }
        OpsCommand::Workbench { command: OpsWorkbenchCommand::Open { no_browser } } => {
            dispatch_workbench_open(profile_dir.to_path_buf(), endpoint, no_browser).await
        }
        _ => unreachable!("dispatch_local only handles offline ops commands"),
    }
}

async fn dispatch_workbench_open(
    profile_dir: std::path::PathBuf,
    endpoint: Option<String>,
    no_browser: bool,
) -> CommandResult {
    let report = tokio::task::spawn_blocking(move || {
        crate::workbench_open::open_workbench(&profile_dir, endpoint, no_browser)
    })
    .await
    .map_err(|err| super::map_anyhow_error(anyhow::anyhow!("workbench.open_join_error: {err}")))?
    .map_err(super::map_anyhow_error)?;
    let human = format!(
        "Workbench UI: url={} pid={} static_ui_enabled={} opened_browser={}\n",
        report.ui_url, report.pid, report.static_ui_enabled, report.opened_browser
    );
    super::snapshot_outcome(&report, human, None)
}

fn dispatch_execpolicy_inspect(profile_dir: &Path, json: bool) -> CommandResult {
    let loaded = zen_agent_adapters::load_execpolicy(profile_dir);
    let data = crate::output::execpolicy_inspect_json_value(&loaded);
    let human = crate::output::format_execpolicy_inspect(&loaded);
    let legacy = if json {
        Some(
            crate::output::format_execpolicy_inspect_json(&loaded)
                .map_err(super::map_anyhow_error)?,
        )
    } else {
        None
    };
    super::snapshot_outcome(&data, human, legacy)
}

#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize)]
pub struct WorkbenchStatusReport {
    pub configured: bool,
    pub enabled: bool,
    pub running: bool,
    pub pid: Option<u32>,
    pub pid_alive: bool,
    pub listen_address: Option<String>,
    pub base_url: Option<String>,
    pub static_ui_enabled: bool,
    pub ui_url: Option<String>,
    pub allowed_origins: Vec<String>,
    pub token_present: bool,
    pub runtime_file_permissions_ok: bool,
    pub diagnostics: Vec<String>,
}

#[derive(Debug, Default, serde::Deserialize)]
struct LocalWorkbenchServiceProfile {
    #[serde(default)]
    bind_address: Option<String>,
    #[serde(default)]
    auth: Option<LocalWorkbenchAuthProfile>,
    #[serde(default)]
    mobile_http: Option<LocalMobileHttpProfile>,
    #[serde(default)]
    local_workbench: Option<zen_agent_core::LocalWorkbenchProfileConfig>,
}

fn default_workbench_auth_mode() -> zen_agent_core::AuthMode {
    zen_agent_core::AuthMode::TeamEnforced
}

#[derive(Debug, serde::Deserialize)]
struct LocalWorkbenchAuthProfile {
    #[serde(default = "default_workbench_auth_mode")]
    mode: zen_agent_core::AuthMode,
}

#[derive(Debug, Default, serde::Deserialize)]
struct LocalMobileHttpProfile {
    #[serde(default)]
    enabled: bool,
    #[serde(default)]
    listen_address: Option<String>,
}

enum BoundedFileError {
    Symlink,
    NotRegular,
    TooLarge,
    Unreadable,
}

struct BoundedFile {
    bytes: Vec<u8>,
    metadata: std::fs::Metadata,
}

fn read_regular_file_bounded(
    path: &Path,
    max_bytes: u64,
) -> std::result::Result<Option<BoundedFile>, BoundedFileError> {
    let metadata = match std::fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err(BoundedFileError::Unreadable),
    };
    if zen_agent_adapters::is_symlink_or_reparse_metadata(&metadata) {
        return Err(BoundedFileError::Symlink);
    }
    if !metadata.is_file() {
        return Err(BoundedFileError::NotRegular);
    }
    if metadata.len() > max_bytes {
        return Err(BoundedFileError::TooLarge);
    }
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC);
    }
    let file = options.open(path).map_err(|error| {
        #[cfg(unix)]
        if error.raw_os_error() == Some(libc::ELOOP) {
            return BoundedFileError::Symlink;
        }
        let _ = error;
        BoundedFileError::Unreadable
    })?;
    let opened = file.metadata().map_err(|_| BoundedFileError::Unreadable)?;
    if zen_agent_adapters::is_symlink_or_reparse_metadata(&opened) {
        return Err(BoundedFileError::Symlink);
    }
    if !opened.is_file() {
        return Err(BoundedFileError::NotRegular);
    }
    if opened.len() > max_bytes {
        return Err(BoundedFileError::TooLarge);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if metadata.dev() != opened.dev() || metadata.ino() != opened.ino() {
            return Err(BoundedFileError::Symlink);
        }
    }
    let mut bytes = Vec::new();
    file.take(max_bytes + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| BoundedFileError::Unreadable)?;
    if bytes.len() as u64 > max_bytes {
        return Err(BoundedFileError::TooLarge);
    }
    Ok(Some(BoundedFile {
        bytes,
        metadata: opened,
    }))
}

fn load_workbench_service_profile(
    profile_dir: &Path,
) -> std::result::Result<Option<LocalWorkbenchServiceProfile>, &'static str> {
    let layout = zen_agent_client::LocalProfileLayout::from_profile_dir(profile_dir);
    let file = match read_regular_file_bounded(&layout.service_config_path, 1024 * 1024) {
        Ok(Some(file)) => file,
        Ok(None) => return Ok(None),
        Err(BoundedFileError::Symlink) => return Err("workbench.config_symlink_rejected"),
        Err(BoundedFileError::TooLarge) => return Err("workbench.config_too_large"),
        Err(BoundedFileError::NotRegular | BoundedFileError::Unreadable) => {
            return Err("workbench.config_invalid")
        }
    };
    let raw = String::from_utf8(file.bytes).map_err(|_| "workbench.config_invalid")?;
    if raw.trim().is_empty() {
        return Err("workbench.config_invalid");
    }
    let profile: LocalWorkbenchServiceProfile =
        serde_json::from_str(&raw).map_err(|_| "workbench.config_invalid")?;
    Ok(Some(profile))
}

struct ParsedWorkbenchRuntime {
    pid: u32,
    listen_address: SocketAddr,
    base_url: String,
    static_ui_enabled: bool,
    ui_url: Option<String>,
    allowed_origins: Vec<String>,
    token_present: bool,
}

fn parse_workbench_runtime_document(
    bytes: &[u8],
) -> std::result::Result<ParsedWorkbenchRuntime, &'static str> {
    let value: serde_json::Value =
        serde_json::from_slice(bytes).map_err(|_| "workbench.runtime_file_invalid")?;
    let object = value
        .as_object()
        .ok_or("workbench.runtime_file_invalid")?;
    match object.get("schema_version").and_then(serde_json::Value::as_str) {
        Some("zen.workbench.runtime/v1") => {}
        _ => return Err("workbench.runtime_schema_unsupported"),
    }
    let pid = object
        .get("pid")
        .and_then(serde_json::Value::as_u64)
        .filter(|pid| *pid >= 1 && *pid <= u32::MAX as u64)
        .ok_or("workbench.runtime_file_invalid")? as u32;
    let listen_address = object
        .get("listen_address")
        .and_then(serde_json::Value::as_str)
        .ok_or("workbench.runtime_file_invalid")?
        .parse::<SocketAddr>()
        .map_err(|_| "workbench.runtime_file_invalid")?;
    if !listen_address.ip().is_loopback() {
        return Err("workbench.non_loopback_listen_forbidden");
    }
    let expected_base_url = format!("http://{listen_address}/api/workbench/v1");
    let base_url = object
        .get("base_url")
        .and_then(serde_json::Value::as_str)
        .ok_or("workbench.runtime_file_invalid")?;
    if base_url != expected_base_url {
        return Err("workbench.runtime_file_invalid");
    }
    let static_ui_enabled = match object.get("static_ui_enabled") {
        None => false,
        Some(serde_json::Value::Bool(enabled)) => *enabled,
        Some(_) => return Err("workbench.runtime_file_invalid"),
    };
    let expected_ui_url = format!("http://{listen_address}/");
    let ui_url = match object.get("ui_url") {
        None | Some(serde_json::Value::Null) => {
            if static_ui_enabled {
                Some(expected_ui_url)
            } else {
                None
            }
        }
        Some(serde_json::Value::String(raw)) => {
            if raw != &expected_ui_url {
                return Err("workbench.runtime_file_invalid");
            }
            Some(raw.to_owned())
        }
        Some(_) => return Err("workbench.runtime_file_invalid"),
    };
    let raw_origins = object
        .get("allowed_origins")
        .and_then(serde_json::Value::as_array)
        .ok_or("workbench.runtime_file_invalid")?;
    if raw_origins.len() > 16 {
        return Err("workbench.runtime_file_invalid");
    }
    let mut allowed_origins = Vec::with_capacity(raw_origins.len());
    for origin in raw_origins {
        let raw = origin
            .as_str()
            .ok_or("workbench.runtime_file_invalid")?;
        let normalized = zen_agent_core::validate_local_workbench_origin(raw)
            .map_err(|_| "workbench.runtime_file_invalid")?;
        if !allowed_origins.contains(&normalized) {
            allowed_origins.push(normalized);
        }
    }
    let token_present = match object.get("bootstrap_token") {
        None => false,
        Some(serde_json::Value::String(token)) => !token.is_empty(),
        Some(_) => return Err("workbench.runtime_file_invalid"),
    };
    Ok(ParsedWorkbenchRuntime {
        pid,
        listen_address,
        base_url: base_url.to_owned(),
        static_ui_enabled,
        ui_url,
        allowed_origins,
        token_present,
    })
}

fn runtime_permissions_ok(metadata: &std::fs::Metadata) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        metadata.permissions().mode() & 0o777 == 0o600
    }
    #[cfg(not(unix))]
    {
        // Owner-only Windows ACL verification is not available in this offline
        // diagnostic; fail closed and report it as unverified rather than ok.
        let _ = metadata;
        false
    }
}

fn runtime_dir_permissions_ok(metadata: &std::fs::Metadata) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        metadata.permissions().mode() & 0o777 == 0o700
    }
    #[cfg(not(unix))]
    {
        let _ = metadata;
        true
    }
}

fn workbench_pid_is_alive(pid: u32) -> bool {
    if pid <= 1 {
        return false;
    }
    #[cfg(unix)]
    {
        // Only treat processes owned by the current user (`kill(pid, 0) == 0`)
        // as alive; EPERM indicates a process owned by another account (PID reuse).
        // SAFETY: `kill(pid, 0)` performs existence/permission probing without signaling.
        unsafe { libc::kill(pid as libc::pid_t, 0) == 0 }
    }
    #[cfg(not(unix))]
    {
        crate::daemon::process_is_alive(pid)
    }
}

fn inspect_workbench_status(profile_dir: &Path) -> WorkbenchStatusReport {
    let mut report = WorkbenchStatusReport::default();
    match load_workbench_service_profile(profile_dir) {
        Ok(Some(profile)) => {
            if let Some(config) = profile.local_workbench.as_ref() {
                report.configured = true;
                report.enabled = config.enabled;
                if config.enabled {
                    let mut config_parse_ok = true;
                    if profile
                        .auth
                        .as_ref()
                        .is_some_and(|auth| auth.mode == zen_agent_core::AuthMode::TeamEnforced)
                    {
                        report
                            .diagnostics
                            .push("workbench.team_edition_denied".to_owned());
                        config_parse_ok = false;
                    }
                    let bind = match profile.bind_address.as_deref() {
                        Some(raw) => match raw.parse::<SocketAddr>() {
                            Ok(address) => Some(address),
                            Err(_) => {
                                report
                                    .diagnostics
                                    .push("workbench.config_invalid".to_owned());
                                config_parse_ok = false;
                                None
                            }
                        },
                        None => Some(
                            "127.0.0.1:50051"
                                .parse::<SocketAddr>()
                                .expect("default service bind address"),
                        ),
                    };
                    let mobile = match profile
                        .mobile_http
                        .as_ref()
                        .filter(|mobile| mobile.enabled)
                    {
                        Some(mobile) => match mobile.listen_address.as_deref() {
                            Some(raw) => match raw.parse::<SocketAddr>() {
                                Ok(address) => Some(address),
                                Err(_) => {
                                    report
                                        .diagnostics
                                        .push("workbench.config_invalid".to_owned());
                                    config_parse_ok = false;
                                    None
                                }
                            },
                            None => {
                                report
                                    .diagnostics
                                    .push("workbench.config_invalid".to_owned());
                                config_parse_ok = false;
                                None
                            }
                        },
                        None => None,
                    };
                    if config_parse_ok {
                        match zen_agent_core::validate_local_workbench_profile(
                            config,
                            bind,
                            mobile,
                            Some(profile_dir),
                        ) {
                            Ok((address, origins, static_dir)) => {
                                report.listen_address = Some(address.to_string());
                                report.allowed_origins = origins;
                                report.base_url = Some(format!(
                                    "http://{address}/api/workbench/v1"
                                ));
                                report.static_ui_enabled = static_dir.is_some();
                                report.ui_url = static_dir
                                    .as_ref()
                                    .map(|_| format!("http://{address}/"));
                            }
                            Err(error) => report.diagnostics.push(error.to_string()),
                        }
                    }
                } else {
                    if let Ok(address) = config.listen_address.parse::<SocketAddr>() {
                        report.listen_address = Some(address.to_string());
                    }
                    if let Ok(origins) = config
                        .allowed_origins
                        .iter()
                        .map(|raw| zen_agent_core::validate_local_workbench_origin(raw))
                        .collect::<Result<Vec<_>, _>>()
                    {
                        report.allowed_origins = origins;
                    }
                }
            }
        }
        Ok(None) => {}
        Err(code) => report.diagnostics.push(code.to_owned()),
    }

    let runtime_dir = profile_dir.join("runtime");
    match std::fs::symlink_metadata(&runtime_dir) {
        Ok(meta) if zen_agent_adapters::is_symlink_or_reparse_metadata(&meta) => {
            report
                .diagnostics
                .push("workbench.runtime_dir_symlink_rejected".to_owned());
        }
        Ok(meta) if !meta.is_dir() => {
            report
                .diagnostics
                .push("workbench.runtime_dir_invalid".to_owned());
        }
        Ok(dir_meta) => {
            let dir_permissions_ok = runtime_dir_permissions_ok(&dir_meta);
            if !dir_permissions_ok {
                report
                    .diagnostics
                    .push("workbench.runtime_dir_permissions_insecure".to_owned());
            }
            let runtime_path = runtime_dir.join("workbench.json");
            match read_regular_file_bounded(&runtime_path, 16 * 1024) {
                Ok(None) => {}
                Ok(Some(file)) => {
                    let file_permissions_ok = runtime_permissions_ok(&file.metadata);
                    report.runtime_file_permissions_ok = file_permissions_ok && dir_permissions_ok;
                    if !file_permissions_ok {
                        #[cfg(unix)]
                        report
                            .diagnostics
                            .push("workbench.runtime_file_permissions_insecure".to_owned());
                        #[cfg(not(unix))]
                        report
                            .diagnostics
                            .push("workbench.runtime_file_permissions_unverified".to_owned());
                    }
                    match parse_workbench_runtime_document(&file.bytes) {
                        Ok(parsed) => {
                            report.pid = Some(parsed.pid);
                            report.pid_alive = workbench_pid_is_alive(parsed.pid);
                            report.running = report.pid_alive;
                            report.listen_address =
                                Some(parsed.listen_address.to_string());
                            report.base_url = Some(parsed.base_url);
                            report.static_ui_enabled = parsed.static_ui_enabled;
                            report.ui_url = parsed.ui_url;
                            report.allowed_origins = parsed.allowed_origins;
                            report.token_present = parsed.token_present;
                        }
                        Err(code) => report.diagnostics.push(code.to_owned()),
                    }
                }
                Err(error) => {
                    let code = match error {
                        BoundedFileError::Symlink => {
                            "workbench.runtime_file_symlink_rejected"
                        }
                        BoundedFileError::NotRegular => "workbench.runtime_file_invalid",
                        BoundedFileError::TooLarge => "workbench.runtime_file_too_large",
                        BoundedFileError::Unreadable => "workbench.runtime_file_unreadable",
                    };
                    report.diagnostics.push(code.to_owned());
                }
            }
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(_) => report
            .diagnostics
            .push("workbench.runtime_file_unreadable".to_owned()),
    }
    report
}

fn dispatch_workbench_status(profile_dir: &Path, json: bool) -> CommandResult {
    let report = inspect_workbench_status(profile_dir);
    let data = crate::output::workbench_status_json_value(&report);
    let human = crate::output::format_workbench_status(&report);
    let legacy = if json {
        Some(
            crate::output::format_workbench_status_json(&report)
                .map_err(super::map_anyhow_error)?,
        )
    } else {
        None
    };
    super::snapshot_outcome(&data, human, legacy)
}

pub(crate) async fn dispatch(context: &CommandContext, command: OpsCommand) -> Result<()> {
    debug_assert!(!matches!(command, OpsCommand::Doctor { .. }));
    dispatch_typed(context, command)
        .await
        .map(|_| ())
        .map_err(anyhow::Error::new)
}

#[cfg(test)]
mod workbench_status_tests {
    use std::path::Path;

    use clap::Parser;
    use serde_json::Value;

    use crate::args::Cli;
    use crate::dispatch::{run_cli_typed, OutputMode, RootOutcome};
    use crate::input::InvocationInput;
    use crate::launch::TerminalFacts;

    async fn run_status(profile: &Path, json: bool) -> (OutputMode, Value, String) {
        let profile_arg = profile.to_string_lossy().into_owned();
        let mut args = vec![
            "zen",
            "--profile-dir",
            profile_arg.as_str(),
            "ops",
            "workbench",
            "status",
        ];
        if json {
            args.push("--json");
        }
        let cli = Cli::try_parse_from(args).expect("parse ops workbench status");
        let execution = run_cli_typed(
            cli,
            InvocationInput::for_test(TerminalFacts::non_terminal(), None),
        )
        .await;
        let mode = execution.output;
        let RootOutcome::Command(result) = execution.outcome else {
            panic!("expected command outcome");
        };
        let outcome = result.expect("workbench status must succeed");
        (mode, outcome.payload.data, outcome.payload.human)
    }

    fn write_service_config(profile: &Path, enabled: bool) -> anyhow::Result<()> {
        std::fs::create_dir_all(profile)?;
        let config = serde_json::json!({
            "bind_address": "127.0.0.1:50051",
            "chat_model": {
                "provider": "stub",
                "api_key_env": "OPENAI_API_KEY"
            },
            "local_workbench": {
                "enabled": enabled,
                "listen_address": "127.0.0.1:43123",
                "allowed_origins": ["http://127.0.0.1:5173", "tauri://localhost"],
                "max_sse_connections": 8
            }
        });
        std::fs::write(profile.join("service.json"), serde_json::to_vec(&config)?)?;
        Ok(())
    }

    fn write_runtime_document(
        profile: &Path,
        pid: u32,
        token: &str,
        listen_address: &str,
    ) -> anyhow::Result<std::path::PathBuf> {
        let runtime_dir = profile.join("runtime");
        std::fs::create_dir_all(&runtime_dir)?;
        let path = runtime_dir.join("workbench.json");
        let document = serde_json::json!({
            "schema_version": "zen.workbench.runtime/v1",
            "pid": pid,
            "listen_address": listen_address,
            "base_url": format!("http://{listen_address}/api/workbench/v1"),
            "allowed_origins": ["http://127.0.0.1:5173", "tauri://localhost"],
            "bootstrap_token": token,
            "started_at": "2026-12-20T11:00:00Z"
        });
        std::fs::write(&path, serde_json::to_vec_pretty(&document)?)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&runtime_dir, std::fs::Permissions::from_mode(0o700))?;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))?;
        }
        Ok(path)
    }

    #[tokio::test]
    async fn ops_workbench_status_never_echoes_bootstrap_token_in_human_or_json(
    ) -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        let profile = dir.path().join("profile");
        write_service_config(&profile, true)?;
        let token = "deadbeef".repeat(8);
        let pid = std::process::id();
        write_runtime_document(&profile, pid, &token, "127.0.0.1:43123")?;

        let (mode, data, human) = run_status(&profile, false).await;
        assert_eq!(mode, OutputMode::Human);
        assert!(human.contains("configured=true"), "{human}");
        assert!(human.contains("enabled=true"), "{human}");
        assert!(human.contains("running=true"), "{human}");
        assert!(human.contains(&format!("pid={pid}")), "{human}");
        assert!(human.contains("pid_alive=true"), "{human}");
        assert!(
            human.contains("listen_address=127.0.0.1:43123"),
            "{human}"
        );
        assert!(
            human.contains("base_url=http://127.0.0.1:43123/api/workbench/v1"),
            "{human}"
        );
        assert!(
            human.contains("allowed_origins=http://127.0.0.1:5173,tauri://localhost"),
            "{human}"
        );
        assert!(human.contains("token_present=true"), "{human}");
        #[cfg(unix)]
        assert!(human.contains("runtime_file_permissions_ok=true"), "{human}");
        #[cfg(not(unix))]
        assert!(human.contains("runtime_file_permissions_ok=false"), "{human}");
        assert!(!human.contains(&token), "{human}");
        assert!(!human.contains("deadbeef"), "{human}");
        assert_eq!(data["configured"], true);
        assert_eq!(data["enabled"], true);
        assert_eq!(data["running"], true);
        assert_eq!(data["pid"], pid);
        assert_eq!(data["static_ui_enabled"], false);
        assert_eq!(data["ui_url"], Value::Null);

        let (mode, data, legacy) = run_status(&profile, true).await;
        assert_eq!(mode, OutputMode::Json);
        assert_eq!(data["configured"], true);
        assert_eq!(data["enabled"], true);
        assert_eq!(data["running"], true);
        assert_eq!(data["pid"], pid);
        assert_eq!(data["pid_alive"], true);
        assert_eq!(data["listen_address"], "127.0.0.1:43123");
        assert_eq!(data["base_url"], "http://127.0.0.1:43123/api/workbench/v1");
        assert_eq!(data["static_ui_enabled"], false);
        assert_eq!(data["ui_url"], Value::Null);
        assert_eq!(
            data["allowed_origins"],
            serde_json::json!(["http://127.0.0.1:5173", "tauri://localhost"])
        );
        assert_eq!(data["token_present"], true);
        #[cfg(unix)]
        {
            assert_eq!(data["runtime_file_permissions_ok"], true);
            assert_eq!(data["diagnostics"], serde_json::json!([]));
        }
        #[cfg(not(unix))]
        {
            assert_eq!(data["runtime_file_permissions_ok"], false);
            assert_eq!(
                data["diagnostics"],
                serde_json::json!(["workbench.runtime_file_permissions_unverified"])
            );
        }
        let rendered = format!("{data} {legacy}");
        assert!(!rendered.contains(&token), "{rendered}");
        assert!(!rendered.contains("deadbeef"), "{rendered}");
        assert!(!rendered.contains("bootstrap_token"), "{rendered}");
        assert!(!data.to_string().contains(&profile.to_string_lossy().into_owned()));
        Ok(())
    }

    #[tokio::test]
    async fn ops_workbench_status_reports_disabled_when_unconfigured() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        let unconfigured = dir.path().join("missing-profile");
        for json in [false, true] {
            let (_, data, text) = run_status(&unconfigured, json).await;
            assert_eq!(data["configured"], false);
            assert_eq!(data["enabled"], false);
            assert_eq!(data["running"], false);
            assert_eq!(data["pid"], Value::Null);
            assert_eq!(data["pid_alive"], false);
            assert_eq!(data["token_present"], false);
            assert_eq!(data["runtime_file_permissions_ok"], false);
            assert_eq!(data["diagnostics"], serde_json::json!([]));
            assert!(!text.contains("bootstrap_token"));
        }

        let disabled = dir.path().join("disabled-profile");
        write_service_config(&disabled, false)?;
        let (_, data, _) = run_status(&disabled, true).await;
        assert_eq!(data["configured"], true);
        assert_eq!(data["enabled"], false);
        assert_eq!(data["running"], false);
        assert_eq!(data["token_present"], false);
        assert_eq!(data["diagnostics"], serde_json::json!([]));

        let invalid = dir.path().join("invalid-profile");
        std::fs::create_dir_all(&invalid)?;
        std::fs::write(invalid.join("service.json"), "{not valid json")?;
        let (_, data, _) = run_status(&invalid, true).await;
        assert_eq!(data["configured"], false);
        assert_eq!(data["enabled"], false);
        let diagnostics = data["diagnostics"].as_array().expect("diagnostics");
        assert!(
            diagnostics
                .iter()
                .any(|value| value == "workbench.config_invalid"),
            "{data}"
        );
        Ok(())
    }

    #[tokio::test]
    async fn ops_workbench_status_rejects_oversized_or_symlink_runtime_file(
    ) -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        let oversized = dir.path().join("oversized-profile");
        std::fs::create_dir_all(oversized.join("runtime"))?;
        let oversized_token = "cafebabe".repeat(8);
        let document = serde_json::json!({
            "schema_version": "zen.workbench.runtime/v1",
            "pid": std::process::id(),
            "listen_address": "127.0.0.1:43123",
            "base_url": "http://127.0.0.1:43123/api/workbench/v1",
            "allowed_origins": ["http://127.0.0.1:5173"],
            "bootstrap_token": oversized_token,
            "started_at": "2026-12-20T11:00:00Z",
            "padding": "x".repeat(17 * 1024)
        });
        let oversized_path = oversized.join("runtime").join("workbench.json");
        std::fs::write(&oversized_path, serde_json::to_vec(&document)?)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(
                &oversized_path,
                std::fs::Permissions::from_mode(0o600),
            )?;
        }
        for json in [false, true] {
            let (_, data, human) = run_status(&oversized, json).await;
            assert_eq!(data["token_present"], false);
            assert_eq!(data["running"], false);
            let diagnostics = data["diagnostics"].as_array().expect("diagnostics");
            assert!(
                diagnostics
                    .iter()
                    .any(|value| value == "workbench.runtime_file_too_large"),
                "{data}"
            );
            let rendered = format!("{data} {human}");
            assert!(!rendered.contains(&oversized_token));
            assert!(!rendered.contains("padding"));
        }

        #[cfg(unix)]
        {
            use std::os::unix::fs::symlink;

            let symlinked = dir.path().join("symlink-profile");
            std::fs::create_dir_all(symlinked.join("runtime"))?;
            let outside = dir.path().join("outside-runtime.json");
            let symlink_token = "feedface".repeat(8);
            std::fs::write(
                &outside,
                serde_json::to_vec(&serde_json::json!({
                    "schema_version": "zen.workbench.runtime/v1",
                    "pid": std::process::id(),
                    "listen_address": "127.0.0.1:43123",
                    "base_url": "http://127.0.0.1:43123/api/workbench/v1",
                    "allowed_origins": [],
                    "bootstrap_token": symlink_token,
                    "started_at": "2026-12-20T11:00:00Z"
                }))?,
            )?;
            symlink(
                &outside,
                symlinked.join("runtime").join("workbench.json"),
            )?;
            let (_, data, human) = run_status(&symlinked, true).await;
            assert_eq!(data["token_present"], false);
            assert_eq!(data["running"], false);
            let diagnostics = data["diagnostics"].as_array().expect("diagnostics");
            assert!(
                diagnostics
                    .iter()
                    .any(|value| value == "workbench.runtime_file_symlink_rejected"),
                "{data}"
            );
            let rendered = format!("{data} {human}");
            assert!(!rendered.contains(&symlink_token));
            assert!(!rendered.contains("feedface"));

            let dir_linked = dir.path().join("dir-link-profile");
            std::fs::create_dir_all(&dir_linked)?;
            let outside_dir = dir.path().join("outside-runtime-dir");
            std::fs::create_dir_all(&outside_dir)?;
            std::fs::write(
                outside_dir.join("workbench.json"),
                serde_json::to_vec(&serde_json::json!({
                    "schema_version": "zen.workbench.runtime/v1",
                    "pid": std::process::id(),
                    "listen_address": "127.0.0.1:43123",
                    "base_url": "http://127.0.0.1:43123/api/workbench/v1",
                    "allowed_origins": [],
                    "bootstrap_token": symlink_token,
                    "started_at": "2026-12-20T11:00:00Z"
                }))?,
            )?;
            symlink(&outside_dir, dir_linked.join("runtime"))?;
            let (_, data, human) = run_status(&dir_linked, true).await;
            assert_eq!(data["token_present"], false);
            assert_eq!(data["running"], false);
            let diagnostics = data["diagnostics"].as_array().expect("diagnostics");
            assert!(
                diagnostics
                    .iter()
                    .any(|value| value == "workbench.runtime_dir_symlink_rejected"),
                "{data}"
            );
            assert!(!format!("{data} {human}").contains(&symlink_token));
        }
        Ok(())
    }

    #[tokio::test]
    async fn ops_workbench_status_validates_config_fail_closed_matrix() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        let base = serde_json::json!({
            "bind_address": "127.0.0.1:50051",
            "mobile_http": {
                "enabled": false,
                "listen_address": "127.0.0.1:60000"
            },
            "local_workbench": {
                "enabled": true,
                "listen_address": "127.0.0.1:43123",
                "allowed_origins": ["http://127.0.0.1:5173", "tauri://localhost"],
                "max_sse_connections": 8
            }
        });
        let mut cases = Vec::new();
        let mut config = base.clone();
        config["local_workbench"]["listen_address"] = serde_json::json!("0.0.0.0:8787");
        cases.push((config, "workbench.non_loopback_listen_forbidden"));
        let mut config = base.clone();
        config["local_workbench"]["allowed_origins"] = serde_json::json!([]);
        cases.push((config, "workbench.invalid_allowed_origin"));
        let mut config = base.clone();
        config["local_workbench"]["allowed_origins"] = serde_json::json!(["*"]);
        cases.push((config, "workbench.invalid_allowed_origin"));
        let mut config = base.clone();
        config["local_workbench"]["allowed_origins"] =
            serde_json::json!(["http://localhost:5173/app"]);
        cases.push((config, "workbench.invalid_allowed_origin"));
        let mut config = base.clone();
        config["local_workbench"]["allowed_origins"] =
            serde_json::json!(["http://evil.example:5173"]);
        cases.push((config, "workbench.invalid_allowed_origin"));
        for limit in [0, 17] {
            let mut config = base.clone();
            config["local_workbench"]["max_sse_connections"] = serde_json::json!(limit);
            cases.push((config, "workbench.invalid_sse_limit"));
        }
        let mut config = base.clone();
        config["local_workbench"]["allow_cookie_session"] = serde_json::json!(true);
        cases.push((config, "workbench.config_invalid"));
        let mut config = base.clone();
        config["bind_address"] = serde_json::json!("127.0.0.1:43123");
        cases.push((config, "workbench.listen_address_conflict"));
        let mut config = base.clone();
        config["mobile_http"]["enabled"] = serde_json::json!(true);
        config["mobile_http"]["listen_address"] = serde_json::json!("127.0.0.1:43123");
        cases.push((config, "workbench.listen_address_conflict"));

        for (index, (config, expected)) in cases.into_iter().enumerate() {
            let profile = dir.path().join(format!("case-{index}"));
            std::fs::create_dir_all(&profile)?;
            std::fs::write(
                profile.join("service.json"),
                serde_json::to_vec(&config)?,
            )?;
            let (_, data, human) = run_status(&profile, true).await;
            let diagnostics = data["diagnostics"].as_array().expect("diagnostics");
            assert!(
                diagnostics
                    .iter()
                    .any(|value| value.as_str() == Some(expected)),
                "case {index} expected {expected}: {data} {human}"
            );
            assert_eq!(data["running"], false);
            assert_eq!(data["token_present"], false);
        }

        let valid_profile = dir.path().join("valid-default-limit");
        std::fs::create_dir_all(&valid_profile)?;
        let mut valid = base.clone();
        valid["local_workbench"]
            .as_object_mut()
            .expect("object")
            .remove("max_sse_connections");
        std::fs::write(
            valid_profile.join("service.json"),
            serde_json::to_vec(&valid)?,
        )?;
        let (_, data, _) = run_status(&valid_profile, true).await;
        assert_eq!(data["configured"], true);
        assert_eq!(data["enabled"], true);
        assert_eq!(data["listen_address"], "127.0.0.1:43123");
        assert_eq!(data["diagnostics"], serde_json::json!([]));

        let runtime_profile = dir.path().join("runtime-non-loopback");
        write_service_config(&runtime_profile, true)?;
        let runtime_path = write_runtime_document(
            &runtime_profile,
            std::process::id(),
            &"deadbeef".repeat(8),
            "0.0.0.0:43123",
        )?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&runtime_path, std::fs::Permissions::from_mode(0o600))?;
        }
        let (_, data, _) = run_status(&runtime_profile, true).await;
        assert_eq!(data["running"], false);
        assert_eq!(data["token_present"], false);
        let diagnostics = data["diagnostics"].as_array().expect("diagnostics");
        assert!(
            diagnostics
                .iter()
                .any(|value| value == "workbench.non_loopback_listen_forbidden"),
            "{data}"
        );
        Ok(())
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn ops_workbench_status_flags_insecure_runtime_file_permissions() -> anyhow::Result<()> {
        use std::os::unix::fs::PermissionsExt;

        let dir = tempfile::tempdir()?;
        let profile = dir.path().join("profile");
        write_service_config(&profile, true)?;
        let token = "12345678".repeat(8);
        let path = write_runtime_document(&profile, std::process::id(), &token, "127.0.0.1:43123")?;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644))?;
        let (_, data, human) = run_status(&profile, true).await;
        assert_eq!(data["runtime_file_permissions_ok"], false);
        assert_eq!(data["token_present"], true);
        assert_eq!(data["running"], true);
        let diagnostics = data["diagnostics"].as_array().expect("diagnostics");
        assert!(
            diagnostics
                .iter()
                .any(|value| value == "workbench.runtime_file_permissions_insecure"),
            "{data}"
        );
        assert!(!format!("{data} {human}").contains(&token));

        // Reset file to 0600, widen runtime directory to 0755 -> must flag insecure dir.
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))?;
        std::fs::set_permissions(
            profile.join("runtime"),
            std::fs::Permissions::from_mode(0o755),
        )?;
        let (_, dir_data, _) = run_status(&profile, true).await;
        assert_eq!(dir_data["runtime_file_permissions_ok"], false);
        assert!(
            dir_data["diagnostics"]
                .as_array()
                .expect("diagnostics")
                .iter()
                .any(|value| value == "workbench.runtime_dir_permissions_insecure"),
            "{dir_data}"
        );
        Ok(())
    }

    #[tokio::test]
    async fn ops_workbench_status_flags_team_enforced_and_empty_service_config(
    ) -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;

        let team_profile = dir.path().join("team-profile");
        std::fs::create_dir_all(&team_profile)?;
        let team_config = serde_json::json!({
            "bind_address": "127.0.0.1:50051",
            "chat_model": { "provider": "stub", "api_key_env": "OPENAI_API_KEY" },
            "auth": {
                "mode": "team_enforced",
                "listen_address": "127.0.0.1:8080",
                "public_origin": "https://team.example.com",
                "oidc_issuer": "https://idp.example.com",
                "oidc_client_id": "zen-team",
                "oidc_client_secret_ref": "env:ZEN_OIDC_SECRET",
                "session_cookie_secret_ref": "env:ZEN_COOKIE_SECRET"
            },
            "local_workbench": {
                "enabled": true,
                "listen_address": "127.0.0.1:43123",
                "allowed_origins": ["http://127.0.0.1:5173"]
            }
        });
        std::fs::write(
            team_profile.join("service.json"),
            serde_json::to_vec(&team_config)?,
        )?;
        let (_, team_data, _) = run_status(&team_profile, true).await;
        assert!(
            team_data["diagnostics"]
                .as_array()
                .expect("diagnostics")
                .iter()
                .any(|value| value == "workbench.team_edition_denied"),
            "{team_data}"
        );

        let empty_profile = dir.path().join("empty-profile");
        std::fs::create_dir_all(&empty_profile)?;
        std::fs::write(empty_profile.join("service.json"), "   \n")?;
        let (_, empty_data, _) = run_status(&empty_profile, true).await;
        assert!(
            empty_data["diagnostics"]
                .as_array()
                .expect("diagnostics")
                .iter()
                .any(|value| value == "workbench.config_invalid"),
            "{empty_data}"
        );
        Ok(())
    }
}
