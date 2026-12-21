//! Shared shell input validation, approval presentation and backend selection.
mod docker;
mod native;
mod readonly;

pub(crate) use docker::rebuild_opaque_shell_staging;
use native::prepare_native_local_opaque_shell;
pub(crate) use readonly::command_classifies_read_only_locally;
use readonly::try_prepare_shell_read_only;

use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    sync::Arc,
};

use anyhow::{ensure, Result};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use tempfile::TempDir;
use time::{Duration, OffsetDateTime};
use zen_agent_domain::{
    ApprovalMode, ApprovalScope, ApprovalTtlPolicy, BackendKind, EnvironmentPolicy,
    EphemeralStagingSpec, ExecPolicy, ExecPolicyDecision, ExecutionIdentity, ExecutionMode,
    ExecutionOrigin, GrantCoverageRequest, GrantScope, GrantScopeInput, MountAccess, MountRule,
    NetworkMode, ProcessOperationKind, ProcessPolicy, ResourceBinding, ResourceIdentity,
    ResourceLimits, RiskAssessment, RiskClass, SandboxAttestation, SandboxExecRequest,
    SandboxExecutionPlan, SandboxExecutionPlanInput, SandboxRequestIdentity, SecurityDigest,
    SHELL_DEFAULT_TIMEOUT_SECS, SHELL_MAX_TIMEOUT_SECS,
};

const TOOL_NAME: &str = "native.shell.run";
const POLICY_REVISION: &str = "v0.20.0-opaque-shell-once-v1";
const SHELL_READ_ONLY_POLICY_REVISION: &str = "v0.31.0-shell-read-only-v1";
const COMMAND_LIMIT: usize = 4096;
const SHELL_WAIT_SECS_MAX: u64 = 60;

pub(crate) trait PathProbe: Send + Sync {
    fn path_var(&self) -> Option<String>;
}

pub(crate) struct OpaqueShellBuildContext {
    pub workspace_id: String,
    pub session_id: String,
    pub task_id: String,
    pub authorization_root: std::path::PathBuf,
    pub origin: ExecutionOrigin,
    pub attestation: SandboxAttestation,
    pub execpolicy: Option<Arc<ExecPolicy>>,
    pub ttl_policy: ApprovalTtlPolicy,
    pub now: OffsetDateTime,
    pub path_probe: Option<Arc<dyn PathProbe>>,
    pub team_enforced: bool,
}

/// Effective shell execution options parsed from a `native.shell.run` input.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ShellAsyncExecutionOptions {
    pub timeout_secs: u64,
    pub wait_secs: Option<u64>,
}

/// RAII owner for an ephemeral staging directory used during one-shot opaque
/// shell execution. Cleans up the directory when dropped.
pub(crate) struct EphemeralStagingGuard {
    path: PathBuf,
}

impl EphemeralStagingGuard {
    fn from_path(path: PathBuf) -> Self {
        Self { path }
    }
}

impl Drop for EphemeralStagingGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

pub(crate) struct PreparedOpaqueShell {
    pub plan: Arc<SandboxExecutionPlan>,
    pub exec: SandboxExecRequest,
    #[cfg_attr(not(test), allow(dead_code))]
    pub staging: Option<Arc<TempDir>>,
    pub staging_spec: Option<EphemeralStagingSpec>,
    pub execpolicy_family: Option<String>,
    pub reusable_candidate: Option<GrantScope>,
    pub reusable_coverage: Option<GrantCoverageRequest>,
}

pub(crate) fn opaque_shell_display_command(input_json: &str) -> Option<String> {
    let input = parse_shell_input(input_json).ok()?;
    let timeout_secs = input.effective_timeout_secs();
    let cwd = input.normalized_cwd;
    let mut display = if cwd == "." {
        input.command
    } else {
        format!("{} [cwd_relative: {cwd}]", input.command)
    };
    if timeout_secs != SHELL_DEFAULT_TIMEOUT_SECS {
        display.push_str(&format!(" [timeout_secs: {timeout_secs}]"));
    }
    Some(display)
}

pub(crate) fn opaque_shell_cwd_relative(input_json: &str) -> Option<String> {
    parse_shell_input(input_json)
        .ok()
        .map(|input| input.normalized_cwd)
}

pub(crate) fn shell_async_execution_options(
    input_json: &str,
) -> Result<ShellAsyncExecutionOptions> {
    let input = parse_shell_input(input_json)?;
    Ok(ShellAsyncExecutionOptions {
        timeout_secs: input.effective_timeout_secs(),
        wait_secs: input.wait_secs,
    })
}

pub(crate) fn shell_approval_display_command(
    input_json: &str,
    execpolicy_family: Option<&str>,
    execpolicy_digest: Option<&SecurityDigest>,
) -> Option<String> {
    let mut display = opaque_shell_display_command(input_json)?;
    if let Some(family) = execpolicy_family {
        display.push_str(&format!(" [classification: read (execpolicy: {family})]"));
        if let Some(digest) = execpolicy_digest {
            let prefix: String = digest.as_str().chars().take(19).collect();
            display.push_str(&format!(" [execpolicy_digest: {prefix}]"));
        }
    }
    Some(display)
}

pub(crate) fn prepare_opaque_shell(
    input_json: &str,
    context: OpaqueShellBuildContext,
) -> Result<PreparedOpaqueShell> {
    let backend = context.attestation.backend();
    if matches!(
        backend,
        BackendKind::LinuxNative | BackendKind::WindowsNative
    ) {
        if matches!(
            context.origin,
            ExecutionOrigin::LocalInteractive | ExecutionOrigin::Acp
        ) {
            if let Some(policy) = context.execpolicy.as_deref() {
                if let Some(prepared) =
                    try_prepare_shell_read_only(input_json, &context, backend, policy)?
                {
                    return Ok(prepared);
                }
            }
        }
        return prepare_native_local_opaque_shell(input_json, context, backend);
    }
    docker::prepare_docker_shell(input_json, context, backend)
}

#[cfg(test)]
fn parse_command(input_json: &str) -> Result<String> {
    parse_shell_input(input_json).map(|input| input.command)
}

pub(crate) fn shell_command_and_repeat_intent(input_json: &str) -> Result<(String, bool)> {
    let input = parse_shell_input(input_json)?;
    Ok((input.command, input.repeat_reason.is_some()))
}

fn opaque_shell_resource_limits() -> Result<ResourceLimits> {
    ResourceLimits::bounded_defaults()
        .with_output_limit(zen_agent_domain::SHELL_OFFLOAD_OUTPUT_MAX_BYTES)
}

fn resolve_native_cwd(auth_canonical: &Path, normalized: &str) -> Result<PathBuf> {
    if normalized == "." {
        return Ok(auth_canonical.to_path_buf());
    }
    let mut current = auth_canonical.to_path_buf();
    for part in normalized.split('/') {
        current.push(part);
        let meta = std::fs::symlink_metadata(&current)
            .map_err(|_| anyhow::anyhow!("opaque_shell.cwd_escape"))?;
        ensure!(
            !zen_agent_adapters::is_symlink_or_reparse_metadata(&meta) && meta.is_dir(),
            "opaque_shell.cwd_escape"
        );
    }
    let canonical =
        std::fs::canonicalize(&current).map_err(|_| anyhow::anyhow!("opaque_shell.cwd_escape"))?;
    ensure!(
        canonical.starts_with(auth_canonical),
        "opaque_shell.cwd_escape"
    );
    Ok(canonical)
}

fn parse_shell_input(input_json: &str) -> Result<OpaqueShellInput> {
    let mut input: OpaqueShellInput = serde_json::from_str(input_json)?;
    ensure!(
        !input.command.is_empty()
            && input.command.len() <= COMMAND_LIMIT
            && !input.command.chars().any(char::is_control),
        "opaque_shell.command_required"
    );
    if let Some(reason) = input.repeat_reason.as_deref() {
        ensure!(
            !reason.trim().is_empty()
                && reason.len() <= 200
                && !reason.chars().any(char::is_control),
            "opaque_shell.repeat_reason_invalid"
        );
    }
    if let Some(files) = input.workspace_files.as_deref() {
        ensure!(
            files.len() <= COMMAND_LIMIT && !files.chars().any(char::is_control),
            "opaque_shell.workspace_files_invalid"
        );
    }
    if let Some(timeout_secs) = input.timeout_secs {
        ensure!(
            (1..=SHELL_MAX_TIMEOUT_SECS).contains(&timeout_secs),
            "opaque_shell.timeout_invalid"
        );
    }
    if let Some(wait_secs) = input.wait_secs {
        ensure!(
            wait_secs <= SHELL_WAIT_SECS_MAX,
            "opaque_shell.wait_secs_invalid"
        );
    }
    input.normalized_cwd = zen_agent_domain::normalize_cwd_relative(input.cwd_relative.as_deref())?;
    Ok(input)
}

fn workspace_display(path: &Path) -> Result<String> {
    let text = path.to_string_lossy();
    let stripped = text
        .strip_prefix(r"\\?\")
        .unwrap_or(text.as_ref())
        .replace('\\', "/");
    let mut display = stripped;
    if display.len() >= 2 && display.as_bytes()[1] == b':' {
        display.replace_range(0..1, &display[0..1].to_ascii_uppercase());
    }
    if display.len() > 1 && display.ends_with('/') {
        display.pop();
    }
    ensure!(!display.is_empty(), "opaque_shell.workspace_required");
    Ok(display)
}

fn opaque_shell_action_digest(
    command: &str,
    normalized_cwd: &str,
    timeout_secs: u64,
) -> Result<SecurityDigest> {
    if timeout_secs != SHELL_DEFAULT_TIMEOUT_SECS {
        let mut hasher = Sha256::new();
        hasher.update(b"zen-agent/opaque-shell-action/v3");
        hasher.update([0]);
        for value in [command, normalized_cwd] {
            hasher.update((value.len() as u64).to_be_bytes());
            hasher.update(value.as_bytes());
        }
        hasher.update(timeout_secs.to_be_bytes());
        return SecurityDigest::parse(format!("sha256:{:x}", hasher.finalize()));
    }
    if normalized_cwd == "." {
        return digest_text("zen-agent/opaque-shell-action/v1", command);
    }
    let mut hasher = Sha256::new();
    hasher.update(b"zen-agent/opaque-shell-action/v2");
    hasher.update([0]);
    for value in [command, normalized_cwd] {
        hasher.update((value.len() as u64).to_be_bytes());
        hasher.update(value.as_bytes());
    }
    SecurityDigest::parse(format!("sha256:{:x}", hasher.finalize()))
}

fn ensure_shell_async_options_supported(
    input: &OpaqueShellInput,
    context: &OpaqueShellBuildContext,
    backend: BackendKind,
) -> Result<()> {
    if !input.requests_async_options() {
        return Ok(());
    }
    let native_local = matches!(
        backend,
        BackendKind::LinuxNative | BackendKind::WindowsNative
    );
    let origin_allowed = matches!(
        context.origin,
        ExecutionOrigin::LocalInteractive | ExecutionOrigin::Acp
    );
    ensure!(
        native_local && origin_allowed && !context.team_enforced,
        "opaque_shell.async_unsupported"
    );
    Ok(())
}

fn digest_text(domain: &str, value: &str) -> Result<SecurityDigest> {
    let mut hasher = Sha256::new();
    hasher.update(domain.as_bytes());
    hasher.update([0]);
    hasher.update((value.len() as u64).to_be_bytes());
    hasher.update(value.as_bytes());
    SecurityDigest::parse(format!("sha256:{:x}", hasher.finalize()))
}

fn digest_bytes(bytes: &[u8]) -> Result<SecurityDigest> {
    SecurityDigest::parse(format!("sha256:{:x}", Sha256::digest(bytes)))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct OpaqueShellInput {
    command: String,
    #[serde(default)]
    repeat_reason: Option<String>,
    #[serde(default)]
    workspace_files: Option<String>,
    #[serde(default)]
    cwd_relative: Option<String>,
    #[serde(default)]
    timeout_secs: Option<u64>,
    #[serde(default)]
    wait_secs: Option<u64>,
    #[serde(skip)]
    normalized_cwd: String,
}

impl OpaqueShellInput {
    fn effective_timeout_secs(&self) -> u64 {
        self.timeout_secs.unwrap_or(SHELL_DEFAULT_TIMEOUT_SECS)
    }

    fn requests_async_options(&self) -> bool {
        self.wait_secs.is_some()
            || self.effective_timeout_secs() > SHELL_DEFAULT_TIMEOUT_SECS
    }
}

#[cfg(test)]
mod tests;
