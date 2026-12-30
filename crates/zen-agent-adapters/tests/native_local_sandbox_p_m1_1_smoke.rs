use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

use sha2::{Digest, Sha256};
use zen_agent_adapters::{
    current_host_native_backend, default_native_shell_executable, inspect_native_resource_identity,
    normalize_native_display_path, NativeLocalSandboxConfig, NativeLocalSandboxRuntime,
};
use zen_agent_core::personal_profile::{
    initialize_personal_profile, load_personal_service_profile_config,
};
use zen_agent_domain::{
    ApprovalMode, ApprovalScope, BackendGeneration, EnvironmentPolicy, ExecutionIdentity,
    ExecutionMode, ExecutionOrigin, LeaseNonce, LeaseOwnerToken, MountAccess, MountRule,
    NetworkMode, ProcessOperationKind, ProcessPolicy, ResourceBinding, ResourceLimits,
    RiskAssessment, RiskClass, SandboxErrorCode, SandboxExecRequest, SandboxExecutionPlan,
    SandboxExecutionPlanInput, SandboxLeaseId, SandboxPrepareRequest, SandboxRequestIdentity,
    SecurityDigest,
};
use zen_agent_ports::SandboxRuntimePort;

fn digest_str(input: &str) -> SecurityDigest {
    let mut h = Sha256::new();
    h.update(input.as_bytes());
    SecurityDigest::parse(format!("sha256:{:x}", h.finalize())).unwrap()
}

fn build_native_plan(
    runtime: &NativeLocalSandboxRuntime,
    auth_root: &std::path::Path,
    working_dir: &std::path::Path,
    command: &str,
    wall_clock_ms: u64,
) -> (SandboxExecutionPlan, SandboxExecRequest) {
    build_native_plan_with_stdin(
        runtime,
        auth_root,
        working_dir,
        command,
        wall_clock_ms,
        Vec::new(),
    )
}

fn build_native_plan_with_stdin(
    runtime: &NativeLocalSandboxRuntime,
    auth_root: &std::path::Path,
    working_dir: &std::path::Path,
    command: &str,
    wall_clock_ms: u64,
    stdin: Vec<u8>,
) -> (SandboxExecutionPlan, SandboxExecRequest) {
    let backend = runtime.backend();
    let attestation = runtime.attestation();
    let auth_canon = std::fs::canonicalize(auth_root).unwrap();
    let work_canon = std::fs::canonicalize(working_dir).unwrap();
    let shell_canon = std::fs::canonicalize(default_native_shell_executable()).unwrap();

    let auth_binding = ResourceBinding::new(
        normalize_native_display_path(&auth_canon),
        inspect_native_resource_identity(&auth_canon, backend).unwrap(),
    )
    .unwrap();
    let work_binding = ResourceBinding::new(
        normalize_native_display_path(&work_canon),
        inspect_native_resource_identity(&work_canon, backend).unwrap(),
    )
    .unwrap();
    let exec_display = normalize_native_display_path(&shell_canon);
    let exec_binding = ResourceBinding::new(
        exec_display.clone(),
        inspect_native_resource_identity(&shell_canon, backend).unwrap(),
    )
    .unwrap();

    let flag = if cfg!(windows) { "/C" } else { "-c" };
    let argv = vec![exec_display, flag.to_owned(), command.to_owned()];
    let resources = ResourceLimits::new(
        1000,
        256 * 1024 * 1024,
        64,
        64 * 1024 * 1024,
        64 * 1024 * 1024,
        64 * 1024 * 1024,
        16 * 1024 * 1024,
        wall_clock_ms,
        1_048_576,
        1_048_576,
    )
    .unwrap();
    let stdin_digest = {
        let mut h = Sha256::new();
        h.update(&stdin);
        SecurityDigest::parse(format!("sha256:{:x}", h.finalize())).unwrap()
    };
    let stdin_len = stdin.len() as u64;
    let exec = SandboxExecRequest::new(argv.clone(), stdin, resources.max_output_bytes()).unwrap();
    let request_identity =
        SandboxRequestIdentity::from_normalized(&argv, stdin_digest, stdin_len).unwrap();
    let plan = SandboxExecutionPlan::new(SandboxExecutionPlanInput {
        execution_id: ExecutionIdentity::new(),
        schema_revision: 1,
        policy_revision: "v0.20.0-opaque-shell-once-v1".to_owned(),
        workspace_id: "ws-personal-test".to_owned(),
        session_id: "550e8400-e29b-41d4-a716-446655440099".to_owned(),
        task_id: "550e8400-e29b-41d4-a716-446655440100".to_owned(),
        origin: ExecutionOrigin::LocalInteractive,
        tool_name: "native.shell.run".to_owned(),
        tool_descriptor_digest: digest_str("native.shell.run"),
        backend,
        backend_version: attestation.backend_version().to_owned(),
        backend_attestation_digest: attestation.attestation_digest().clone(),
        authorization_root: auth_binding.clone(),
        working_directory: work_binding,
        executable: exec_binding,
        inputs: Vec::new(),
        request_identity,
        mounts: vec![MountRule::new(
            auth_binding,
            "/workspace",
            MountAccess::ReadWrite,
            Some(resources.scratch_bytes()),
            Some(10_000),
        )
        .unwrap()],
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
        normalized_action_digest: digest_str(command),
        risk: RiskAssessment::new(
            [RiskClass::ProcessExecute, RiskClass::WorkspaceWrite],
            ["sandbox.opaque_shell"],
        )
        .unwrap(),
        approval_mode: ApprovalMode::ApproveOnce,
        legal_approval_scopes: BTreeSet::from([ApprovalScope::Once]),
        required_controls: attestation.supported_controls().clone(),
    })
    .unwrap();
    (plan, exec)
}

#[tokio::test]
async fn native_local_sandbox_executes_with_scrubbed_env_timeout_and_boundary_guards() {
    let dir = tempfile::tempdir().unwrap();
    let workspace = dir.path().join("workspace");
    let outside = dir.path().join("outside");
    std::fs::create_dir_all(&workspace).unwrap();
    std::fs::create_dir_all(&outside).unwrap();
    std::fs::write(workspace.join("marker.txt"), "hello-native-personal").unwrap();

    // Inject a synthetic secret env var into the parent process; native sandbox MUST scrub it.
    std::env::set_var("ZEN_AGENT_TEST_SECRET", "super-secret-leak");

    let runtime = NativeLocalSandboxRuntime::new(
        NativeLocalSandboxConfig {
            backend: current_host_native_backend(),
            timeout: Duration::from_secs(5),
            max_input_bytes: 1_048_576,
            max_output_bytes: 65_536,
        },
        BackendGeneration::new(1).unwrap(),
    )
    .expect("native runtime initializes without Docker");

    assert!(runtime.health().await.is_ready());

    // 1. Happy path inside workspace + env scrubbing check
    let cmd = if cfg!(windows) {
        "type marker.txt && echo SECRET=%ZEN_AGENT_TEST_SECRET%"
    } else {
        "cat marker.txt && printf ' SECRET=%s' \"$ZEN_AGENT_TEST_SECRET\""
    };
    let (plan, exec) = build_native_plan(&runtime, &workspace, &workspace, cmd, 5_000);
    let mut lease = runtime
        .prepare(
            plan,
            SandboxPrepareRequest::new(
                SandboxLeaseId::new(),
                LeaseNonce::parse(uuid::Uuid::new_v4().simple().to_string()).unwrap(),
                LeaseOwnerToken::parse(uuid::Uuid::new_v4().simple().to_string()).unwrap(),
            ),
        )
        .await
        .expect("prepare native lease");
    let result = runtime
        .activate_one_shot(&mut lease, exec)
        .await
        .expect("execute native one-shot");
    assert_eq!(result.exit_code(), 0);
    let stdout = String::from_utf8_lossy(result.stdout());
    assert!(stdout.contains("hello-native-personal"), "stdout={stdout}");
    assert!(
        !stdout.contains("super-secret-leak"),
        "secret leaked into native child env: {stdout}"
    );

    // 2. Boundary check: symlink inside workspace pointing outside must fail with FilesystemEscape
    #[cfg(unix)]
    {
        let escape_link = workspace.join("escape_link");
        std::os::unix::fs::symlink(&outside, &escape_link).unwrap();
        let backend = runtime.backend();
        let attestation = runtime.attestation();
        let auth_canon = std::fs::canonicalize(&workspace).unwrap();
        let shell_canon = std::fs::canonicalize(default_native_shell_executable()).unwrap();
        let auth_binding = ResourceBinding::new(
            auth_canon.to_string_lossy().into_owned(),
            inspect_native_resource_identity(&auth_canon, backend).unwrap(),
        )
        .unwrap();
        let work_binding = ResourceBinding::new(
            auth_canon
                .join("escape_link")
                .to_string_lossy()
                .into_owned(),
            inspect_native_resource_identity(&escape_link, backend).unwrap(),
        )
        .unwrap();
        let exec_display = shell_canon.to_string_lossy().into_owned();
        let exec_binding = ResourceBinding::new(
            exec_display.clone(),
            inspect_native_resource_identity(&shell_canon, backend).unwrap(),
        )
        .unwrap();
        let argv = vec![exec_display, "-c".to_owned(), "pwd".to_owned()];
        let resources = ResourceLimits::bounded_defaults();
        let request_identity =
            SandboxRequestIdentity::from_normalized(&argv, digest_str(""), 0).unwrap();
        let escape_plan = SandboxExecutionPlan::new(SandboxExecutionPlanInput {
            execution_id: ExecutionIdentity::new(),
            schema_revision: 1,
            policy_revision: "v0.20.0-opaque-shell-once-v1".to_owned(),
            workspace_id: "ws-personal-test".to_owned(),
            session_id: "550e8400-e29b-41d4-a716-446655440099".to_owned(),
            task_id: "550e8400-e29b-41d4-a716-446655440100".to_owned(),
            origin: ExecutionOrigin::LocalInteractive,
            tool_name: "native.shell.run".to_owned(),
            tool_descriptor_digest: digest_str("native.shell.run"),
            backend,
            backend_version: attestation.backend_version().to_owned(),
            backend_attestation_digest: attestation.attestation_digest().clone(),
            authorization_root: auth_binding.clone(),
            working_directory: work_binding,
            executable: exec_binding,
            inputs: Vec::new(),
            request_identity,
            mounts: vec![MountRule::new(
                auth_binding,
                "/workspace",
                MountAccess::ReadWrite,
                Some(resources.scratch_bytes()),
                Some(10_000),
            )
            .unwrap()],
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
            normalized_action_digest: digest_str("pwd"),
            risk: RiskAssessment::new(
                [RiskClass::ProcessExecute, RiskClass::WorkspaceWrite],
                ["sandbox.opaque_shell"],
            )
            .unwrap(),
            approval_mode: ApprovalMode::ApproveOnce,
            legal_approval_scopes: BTreeSet::from([ApprovalScope::Once]),
            required_controls: attestation.supported_controls().clone(),
        })
        .unwrap();
        let escape_err = runtime
            .prepare(
                escape_plan,
                SandboxPrepareRequest::new(
                    SandboxLeaseId::new(),
                    LeaseNonce::parse(uuid::Uuid::new_v4().simple().to_string()).unwrap(),
                    LeaseOwnerToken::parse(uuid::Uuid::new_v4().simple().to_string()).unwrap(),
                ),
            )
            .await
            .expect_err("symlink escape outside workspace must fail closed");
        assert_eq!(escape_err.code(), SandboxErrorCode::FilesystemEscape);
    }

    // 3. Timeout + process group termination check (Unix)
    #[cfg(unix)]
    {
        let (timeout_plan, timeout_exec) =
            build_native_plan(&runtime, &workspace, &workspace, "sleep 30 & wait", 1_000);
        let mut timeout_lease = runtime
            .prepare(
                timeout_plan,
                SandboxPrepareRequest::new(
                    SandboxLeaseId::new(),
                    LeaseNonce::parse(uuid::Uuid::new_v4().simple().to_string()).unwrap(),
                    LeaseOwnerToken::parse(uuid::Uuid::new_v4().simple().to_string()).unwrap(),
                ),
            )
            .await
            .unwrap();
        let timeout_res = runtime
            .activate_one_shot(&mut timeout_lease, timeout_exec)
            .await
            .expect("timeout returns bounded result");
        assert_eq!(timeout_res.exit_code(), 124);
        let stderr = String::from_utf8_lossy(timeout_res.stderr());
        assert!(stderr.contains("timed out"), "stderr={stderr}");

        // 3b. Large stdin (>128 KiB) when child ignores stdin must NOT deadlock
        let big_stdin = vec![b'x'; 192 * 1024];
        let (stdin_plan, stdin_exec) = build_native_plan_with_stdin(
            &runtime,
            &workspace,
            &workspace,
            "echo stdin_ok",
            5_000,
            big_stdin,
        );
        let mut stdin_lease = runtime
            .prepare(
                stdin_plan,
                SandboxPrepareRequest::new(
                    SandboxLeaseId::new(),
                    LeaseNonce::parse(uuid::Uuid::new_v4().simple().to_string()).unwrap(),
                    LeaseOwnerToken::parse(uuid::Uuid::new_v4().simple().to_string()).unwrap(),
                ),
            )
            .await
            .unwrap();
        let stdin_res = runtime
            .activate_one_shot(&mut stdin_lease, stdin_exec)
            .await
            .expect("large stdin must not deadlock");
        assert_eq!(stdin_res.exit_code(), 0);
        assert!(String::from_utf8_lossy(stdin_res.stdout()).contains("stdin_ok"));

        // 3d. Clean exit with background descendant must clean process group and not hang wall_clock
        let bg_start = std::time::Instant::now();
        let (bg_plan, bg_exec) = build_native_plan(
            &runtime,
            &workspace,
            &workspace,
            "sleep 30 & echo bg_parent_done",
            10_000,
        );
        let mut bg_lease = runtime
            .prepare(
                bg_plan,
                SandboxPrepareRequest::new(
                    SandboxLeaseId::new(),
                    LeaseNonce::parse(uuid::Uuid::new_v4().simple().to_string()).unwrap(),
                    LeaseOwnerToken::parse(uuid::Uuid::new_v4().simple().to_string()).unwrap(),
                ),
            )
            .await
            .unwrap();
        let bg_res = runtime
            .activate_one_shot(&mut bg_lease, bg_exec)
            .await
            .expect("clean exit with background child must return promptly");
        assert_eq!(bg_res.exit_code(), 0);
        assert!(
            bg_start.elapsed() < Duration::from_secs(4),
            "background descendant must not hang activate_one_shot (elapsed={:?})",
            bg_start.elapsed()
        );
    }

    // 3e. Cross-platform attestation disclosures, enforced controls, and same-length content TOCTOU digest
    let finding_codes: Vec<&str> = runtime
        .attestation()
        .findings()
        .iter()
        .map(|f| f.code())
        .collect();
    assert!(finding_codes.contains(&"native_local.supervised_host_filesystem"));
    assert!(finding_codes.contains(&"native_local.no_network_namespace"));
    assert!(finding_codes.contains(&"native_local.requires_interactive_approval"));
    let enforced = zen_agent_adapters::native_local_enforced_controls(runtime.backend());
    assert!(
        !enforced.contains(zen_agent_domain::SandboxControl::FilesystemPolicy)
            && !enforced.contains(zen_agent_domain::SandboxControl::NetworkIsolation),
        "enforced controls must not falsely claim container filesystem/network namespaces"
    );
    let toctou_file = workspace.join("toctou-target.bin");
    std::fs::write(&toctou_file, b"AAAA-ORIGINAL-16").unwrap();
    let id_before = inspect_native_resource_identity(&toctou_file, runtime.backend()).unwrap();
    std::fs::write(&toctou_file, b"ZZZZ-TAMPERED-16").unwrap();
    let id_after = inspect_native_resource_identity(&toctou_file, runtime.backend()).unwrap();
    assert_ne!(
        id_before, id_after,
        "same-length byte tampering must produce a different TOCTOU content digest"
    );

    // 4. Personal profile initializer produces Docker-free native sandbox + supervised approval config
    let personal_root = dir.path().join("personal-init");
    std::fs::create_dir_all(&personal_root).unwrap();
    let layout = initialize_personal_profile(&personal_root).unwrap();
    let loaded = load_personal_service_profile_config(&layout.profile_dir)
        .unwrap()
        .expect("service.json loaded");
    let sandbox = loaded.sandbox.expect("native sandbox configured");
    assert!(sandbox.enabled);
    assert!(sandbox.docker.is_none());
    assert!(sandbox.linux_native.as_ref().is_some_and(|l| l.enabled));
    assert!(sandbox.windows_native.as_ref().is_some_and(|w| w.enabled));
    let approval = loaded.approval.expect("supervised approval configured");
    assert!(approval.enabled);
    assert!(approval.require_execution_audit);
}
