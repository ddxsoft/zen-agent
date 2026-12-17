use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use sha2::{Digest, Sha256};
use tokio_util::sync::CancellationToken;
use zen_agent_adapters::{
    current_host_native_backend, default_native_shell_executable,
    inspect_native_resource_identity, native_local_supported_controls, normalize_native_display_path,
    InMemoryProgramRegistry, InMemoryProtectedSecretBackend, NativeLocalSandboxConfig,
    NativeLocalSandboxRuntime, ProgramExecutionObserverGuard, ProgramExecutionObserverHub,
    ProgramProgressEvent, ProtectedProgramSecretResolver,
};
use zen_agent_domain::{
    ApprovalMode, ApprovalScope, BackendGeneration, EnvironmentPolicy, ExecutionIdentity,
    ExecutionMode, ExecutionOrigin, LeaseNonce, LeaseOwnerToken, MountAccess, MountRule,
    NetworkMode, ProcessOperationKind, ProcessPolicy, ProgramContractSpec, ProgramEnvelopeMode,
    ProgramRegistration, ProgramRegistrySnapshot, ProgramSubcommandClass, ResourceBinding,
    ResourceLimits, RiskAssessment, RiskClass, SandboxErrorCode,
    SandboxExecRequest, SandboxExecutionPlan, SandboxExecutionPlanInput, SandboxLease,
    SandboxLeaseId,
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
    build_fixed_program_fixture_with(
        runtime,
        workspace,
        executable_path,
        include_secret_ref,
        with_fsize_32m,
        None,
        None,
    )
}

/// Fixture variant that widens the output budget for redacted-offload coverage
/// and optionally replaces the child command line.
fn build_fixed_program_fixture_with(
    runtime: &NativeLocalSandboxRuntime,
    workspace: &Path,
    executable_path: &Path,
    include_secret_ref: bool,
    with_fsize_32m: bool,
    max_output_bytes: Option<u64>,
    command_line: Option<&str>,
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
        async_allowed: false,
        default_wait_secs: None,
        offload_large_output: false,
        output_inline_budget_bytes: 32 * 1024,
        program_output_offload_max_bytes: 16 * 1024 * 1024,
        trusted_session_eligible: false,
        async_wakeup: zen_agent_domain::ProgramAsyncWakeupMode::NotifyOnly,
        max_auto_resume_per_session: zen_agent_domain::DEFAULT_MAX_AUTO_RESUME_PER_SESSION,
        write_lock_scope: zen_agent_domain::ProgramWriteLockScope::Program,
        write_lock_arg_flags: Vec::new(),
        max_concurrent_writes: zen_agent_domain::DEFAULT_MAX_CONCURRENT_WRITES,
        trace_env: zen_agent_domain::ProgramTraceEnvSpec::default(),
        pre_confirm_link: None,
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
            command_line
                .unwrap_or("echo TOK=%ANIMATION_CLI_TOKEN% CFG=%ANIMATION_CLI_CONFIG_DIR% PROXY=%HTTPS_PROXY% && echo ERR=%ANIMATION_CLI_TOKEN% 1>&2")
                .to_owned(),
        ]
    } else {
        vec![
            exec_display,
            "-c".to_owned(),
            command_line
                .unwrap_or("printf 'TOK=%s CFG=%s PROXY=%s' \"$ANIMATION_CLI_TOKEN\" \"$ANIMATION_CLI_CONFIG_DIR\" \"$HTTPS_PROXY\" && printf 'ERR=%s' \"$ANIMATION_CLI_TOKEN\" >&2")
                .to_owned(),
        ]
    };

    let mut resources = match max_output_bytes {
        Some(bytes) => ResourceLimits::new(
            1000,
            512 * 1024 * 1024,
            32,
            64 * 1024 * 1024,
            64 * 1024 * 1024,
            512 * 1024 * 1024,
            64 * 1024 * 1024,
            120_000,
            1024 * 1024,
            bytes,
        )
        .unwrap(),
        None => ResourceLimits::bounded_defaults(),
    };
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

const STREAM_PROGRESS_SECRET: &str = "tok_stream_secret_xyz";
const STREAM_STDERR_FIXED_LINES: usize = 5;
const STREAM_MULTIBYTE_LINE: &str = "MULTI=";
const STREAM_MULTIBYTE_CHARS: usize = 400;
const STREAM_STDERR_LOOP_LINES: usize = 40;
const STREAM_STDERR_TOTAL_LINES: usize = STREAM_STDERR_FIXED_LINES + STREAM_STDERR_LOOP_LINES;
const STREAM_PROGRESS_LINE_MAX_BYTES: usize = 512;
const STREAM_STDOUT_ENVELOPE: &str = r#"{"schema":"zen.program.v1","status":"ok"}"#;

/// Builds a cross-platform shell argv for the copied host shell used by the other
/// fixed-program smoke tests: several `stderr` batches (including a plaintext
/// injected secret, a raw control byte and >512-byte ASCII/multibyte lines) plus
/// one complete `stdout` JSON envelope.
fn streaming_progress_argv(exec_display: &str) -> Vec<String> {
    // The host shell is cmd.exe on Windows, whose argument quoting mangles embedded
    // double quotes, so the JSON envelope is copied verbatim from a workspace file.
    let long_line = format!("LONG=%s{}", "A".repeat(700));
    let (secret_head, secret_tail) = STREAM_PROGRESS_SECRET.split_at(14);
    if cfg!(windows) {
        let mut commands = vec!["type envelope.json".to_owned()];
        commands.push(format!("echo {long_line} 1>&2").replace("%s", "%ANIMATION_CLI_TOKEN%"));
        commands.push("type multibyte.txt 1>&2".to_owned());
        commands.push(format!(
            "echo CTRL{}CHAR SEC=%ANIMATION_CLI_TOKEN% 1>&2",
            '\u{8}'
        ));
        commands.push("echo PROXY=%HTTPS_PROXY% 1>&2".to_owned());
        commands.push(format!(
            "echo EVASION={secret_head}{}{secret_tail} 1>&2",
            '\u{8}'
        ));
        commands.push(format!(
            "for /L %i in (1,1,{STREAM_STDERR_LOOP_LINES}) do @echo LINE%i ERR=%ANIMATION_CLI_TOKEN% 1>&2"
        ));
        vec![exec_display.to_owned(), "/C".to_owned(), commands.join(" & ")]
    } else {
        let script = format!(
            "cat envelope.json; \
             printf '{long_line}\\n' \"$ANIMATION_CLI_TOKEN\" >&2; \
             cat multibyte.txt >&2; \
             printf 'CTRL\\bCHAR SEC=%s\\n' \"$ANIMATION_CLI_TOKEN\" >&2; \
             printf 'PROXY=%s\\n' \"$HTTPS_PROXY\" >&2; \
             printf 'EVASION={secret_head}\\b{secret_tail}\\n' >&2; \
             i=1; while [ $i -le {STREAM_STDERR_LOOP_LINES} ]; do \
                 printf 'LINE%s ERR=%s\\n' \"$i\" \"$ANIMATION_CLI_TOKEN\" >&2; \
                 i=$((i+1)); \
             done"
        );
        vec![exec_display.to_owned(), "-c".to_owned(), script]
    }
}

/// Rebuilds the fixture plan so its approved request identity and environment match
/// a custom argv (and optional extra non-secret environment variables).
fn rebuild_plan_with_argv_and_env(
    plan: &SandboxExecutionPlan,
    argv: &[String],
    extra_env: &[(&str, &str)],
) -> (SandboxExecRequest, SandboxExecutionPlan) {
    rebuild_plan_with_argv_env_and_resources(plan, argv, extra_env, plan.resources().clone())
}

/// Rebuilds the fixture plan with a replacement [`ResourceLimits`] (used by the
/// wall-clock timeout test to shorten the plan's deadline).
fn rebuild_plan_with_argv_env_and_resources(
    plan: &SandboxExecutionPlan,
    argv: &[String],
    extra_env: &[(&str, &str)],
    resources: ResourceLimits,
) -> (SandboxExecRequest, SandboxExecutionPlan) {
    let mut environment_values = plan.environment_values().clone();
    for (name, value) in extra_env {
        environment_values.insert((*name).to_owned(), (*value).to_owned());
    }
    let environment = EnvironmentPolicy::new(
        environment_values.keys().cloned().collect::<Vec<_>>(),
        plan.environment()
            .secret_references()
            .iter()
            .cloned()
            .collect::<Vec<_>>(),
    )
    .unwrap();
    let exec = SandboxExecRequest::new(
        argv.to_vec(),
        Vec::new(),
        resources.max_output_bytes(),
    )
    .unwrap();
    let request_identity =
        SandboxRequestIdentity::from_normalized(argv, digest_str(""), 0).unwrap();
    let rebuilt = SandboxExecutionPlan::new(SandboxExecutionPlanInput {
        execution_id: plan.execution_id().clone(),
        schema_revision: plan.schema_revision(),
        policy_revision: plan.policy_revision().to_owned(),
        workspace_id: plan.workspace_id().to_owned(),
        session_id: plan.session_id().to_owned(),
        task_id: plan.task_id().to_owned(),
        origin: plan.origin(),
        tool_name: plan.tool_name().to_owned(),
        tool_descriptor_digest: plan.tool_descriptor_digest().clone(),
        backend: plan.backend(),
        backend_version: plan.backend_version().to_owned(),
        backend_attestation_digest: plan.backend_attestation_digest().clone(),
        authorization_root: plan.authorization_root().clone(),
        working_directory: plan.working_directory().clone(),
        executable: plan.executable().clone(),
        inputs: plan.inputs().to_vec(),
        request_identity,
        mounts: plan.mounts().to_vec(),
        network: plan.network(),
        environment,
        environment_values,
        resources,
        process: plan.process().clone(),
        process_session_ttl_seconds: plan.process_session_ttl_seconds(),
        normalized_action_digest: plan.normalized_action_digest().clone(),
        risk: plan.risk().clone(),
        approval_mode: plan.approval_mode(),
        legal_approval_scopes: plan.legal_approval_scopes().clone(),
        required_controls: plan.required_controls().clone(),
    })
    .unwrap();
    (exec, rebuilt)
}

fn rebuild_plan_with_argv(
    plan: &SandboxExecutionPlan,
    argv: &[String],
) -> (SandboxExecRequest, SandboxExecutionPlan) {
    rebuild_plan_with_argv_and_env(plan, argv, &[])
}

#[tokio::test]
async fn fixed_program_streams_redacted_stderr_progress_without_splitting_stdout() {
    let dir = tempfile::tempdir().unwrap();
    let workspace = dir.path().join("workspace");
    let tools_dir = dir.path().join("tools");
    fs::create_dir_all(&workspace).unwrap();
    fs::create_dir_all(&tools_dir).unwrap();
    fs::write(workspace.join("envelope.json"), STREAM_STDOUT_ENVELOPE.as_bytes()).unwrap();
    let multibyte_line = format!(
        "{STREAM_MULTIBYTE_LINE}{}\n",
        "é".repeat(STREAM_MULTIBYTE_CHARS)
    );
    fs::write(workspace.join("multibyte.txt"), multibyte_line.as_bytes()).unwrap();
    let exe_path = copy_test_executable(&tools_dir);

    let secret_resolver = Arc::new(ProtectedProgramSecretResolver::new(
        InMemoryProtectedSecretBackend::default(),
    ));
    secret_resolver
        .store_secret("animation.token", STREAM_PROGRESS_SECRET)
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
    let (reg, base_plan, _) =
        build_fixed_program_fixture(&base_runtime, &workspace, &exe_path, true, false);
    let exec_display =
        normalize_native_display_path(&fs::canonicalize(&exe_path).unwrap());
    let argv = streaming_progress_argv(&exec_display);
    let (exec, plan) = rebuild_plan_with_argv(&base_plan, &argv);
    let execution_id = plan.execution_id().to_string();

    let hub = Arc::new(ProgramExecutionObserverHub::new());
    let (progress_tx, mut progress_rx) = tokio::sync::mpsc::channel(64);
    let guard = hub.register(
        execution_id.clone(),
        CancellationToken::new(),
        progress_tx,
    );
    assert!(hub.is_registered(&execution_id));

    let snapshot = ProgramRegistrySnapshot {
        registry_digest: digest_str("reg"),
        programs: BTreeMap::from([("anim".to_owned(), reg)]),
        diagnostics: Vec::new(),
    };
    let runtime = base_runtime
        .with_program_runtime(
            Arc::new(InMemoryProgramRegistry::new(snapshot)),
            secret_resolver,
        )
        .with_program_observer_hub(hub.clone());

    let mut lease = runtime.prepare(plan, prepare_request()).await.unwrap();
    let result = runtime
        .activate_one_shot(&mut lease, exec)
        .await
        .expect("activate fixed program with streaming observer");

    // Final stdout must be the complete, unsplit JSON envelope.
    let stdout = String::from_utf8(result.stdout().to_vec()).expect("stdout is valid utf8");
    assert_eq!(stdout, STREAM_STDOUT_ENVELOPE, "stdout envelope corrupted: {stdout}");
    assert_eq!(stdout.lines().count(), 1, "stdout envelope was split: {stdout}");

    // Buffered stderr keeps all lines but is redacted exactly like before this change.
    let stderr = String::from_utf8_lossy(result.stderr());
    assert!(!stderr.contains(STREAM_PROGRESS_SECRET), "secret leaked: {stderr}");
    assert!(!stderr.contains("proxysecret99"), "proxy secret leaked: {stderr}");
    assert_eq!(
        stderr.lines().count(),
        STREAM_STDERR_TOTAL_LINES,
        "buffered stderr line count changed: {stderr}"
    );
    assert!(!result.truncated(), "streaming progress must not consume the final budget");
    assert_eq!(result.exit_code(), 0);

    // Collect every progress event that survived the non-blocking rate limiter.
    let mut events = Vec::new();
    while let Ok(event) = progress_rx.try_recv() {
        events.push(event);
    }
    assert!(
        events.len() >= 5,
        "expected the initial burst of progress events, got {}",
        events.len()
    );
    assert!(
        events.len() < STREAM_STDERR_TOTAL_LINES,
        "rate limiter did not drop any of {} stderr lines (got {})",
        STREAM_STDERR_TOTAL_LINES,
        events.len()
    );
    let max_elapsed_ms = events.last().unwrap().elapsed_ms();
    let rate_limit_ceiling = 5 + max_elapsed_ms / 200 + 1;
    assert!(
        (events.len() as u64) <= rate_limit_ceiling,
        "rate limit exceeded: {} events within {}ms",
        events.len(),
        max_elapsed_ms
    );
    for event in &events {
        assert_eq!(event.execution_id(), execution_id);
        let line = event.line_redacted();
        assert!(!line.contains(STREAM_PROGRESS_SECRET), "secret leaked into progress: {line}");
        assert!(!line.contains("proxysecret99"), "proxy secret leaked into progress: {line}");
        assert!(
            !line.chars().any(char::is_control),
            "control character leaked into progress: {line:?}"
        );
        assert!(
            line.len() <= STREAM_PROGRESS_LINE_MAX_BYTES,
            "progress line exceeded {} bytes: {}",
            STREAM_PROGRESS_LINE_MAX_BYTES,
            line.len()
        );
    }
    assert!(
        events.iter().any(|event| event.line_redacted().contains("[REDACTED]")),
        "no redacted progress line observed"
    );
    let long_line = &events[0];
    assert!(
        long_line.line_redacted().starts_with("LONG=[REDACTED]"),
        "first progress line not redacted: {}",
        long_line.line_redacted()
    );
    assert_eq!(
        long_line.line_redacted().len(),
        STREAM_PROGRESS_LINE_MAX_BYTES,
        "long progress line was not utf8-safely truncated"
    );
    let multibyte = &events[1];
    assert!(
        multibyte.line_redacted().starts_with(STREAM_MULTIBYTE_LINE),
        "multibyte progress line lost its prefix: {}",
        multibyte.line_redacted()
    );
    assert_eq!(
        multibyte.line_redacted().len(),
        STREAM_PROGRESS_LINE_MAX_BYTES,
        "multibyte progress line was not truncated at the byte ceiling"
    );
    assert!(
        multibyte.line_redacted().ends_with('é'),
        "multibyte progress line was split mid-codepoint"
    );
    assert_eq!(
        multibyte.line_redacted().chars().count(),
        STREAM_MULTIBYTE_LINE.len()
            + (STREAM_PROGRESS_LINE_MAX_BYTES - STREAM_MULTIBYTE_LINE.len()) / 2,
        "multibyte truncation did not land on a codepoint boundary"
    );
    assert!(
        events
            .iter()
            .any(|event| event.line_redacted().starts_with("CTRLCHAR")),
        "control characters were not cleaned from progress lines"
    );
    assert!(
        events
            .iter()
            .any(|event| event.line_redacted().contains("EVASION=[REDACTED]")),
        "control-byte secret evasion was not redacted: {:?}",
        events
            .iter()
            .map(|event| event.line_redacted())
            .collect::<Vec<_>>()
    );

    drop(guard);
    assert!(!hub.is_registered(&execution_id), "observer guard did not unregister");
}

// ---------------------------------------------------------------------------
// Task 6: two-phase graceful interrupt (SIGINT / CTRL_BREAK -> grace -> kill)
// ---------------------------------------------------------------------------

const INTERRUPT_HELPER_ENV: &str = "ZEN_FIXED_PROGRAM_INTERRUPT_HELPER";
const INTERRUPT_HELPER_TEST_NAME: &str = "fixed_program_interrupt_helper_child";

/// Number of stderr lines used to prove the progress sink cannot back-pressure the
/// child: enough bytes to overflow the OS pipe buffer if the stderr reader ever
/// awaited on the progress channel instead of dropping on a full channel.
const STREAM_FLOOD_STDERR_LINES: usize = 3000;

/// Builds a shell argv that emits the complete stdout envelope and then floods
/// stderr with many short lines, exercising the non-blocking progress sink.
fn stderr_flood_argv(exec_display: &str, lines: usize) -> Vec<String> {
    if cfg!(windows) {
        let script = format!(
            "type envelope.json & for /L %i in (1,1,{lines}) do @echo PROGRESS_%i_PADDING_PADDING 1>&2"
        );
        vec![exec_display.to_owned(), "/C".to_owned(), script]
    } else {
        let script = format!(
            "cat envelope.json; i=1; while [ $i -le {lines} ]; do \
                 printf 'PROGRESS_%s_PADDING_PADDING\\n' \"$i\" >&2; \
                 i=$((i+1)); \
             done"
        );
        vec![exec_display.to_owned(), "-c".to_owned(), script]
    }
}

/// Proves the progress sink never back-pressures the child: a capacity-1 channel whose
/// receiver is never drained (and is dropped mid-run) must not stall the stderr reader
/// or the child, the stdout envelope must stay intact, and the closed channel must not
/// panic.
#[tokio::test]
async fn fixed_program_progress_channel_never_backpressures_the_child() {
    let dir = tempfile::tempdir().unwrap();
    let workspace = dir.path().join("workspace");
    let tools_dir = dir.path().join("tools");
    fs::create_dir_all(&workspace).unwrap();
    fs::create_dir_all(&tools_dir).unwrap();
    fs::write(
        workspace.join("envelope.json"),
        STREAM_STDOUT_ENVELOPE.as_bytes(),
    )
    .unwrap();
    let exe_path = copy_test_executable(&tools_dir);

    let base_runtime = NativeLocalSandboxRuntime::new(
        NativeLocalSandboxConfig {
            backend: current_host_native_backend(),
            timeout: Duration::from_secs(30),
            max_input_bytes: 1_048_576,
            max_output_bytes: 65_536,
        },
        BackendGeneration::new(1).unwrap(),
    )
    .unwrap();
    let (reg, base_plan, _) =
        build_fixed_program_fixture(&base_runtime, &workspace, &exe_path, false, false);
    let exec_display = normalize_native_display_path(&fs::canonicalize(&exe_path).unwrap());
    let argv = stderr_flood_argv(&exec_display, STREAM_FLOOD_STDERR_LINES);
    let (exec, plan) = rebuild_plan_with_argv(&base_plan, &argv);
    let execution_id = plan.execution_id().to_string();

    let hub = Arc::new(ProgramExecutionObserverHub::new());
    // Capacity 1, never drained: a blocking send would stop the stderr reader after one
    // event, fill the child's stderr pipe and deadlock the child.
    let (progress_tx, mut progress_rx) = tokio::sync::mpsc::channel(1);
    let guard = hub.register(
        execution_id.clone(),
        CancellationToken::new(),
        progress_tx,
    );

    let snapshot = ProgramRegistrySnapshot {
        registry_digest: digest_str("reg"),
        programs: BTreeMap::from([("anim".to_owned(), reg)]),
        diagnostics: Vec::new(),
    };
    let runtime = base_runtime
        .with_program_runtime(
            Arc::new(InMemoryProgramRegistry::new(snapshot)),
            Arc::new(ProtectedProgramSecretResolver::new(
                InMemoryProtectedSecretBackend::default(),
            )),
        )
        .with_program_observer_hub(hub.clone());
    let mut lease = runtime.prepare(plan, prepare_request()).await.unwrap();

    let activation =
        tokio::spawn(async move { runtime.activate_one_shot(&mut lease, exec).await });
    // Wait until the child is already streaming stderr, then drop the receiver mid-run.
    let first_event = tokio::time::timeout(Duration::from_secs(10), progress_rx.recv())
        .await
        .expect("no progress event reached the undrained capacity-1 channel")
        .expect("progress channel closed before the child produced a line");
    assert_eq!(first_event.execution_id(), execution_id);
    drop(progress_rx);

    let result = tokio::time::timeout(Duration::from_secs(20), activation)
        .await
        .expect("child stalled on the full progress channel")
        .expect("activate task panicked")
        .expect("activate returned a sandbox error");

    assert_eq!(
        result.exit_code(),
        0,
        "flooding stderr with an undrained progress channel must not fail the child"
    );
    let stdout = String::from_utf8(result.stdout().to_vec()).expect("stdout is valid utf8");
    assert_eq!(
        stdout, STREAM_STDOUT_ENVELOPE,
        "stdout envelope corrupted by stderr progress flooding: {stdout}"
    );
    drop(guard);
    assert!(!hub.is_registered(&execution_id));
}

/// Copies the running test binary into the fixed-program tools directory; the
/// copied binary is re-invoked through the managed runtime in helper mode.
fn copy_interrupt_helper_executable(dir: &Path) -> PathBuf {
    let source = std::env::current_exe().expect("current test executable");
    let filename = if cfg!(windows) {
        "fixed_program_interrupt_helper.exe"
    } else {
        "fixed_program_interrupt_helper"
    };
    let target = dir.join(filename);
    fs::copy(&source, &target).expect("copy test executable as fixed-program interrupt helper");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut perms = fs::metadata(&target).unwrap().permissions();
        perms.set_mode(0o755);
        fs::set_permissions(&target, perms).unwrap();
    }
    target
}

fn interrupt_helper_argv(exec_display: &str) -> Vec<String> {
    vec![
        exec_display.to_owned(),
        "--ignored".to_owned(),
        "--exact".to_owned(),
        INTERRUPT_HELPER_TEST_NAME.to_owned(),
    ]
}

async fn wait_for_file(path: &Path, timeout: Duration) -> bool {
    let deadline = std::time::Instant::now() + timeout;
    loop {
        if path.is_file() {
            return true;
        }
        if std::time::Instant::now() >= deadline {
            return false;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

fn process_is_alive(pid: u32) -> bool {
    #[cfg(windows)]
    {
        use interrupt_helper_win32::*;
        let handle = unsafe { OpenProcess(SYNCHRONIZE, 0, pid) };
        if handle.is_null() {
            return false;
        }
        let wait = unsafe { WaitForSingleObject(handle, 0) };
        unsafe { CloseHandle(handle) };
        wait == WAIT_TIMEOUT
    }
    #[cfg(unix)]
    {
        extern "C" {
            fn kill(pid: std::os::raw::c_int, signal: std::os::raw::c_int) -> std::os::raw::c_int;
        }
        unsafe { kill(pid as std::os::raw::c_int, 0) == 0 }
    }
}

#[cfg(windows)]
mod interrupt_helper_win32 {
    use std::ffi::c_void;

    #[link(name = "kernel32")]
    extern "system" {
        pub fn SetConsoleCtrlHandler(
            handler: Option<unsafe extern "system" fn(u32) -> i32>,
            add: i32,
        ) -> i32;
        pub fn ExitProcess(exit_code: u32);
        pub fn OpenProcess(access: u32, inherit: i32, process_id: u32) -> *mut c_void;
        pub fn WaitForSingleObject(handle: *mut c_void, milliseconds: u32) -> u32;
        pub fn CloseHandle(handle: *mut c_void) -> i32;
        pub fn GetConsoleProcessList(lpdw_process_list: *mut u32, dw_process_count: u32) -> u32;
    }

    pub const SYNCHRONIZE: u32 = 0x0010_0000;
    pub const WAIT_TIMEOUT: u32 = 0x0000_0102;
}

/// Whether this host can deliver a console control event to a managed child.
///
/// `GenerateConsoleCtrlEvent` and `SetConsoleCtrlHandler` are no-ops when the current
/// process has no console (a Windows service or a headless CI agent), so the graceful
/// `CTRL_BREAK` cannot be delivered there; the runtime then degrades to
/// grace-then-force-kill (the graceful phase is attempted, the grace window expires, and
/// the process tree is terminated). The plan/spec decision between a dedicated console
/// and this documented degradation is the controller's call, so the runtime's
/// `CREATE_NO_WINDOW` policy is intentionally unchanged. Tests use this helper to skip
/// only the assertions that require a shared console while still running the
/// force-kill/timeout/no-orphan invariants that work headless. It mirrors the runtime's
/// `windows_job::current_process_has_console` (`GetConsoleProcessList` also reports
/// windowless ConPTY consoles, unlike `GetConsoleWindow`).
#[cfg(windows)]
fn host_has_console() -> bool {
    let mut process_ids = [0u32; 2];
    unsafe {
        interrupt_helper_win32::GetConsoleProcessList(
            process_ids.as_mut_ptr(),
            process_ids.len() as u32,
        ) > 0
    }
}

/// Unix signal delivery does not need a console, so the capability is always present.
#[cfg(not(windows))]
fn host_has_console() -> bool {
    true
}

#[cfg(unix)]
mod interrupt_helper_unix {
    use std::os::raw::{c_int, c_void};
    use std::sync::atomic::{AtomicI32, Ordering};

    pub const SIGINT: c_int = 2;

    static MARKER_FD: AtomicI32 = AtomicI32::new(-1);

    extern "C" {
        fn signal(signal: c_int, handler: extern "C" fn(c_int)) -> usize;
        fn write(fd: c_int, buffer: *const c_void, count: usize) -> isize;
        fn _exit(status: c_int) -> !;
    }

    pub fn install(sigint_handler: extern "C" fn(c_int), marker_path: &str) {
        use std::os::unix::io::IntoRawFd;
        let marker = std::fs::File::create(marker_path).expect("create interrupt marker");
        MARKER_FD.store(marker.into_raw_fd(), Ordering::SeqCst);
        unsafe {
            signal(SIGINT, sigint_handler);
        }
    }

    pub fn write_marker(bytes: &[u8]) {
        let fd = MARKER_FD.load(Ordering::SeqCst);
        if fd >= 0 {
            unsafe { write(fd, bytes.as_ptr().cast(), bytes.len()) };
        }
    }

    pub fn exit(code: c_int) -> ! {
        unsafe { _exit(code) }
    }
}

#[cfg(unix)]
extern "C" fn interrupt_helper_graceful_sigint(_signal: std::os::raw::c_int) {
    interrupt_helper_unix::write_marker(b"mode=graceful\n");
    interrupt_helper_unix::exit(130);
}

#[cfg(unix)]
extern "C" fn interrupt_helper_unresponsive_sigint(_signal: std::os::raw::c_int) {
    interrupt_helper_unix::write_marker(b"ignored\n");
}

#[cfg(windows)]
unsafe extern "system" fn interrupt_helper_graceful_ctrl(ctrl_type: u32) -> i32 {
    let _ = fs::write(
        "helper-cleanup",
        format!("mode=graceful ctrl_type={ctrl_type}\n"),
    );
    interrupt_helper_win32::ExitProcess(130);
    130
}

#[cfg(windows)]
unsafe extern "system" fn interrupt_helper_unresponsive_ctrl(ctrl_type: u32) -> i32 {
    let _ = fs::write(
        "helper-interrupt-received",
        format!("ignored ctrl_type={ctrl_type}\n"),
    );
    1
}

/// Subprocess helper: installs a graceful (persist state, exit 130) or an
/// unresponsive (persist marker, keep running) console interrupt handler, then
/// waits to be signalled. It only acts when re-invoked through
/// [`interrupt_helper_argv`] with [`INTERRUPT_HELPER_ENV`] set.
#[test]
#[ignore = "subprocess helper for the fixed-program interrupt tests"]
fn fixed_program_interrupt_helper_child() {
    let Some(mode) = std::env::var_os(INTERRUPT_HELPER_ENV) else {
        return;
    };
    let mode = mode.to_string_lossy().into_owned();
    fs::write("helper-pid", std::process::id().to_string()).unwrap();
    #[cfg(windows)]
    {
        let handler: unsafe extern "system" fn(u32) -> i32 = match mode.as_str() {
            "graceful" => interrupt_helper_graceful_ctrl,
            "unresponsive" => interrupt_helper_unresponsive_ctrl,
            _ => return,
        };
        unsafe {
            interrupt_helper_win32::SetConsoleCtrlHandler(Some(handler), 1);
        }
    }
    #[cfg(unix)]
    {
        match mode.as_str() {
            "graceful" => {
                interrupt_helper_unix::install(interrupt_helper_graceful_sigint, "helper-cleanup")
            }
            "unresponsive" => interrupt_helper_unix::install(
                interrupt_helper_unresponsive_sigint,
                "helper-interrupt-received",
            ),
            _ => return,
        }
    }
    // Written only after the handler is installed so the parent cannot signal
    // before the child is ready to persist state.
    fs::write("helper-started", mode.as_bytes()).unwrap();
    loop {
        std::thread::sleep(Duration::from_millis(10));
    }
}

struct FixedProgramInterruptFixture {
    runtime: NativeLocalSandboxRuntime,
    lease: SandboxLease,
    exec: SandboxExecRequest,
    cancel_token: CancellationToken,
    workspace: PathBuf,
    _observer_guard: ProgramExecutionObserverGuard,
    _tempdir: tempfile::TempDir,
}

async fn build_fixed_program_interrupt_fixture(
    mode: &str,
    graceful_interrupt_timeout: Duration,
    wall_clock_ms: Option<u64>,
) -> FixedProgramInterruptFixture {
    let tempdir = tempfile::tempdir().unwrap();
    let workspace = tempdir.path().join("workspace");
    let tools_dir = tempdir.path().join("tools");
    fs::create_dir_all(&workspace).unwrap();
    fs::create_dir_all(&tools_dir).unwrap();
    let exe_path = copy_interrupt_helper_executable(&tools_dir);

    let base_runtime = NativeLocalSandboxRuntime::new(
        NativeLocalSandboxConfig {
            backend: current_host_native_backend(),
            timeout: Duration::from_secs(30),
            max_input_bytes: 1_048_576,
            max_output_bytes: 65_536,
        },
        BackendGeneration::new(1).unwrap(),
    )
    .unwrap();
    let (registration, base_plan, _) =
        build_fixed_program_fixture(&base_runtime, &workspace, &exe_path, false, false);
    let exec_display = normalize_native_display_path(&fs::canonicalize(&exe_path).unwrap());
    let argv = interrupt_helper_argv(&exec_display);
    let (exec, plan) =
        rebuild_plan_with_argv_and_env(&base_plan, &argv, &[(INTERRUPT_HELPER_ENV, mode)]);
    // A shortened plan wall clock lets the timeout test stay fast; the runtime clamps the
    // effective deadline to a 1s floor (`.max(Duration::from_secs(1))`).
    let (exec, plan) = match wall_clock_ms {
        Some(wall_clock_ms) => {
            let current = plan.resources();
            let resources = ResourceLimits::new(
                current.cpu_millis(),
                current.memory_bytes(),
                current.pids(),
                current.tmpfs_bytes(),
                current.writable_layer_bytes(),
                current.scratch_bytes(),
                current.output_root_bytes(),
                wall_clock_ms,
                current.max_input_bytes(),
                current.max_output_bytes(),
            )
            .expect("shortened wall-clock resource limits are valid");
            rebuild_plan_with_argv_env_and_resources(
                &plan,
                &argv,
                &[(INTERRUPT_HELPER_ENV, mode)],
                resources,
            )
        }
        None => (exec, plan),
    };
    let execution_id = plan.execution_id().to_string();

    let hub = Arc::new(ProgramExecutionObserverHub::new());
    let (progress_tx, _progress_rx) = tokio::sync::mpsc::channel(16);
    let cancel_token = CancellationToken::new();
    let observer_guard = hub.register(execution_id, cancel_token.clone(), progress_tx);

    let snapshot = ProgramRegistrySnapshot {
        registry_digest: digest_str("reg"),
        programs: BTreeMap::from([("anim".to_owned(), registration)]),
        diagnostics: Vec::new(),
    };
    let runtime = base_runtime
        .with_program_runtime(
            Arc::new(InMemoryProgramRegistry::new(snapshot)),
            Arc::new(ProtectedProgramSecretResolver::new(
                InMemoryProtectedSecretBackend::default(),
            )),
        )
        .with_program_observer_hub(hub)
        .with_graceful_interrupt_timeout(graceful_interrupt_timeout);

    let lease = runtime.prepare(plan, prepare_request()).await.unwrap();
    FixedProgramInterruptFixture {
        runtime,
        lease,
        exec,
        cancel_token,
        workspace,
        _observer_guard: observer_guard,
        _tempdir: tempdir,
    }
}

#[tokio::test]
async fn fixed_program_graceful_interrupt_allows_clean_exit_130() {
    if !host_has_console() {
        eprintln!(
            "skipping fixed_program_graceful_interrupt_allows_clean_exit_130: \
             this host has no console, so GenerateConsoleCtrlEvent/SetConsoleCtrlHandler \
             are no-ops and the graceful CTRL_BREAK cannot be delivered; the runtime \
             degrades to grace-then-force-kill"
        );
        return;
    }
    let fixture =
        build_fixed_program_interrupt_fixture("graceful", Duration::from_millis(2500), None).await;
    let FixedProgramInterruptFixture {
        runtime,
        mut lease,
        exec,
        cancel_token,
        workspace,
        _observer_guard,
        _tempdir,
    } = fixture;
    let activation = tokio::spawn(async move { runtime.activate_one_shot(&mut lease, exec).await });

    assert!(
        wait_for_file(&workspace.join("helper-started"), Duration::from_secs(15)).await,
        "interrupt helper child never started"
    );
    cancel_token.cancel();
    let result = tokio::time::timeout(Duration::from_secs(20), activation)
        .await
        .expect("graceful interrupt did not return within 20s")
        .expect("activate task panicked")
        .expect("activate returned a sandbox error");

    assert_eq!(
        result.exit_code(),
        130,
        "child's own graceful exit code must be preserved"
    );
    assert!(result.interrupted(), "cancel path must set interrupted");
    assert!(!result.timed_out(), "cancel path must not set timed_out");
    let cleanup = fs::read_to_string(workspace.join("helper-cleanup"))
        .expect("child did not persist its state before exiting");
    assert!(
        cleanup.contains("graceful"),
        "unexpected persisted cleanup marker: {cleanup}"
    );
}

#[tokio::test]
async fn fixed_program_unresponsive_process_is_force_killed_after_grace_period() {
    let fixture =
        build_fixed_program_interrupt_fixture("unresponsive", Duration::from_millis(300), None)
            .await;
    let FixedProgramInterruptFixture {
        runtime,
        mut lease,
        exec,
        cancel_token,
        workspace,
        _observer_guard,
        _tempdir,
    } = fixture;
    let activation = tokio::spawn(async move { runtime.activate_one_shot(&mut lease, exec).await });

    assert!(
        wait_for_file(&workspace.join("helper-started"), Duration::from_secs(15)).await,
        "interrupt helper child never started"
    );
    let cancel_at = std::time::Instant::now();
    cancel_token.cancel();
    let result = tokio::time::timeout(Duration::from_secs(20), activation)
        .await
        .expect("unresponsive process was not force-killed within 20s")
        .expect("activate task panicked")
        .expect("activate returned a sandbox error");
    let elapsed = cancel_at.elapsed();

    assert!(result.interrupted(), "cancel path must set interrupted");
    assert!(!result.timed_out(), "cancel path must not set timed_out");
    assert_eq!(result.exit_code(), 130, "cancelled force kill exit code");
    assert!(
        elapsed >= Duration::from_millis(300),
        "configured 300ms grace period was not honored: {elapsed:?}"
    );
    assert!(
        elapsed < Duration::from_secs(10),
        "force kill took far longer than the grace period: {elapsed:?}"
    );
    let interrupt_marker = fs::metadata(workspace.join("helper-interrupt-received"))
        .map(|metadata| metadata.len())
        .unwrap_or(0);
    if host_has_console() {
        assert!(
            interrupt_marker > 0,
            "graceful interrupt never reached the unresponsive child"
        );
    } else {
        eprintln!(
            "skipping graceful-intercept assertion in \
             fixed_program_unresponsive_process_is_force_killed_after_grace_period: \
             no console on this host, so CTRL_BREAK delivery is not observable; the \
             force-kill, cancellation flags, grace window and no-orphan checks still run"
        );
    }

    let pid: u32 = fs::read_to_string(workspace.join("helper-pid"))
        .expect("helper pid file missing")
        .trim()
        .parse()
        .expect("helper pid is not a number");
    let mut alive = process_is_alive(pid);
    for _ in 0..40 {
        if !alive {
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
        alive = process_is_alive(pid);
    }
    assert!(
        !alive,
        "force-killed fixed-program child pid {pid} is still running"
    );
}

/// Exercises the wall-clock timeout branch of the two-phase interrupt (previously
/// untested): a child that would otherwise keep running is first asked to exit via the
/// graceful signal, the grace window expires, and the process tree is force-killed.
///
/// Plan-text conflict: the plan asks both to "preserve the child's real exit code" and
/// to "return 124 on timeout". This implementation resolves that conflict in favour of a
/// consistent timeout contract: the timeout path always reports exit code 124, even if
/// the child happens to react to the graceful interrupt inside the grace window. Only
/// cancellation preserves the child's own graceful exit code. See the
/// `match (graceful_exit, timed_out)` table in
/// `NativeLocalSandboxRuntime::activate_one_shot`.
#[tokio::test]
async fn fixed_program_timeout_two_phase_interrupt_returns_124_and_timed_out() {
    // No cancellation is ever requested: the wall clock alone triggers the interrupt.
    // The plan asks for a sub-second deadline; the runtime clamps the effective deadline
    // to its 1s floor (`.max(Duration::from_secs(1))`), which the elapsed assertion below
    // accounts for.
    let fixture = build_fixed_program_interrupt_fixture(
        "unresponsive",
        Duration::from_millis(200),
        Some(400),
    )
    .await;
    let FixedProgramInterruptFixture {
        runtime,
        mut lease,
        exec,
        cancel_token,
        workspace,
        _observer_guard,
        _tempdir,
    } = fixture;
    let started_at = std::time::Instant::now();
    let activation = tokio::spawn(async move { runtime.activate_one_shot(&mut lease, exec).await });

    assert!(
        wait_for_file(&workspace.join("helper-started"), Duration::from_secs(15)).await,
        "interrupt helper child never started"
    );
    let result = tokio::time::timeout(Duration::from_secs(20), activation)
        .await
        .expect("timed-out process was not force-killed within 20s")
        .expect("activate task panicked")
        .expect("activate returned a sandbox error");
    let elapsed = started_at.elapsed();
    assert!(
        !cancel_token.is_cancelled(),
        "the timeout path must not require cancellation"
    );

    assert!(result.timed_out(), "wall-clock expiry must set timed_out");
    assert!(
        !result.interrupted(),
        "wall-clock expiry must not set interrupted"
    );
    assert_eq!(
        result.exit_code(),
        124,
        "the timeout path must consistently return 124"
    );
    assert!(
        elapsed >= Duration::from_millis(900),
        "the runtime's 1s wall-clock floor was not honored: {elapsed:?}"
    );
    assert!(
        elapsed < Duration::from_secs(10),
        "timeout path took far longer than the wall clock plus grace period: {elapsed:?}"
    );

    // Two-phase ordering: the unresponsive helper persists a marker when it receives the
    // graceful signal, proving the timeout path did not jump straight to force kill. A
    // console-less Windows host cannot deliver CTRL_BREAK, so only that assertion is
    // skipped there; the force-kill/124/timed_out/no-orphan invariants still run.
    if host_has_console() {
        let interrupt_marker = fs::metadata(workspace.join("helper-interrupt-received"))
            .map(|metadata| metadata.len())
            .unwrap_or(0);
        assert!(
            interrupt_marker > 0,
            "graceful interrupt was not delivered during the grace window before the force kill"
        );
    } else {
        eprintln!(
            "skipping graceful-signal assertion in \
             fixed_program_timeout_two_phase_interrupt_returns_124_and_timed_out: no \
             console on this host, so CTRL_BREAK delivery is not observable; the \
             force-kill/124/timed_out/no-orphan invariants still run"
        );
    }

    let pid: u32 = fs::read_to_string(workspace.join("helper-pid"))
        .expect("helper pid file missing")
        .trim()
        .parse()
        .expect("helper pid is not a number");
    let mut alive = process_is_alive(pid);
    for _ in 0..40 {
        if !alive {
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
        alive = process_is_alive(pid);
    }
    assert!(
        !alive,
        "timed-out fixed-program child pid {pid} is still running"
    );
}

#[test]
fn fixed_program_observer_hub_keeps_execution_delivery_isolated() {
    let hub = ProgramExecutionObserverHub::new();
    let (tx_a, mut rx_a) = tokio::sync::mpsc::channel(4);
    let (tx_b, mut rx_b) = tokio::sync::mpsc::channel(4);
    let guard_a = hub.register("exec-a", CancellationToken::new(), tx_a.clone());
    let guard_b = hub.register("exec-b", CancellationToken::new(), tx_b.clone());
    assert_eq!(hub.len(), 2);

    tx_a.try_send(ProgramProgressEvent::new("exec-a", 1, "line-a"))
        .unwrap();
    let received_a = rx_a.try_recv().expect("progress for exec-a is missing");
    assert_eq!(received_a.execution_id(), "exec-a");
    assert!(
        rx_b.try_recv().is_err(),
        "progress for exec-a leaked into exec-b's channel"
    );

    tx_b
        .try_send(ProgramProgressEvent::new("exec-b", 2, "line-b"))
        .unwrap();
    assert_eq!(rx_b.try_recv().unwrap().execution_id(), "exec-b");
    assert!(
        rx_a.try_recv().is_err(),
        "progress for exec-b leaked into exec-a's channel"
    );

    assert!(hub.observer("exec-a").is_some());
    assert!(hub.observer("exec-b").is_some());

    drop(guard_a);
    assert!(!hub.is_registered("exec-a"));
    assert!(
        hub.is_registered("exec-b"),
        "dropping exec-a's guard unregistered exec-b"
    );
    assert!(hub.observer("exec-b").is_some());

    drop(guard_b);
    assert!(!hub.is_registered("exec-b"));
    assert!(hub.is_empty());
}

#[test]
fn fixed_program_observer_hub_reregistration_survives_a_stale_guard_drop() {
    let hub = ProgramExecutionObserverHub::new();
    let (tx, _rx) = tokio::sync::mpsc::channel(4);
    let stale_token = CancellationToken::new();
    let current_token = CancellationToken::new();
    let stale = hub.register("exec-a", stale_token.clone(), tx.clone());
    let current = hub.register("exec-a", current_token.clone(), tx);

    // Re-registering the same execution id with the same sender must replace the entry;
    // dropping the stale guard must not delete the registration that replaced it.
    drop(stale);
    assert!(
        hub.is_registered("exec-a"),
        "stale guard unregistered the newer registration for the same execution id"
    );
    let observed = hub
        .observer("exec-a")
        .expect("newer registration must survive the stale guard drop");
    current_token.cancel();
    assert!(
        observed.cancel_token().is_cancelled(),
        "the hub still exposes the stale registration's cancellation token"
    );
    assert!(!stale_token.is_cancelled());

    // The current guard still owns cleanup of the registration it created.
    drop(current);
    assert!(!hub.is_registered("exec-a"));
}

#[tokio::test]
async fn fixed_program_captures_beyond_default_one_mib_when_requested() {
    let dir = tempfile::tempdir().unwrap();
    let workspace = dir.path().join("workspace");
    let tools_dir = dir.path().join("tools");
    fs::create_dir_all(&workspace).unwrap();
    fs::create_dir_all(&tools_dir).unwrap();
    let exe_path = copy_test_executable(&tools_dir);

    // ~1.5 MiB payload produced without a huge argv.
    let payload = "0123456789abcdef".repeat(96 * 1024);
    fs::write(workspace.join("big.txt"), &payload).unwrap();

    let secret_resolver = Arc::new(ProtectedProgramSecretResolver::new(
        InMemoryProtectedSecretBackend::default(),
    ));
    secret_resolver
        .store_secret("animation.token", "tok_super_secret_xyz")
        .await
        .unwrap();

    // Host-wide default stays at 1 MiB: only the FixedProgram offload budget may
    // climb above it, and only up to the 16 MiB domain ceiling.
    let base_runtime = NativeLocalSandboxRuntime::new(
        NativeLocalSandboxConfig {
            backend: current_host_native_backend(),
            timeout: Duration::from_secs(20),
            max_input_bytes: 1_048_576,
            max_output_bytes: 65_536,
        },
        BackendGeneration::new(1).unwrap(),
    )
    .unwrap();

    let command_line = if cfg!(windows) {
        "type big.txt"
    } else {
        "cat big.txt"
    };
    let (reg, plan, exec) = build_fixed_program_fixture_with(
        &base_runtime,
        &workspace,
        &exe_path,
        false,
        false,
        Some(2 * 1024 * 1024),
        Some(command_line),
    );
    let snapshot = ProgramRegistrySnapshot {
        registry_digest: digest_str("reg-offload"),
        programs: BTreeMap::from([("anim".to_owned(), reg)]),
        diagnostics: Vec::new(),
    };
    let runtime = base_runtime.with_program_runtime(
        Arc::new(InMemoryProgramRegistry::new(snapshot)),
        secret_resolver,
    );
    let mut lease = runtime
        .prepare(plan, prepare_request())
        .await
        .expect("prepare fixed program lease");
    let result = runtime
        .activate_one_shot(&mut lease, exec)
        .await
        .expect("activate fixed program");

    assert_eq!(result.exit_code(), 0);
    assert!(
        result.stdout().len() > 1_048_576,
        "FixedProgram capture must exceed the 1 MiB default when the request asks for it, got {} bytes",
        result.stdout().len()
    );
    assert!(!result.truncated(), "the 2 MiB request must not truncate 1.5 MiB");
    assert_eq!(
        String::from_utf8_lossy(result.stdout()),
        payload,
        "the captured bytes must match the child output exactly"
    );
}
