//! Native one-shot shell plan for commands requiring per-call approval.
use super::*;

pub(super) fn prepare_native_local_opaque_shell(
    input_json: &str,
    context: OpaqueShellBuildContext,
    backend: BackendKind,
) -> Result<PreparedOpaqueShell> {
    let input = parse_shell_input(input_json)?;
    ensure_shell_async_options_supported(&input, &context, backend)?;
    ensure!(
        matches!(
            context.origin,
            ExecutionOrigin::LocalInteractive | ExecutionOrigin::Acp
        ),
        "opaque_shell.docker_required"
    );
    let timeout_secs = input.effective_timeout_secs();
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
    let resources = opaque_shell_resource_limits()?.with_timeout_seconds(timeout_secs)?;
    let exec = SandboxExecRequest::new(argv.clone(), Vec::new(), resources.max_output_bytes())?;
    let request_identity = SandboxRequestIdentity::from_normalized(&argv, digest_bytes(&[])?, 0)?;
    let action_digest = opaque_shell_action_digest(&command, &normalized_cwd, timeout_secs)?;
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
        execpolicy_family: None,
        reusable_candidate: None,
        reusable_coverage: None,
    })
}
