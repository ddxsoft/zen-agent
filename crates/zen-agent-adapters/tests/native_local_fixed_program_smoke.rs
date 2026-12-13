use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use sha2::{Digest, Sha256};
use zen_agent_adapters::{
    current_host_native_backend, default_native_shell_executable,
    inspect_native_resource_identity, native_local_supported_controls, normalize_native_display_path,
    InMemoryProgramRegistry, InMemoryProtectedSecretBackend, NativeLocalSandboxConfig,
    NativeLocalSandboxRuntime, ProtectedProgramSecretResolver,
};
use zen_agent_domain::{
    ApprovalMode, ApprovalScope, BackendGeneration, EnvironmentPolicy, ExecutionIdentity,
    ExecutionMode, ExecutionOrigin, LeaseNonce, LeaseOwnerToken, MountAccess, MountRule,
    NetworkMode, ProcessOperationKind, ProcessPolicy, ProgramContractSpec, ProgramEnvelopeMode,
    ProgramRegistration, ProgramRegistrySnapshot, ProgramSubcommandClass, ResourceBinding,
    ResourceLimits, RiskAssessment, RiskClass, SandboxErrorCode,
    SandboxExecRequest, SandboxExecutionPlan, SandboxExecutionPlanInput, SandboxLeaseId,
    SandboxPrepareRequest, SandboxRequestIdentity, SecurityDigest,
};
use zen_agent_ports::SandboxRuntimePort;

fn sha256_file(path: &Path) -> SecurityDigest {
    let bytes = fs::read(path).unwrap();
    SecurityDigest::parse(format!("sha256:{:x}", Sha256::digest(bytes))).unwrap()
}

fn digest_str(text: &str) -> SecurityDigest {
    SecurityDigest::parse(format!("sha256:{:x}", Sha256::digest(text.as_bytes()))).unwrap()
}

fn copy_test_executable(dir: &Path) -> PathBuf {
    let source = default_native_shell_executable();
    let filename = if cfg!(windows) {
        "fake_anim.exe"
    } else {
        "fake_anim"
    };
    let target = dir.join(filename);
    fs::copy(&source, &target).expect("copy host shell as isolated fixed-program binary");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut perms = fs::metadata(&target).unwrap().permissions();
        perms.set_mode(0o755);
        fs::set_permissions(&target, perms).unwrap();
    }
    target
}

fn prepare_request() -> SandboxPrepareRequest {
    SandboxPrepareRequest::new(
        SandboxLeaseId::new(),
        LeaseNonce::parse(uuid::Uuid::new_v4().simple().to_string()).unwrap(),
        LeaseOwnerToken::parse(uuid::Uuid::new_v4().simple().to_string()).unwrap(),
    )
}

fn build_fixed_program_fixture(
    runtime: &NativeLocalSandboxRuntime,
    workspace: &Path,
    executable_path: &Path,
    include_secret_ref: bool,
    with_fsize_32m: bool,
) -> (ProgramRegistration, SandboxExecutionPlan, SandboxExecRequest) {
    let backend = runtime.backend();
    let attestation = runtime.attestation();
    let auth_canon = fs::canonicalize(workspace).unwrap();
    let exec_canon = fs::canonicalize(executable_path).unwrap();
    let auth_display = normalize_native_display_path(&auth_canon);
    let exec_display = normalize_native_display_path(&exec_canon);
    let exec_sha = sha256_file(&exec_canon);

    let registration = ProgramRegistration {
        id: "anim".to_owned(),
        display_name: "Animation CLI".to_owned(),
        executable: exec_display.clone(),
        executable_sha256: exec_sha,
        cwd_relative: ".".to_owned(),
        allowed_origins: vec![ExecutionOrigin::LocalInteractive, ExecutionOrigin::Acp],
        config_dir: None,
        timeout_secs: 30,
        max_output_bytes: 65_536,
        max_stdin_bytes: 0,
        max_file_size_bytes: 32 * 1024 * 1024,
        prepend_args: Vec::new(),
        denied_flags: Vec::new(),
        pass_env_allowlist: vec!["HTTPS_PROXY".to_owned()],
        network: Vec::new(),
        read_session_grant_allowed: true,
        env: BTreeMap::from([("ANIMATION_CLI_CONFIG_DIR".to_owned(), "/tmp/anim-cfg".to_owned())]),
        secret_env: if include_secret_ref {
            BTreeMap::from([("ANIMATION_CLI_TOKEN".to_owned(), "animation.token".to_owned())])
        } else {
            BTreeMap::new()
        },
        subcommands: BTreeMap::from([("doctor".to_owned(), ProgramSubcommandClass::Read)]),
        contract: ProgramContractSpec {
            envelope_mode: ProgramEnvelopeMode::Raw,
            ..Default::default()
        },
        exit_codes: BTreeMap::new(),
        reconcile_subcommand: None,
        recovery_subcommands: Vec::new(),
        supports_idempotency_key: false,
        link_schema_version: None,
        link_fields: BTreeMap::new(),
    };

    let auth_binding = ResourceBinding::new(
        auth_display.clone(),
        inspect_native_resource_identity(&auth_canon, backend).unwrap(),
    )
    .unwrap();
    let exec_binding = ResourceBinding::new(
        exec_display.clone(),
        inspect_native_resource_identity(&exec_canon, backend).unwrap(),
    )
    .unwrap();

    let argv = if cfg!(windows) {
        vec![
            exec_display,
            "/C".to_owned(),
            "echo TOK=%ANIMATION_CLI_TOKEN% CFG=%ANIMATION_CLI_CONFIG_DIR% PROXY=%HTTPS_PROXY% && echo ERR=%ANIMATION_CLI_TOKEN% 1>&2".to_owned(),
        ]
    } else {
        vec![
            exec_display,
            "-c".to_owned(),
            "printf 'TOK=%s CFG=%s PROXY=%s' \"$ANIMATION_CLI_TOKEN\" \"$ANIMATION_CLI_CONFIG_DIR\" \"$HTTPS_PROXY\" && printf 'ERR=%s' \"$ANIMATION_CLI_TOKEN\" >&2".to_owned(),
        ]
    };

    let mut resources = ResourceLimits::bounded_defaults();
    if with_fsize_32m {
        resources = resources
            .with_max_file_size_bytes(32 * 1024 * 1024)
            .unwrap();
    }

    let exec = SandboxExecRequest::new(argv.clone(), Vec::new(), resources.max_output_bytes()).unwrap();
    let request_identity =
        SandboxRequestIdentity::from_normalized(&argv, digest_str(""), 0).unwrap();

    let secret_refs = if include_secret_ref {
        vec!["ANIMATION_CLI_TOKEN".to_owned()]
    } else {
        Vec::new()
    };
    let environment_values = BTreeMap::from([
        (
            "ANIMATION_CLI_CONFIG_DIR".to_owned(),
            "/tmp/anim-cfg".to_owned(),
        ),
        (
            "HTTPS_PROXY".to_owned(),
            "http://alice:proxysecret99@proxy.local:8080".to_owned(),
        ),
    ]);
    let environment = EnvironmentPolicy::new(
        environment_values.keys().cloned().collect::<Vec<_>>(),
        secret_refs,
    )
    .unwrap();

    let plan = SandboxExecutionPlan::new(SandboxExecutionPlanInput {
        execution_id: ExecutionIdentity::new(),
        schema_revision: 1,
        policy_revision: "v0.30.0-fixed-program-read-session-v1".to_owned(),
        workspace_id: "ws-personal-test".to_owned(),
        session_id: "550e8400-e29b-41d4-a716-446655440099".to_owned(),
        task_id: "550e8400-e29b-41d4-a716-446655440100".to_owned(),
        origin: ExecutionOrigin::LocalInteractive,
        tool_name: "native.program.run:anim:read".to_owned(),
        tool_descriptor_digest: digest_str("native.program.run:anim:read"),
        backend,
        backend_version: attestation.backend_version().to_owned(),
        backend_attestation_digest: attestation.attestation_digest().clone(),
        authorization_root: auth_binding.clone(),
        working_directory: auth_binding.clone(),
        executable: exec_binding,
        inputs: Vec::new(),
        request_identity,
        mounts: vec![MountRule::new(
            auth_binding,
            "/workspace",
            MountAccess::ReadOnly,
            None,
            None,
        )
        .unwrap()],
        network: NetworkMode::None,
        environment,
        environment_values,
        resources,
        process: ProcessPolicy {
            operation: ProcessOperationKind::FixedProgram,
            mode: ExecutionMode::OneShot,
            allow_children: true,
            kill_process_tree: true,
        },
        process_session_ttl_seconds: None,
        normalized_action_digest: digest_str("doctor"),
        risk: RiskAssessment::new([RiskClass::Read, RiskClass::ProcessExecute], ["program.read"])
            .unwrap(),
        approval_mode: ApprovalMode::Approve,
        legal_approval_scopes: BTreeSet::from([ApprovalScope::Once, ApprovalScope::Session]),
        required_controls: native_local_supported_controls(backend),
    })
    .unwrap();

    (registration, plan, exec)
}

#[tokio::test]
async fn fixed_program_executes_injects_secrets_in_memory_and_redacts_output() {
    let dir = tempfile::tempdir().unwrap();
    let workspace = dir.path().join("workspace");
    let tools_dir = dir.path().join("tools");
    fs::create_dir_all(&workspace).unwrap();
    fs::create_dir_all(&tools_dir).unwrap();
    let exe_path = copy_test_executable(&tools_dir);

    let secret_backend = InMemoryProtectedSecretBackend::default();
    let secret_resolver = Arc::new(ProtectedProgramSecretResolver::new(secret_backend));
    secret_resolver
        .store_secret("animation.token", "tok_super_secret_xyz")
        .await
        .unwrap();

    let dummy_runtime = NativeLocalSandboxRuntime::new(
        NativeLocalSandboxConfig {
            backend: current_host_native_backend(),
            timeout: Duration::from_secs(10),
            max_input_bytes: 1_048_576,
            max_output_bytes: 65_536,
        },
        BackendGeneration::new(1).unwrap(),
    )
    .unwrap();

    let (reg, plan, exec) =
        build_fixed_program_fixture(&dummy_runtime, &workspace, &exe_path, true, false);

    // Without program runtime configured, prepare must fail closed with CapabilityMismatch.
    let unconfigured_err = dummy_runtime
        .prepare(plan.clone(), prepare_request())
        .await
        .unwrap_err();
    assert_eq!(unconfigured_err.code(), SandboxErrorCode::CapabilityMismatch);

    let snapshot = ProgramRegistrySnapshot {
        registry_digest: digest_str("reg"),
        programs: BTreeMap::from([("anim".to_owned(), reg)]),
        diagnostics: Vec::new(),
    };
    let registry = Arc::new(InMemoryProgramRegistry::new(snapshot));

    let runtime = dummy_runtime.with_program_runtime(registry, secret_resolver);
    let mut lease = runtime
        .prepare(plan, prepare_request())
        .await
        .expect("prepare fixed program lease");
    let result = runtime
        .activate_one_shot(&mut lease, exec)
        .await
        .expect("activate fixed program");
    assert_eq!(result.exit_code(), 0);
    assert!(!result.timed_out());
    let stdout = String::from_utf8_lossy(result.stdout());
    let stderr = String::from_utf8_lossy(result.stderr());
    assert!(stdout.contains("CFG=/tmp/anim-cfg"), "stdout={stdout}");
    assert!(!stdout.contains("tok_super_secret_xyz"), "secret leaked: {stdout}");
    assert!(!stderr.contains("tok_super_secret_xyz"), "secret leaked on stderr: {stderr}");
    assert!(!stdout.contains("proxysecret99"), "proxy secret leaked: {stdout}");
    assert!(stdout.contains("TOK=[REDACTED]"), "expected redacted token in {stdout}");
    assert!(stderr.contains("ERR=[REDACTED]"), "expected redacted token in {stderr}");
    assert!(
        stdout.contains("PROXY=http://[REDACTED]@proxy.local:8080"),
        "expected redacted proxy userinfo in {stdout}"
    );
    assert!(
        result.redacted_secret_count() >= 3,
        "expected at least 3 redactions, got {}",
        result.redacted_secret_count()
    );
}

#[tokio::test]
async fn fixed_program_enforces_plan_max_input_bytes_and_handles_boundary_secret_redaction() {
    let dir = tempfile::tempdir().unwrap();
    let workspace = dir.path().join("workspace");
    let tools_dir = dir.path().join("tools");
    fs::create_dir_all(&workspace).unwrap();
    fs::create_dir_all(&tools_dir).unwrap();
    let exe_path = copy_test_executable(&tools_dir);

    let secret_resolver = Arc::new(ProtectedProgramSecretResolver::new(
        InMemoryProtectedSecretBackend::default(),
    ));
    secret_resolver
        .store_secret("animation.token", "BOUNDARY_SECRET_TOKEN_XYZ")
        .await
        .unwrap();

    let base_runtime = NativeLocalSandboxRuntime::new(
        NativeLocalSandboxConfig {
            backend: current_host_native_backend(),
            timeout: Duration::from_secs(10),
            max_input_bytes: 1_048_576,
            max_output_bytes: 65_536,
        },
        BackendGeneration::new(1).unwrap(),
    )
    .unwrap();

    let (reg, mut plan, _) =
        build_fixed_program_fixture(&base_runtime, &workspace, &exe_path, true, false);
    let snapshot = ProgramRegistrySnapshot {
        registry_digest: digest_str("reg"),
        programs: BTreeMap::from([("anim".to_owned(), reg.clone())]),
        diagnostics: Vec::new(),
    };
    let runtime = base_runtime.with_program_runtime(
        Arc::new(InMemoryProgramRegistry::new(snapshot)),
        secret_resolver,
    );

    // 1. Plain `native.program.run` without explicit `:<id>:<class>` must fail closed at prepare.
    let auth_canon = fs::canonicalize(&workspace).unwrap();
    let exec_canon = fs::canonicalize(&exe_path).unwrap();
    let exec_display = normalize_native_display_path(&exec_canon);
    let plain_argv = if cfg!(windows) {
        vec![exec_display.clone(), "/C".to_owned(), "echo 0123456789%ANIMATION_CLI_TOKEN% && echo ERR_TAIL_KEEP_12345 1>&2".to_owned()]
    } else {
        vec![exec_display.clone(), "-c".to_owned(), "printf '0123456789%s' \"$ANIMATION_CLI_TOKEN\" && printf 'ERR_TAIL_KEEP_12345' >&2".to_owned()]
    };
    let plain_exec = SandboxExecRequest::new(plain_argv.clone(), Vec::new(), 65_536).unwrap();
    let plain_req = SandboxRequestIdentity::from_normalized(&plain_argv, digest_str(""), 0).unwrap();

    let plain_plan = SandboxExecutionPlan::new(SandboxExecutionPlanInput {
        execution_id: ExecutionIdentity::new(),
        schema_revision: 1,
        policy_revision: "v0.30.0-fixed-program-read-session-v1".to_owned(),
        workspace_id: "ws-personal-test".to_owned(),
        session_id: "550e8400-e29b-41d4-a716-446655440099".to_owned(),
        task_id: "550e8400-e29b-41d4-a716-446655440100".to_owned(),
        origin: ExecutionOrigin::LocalInteractive,
        tool_name: "native.program.run".to_owned(),
        tool_descriptor_digest: digest_str("native.program.run"),
        backend: runtime.backend(),
        backend_version: runtime.attestation().backend_version().to_owned(),
        backend_attestation_digest: runtime.attestation().attestation_digest().clone(),
        authorization_root: plan.authorization_root().clone(),
        working_directory: plan.working_directory().clone(),
        executable: plan.executable().clone(),
        inputs: Vec::new(),
        request_identity: plain_req,
        mounts: plan.mounts().to_vec(),
        network: NetworkMode::None,
        environment: plan.environment().clone(),
        environment_values: plan.environment_values().clone(),
        resources: plan.resources().clone(),
        process: plan.process().clone(),
        process_session_ttl_seconds: None,
        normalized_action_digest: digest_str("doctor"),
        risk: plan.risk().clone(),
        approval_mode: plan.approval_mode(),
        legal_approval_scopes: plan.legal_approval_scopes().clone(),
        required_controls: plan.required_controls().clone(),
    })
    .unwrap();
    let plain_err = runtime.prepare(plain_plan, prepare_request()).await.unwrap_err();
    assert_eq!(plain_err.code(), SandboxErrorCode::CapabilityMismatch);
    let _ = plain_exec;

    // 2. Plan max_input_bytes (8 bytes) enforces stricter ceiling than host config (1 MiB).
    let tiny_limits = ResourceLimits::new(
        1000,
        512 * 1024 * 1024,
        32,
        64 * 1024 * 1024,
        64 * 1024 * 1024,
        512 * 1024 * 1024,
        64 * 1024 * 1024,
        120_000,
        8,
        65_536,
    )
    .unwrap();
    let stdin_payload = b"0123456789abcdef".to_vec();
    let stdin_exec = SandboxExecRequest::new(plain_argv.clone(), stdin_payload.clone(), 65_536).unwrap();
    let stdin_req = SandboxRequestIdentity::from_normalized(
        &plain_argv,
        SecurityDigest::parse(format!("sha256:{:x}", Sha256::digest(&stdin_payload))).unwrap(),
        stdin_payload.len() as u64,
    )
    .unwrap();
    let stdin_plan = SandboxExecutionPlan::new(SandboxExecutionPlanInput {
        execution_id: ExecutionIdentity::new(),
        schema_revision: 1,
        policy_revision: "v0.30.0-fixed-program-read-session-v1".to_owned(),
        workspace_id: "ws-personal-test".to_owned(),
        session_id: "550e8400-e29b-41d4-a716-446655440099".to_owned(),
        task_id: "550e8400-e29b-41d4-a716-446655440100".to_owned(),
        origin: ExecutionOrigin::LocalInteractive,
        tool_name: "native.program.run:anim:read".to_owned(),
        tool_descriptor_digest: digest_str("native.program.run:anim:read"),
        backend: runtime.backend(),
        backend_version: runtime.attestation().backend_version().to_owned(),
        backend_attestation_digest: runtime.attestation().attestation_digest().clone(),
        authorization_root: plan.authorization_root().clone(),
        working_directory: plan.working_directory().clone(),
        executable: plan.executable().clone(),
        inputs: Vec::new(),
        request_identity: stdin_req,
        mounts: plan.mounts().to_vec(),
        network: NetworkMode::None,
        environment: plan.environment().clone(),
        environment_values: plan.environment_values().clone(),
        resources: tiny_limits,
        process: plan.process().clone(),
        process_session_ttl_seconds: None,
        normalized_action_digest: digest_str("doctor"),
        risk: plan.risk().clone(),
        approval_mode: plan.approval_mode(),
        legal_approval_scopes: plan.legal_approval_scopes().clone(),
        required_controls: plan.required_controls().clone(),
    })
    .unwrap();
    let mut lease_stdin = runtime.prepare(stdin_plan, prepare_request()).await.unwrap();
    let stdin_err = runtime
        .activate_one_shot(&mut lease_stdin, stdin_exec)
        .await
        .unwrap_err();
    assert_eq!(stdin_err.code(), SandboxErrorCode::OutputLimitExceeded);

    // 3. Secret straddling output cap (28 bytes) must NEVER leak prefix; stderr tail preserved & valid UTF-8.
    let tight_limits = ResourceLimits::new(
        1000,
        512 * 1024 * 1024,
        32,
        64 * 1024 * 1024,
        64 * 1024 * 1024,
        512 * 1024 * 1024,
        64 * 1024 * 1024,
        120_000,
        1_024,
        28,
    )
    .unwrap();
    let boundary_exec = SandboxExecRequest::new(plain_argv.clone(), Vec::new(), 28).unwrap();
    let boundary_req = SandboxRequestIdentity::from_normalized(&plain_argv, digest_str(""), 0).unwrap();
    plan = SandboxExecutionPlan::new(SandboxExecutionPlanInput {
        execution_id: ExecutionIdentity::new(),
        schema_revision: 1,
        policy_revision: "v0.30.0-fixed-program-read-session-v1".to_owned(),
        workspace_id: "ws-personal-test".to_owned(),
        session_id: "550e8400-e29b-41d4-a716-446655440099".to_owned(),
        task_id: "550e8400-e29b-41d4-a716-446655440100".to_owned(),
        origin: ExecutionOrigin::LocalInteractive,
        tool_name: "native.program.run:anim:read".to_owned(),
        tool_descriptor_digest: digest_str("native.program.run:anim:read"),
        backend: runtime.backend(),
        backend_version: runtime.attestation().backend_version().to_owned(),
        backend_attestation_digest: runtime.attestation().attestation_digest().clone(),
        authorization_root: plan.authorization_root().clone(),
        working_directory: plan.working_directory().clone(),
        executable: plan.executable().clone(),
        inputs: Vec::new(),
        request_identity: boundary_req,
        mounts: plan.mounts().to_vec(),
        network: NetworkMode::None,
        environment: EnvironmentPolicy::new(Vec::<String>::new(), ["ANIMATION_CLI_TOKEN".to_owned()]).unwrap(),
        environment_values: BTreeMap::new(),
        resources: tight_limits,
        process: plan.process().clone(),
        process_session_ttl_seconds: None,
        normalized_action_digest: digest_str("doctor"),
        risk: plan.risk().clone(),
        approval_mode: plan.approval_mode(),
        legal_approval_scopes: plan.legal_approval_scopes().clone(),
        required_controls: plan.required_controls().clone(),
    })
    .unwrap();
    let mut lease_boundary = runtime.prepare(plan, prepare_request()).await.unwrap();
    let res = runtime
        .activate_one_shot(&mut lease_boundary, boundary_exec)
        .await
        .unwrap();
    let out_str = std::str::from_utf8(res.stdout()).expect("valid utf8 stdout");
    let err_str = std::str::from_utf8(res.stderr()).expect("valid utf8 stderr");
    assert!(!out_str.contains("BOUNDARY"), "secret prefix leaked: {out_str}");
    assert!(!out_str.contains("[REDA") || out_str.contains("[REDACTED]"), "broken redaction marker: {out_str}");
    assert!(res.stdout().len() + res.stderr().len() <= 28);
    assert!(res.truncated());
    assert!(res.redacted_secret_count() >= 1);
    assert!(!err_str.is_empty(), "expected preserved stderr tail");
    let _ = auth_canon;
}

#[tokio::test]
async fn fixed_program_rejects_toctou_tamper_and_missing_secret() {
    let dir = tempfile::tempdir().unwrap();
    let workspace = dir.path().join("workspace");
    let tools_dir = dir.path().join("tools");
    fs::create_dir_all(&workspace).unwrap();
    fs::create_dir_all(&tools_dir).unwrap();
    let exe_path = copy_test_executable(&tools_dir);

    let secret_backend = InMemoryProtectedSecretBackend::default();
    let secret_resolver = Arc::new(ProtectedProgramSecretResolver::new(secret_backend));

    let base_runtime = NativeLocalSandboxRuntime::new(
        NativeLocalSandboxConfig {
            backend: current_host_native_backend(),
            timeout: Duration::from_secs(10),
            max_input_bytes: 1_048_576,
            max_output_bytes: 65_536,
        },
        BackendGeneration::new(1).unwrap(),
    )
    .unwrap();
    let (reg, plan, exec) =
        build_fixed_program_fixture(&base_runtime, &workspace, &exe_path, true, false);
    let snapshot = ProgramRegistrySnapshot {
        registry_digest: digest_str("reg"),
        programs: BTreeMap::from([("anim".to_owned(), reg)]),
        diagnostics: Vec::new(),
    };
    let runtime = base_runtime.with_program_runtime(
        Arc::new(InMemoryProgramRegistry::new(snapshot)),
        secret_resolver.clone(),
    );

    // Missing secret fails closed with BackendUnavailable.
    let mut lease_missing_secret = runtime
        .prepare(plan.clone(), prepare_request())
        .await
        .unwrap();
    let missing_err = runtime
        .activate_one_shot(&mut lease_missing_secret, exec.clone())
        .await
        .unwrap_err();
    assert_eq!(missing_err.code(), SandboxErrorCode::BackendUnavailable);

    // Store secret, prepare cleanly, then tamper binary bytes -> ResourceIdentityChanged.
    secret_resolver
        .store_secret("animation.token", "tok_valid")
        .await
        .unwrap();
    let mut lease_tamper = runtime.prepare(plan, prepare_request()).await.unwrap();
    let mut bytes = fs::read(&exe_path).unwrap();
    bytes.push(0x00);
    fs::write(&exe_path, bytes).unwrap();
    let tamper_err = runtime
        .activate_one_shot(&mut lease_tamper, exec)
        .await
        .unwrap_err();
    assert_eq!(tamper_err.code(), SandboxErrorCode::ResourceIdentityChanged);
}

#[cfg(unix)]
#[tokio::test]
async fn fixed_program_respects_32mib_rlimit_fsize_on_unix() {
    let dir = tempfile::tempdir().unwrap();
    let workspace = dir.path().join("workspace");
    let tools_dir = dir.path().join("tools");
    fs::create_dir_all(&workspace).unwrap();
    fs::create_dir_all(&tools_dir).unwrap();
    let exe_path = copy_test_executable(&tools_dir);
    let out_file = workspace.join("big.bin");

    let secret_resolver = Arc::new(ProtectedProgramSecretResolver::new(
        InMemoryProtectedSecretBackend::default(),
    ));
    let base_runtime = NativeLocalSandboxRuntime::new(
        NativeLocalSandboxConfig {
            backend: current_host_native_backend(),
            timeout: Duration::from_secs(10),
            max_input_bytes: 1_048_576,
            max_output_bytes: 65_536,
        },
        BackendGeneration::new(1).unwrap(),
    )
    .unwrap();
    let (reg, _, _) =
        build_fixed_program_fixture(&base_runtime, &workspace, &exe_path, false, true);

    let auth_canon = fs::canonicalize(&workspace).unwrap();
    let exec_canon = fs::canonicalize(&exe_path).unwrap();
    let auth_display = normalize_native_display_path(&auth_canon);
    let exec_display = normalize_native_display_path(&exec_canon);
    let script = format!("dd if=/dev/zero of={} bs=1M count=20 2>/dev/null", out_file.display());
    let argv = vec![exec_display.clone(), "-c".to_owned(), script];
    let resources = ResourceLimits::bounded_defaults()
        .with_max_file_size_bytes(32 * 1024 * 1024)
        .unwrap();
    let exec = SandboxExecRequest::new(argv.clone(), Vec::new(), resources.max_output_bytes()).unwrap();
    let auth_binding = ResourceBinding::new(
        auth_display,
        inspect_native_resource_identity(&auth_canon, base_runtime.backend()).unwrap(),
    )
    .unwrap();
    let exec_binding = ResourceBinding::new(
        exec_display,
        inspect_native_resource_identity(&exec_canon, base_runtime.backend()).unwrap(),
    )
    .unwrap();
    let plan = SandboxExecutionPlan::new(SandboxExecutionPlanInput {
        execution_id: ExecutionIdentity::new(),
        schema_revision: 1,
        policy_revision: "v0.30.0-fixed-program-read-session-v1".to_owned(),
        workspace_id: "ws-personal-test".to_owned(),
        session_id: "550e8400-e29b-41d4-a716-446655440099".to_owned(),
        task_id: "550e8400-e29b-41d4-a716-446655440100".to_owned(),
        origin: ExecutionOrigin::LocalInteractive,
        tool_name: "native.program.run:anim:read".to_owned(),
        tool_descriptor_digest: digest_str("native.program.run:anim:read"),
        backend: base_runtime.backend(),
        backend_version: base_runtime.attestation().backend_version().to_owned(),
        backend_attestation_digest: base_runtime.attestation().attestation_digest().clone(),
        authorization_root: auth_binding.clone(),
        working_directory: auth_binding.clone(),
        executable: exec_binding,
        inputs: Vec::new(),
        request_identity: SandboxRequestIdentity::from_normalized(&argv, digest_str(""), 0).unwrap(),
        mounts: vec![MountRule::new(auth_binding, "/workspace", MountAccess::ReadOnly, None, None).unwrap()],
        network: NetworkMode::None,
        environment: EnvironmentPolicy::empty(),
        environment_values: BTreeMap::new(),
        resources,
        process: ProcessPolicy {
            operation: ProcessOperationKind::FixedProgram,
            mode: ExecutionMode::OneShot,
            allow_children: true,
            kill_process_tree: true,
        },
        process_session_ttl_seconds: None,
        normalized_action_digest: digest_str("doctor"),
        risk: RiskAssessment::new([RiskClass::Read, RiskClass::ProcessExecute], ["program.read"]).unwrap(),
        approval_mode: ApprovalMode::Approve,
        legal_approval_scopes: BTreeSet::from([ApprovalScope::Once, ApprovalScope::Session]),
        required_controls: native_local_supported_controls(base_runtime.backend()),
    })
    .unwrap();

    let snapshot = ProgramRegistrySnapshot {
        registry_digest: digest_str("reg"),
        programs: BTreeMap::from([("anim".to_owned(), reg)]),
        diagnostics: Vec::new(),
    };
    let runtime = base_runtime.with_program_runtime(
        Arc::new(InMemoryProgramRegistry::new(snapshot)),
        secret_resolver,
    );
    let mut lease = runtime.prepare(plan, prepare_request()).await.unwrap();
    let res = runtime.activate_one_shot(&mut lease, exec).await.unwrap();
    assert_eq!(res.exit_code(), 0);
    assert_eq!(fs::metadata(&out_file).unwrap().len(), 20 * 1024 * 1024);
}
