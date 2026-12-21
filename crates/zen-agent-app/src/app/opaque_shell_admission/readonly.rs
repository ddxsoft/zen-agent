//! Native read-only eligibility, execution plan and session grant binding.
use super::*;

pub(crate) fn command_classifies_read_only_locally(
    input_json: &str,
    policy: &ExecPolicy,
    root: &Path,
) -> bool {
    let Ok(input) = parse_shell_input(input_json) else {
        return false;
    };
    let backend = if cfg!(windows) {
        BackendKind::WindowsNative
    } else {
        BackendKind::LinuxNative
    };
    eligible_directories(&input, policy, root, backend, None).is_some()
}

pub(super) fn try_prepare_shell_read_only(
    input_json: &str,
    context: &OpaqueShellBuildContext,
    backend: BackendKind,
    policy: &ExecPolicy,
) -> Result<Option<PreparedOpaqueShell>> {
    let Ok(input) = parse_shell_input(input_json) else {
        return Ok(None);
    };
    // Fail closed for team-enforced runtimes and unsupported backends/origins
    // before the read-only plan can be selected: the `ShellReadOnly` path must
    // enforce the same async-option contract as the OpaqueShell/Docker paths.
    ensure_shell_async_options_supported(&input, context, backend)?;
    Ok(prepare_shell_read_only_plan(
        &input, context, backend, policy,
    ))
}

fn prepare_shell_read_only_plan(
    input: &OpaqueShellInput,
    context: &OpaqueShellBuildContext,
    backend: BackendKind,
    policy: &ExecPolicy,
) -> Option<PreparedOpaqueShell> {
    let (auth_canonical, cwd_canonical, family) = eligible_directories(
        input,
        policy,
        &context.authorization_root,
        backend,
        context.path_probe.as_deref(),
    )?;
    let timeout_secs = input.effective_timeout_secs();
    let command = input.command.clone();
    let normalized_cwd = input.normalized_cwd.clone();
    let shell_path =
        std::fs::canonicalize(zen_agent_adapters::default_native_shell_executable()).ok()?;
    let exec_display = workspace_display(&shell_path).ok()?;
    let workspace = ResourceBinding::new(
        workspace_display(&auth_canonical).ok()?,
        zen_agent_adapters::inspect_native_resource_identity(&auth_canonical, backend).ok()?,
    )
    .ok()?;
    let working_directory = if normalized_cwd == "." {
        workspace.clone()
    } else {
        ResourceBinding::new(
            workspace_display(&cwd_canonical).ok()?,
            zen_agent_adapters::inspect_native_resource_identity(&cwd_canonical, backend).ok()?,
        )
        .ok()?
    };
    let executable = ResourceBinding::new(
        exec_display.clone(),
        zen_agent_adapters::inspect_native_resource_identity(&shell_path, backend).ok()?,
    )
    .ok()?;
    let flag = match backend {
        BackendKind::WindowsNative => "/C",
        _ => "-c",
    };
    let argv = vec![exec_display, flag.to_owned(), command.clone()];
    let resources = opaque_shell_resource_limits()
        .ok()?
        .with_timeout_seconds(timeout_secs)
        .ok()?;
    let resource_ceiling = opaque_shell_resource_limits()
        .ok()?
        .with_timeout_seconds(SHELL_DEFAULT_TIMEOUT_SECS)
        .ok()?;
    let exec =
        SandboxExecRequest::new(argv.clone(), Vec::new(), resources.max_output_bytes()).ok()?;
    let request_identity =
        SandboxRequestIdentity::from_normalized(&argv, digest_bytes(&[]).ok()?, 0).ok()?;
    let action_digest = opaque_shell_action_digest(&command, &normalized_cwd, timeout_secs).ok()?;
    let execpolicy_digest = policy.digest();
    let tool_name = format!("native.shell.run:{family}:read");
    let tool_digest = digest_text(
        "zen-agent/opaque-shell-readonly-tool/v1",
        &format!("{tool_name}\0{}", execpolicy_digest.as_str()),
    )
    .ok()?;
    let mounts = vec![MountRule::new(
        workspace.clone(),
        "/workspace",
        MountAccess::ReadWrite,
        Some(resources.scratch_bytes()),
        Some(10_000),
    )
    .ok()?];
    let risk_classes = BTreeSet::from([RiskClass::Read, RiskClass::ProcessExecute]);
    let session_eligible = context.origin == ExecutionOrigin::LocalInteractive;
    let approval_mode = if session_eligible {
        ApprovalMode::Approve
    } else {
        ApprovalMode::ApproveOnce
    };
    let legal_approval_scopes = if session_eligible {
        BTreeSet::from([ApprovalScope::Once, ApprovalScope::Session])
    } else {
        BTreeSet::from([ApprovalScope::Once])
    };
    let plan = Arc::new(
        SandboxExecutionPlan::new(SandboxExecutionPlanInput {
            execution_id: ExecutionIdentity::new(),
            schema_revision: 1,
            policy_revision: SHELL_READ_ONLY_POLICY_REVISION.to_owned(),
            workspace_id: context.workspace_id.clone(),
            session_id: context.session_id.clone(),
            task_id: context.task_id.clone(),
            origin: context.origin,
            tool_name: tool_name.clone(),
            tool_descriptor_digest: tool_digest.clone(),
            backend,
            backend_version: context.attestation.backend_version().to_owned(),
            backend_attestation_digest: context.attestation.attestation_digest().clone(),
            authorization_root: workspace.clone(),
            working_directory,
            executable: executable.clone(),
            inputs: Vec::new(),
            request_identity,
            mounts: mounts.clone(),
            network: NetworkMode::None,
            environment: EnvironmentPolicy::empty(),
            environment_values: BTreeMap::new(),
            resources: resources.clone(),
            process: ProcessPolicy {
                operation: ProcessOperationKind::ShellReadOnly,
                mode: ExecutionMode::OneShot,
                allow_children: false,
                kill_process_tree: true,
            },
            process_session_ttl_seconds: None,
            normalized_action_digest: action_digest,
            risk: RiskAssessment::new(risk_classes.clone(), ["sandbox.shell.read_only"]).ok()?,
            approval_mode,
            legal_approval_scopes,
            required_controls: context.attestation.supported_controls().clone(),
        })
        .ok()?,
    );
    context.attestation.verify_plan(&plan).ok()?;

    let (reusable_candidate, reusable_coverage) = if session_eligible {
        let ttl_seconds = context
            .ttl_policy
            .max_grant_ttl_seconds(ApprovalScope::Session)?;
        let expires_at = context.now + Duration::seconds(ttl_seconds as i64);
        let backend_trust_revision = context.attestation.attestation_digest().as_str().to_owned();
        let candidate = GrantScope::new(
            GrantScopeInput {
                schema_revision: 1,
                policy_revision: SHELL_READ_ONLY_POLICY_REVISION.to_owned(),
                scope: ApprovalScope::Session,
                session_id: Some(context.session_id.clone()),
                workspace_id: context.workspace_id.clone(),
                allowed_tool_family: tool_name.clone(),
                allowed_tool_family_digest: tool_digest.clone(),
                process_operation: Some(ProcessOperationKind::ShellReadOnly),
                process_executable: Some(executable.clone()),
                process_contract_digest: Some(execpolicy_digest.clone()),
                allowed_risk_classes: risk_classes.clone(),
                approval_ceiling: ApprovalMode::Approve,
                backend,
                backend_trust_revision: backend_trust_revision.clone(),
                authorization_root: workspace.clone(),
                mount_ceiling: mounts.clone(),
                network_ceiling: NetworkMode::None,
                environment_ceiling: EnvironmentPolicy::empty(),
                resource_ceiling: resource_ceiling.clone(),
                brokered_writeback: false,
                normalized_action_digest: None,
                expires_at,
            },
            context.now,
            &context.ttl_policy,
        )
        .ok()?;
        let coverage = GrantCoverageRequest {
            presented_grant_scope_digest: candidate.grant_scope_digest().clone(),
            schema_revision: 1,
            policy_revision: SHELL_READ_ONLY_POLICY_REVISION.to_owned(),
            scope: ApprovalScope::Session,
            session_id: Some(context.session_id.clone()),
            workspace_id: context.workspace_id.clone(),
            allowed_tool_family: tool_name.clone(),
            allowed_tool_family_digest: tool_digest,
            process_operation: Some(ProcessOperationKind::ShellReadOnly),
            process_executable: Some(executable),
            process_contract_digest: Some(execpolicy_digest),
            risk_classes,
            resolved_decision: ApprovalMode::Approve,
            backend,
            backend_trust_revision,
            authorization_root: workspace.clone(),
            requested_mounts: mounts,
            network: NetworkMode::None,
            environment: EnvironmentPolicy::empty(),
            resources,
            brokered_writeback: false,
            normalized_action_digest: None,
        };
        (Some(candidate), Some(coverage))
    } else {
        (None, None)
    };
    Some(PreparedOpaqueShell {
        plan,
        exec,
        staging: None,
        staging_spec: None,
        execpolicy_family: Some(family),
        reusable_candidate,
        reusable_coverage,
    })
}

// Both repeat suppression and grant admission must reject shadowed commands.
fn eligible_directories(
    input: &OpaqueShellInput,
    policy: &ExecPolicy,
    root: &Path,
    backend: BackendKind,
    path_probe: Option<&dyn PathProbe>,
) -> Option<(PathBuf, PathBuf, String)> {
    let ExecPolicyDecision::ReadOnly(matched) = policy.evaluate(&input.command) else {
        return None;
    };
    if input.effective_timeout_secs() > SHELL_DEFAULT_TIMEOUT_SECS {
        return None;
    }
    if cwd_is_sensitive(&input.normalized_cwd) {
        return None;
    }
    let root = std::fs::canonicalize(root).ok()?;
    if !root.is_dir() {
        return None;
    }
    let cwd = resolve_native_cwd(&root, &input.normalized_cwd).ok()?;
    match backend {
        BackendKind::WindowsNative if !cwd_shadows_executable(&cwd, &matched.executable) => {}
        BackendKind::LinuxNative => {
            let path = match path_probe {
                Some(probe) => probe.path_var(),
                None => std::env::var("PATH").ok(),
            };
            if !path.as_deref().is_some_and(posix_path_is_safe) {
                return None;
            }
        }
        _ => return None,
    }
    Some((root, cwd, matched.family))
}

fn cwd_is_sensitive(normalized_cwd: &str) -> bool {
    if zen_agent_domain::is_sensitive_workspace_path(normalized_cwd) {
        return true;
    }
    normalized_cwd.split('/').any(|component| {
        let lower = component.to_ascii_lowercase();
        lower == ".ssh" || lower == ".env" || lower.starts_with(".env.") || lower == ".zen-agent"
    })
}

pub(super) fn posix_path_is_safe(path: &str) -> bool {
    !path.is_empty()
        && path
            .split(':')
            .all(|entry| !entry.is_empty() && entry.starts_with('/'))
}

pub(super) fn cwd_shadows_executable(dir: &Path, executable: &str) -> bool {
    let base = executable.to_ascii_lowercase();
    let candidates: BTreeSet<String> = ["exe", "bat", "cmd", "com"]
        .iter()
        .map(|extension| format!("{base}.{extension}"))
        .collect();
    let Ok(entries) = std::fs::read_dir(dir) else {
        return true;
    };
    entries.into_iter().any(|entry| {
        entry.map_or(true, |entry| {
            candidates.contains(&entry.file_name().to_string_lossy().to_ascii_lowercase())
        })
    })
}
