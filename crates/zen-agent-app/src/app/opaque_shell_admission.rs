//! Once-only opaque shell admission for `native.shell.run`.
//!
//! The plan is a fresh Docker one-shot. It does not carry a reusable grant,
//! so a constrained-snapshot session grant cannot cover a later shell call.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    sync::Arc,
};

use anyhow::{ensure, Result};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use tempfile::TempDir;
use zen_agent_domain::{
    ApprovalMode, ApprovalScope, BackendKind, EnvironmentPolicy, EphemeralStagingSpec,
    ExecutionIdentity, ExecutionMode, ExecutionOrigin, MountAccess, MountRule, NetworkMode,
    ProcessOperationKind, ProcessPolicy, ResourceBinding, ResourceIdentity, ResourceLimits,
    RiskAssessment, RiskClass, SandboxAttestation, SandboxExecRequest, SandboxExecutionPlan,
    SandboxExecutionPlanInput, SandboxRequestIdentity, SecurityDigest,
};

const TOOL_NAME: &str = "native.shell.run";
const POLICY_REVISION: &str = "v0.20.0-opaque-shell-once-v1";
const COMMAND_LIMIT: usize = 4096;

pub(crate) struct OpaqueShellBuildContext {
    pub workspace_id: String,
    pub session_id: String,
    pub task_id: String,
    pub authorization_root: std::path::PathBuf,
    pub origin: ExecutionOrigin,
    pub attestation: SandboxAttestation,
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
}

pub(crate) fn opaque_shell_display_command(input_json: &str) -> Option<String> {
    let input = parse_shell_input(input_json).ok()?;
    let cwd = input.normalized_cwd;
    if cwd == "." {
        Some(input.command)
    } else {
        Some(format!("{} [cwd_relative: {cwd}]", input.command))
    }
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
        return prepare_native_local_opaque_shell(input_json, context, backend);
    }
    ensure!(
        backend == BackendKind::Docker,
        "opaque_shell.docker_required"
    );
    let input = parse_shell_input(input_json)?;
    let command = input.command.clone();
    let normalized_cwd = input.normalized_cwd.clone();
    let (layout, staging) = layout_opaque_shell(
        &context.authorization_root,
        input.workspace_files.as_deref(),
    )?;
    let root_display = workspace_display(&layout.authorization)?;
    let executable_display = workspace_display(&layout.executable)?;
    let staging_spec = EphemeralStagingSpec {
        staging_dir_path: layout.authorization.clone(),
        authorization_root: context.authorization_root.clone(),
        workspace_files: input.workspace_files.clone(),
        expected_tree_digest: layout.tree_digest.clone(),
        expected_executable_digest: layout.executable_digest.clone(),
    };
    let action_digest = opaque_shell_action_digest(&command, &normalized_cwd)?;
    let tool_digest = digest_text("zen-agent/opaque-shell-tool/v1", TOOL_NAME)?;
    let workspace = ResourceBinding::new(
        root_display,
        ResourceIdentity::snapshot(layout.tree_digest)?,
    )?;
    let working_directory = if normalized_cwd == "." {
        workspace.clone()
    } else {
        let cwd_canonical = resolve_native_cwd(&layout.authorization, &normalized_cwd)?;
        let (cwd_digest, _, _) = zen_agent_adapters::measure_snapshot_tree(&cwd_canonical)
            .map_err(|_| anyhow::anyhow!("opaque_shell.cwd_escape"))?;
        ResourceBinding::new(
            workspace_display(&cwd_canonical)?,
            ResourceIdentity::snapshot(cwd_digest)?,
        )?
    };
    let executable = ResourceBinding::new(
        executable_display,
        ResourceIdentity::snapshot(layout.executable_digest)?,
    )?;
    let argv = vec![
        "/.zen-bundle/zen-shell".to_owned(),
        "-c".to_owned(),
        command,
    ];
    let resources = opaque_shell_resource_limits()?;
    let exec = SandboxExecRequest::new(argv.clone(), Vec::new(), resources.max_output_bytes())?;
    let request_identity = SandboxRequestIdentity::from_normalized(&argv, digest_bytes(&[])?, 0)?;
    let plan = Arc::new(SandboxExecutionPlan::new(SandboxExecutionPlanInput {
        execution_id: ExecutionIdentity::new(),
        schema_revision: 1,
        policy_revision: POLICY_REVISION.to_owned(),
        workspace_id: context.workspace_id,
        session_id: context.session_id,
        task_id: context.task_id,
        origin: context.origin,
        tool_name: TOOL_NAME.to_owned(),
        tool_descriptor_digest: tool_digest,
        backend: BackendKind::Docker,
        backend_version: context.attestation.backend_version().to_owned(),
        backend_attestation_digest: context.attestation.attestation_digest().clone(),
        authorization_root: workspace.clone(),
        working_directory,
        executable,
        inputs: Vec::new(),
        request_identity,
        mounts: vec![MountRule::new(
            workspace,
            "/workspace",
            MountAccess::ReadOnly,
            None,
            None,
        )?],
        network: NetworkMode::None,
        environment: EnvironmentPolicy::empty(),
        environment_values: BTreeMap::new(),
        resources,
        process: ProcessPolicy {
            operation: ProcessOperationKind::OpaqueShell,
            mode: ExecutionMode::OneShot,
            allow_children: true,
            kill_process_tree: true,
        },
        process_session_ttl_seconds: None,
        normalized_action_digest: action_digest,
        risk: RiskAssessment::new(
            [RiskClass::ProcessExecute, RiskClass::WorkspaceWrite],
            ["sandbox.opaque_shell"],
        )?,
        approval_mode: ApprovalMode::ApproveOnce,
        legal_approval_scopes: BTreeSet::from([ApprovalScope::Once]),
        required_controls: context.attestation.supported_controls().clone(),
    })?);
    context.attestation.verify_plan(&plan)?;
    Ok(PreparedOpaqueShell {
        plan,
        exec,
        staging: Some(staging),
        staging_spec: Some(staging_spec),
    })
}

fn prepare_native_local_opaque_shell(
    input_json: &str,
    context: OpaqueShellBuildContext,
    backend: BackendKind,
) -> Result<PreparedOpaqueShell> {
    ensure!(
        matches!(
            context.origin,
            ExecutionOrigin::LocalInteractive | ExecutionOrigin::Acp
        ),
        "opaque_shell.docker_required"
    );
    let input = parse_shell_input(input_json)?;
    let command = input.command;
    let normalized_cwd = input.normalized_cwd;
    let auth_canonical = std::fs::canonicalize(&context.authorization_root)?;
    ensure!(
        auth_canonical.is_dir(),
        "opaque_shell.workspace_not_directory"
    );
    let shell_path = std::fs::canonicalize(zen_agent_adapters::default_native_shell_executable())?;
    let root_display = workspace_display(&auth_canonical)?;
    let exec_display = workspace_display(&shell_path)?;
    let workspace = ResourceBinding::new(
        root_display,
        zen_agent_adapters::inspect_native_resource_identity(&auth_canonical, backend)?,
    )?;
    let working_directory = if normalized_cwd == "." {
        workspace.clone()
    } else {
        let cwd_canonical = resolve_native_cwd(&auth_canonical, &normalized_cwd)?;
        ResourceBinding::new(
            workspace_display(&cwd_canonical)?,
            zen_agent_adapters::inspect_native_resource_identity(&cwd_canonical, backend)?,
        )?
    };
    let executable = ResourceBinding::new(
        exec_display.clone(),
        zen_agent_adapters::inspect_native_resource_identity(&shell_path, backend)?,
    )?;
    let flag = match backend {
        BackendKind::WindowsNative => "/C",
        _ => "-c",
    };
    let argv = vec![exec_display, flag.to_owned(), command.clone()];
    let resources = opaque_shell_resource_limits()?;
    let exec = SandboxExecRequest::new(argv.clone(), Vec::new(), resources.max_output_bytes())?;
    let request_identity = SandboxRequestIdentity::from_normalized(&argv, digest_bytes(&[])?, 0)?;
    let action_digest = opaque_shell_action_digest(&command, &normalized_cwd)?;
    let tool_digest = digest_text("zen-agent/opaque-shell-tool/v1", TOOL_NAME)?;
    let plan = Arc::new(SandboxExecutionPlan::new(SandboxExecutionPlanInput {
        execution_id: ExecutionIdentity::new(),
        schema_revision: 1,
        policy_revision: POLICY_REVISION.to_owned(),
        workspace_id: context.workspace_id,
        session_id: context.session_id,
        task_id: context.task_id,
        origin: context.origin,
        tool_name: TOOL_NAME.to_owned(),
        tool_descriptor_digest: tool_digest,
        backend,
        backend_version: context.attestation.backend_version().to_owned(),
        backend_attestation_digest: context.attestation.attestation_digest().clone(),
        authorization_root: workspace.clone(),
        working_directory,
        executable,
        inputs: Vec::new(),
        request_identity,
        mounts: vec![MountRule::new(
            workspace,
            "/workspace",
            MountAccess::ReadWrite,
            Some(resources.scratch_bytes()),
            Some(10_000),
        )?],
        network: NetworkMode::None,
        environment: EnvironmentPolicy::empty(),
        environment_values: BTreeMap::new(),
        resources,
        process: ProcessPolicy {
            operation: ProcessOperationKind::OpaqueShell,
            mode: ExecutionMode::OneShot,
            allow_children: true,
            kill_process_tree: true,
        },
        process_session_ttl_seconds: None,
        normalized_action_digest: action_digest,
        risk: RiskAssessment::new(
            [RiskClass::ProcessExecute, RiskClass::WorkspaceWrite],
            ["sandbox.opaque_shell"],
        )?,
        approval_mode: ApprovalMode::ApproveOnce,
        legal_approval_scopes: BTreeSet::from([ApprovalScope::Once]),
        required_controls: context.attestation.supported_controls().clone(),
    })?);
    context.attestation.verify_plan(&plan)?;
    Ok(PreparedOpaqueShell {
        plan,
        exec,
        staging: None,
        staging_spec: None,
    })
}

/// Re-verifies an existing opaque-shell staging directory or safely rebuilds it
/// from `spec.authorization_root` after a process restart. Any workspace drift,
/// symlink, or digest mismatch fails closed and cleans up the partial directory.
pub(crate) fn rebuild_opaque_shell_staging(
    spec: &EphemeralStagingSpec,
) -> Result<EphemeralStagingGuard> {
    spec.validate()?;
    ensure!(
        !shell_trampoline_bytes().is_empty(),
        "opaque_shell.trampoline_required"
    );
    if let Ok(meta) = std::fs::symlink_metadata(&spec.staging_dir_path) {
        if meta.file_type().is_symlink() || !meta.is_dir() {
            anyhow::bail!("approval.recovery.rebuild_failed_rerequest_required");
        }
        let layout = finish_layout(&spec.staging_dir_path)
            .map_err(|_| anyhow::anyhow!("approval.recovery.rebuild_failed_rerequest_required"))?;
        if layout.tree_digest != spec.expected_tree_digest
            || layout.executable_digest != spec.expected_executable_digest
        {
            anyhow::bail!("approval.recovery.rebuild_failed_rerequest_required");
        }
        return Ok(EphemeralStagingGuard::from_path(
            spec.staging_dir_path.clone(),
        ));
    }

    if !spec.authorization_root.is_dir() {
        anyhow::bail!("approval.recovery.rebuild_failed_rerequest_required");
    }
    std::fs::create_dir(&spec.staging_dir_path)
        .map_err(|_| anyhow::anyhow!("approval.recovery.rebuild_failed_rerequest_required"))?;
    let rebuild = (|| -> Result<()> {
        populate_staging_dir(
            &spec.authorization_root,
            spec.workspace_files.as_deref(),
            &spec.staging_dir_path,
        )?;
        let layout = finish_layout(&spec.staging_dir_path)?;
        ensure!(
            layout.tree_digest == spec.expected_tree_digest
                && layout.executable_digest == spec.expected_executable_digest,
            "approval.recovery.rebuild_failed_rerequest_required"
        );
        Ok(())
    })();
    if rebuild.is_err() {
        let _ = std::fs::remove_dir_all(&spec.staging_dir_path);
        anyhow::bail!("approval.recovery.rebuild_failed_rerequest_required");
    }
    Ok(EphemeralStagingGuard::from_path(
        spec.staging_dir_path.clone(),
    ))
}

const SNAPSHOT_BYTE_LIMIT: u64 = 1024 * 1024;
const SNAPSHOT_ENTRY_LIMIT: u64 = 10_000;
const BUNDLE_ENTRY: &str = "zen-shell";

struct OpaqueShellLayout {
    authorization: PathBuf,
    executable: PathBuf,
    tree_digest: SecurityDigest,
    executable_digest: SecurityDigest,
}

fn shell_trampoline_bytes() -> &'static [u8] {
    include_bytes!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../packaging/sandbox/v0.20.0/zen-shell-linux-amd64"
    ))
}

fn layout_opaque_shell(
    workspace: &Path,
    workspace_files: Option<&str>,
) -> Result<(OpaqueShellLayout, Arc<TempDir>)> {
    ensure!(
        !shell_trampoline_bytes().is_empty(),
        "opaque_shell.trampoline_required"
    );
    let staging = Arc::new(
        tempfile::Builder::new()
            .prefix("zen-agent-opaque-shell-")
            .tempdir()?,
    );
    populate_staging_dir(workspace, workspace_files, staging.path())?;
    Ok((finish_layout(staging.path())?, staging))
}

fn populate_staging_dir(
    workspace: &Path,
    workspace_files: Option<&str>,
    staging_path: &Path,
) -> Result<()> {
    if stage_complete_workspace(workspace, staging_path)? {
        return Ok(());
    }
    let workspace_files = workspace_files
        .ok_or_else(|| anyhow::anyhow!("opaque_shell.workspace_projection_requires_files"))?;
    let referenced = referenced_files(workspace, workspace_files)?;
    let mut remaining = SNAPSHOT_BYTE_LIMIT
        .saturating_sub(u64::try_from(shell_trampoline_bytes().len()).unwrap_or(u64::MAX))
        .saturating_sub(1024);
    for relative in &referenced {
        let size = std::fs::symlink_metadata(workspace.join(relative))?.len();
        ensure!(size <= remaining, "opaque_shell.workspace_too_large");
        remaining -= size;
    }
    zen_agent_adapters::copy_bounded_snapshot_inputs(
        workspace,
        staging_path,
        Some(&referenced),
        SNAPSHOT_BYTE_LIMIT
            .saturating_sub(u64::try_from(shell_trampoline_bytes().len()).unwrap_or(u64::MAX))
            .saturating_sub(1024),
        SNAPSHOT_ENTRY_LIMIT.saturating_sub(4),
    )?;
    install_bundle(staging_path)?;
    Ok(())
}

fn stage_complete_workspace(workspace: &Path, staging: &Path) -> Result<bool> {
    let bundle_bytes = u64::try_from(shell_trampoline_bytes().len()).unwrap_or(u64::MAX);
    if !workspace_fits_snapshot_limit(workspace, bundle_bytes) {
        return Ok(false);
    }
    let Some((_, bytes, entries)) = measured_tree(workspace)? else {
        return Ok(false);
    };
    if bytes.saturating_add(bundle_bytes).saturating_add(1024) > SNAPSHOT_BYTE_LIMIT
        || entries.saturating_add(4) > SNAPSHOT_ENTRY_LIMIT
    {
        return Ok(false);
    }
    zen_agent_adapters::copy_bounded_snapshot_inputs(
        workspace,
        staging,
        None,
        SNAPSHOT_BYTE_LIMIT
            .saturating_sub(bundle_bytes)
            .saturating_sub(1024),
        SNAPSHOT_ENTRY_LIMIT.saturating_sub(4),
    )?;
    install_bundle(staging)?;
    Ok(true)
}

fn workspace_fits_snapshot_limit(workspace: &Path, bundle_bytes: u64) -> bool {
    let mut bytes = bundle_bytes.saturating_add(if bundle_bytes == 0 { 0 } else { 1024 });
    let mut entries = if bundle_bytes == 0 { 0 } else { 4_u64 };
    let mut pending = vec![workspace.to_path_buf()];
    while let Some(directory) = pending.pop() {
        let Ok(children) = std::fs::read_dir(&directory) else {
            return false;
        };
        for child in children {
            let Ok(child) = child else {
                return false;
            };
            entries = entries.saturating_add(1);
            if entries > SNAPSHOT_ENTRY_LIMIT {
                return false;
            }
            let path = child.path();
            let Ok(metadata) = std::fs::symlink_metadata(&path) else {
                return false;
            };
            if metadata.is_dir() {
                pending.push(path);
            } else if metadata.is_file() {
                bytes = bytes.saturating_add(metadata.len());
                if bytes > SNAPSHOT_BYTE_LIMIT {
                    return false;
                }
            } else {
                return false;
            }
        }
    }
    true
}

fn finish_layout(root: &Path) -> Result<OpaqueShellLayout> {
    let authorization = std::fs::canonicalize(root)?;
    let executable = authorization.join(".zen-opaque-shell").join(BUNDLE_ENTRY);
    let Some((tree_digest, bytes, entries)) = measured_tree(&authorization)? else {
        anyhow::bail!("opaque_shell.workspace_too_large");
    };
    ensure!(
        bytes <= SNAPSHOT_BYTE_LIMIT && entries <= SNAPSHOT_ENTRY_LIMIT,
        "opaque_shell.workspace_too_large"
    );
    let executable_digest = SecurityDigest::parse(format!(
        "sha256:{:x}",
        Sha256::digest(std::fs::read(&executable)?)
    ))?;
    Ok(OpaqueShellLayout {
        authorization,
        executable,
        tree_digest,
        executable_digest,
    })
}

fn measured_tree(root: &Path) -> Result<Option<(SecurityDigest, u64, u64)>> {
    match zen_agent_adapters::measure_snapshot_tree(root) {
        Ok((digest, bytes, entries)) => Ok(Some((digest, bytes, entries))),
        Err(_) => Ok(None),
    }
}

fn install_bundle(root: &Path) -> Result<()> {
    let directory = root.join(".zen-opaque-shell");
    std::fs::create_dir_all(&directory)?;
    let bytes = shell_trampoline_bytes();
    let digest = format!("sha256:{:x}", Sha256::digest(bytes));
    let entry = directory.join(BUNDLE_ENTRY);
    std::fs::write(&entry, bytes)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&directory, std::fs::Permissions::from_mode(0o755))?;
        std::fs::set_permissions(&entry, std::fs::Permissions::from_mode(0o755))?;
    }
    let manifest = serde_json::json!({
        "schema_revision": "v0.20.0-workload-bundle-v1",
        "platform": "linux",
        "entry": BUNDLE_ENTRY,
        "entry_sha256": digest,
        "interpreter": null,
        "dependencies": []
    });
    std::fs::write(
        directory.join("manifest.json"),
        serde_json::to_vec(&manifest)?,
    )?;
    Ok(())
}

fn referenced_files(workspace: &Path, workspace_files: &str) -> Result<Vec<PathBuf>> {
    let root = std::fs::canonicalize(workspace)?;
    let mut files = Vec::new();
    for token in shell_words_for_paths(workspace_files)? {
        let token = token.as_str();
        let relative = token.strip_prefix("./").unwrap_or(token);
        ensure!(
            !relative.is_empty()
                && !relative.starts_with('/')
                && !relative.contains('\\')
                && !relative.contains(':')
                && !relative
                    .split('/')
                    .any(|part| part.is_empty() || part == ".."),
            "opaque_shell.workspace_files_invalid"
        );
        let source = workspace.join(relative);
        let metadata = std::fs::symlink_metadata(&source)?;
        ensure!(
            metadata.is_file() && !metadata.file_type().is_symlink(),
            "opaque_shell.workspace_files_invalid"
        );
        let canonical = std::fs::canonicalize(&source)?;
        ensure!(
            canonical == root.join(relative),
            "opaque_shell.workspace_files_invalid"
        );
        files.push(PathBuf::from(relative));
    }
    Ok(files)
}

fn shell_words_for_paths(command: &str) -> Result<Vec<String>> {
    let mut words = Vec::new();
    let mut word = String::new();
    let mut quote = None;
    let mut escaped = false;
    for character in command.chars() {
        if escaped {
            word.push(character);
            escaped = false;
        } else if character == '\\' && quote != Some('\'') {
            escaped = true;
        } else if quote == Some(character) {
            quote = None;
        } else if quote.is_none() && matches!(character, '\'' | '"') {
            quote = Some(character);
        } else if quote.is_none() && character.is_whitespace() {
            if !word.is_empty() {
                words.push(std::mem::take(&mut word));
            }
        } else {
            word.push(character);
        }
    }
    if !word.is_empty() {
        words.push(word);
    }
    ensure!(
        quote.is_none() && !escaped,
        "opaque_shell.workspace_files_invalid"
    );
    Ok(words)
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
    let canonical = std::fs::canonicalize(&current)
        .map_err(|_| anyhow::anyhow!("opaque_shell.cwd_escape"))?;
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
    input.normalized_cwd =
        zen_agent_domain::normalize_cwd_relative(input.cwd_relative.as_deref())?;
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

fn opaque_shell_action_digest(command: &str, normalized_cwd: &str) -> Result<SecurityDigest> {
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
    #[serde(skip)]
    normalized_cwd: String,
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;
    use zen_agent_domain::{BackendGeneration, CapabilitySet, SandboxControl};

    #[test]
    fn opaque_shell_plan_is_once_only_and_command_bound() {
        let prepared = prepare_opaque_shell(
            r#"{"command":"echo hello"}"#,
            context(ExecutionOrigin::LocalInteractive),
        )
        .expect("opaque shell plan");
        let plan = prepared.plan.as_ref();
        assert_eq!(plan.tool_name(), TOOL_NAME);
        assert_eq!(plan.process().operation, ProcessOperationKind::OpaqueShell);
        assert_eq!(plan.process().mode, ExecutionMode::OneShot);
        assert_eq!(plan.approval_mode(), ApprovalMode::ApproveOnce);
        assert_eq!(
            plan.legal_approval_scopes(),
            &BTreeSet::from([ApprovalScope::Once])
        );
        assert!(plan.risk().classes().contains(&RiskClass::WorkspaceWrite));
        assert_eq!(
            prepared.exec.argv(),
            [
                "/.zen-bundle/zen-shell".to_owned(),
                "-c".to_owned(),
                "echo hello".to_owned()
            ]
        );
        let bundle =
            PathBuf::from(plan.authorization_root().display_path()).join(".zen-opaque-shell");
        let manifest =
            zen_agent_sandbox_protocol::WorkloadBundleManifest::load_and_verify_linux_abi(
                &bundle,
                "linux/amd64",
            )
            .expect("opaque shell bundle");
        assert_eq!(manifest.entry, "zen-shell");
        assert!(manifest.interpreter.is_none());
        assert!(manifest.dependencies.is_empty());
        assert_eq!(
            plan.executable()
                .resource_identity()
                .content_digest()
                .map(|digest| digest.as_str()),
            Some(manifest.entry_sha256.as_str())
        );
        assert_ne!(
            plan.authorization_root().display_path(),
            workspace_display(&canonical_root()).expect("display")
        );
        let other = prepare_opaque_shell(
            r#"{"command":"echo other"}"#,
            context(ExecutionOrigin::LocalInteractive),
        )
        .expect("second command");
        assert_ne!(
            plan.normalized_action_digest(),
            other.plan.normalized_action_digest()
        );
        match prepare_opaque_shell(
            r#"{"command":""}"#,
            context(ExecutionOrigin::LocalInteractive),
        ) {
            Err(error) => assert!(error.to_string().contains("opaque_shell.command_required")),
            Ok(_) => panic!("empty command"),
        }
        assert!(prepare_opaque_shell(
            r#"{"command":"echo hello","extra":1}"#,
            context(ExecutionOrigin::LocalInteractive),
        )
        .is_err());
        assert!(prepare_opaque_shell(
            r#"{"command":"echo hello"}"#,
            context(ExecutionOrigin::RemoteHttp),
        )
        .is_err());
    }

    #[test]
    fn explicit_shell_rerun_reason_does_not_change_command_binding() {
        let command = r#"{"command":"echo hello","repeat_reason":"Check whether output changed"}"#;
        assert_eq!(parse_command(command).expect("valid rerun"), "echo hello");
        assert!(parse_command(r#"{"command":"echo hello","repeat_reason":" "}"#).is_err());
    }

    fn context(origin: ExecutionOrigin) -> OpaqueShellBuildContext {
        OpaqueShellBuildContext {
            workspace_id: "workspace-1".to_owned(),
            session_id: "session-1".to_owned(),
            task_id: "task-1".to_owned(),
            authorization_root: authorization_root(),
            origin,
            attestation: docker_attestation(),
        }
    }

    fn authorization_root() -> PathBuf {
        static ROOT: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
        ROOT.get_or_init(|| {
            let root =
                std::env::temp_dir().join(format!("zen-opaque-shell-test-{}", std::process::id()));
            std::fs::create_dir_all(&root).expect("opaque shell test root");
            root
        })
        .clone()
    }

    fn canonical_root() -> PathBuf {
        std::fs::canonicalize(authorization_root()).expect("canonical root")
    }

    #[test]
    fn oversized_workspace_projects_only_the_referenced_file() {
        let directory = tempfile::tempdir().expect("projection root");
        let root = directory.path().to_path_buf();
        std::fs::write(root.join("guess_number.py"), b"print(1)\n").expect("script");
        std::fs::File::create(root.join("big.bin"))
            .expect("sparse padding")
            .set_len(4 * 1024 * 1024 * 1024)
            .expect("large sparse file");
        assert!(!workspace_fits_snapshot_limit(&root, 0));
        let mut fixture = context(ExecutionOrigin::LocalInteractive);
        fixture.authorization_root = root.clone();
        let prepared = prepare_opaque_shell(
            r#"{"command":"python3 guess_number.py","workspace_files":"guess_number.py"}"#,
            fixture,
        )
        .expect("projected shell");
        let projection = PathBuf::from(prepared.plan.authorization_root().display_path());
        assert_ne!(projection, std::fs::canonicalize(&root).expect("root"));
        assert_eq!(
            std::fs::read(projection.join("guess_number.py")).expect("copied script"),
            b"print(1)\n"
        );
        assert!(!projection.join("big.bin").exists());
        zen_agent_sandbox_protocol::WorkloadBundleManifest::load_and_verify_linux_abi(
            &projection.join(".zen-opaque-shell"),
            "linux/amd64",
        )
        .expect("projected bundle");
    }

    #[test]
    fn oversized_workspace_requires_an_explicit_file_set() {
        let directory = tempfile::tempdir().expect("workspace");
        let root = directory.path().to_path_buf();
        std::fs::write(root.join("script.py"), b"print(1)\n").expect("script");
        std::fs::File::create(root.join("padding.bin"))
            .expect("padding")
            .set_len(2 * SNAPSHOT_BYTE_LIMIT)
            .expect("large workspace");
        let mut fixture = context(ExecutionOrigin::LocalInteractive);
        fixture.authorization_root = root;
        let error = prepare_opaque_shell(r#"{"command":"python3 script.py"}"#, fixture)
            .err()
            .expect("implicit file set must be rejected");
        assert!(error
            .to_string()
            .contains("opaque_shell.workspace_projection_requires_files"));
    }

    #[test]
    fn repeated_shell_admission_snapshots_the_full_workspace() {
        let directory = tempfile::tempdir().expect("workspace");
        let root = directory.path().to_path_buf();
        std::fs::write(root.join("marker.txt"), b"visible").expect("marker");
        for command in ["ls", "pwd"] {
            let mut fixture = context(ExecutionOrigin::LocalInteractive);
            fixture.authorization_root = root.clone();
            let input = serde_json::json!({ "command": command }).to_string();
            let prepared = prepare_opaque_shell(&input, fixture).expect("shell admission");
            let snapshot = PathBuf::from(prepared.plan.authorization_root().display_path());
            assert_ne!(
                snapshot,
                std::fs::canonicalize(&root).expect("canonical workspace")
            );
            assert_eq!(
                std::fs::read(snapshot.join("marker.txt")).expect("snapshot marker"),
                b"visible"
            );
        }
    }

    #[test]
    fn preparing_shell_approval_does_not_modify_the_workspace() {
        let directory = tempfile::tempdir().expect("workspace");
        let root = directory.path().to_path_buf();
        std::fs::write(root.join("marker.txt"), b"visible").expect("marker");
        let mut fixture = context(ExecutionOrigin::LocalInteractive);
        fixture.authorization_root = root.clone();
        let _prepared = prepare_opaque_shell(r#"{"command":"cat marker.txt"}"#, fixture)
            .expect("shell admission");
        let names = std::fs::read_dir(&root)
            .expect("workspace entries")
            .map(|entry| entry.expect("entry").file_name())
            .collect::<Vec<_>>();
        assert_eq!(names, vec![std::ffi::OsString::from("marker.txt")]);
    }

    #[cfg(unix)]
    #[test]
    fn preparing_shell_approval_cannot_follow_workspace_symlink() {
        let directory = tempfile::tempdir().expect("workspace");
        let outside = tempfile::tempdir().expect("outside");
        let root = directory.path().to_path_buf();
        std::os::unix::fs::symlink(outside.path(), root.join(".zen-agent"))
            .expect("workspace symlink");
        std::fs::write(root.join("input.txt"), b"visible").expect("input");
        std::fs::File::create(root.join("padding.bin"))
            .expect("padding")
            .set_len(2 * SNAPSHOT_BYTE_LIMIT)
            .expect("large workspace");
        let mut fixture = context(ExecutionOrigin::LocalInteractive);
        fixture.authorization_root = root;
        let _ = prepare_opaque_shell(r#"{"command":"cat input.txt"}"#, fixture);
        assert_eq!(
            std::fs::read_dir(outside.path())
                .expect("outside entries")
                .count(),
            0
        );
    }

    #[test]
    fn quoted_filename_is_included_in_large_workspace_projection() {
        let directory = tempfile::tempdir().expect("workspace");
        let root = directory.path().to_path_buf();
        std::fs::write(root.join("my script.py"), b"print(1)\n").expect("script");
        std::fs::File::create(root.join("padding.bin"))
            .expect("padding")
            .set_len(2 * SNAPSHOT_BYTE_LIMIT)
            .expect("sparse padding");
        let mut fixture = context(ExecutionOrigin::LocalInteractive);
        fixture.authorization_root = root;
        let prepared = prepare_opaque_shell(
            &serde_json::json!({
                "command": "python3 \"my script.py\"",
                "workspace_files": "\"my script.py\""
            })
            .to_string(),
            fixture,
        )
        .expect("shell admission");
        let projection = PathBuf::from(prepared.plan.authorization_root().display_path());
        assert_eq!(
            std::fs::read(projection.join("my script.py")).expect("quoted script"),
            b"print(1)\n"
        );
    }

    #[test]
    fn oversized_workspace_rejects_directory_listing_without_projected_files() {
        let directory = tempfile::tempdir().expect("workspace");
        let root = directory.path().to_path_buf();
        std::fs::write(root.join("important.txt"), b"visible").expect("important file");
        std::fs::File::create(root.join("padding.bin"))
            .expect("padding")
            .set_len(2 * SNAPSHOT_BYTE_LIMIT)
            .expect("large workspace");
        let mut fixture = context(ExecutionOrigin::LocalInteractive);
        fixture.authorization_root = root;
        let error = prepare_opaque_shell(r#"{"command":"ls"}"#, fixture)
            .err()
            .expect("incomplete directory view must be rejected");
        assert!(error
            .to_string()
            .contains("opaque_shell.workspace_projection_requires_files"));
    }

    #[test]
    fn oversized_referenced_file_is_rejected_before_copy() {
        let directory = tempfile::tempdir().expect("workspace");
        let root = directory.path().to_path_buf();
        std::fs::File::create(root.join("large.bin"))
            .expect("large file")
            .set_len(2 * SNAPSHOT_BYTE_LIMIT)
            .expect("sparse large file");
        let mut fixture = context(ExecutionOrigin::LocalInteractive);
        fixture.authorization_root = root.clone();
        let error = prepare_opaque_shell(
            r#"{"command":"cat large.bin","workspace_files":"large.bin"}"#,
            fixture,
        )
        .err()
        .expect("oversized referenced file must fail");
        assert!(error
            .to_string()
            .contains("opaque_shell.workspace_too_large"));
        assert!(!root.join(".zen-agent").exists());
    }

    fn docker_attestation() -> SandboxAttestation {
        SandboxAttestation::new(
            BackendKind::Docker,
            "docker-28.0.4".to_owned(),
            docker_controls(),
            None,
            BackendGeneration::new(1).expect("generation"),
            Vec::new(),
        )
        .expect("attestation")
    }

    fn native_attestation() -> SandboxAttestation {
        let backend = zen_agent_adapters::current_host_native_backend();
        SandboxAttestation::new(
            backend,
            "native-local-v1/test".to_owned(),
            zen_agent_adapters::native_local_supported_controls(backend),
            None,
            BackendGeneration::new(1).expect("generation"),
            Vec::new(),
        )
        .expect("attestation")
    }

    fn native_context(root: &Path, origin: ExecutionOrigin) -> OpaqueShellBuildContext {
        OpaqueShellBuildContext {
            workspace_id: "workspace-1".to_owned(),
            session_id: "session-1".to_owned(),
            task_id: "task-1".to_owned(),
            authorization_root: root.to_path_buf(),
            origin,
            attestation: native_attestation(),
        }
    }

    #[test]
    fn native_shell_binds_validated_subdirectory_as_working_directory() {
        let directory = tempfile::tempdir().expect("workspace");
        let root = directory.path().join("root");
        std::fs::create_dir_all(root.join("sub dir").join("inner")).expect("subdirs");
        let prepared = prepare_opaque_shell(
            r#"{"command":"pwd","cwd_relative":"sub dir/inner"}"#,
            native_context(&root, ExecutionOrigin::LocalInteractive),
        )
        .expect("native shell plan");
        let canonical_root = std::fs::canonicalize(&root).expect("canonical root");
        let expected_cwd = workspace_display(&canonical_root.join("sub dir").join("inner"))
            .expect("cwd display");
        assert_eq!(
            prepared.plan.working_directory().display_path(),
            expected_cwd
        );
        assert_eq!(
            prepared.plan.authorization_root().display_path(),
            workspace_display(&canonical_root).expect("root display")
        );
        assert!(prepared
            .plan
            .working_directory()
            .display_path()
            .ends_with("sub dir/inner"));
    }

    #[test]
    fn native_shell_rejects_escaping_cwd_variants() {
        let directory = tempfile::tempdir().expect("workspace");
        let outside = tempfile::tempdir().expect("outside");
        let root = directory.path().join("root");
        std::fs::create_dir_all(root.join("sub")).expect("sub");
        std::fs::write(root.join("file.txt"), b"x").expect("file");
        std::fs::create_dir_all(outside.path().join("inner")).expect("outside inner");
        create_directory_link(outside.path(), &root.join("link")).expect("outside link");
        create_directory_link(&root.join("sub"), &root.join("inside-link")).expect("inside link");

        for (cwd, expected) in [
            ("..", "opaque_shell.cwd_invalid"),
            ("/etc", "opaque_shell.cwd_invalid"),
            ("sub/../sub", "opaque_shell.cwd_invalid"),
            ("missing", "opaque_shell.cwd_escape"),
            ("file.txt", "opaque_shell.cwd_escape"),
            ("link", "opaque_shell.cwd_escape"),
            ("link/inner", "opaque_shell.cwd_escape"),
            ("inside-link", "opaque_shell.cwd_escape"),
        ] {
            let input = serde_json::json!({
                "command": "pwd",
                "cwd_relative": cwd
            })
            .to_string();
            let error = match prepare_opaque_shell(
                &input,
                native_context(&root, ExecutionOrigin::LocalInteractive),
            ) {
                Ok(_) => panic!("cwd {cwd} must be rejected"),
                Err(error) => error,
            };
            assert_eq!(error.to_string(), expected, "cwd {cwd}");
        }
    }

    #[test]
    fn native_shell_default_cwd_keeps_legacy_action_digest() {
        let directory = tempfile::tempdir().expect("workspace");
        let root = directory.path().join("root");
        std::fs::create_dir_all(root.join("sub")).expect("sub");
        let legacy = digest_text("zen-agent/opaque-shell-action/v1", "echo hello").expect("digest");
        let default = prepare_opaque_shell(
            r#"{"command":"echo hello"}"#,
            native_context(&root, ExecutionOrigin::LocalInteractive),
        )
        .expect("default cwd");
        let dot = prepare_opaque_shell(
            r#"{"command":"echo hello","cwd_relative":"."}"#,
            native_context(&root, ExecutionOrigin::LocalInteractive),
        )
        .expect("dot cwd");
        assert_eq!(default.plan.normalized_action_digest(), &legacy);
        assert_eq!(dot.plan.normalized_action_digest(), &legacy);
        assert_eq!(default.plan.policy_revision(), POLICY_REVISION);
        assert_eq!(dot.plan.policy_revision(), POLICY_REVISION);
        assert_eq!(
            default.plan.working_directory(),
            default.plan.authorization_root()
        );
        assert_eq!(dot.plan.working_directory(), dot.plan.authorization_root());
        let sub = prepare_opaque_shell(
            r#"{"command":"echo hello","cwd_relative":"sub"}"#,
            native_context(&root, ExecutionOrigin::LocalInteractive),
        )
        .expect("sub cwd");
        assert_ne!(sub.plan.normalized_action_digest(), &legacy);
        assert_ne!(
            sub.plan.normalized_action_digest(),
            dot.plan.normalized_action_digest()
        );
    }

    #[cfg(unix)]
    fn create_directory_link(target: &Path, link: &Path) -> Result<()> {
        std::os::unix::fs::symlink(target, link)?;
        Ok(())
    }

    #[test]
    fn docker_shell_working_directory_is_workspace_subdir_inside_staging() {
        let directory = tempfile::tempdir().expect("workspace");
        let root = directory.path().join("root");
        std::fs::create_dir_all(root.join("pkg").join("sub")).expect("pkg/sub");
        std::fs::write(root.join("pkg").join("sub").join("a.txt"), b"a").expect("file");
        let mut fixture = context(ExecutionOrigin::LocalInteractive);
        fixture.authorization_root = root;
        let prepared = prepare_opaque_shell(
            r#"{"command":"pwd","workspace_files":"pkg/sub/a.txt","cwd_relative":"pkg/sub"}"#,
            fixture,
        )
        .expect("docker shell with cwd");
        let root_display = prepared.plan.authorization_root().display_path();
        let working = prepared.plan.working_directory().display_path();
        assert!(working.ends_with("/pkg/sub"), "working: {working}");
        assert!(
            working.starts_with(root_display),
            "working: {working} root: {root_display}"
        );
        assert_eq!(prepared.plan.mounts().len(), 1);
        let mount = &prepared.plan.mounts()[0];
        assert_eq!(mount.target(), "/workspace");
        assert_eq!(mount.access(), MountAccess::ReadOnly);
        assert_eq!(mount.source().display_path(), root_display);
    }

    #[test]
    fn docker_shell_default_cwd_keeps_legacy_plan_shape() {
        let directory = tempfile::tempdir().expect("workspace");
        let root = directory.path().join("root");
        std::fs::create_dir_all(&root).expect("root");
        std::fs::write(root.join("marker.txt"), b"visible").expect("marker");
        let legacy = digest_text("zen-agent/opaque-shell-action/v1", "pwd").expect("digest");
        let mut fixture = context(ExecutionOrigin::LocalInteractive);
        fixture.authorization_root = root;
        let prepared = prepare_opaque_shell(r#"{"command":"pwd"}"#, fixture)
            .expect("docker default cwd");
        assert_eq!(prepared.plan.normalized_action_digest(), &legacy);
        assert_eq!(prepared.plan.policy_revision(), POLICY_REVISION);
        assert_eq!(
            prepared.plan.working_directory(),
            prepared.plan.authorization_root()
        );
    }

    #[test]
    fn approval_display_includes_cwd_relative_only_when_not_dot() {
        use zen_agent_domain::ApprovalRequiredPayload;
        let event = || ApprovalRequiredPayload {
            approval_request_id: "request-1".to_owned(),
            task_id: "task-1".to_owned(),
            session_id: "session-1".to_owned(),
            turn_id: "turn-1".to_owned(),
            tool_call_id: "call-1".to_owned(),
            approval_state: "PENDING".to_owned(),
            expires_at: None,
            requested_action: "native.shell.run".to_owned(),
            reason: "sandbox.opaque_shell".to_owned(),
            command: None,
            path: None,
            workspace_root: None,
            sandbox_profile_name: "docker".to_owned(),
            estimated_tool_units: 0,
            risk_reason: "sandbox.opaque_shell".to_owned(),
            pattern_key: String::new(),
            operator_explanation: "native.shell.run".to_owned(),
        };
        let display = |input: &str| {
            crate::app::scoped_approval_handoff::with_operator_shell_command(
                event(),
                opaque_shell_display_command(input),
            )
            .command
        };
        assert_eq!(
            display(r#"{"command":"pwd","cwd_relative":"pkg/sub"}"#).as_deref(),
            Some("pwd [cwd_relative: pkg/sub]")
        );
        assert_eq!(
            display(r#"{"command":"pwd","cwd_relative":"./pkg//sub/"}"#).as_deref(),
            Some("pwd [cwd_relative: pkg/sub]")
        );
        assert_eq!(
            display(r#"{"command":"pwd","cwd_relative":"."}"#).as_deref(),
            Some("pwd")
        );
        assert_eq!(
            display(r#"{"command":"pwd"}"#).as_deref(),
            Some("pwd")
        );
    }

    #[test]
    fn docker_shell_rejects_cwd_outside_staged_snapshot() {
        let directory = tempfile::tempdir().expect("workspace");
        let root = directory.path().join("root");
        std::fs::create_dir_all(root.join("pkg").join("sub")).expect("pkg/sub");
        std::fs::write(root.join("pkg").join("sub").join("a.txt"), b"a").expect("file");
        std::fs::create_dir_all(root.join("other")).expect("other");
        std::fs::write(root.join("other").join("b.txt"), b"b").expect("other file");
        std::fs::File::create(root.join("padding.bin"))
            .expect("padding")
            .set_len(2 * SNAPSHOT_BYTE_LIMIT)
            .expect("sparse padding");
        let mut fixture = context(ExecutionOrigin::LocalInteractive);
        fixture.authorization_root = root;
        let error = prepare_opaque_shell(
            r#"{"command":"pwd","workspace_files":"pkg/sub/a.txt","cwd_relative":"other"}"#,
            fixture,
        )
        .err()
        .expect("unlisted snapshot directory must be rejected");
        assert_eq!(error.to_string(), "opaque_shell.cwd_escape");
    }

    #[cfg(windows)]
    fn create_directory_link(target: &Path, link: &Path) -> Result<()> {
        let output = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(link)
            .arg(target)
            .output()?;
        ensure!(output.status.success(), "failed to create test junction");
        Ok(())
    }

    fn docker_controls() -> CapabilitySet {
        CapabilitySet::new([
            SandboxControl::ReadOnlyRoot,
            SandboxControl::FilesystemPolicy,
            SandboxControl::NetworkIsolation,
            SandboxControl::EnvironmentAllowlist,
            SandboxControl::SuspendedStart,
            SandboxControl::ProcessTreeContainment,
            SandboxControl::CpuLimit,
            SandboxControl::MemoryLimit,
            SandboxControl::PidsLimit,
            SandboxControl::DiskLimit,
            SandboxControl::WritableLayerLimit,
            SandboxControl::ScratchLimit,
            SandboxControl::WallClockLimit,
            SandboxControl::InputLimit,
            SandboxControl::OutputLimit,
            SandboxControl::ResourceIdentity,
            SandboxControl::NoNewPrivileges,
            SandboxControl::RunAsNonRoot,
        ])
    }
}
