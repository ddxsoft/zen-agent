//! Docker one-shot plan and snapshot lifecycle.
use super::*;

pub(super) fn prepare_docker_shell(
    input_json: &str,
    context: OpaqueShellBuildContext,
    backend: BackendKind,
) -> Result<PreparedOpaqueShell> {
    ensure!(
        backend == BackendKind::Docker,
        "opaque_shell.docker_required"
    );
    let input = parse_shell_input(input_json)?;
    ensure_shell_async_options_supported(&input, &context, backend)?;
    let timeout_secs = input.effective_timeout_secs();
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
    let action_digest = opaque_shell_action_digest(&command, &normalized_cwd, timeout_secs)?;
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
    let resources = opaque_shell_resource_limits()?.with_timeout_seconds(timeout_secs)?;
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
        execpolicy_family: None,
        reusable_candidate: None,
        reusable_coverage: None,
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

pub(super) const SNAPSHOT_BYTE_LIMIT: u64 = 1024 * 1024;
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

pub(super) fn workspace_fits_snapshot_limit(workspace: &Path, bundle_bytes: u64) -> bool {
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
