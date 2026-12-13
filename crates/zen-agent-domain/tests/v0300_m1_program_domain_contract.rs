use std::collections::{BTreeMap, BTreeSet};

use time::{Duration, OffsetDateTime};
use zen_agent_domain::{
    is_sensitive_workspace_path, ApprovalMode, ApprovalScope, ApprovalTtlPolicy, BackendKind,
    CapabilitySet, EnvironmentPolicy, ExecutionIdentity, ExecutionMode, ExecutionOrigin,
    GrantCoverage, GrantScope, GrantScopeInput, MountAccess, MountRule, NetworkMode,
    ProcessOperationKind, ProcessPolicy, ProgramContractSpec, ProgramEnvelopeMode, ResourceBinding,
    ResourceIdentity, ResourceLimits, RiskAssessment, RiskClass, SandboxControl,
    SandboxExecutionPlan, SandboxExecutionPlanInput, SandboxRequestIdentity, SecurityDigest,
};

fn digest(fill: char) -> SecurityDigest {
    SecurityDigest::parse(format!("sha256:{}", fill.to_string().repeat(64))).unwrap()
}

fn snapshot_binding(path: &str, identity: SecurityDigest) -> ResourceBinding {
    ResourceBinding::new(path, ResourceIdentity::snapshot(identity).unwrap()).unwrap()
}

fn required_docker_controls() -> CapabilitySet {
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

fn base_plan_input() -> SandboxExecutionPlanInput {
    SandboxExecutionPlanInput {
        execution_id: ExecutionIdentity::parse("00000000-0000-4000-8000-000000000001").unwrap(),
        schema_revision: 1,
        policy_revision: "policy-v1".to_owned(),
        workspace_id: "workspace-1".to_owned(),
        session_id: "session-1".to_owned(),
        task_id: "task-1".to_owned(),
        origin: ExecutionOrigin::LocalInteractive,
        tool_name: "native.shell.run".to_owned(),
        tool_descriptor_digest: digest('a'),
        backend: BackendKind::Docker,
        backend_version: "docker-27.3.1".to_owned(),
        backend_attestation_digest: digest('b'),
        authorization_root: snapshot_binding("/workspace", digest('e')),
        working_directory: snapshot_binding("/workspace/src", digest('f')),
        executable: snapshot_binding("/usr/bin/bash", digest('9')),
        inputs: Vec::new(),
        request_identity: SandboxRequestIdentity::from_normalized(
            &["/usr/bin/bash", "-lc", "cargo check"],
            digest('d'),
            0,
        )
        .unwrap(),
        mounts: vec![MountRule::new(
            snapshot_binding("/workspace", digest('e')),
            "/workspace",
            MountAccess::ReadOnly,
            None,
            None,
        )
        .unwrap()],
        network: NetworkMode::None,
        environment: EnvironmentPolicy::empty(),
        environment_values: BTreeMap::new(),
        resources: ResourceLimits::bounded_defaults(),
        process: ProcessPolicy {
            operation: ProcessOperationKind::OpaqueShell,
            mode: ExecutionMode::OneShot,
            allow_children: true,
            kill_process_tree: true,
        },
        process_session_ttl_seconds: None,
        normalized_action_digest: digest('c'),
        risk: RiskAssessment::new(
            [RiskClass::ProcessExecute, RiskClass::WorkspaceWrite],
            ["sandbox.opaque_shell"],
        )
        .unwrap(),
        approval_mode: ApprovalMode::ApproveOnce,
        legal_approval_scopes: BTreeSet::from([ApprovalScope::Once]),
        required_controls: required_docker_controls(),
    }
}

#[test]
fn empty_environment_values_and_none_fsize_preserve_legacy_wire_and_digest() {
    let base = base_plan_input();
    let legacy_plan = SandboxExecutionPlan::new(base.clone()).unwrap();
    let legacy_json = legacy_plan.to_persistence_json().unwrap();
    assert!(!legacy_json.contains("environment_values"));
    assert!(!legacy_json.contains("max_file_size_bytes"));
    let legacy_restored = SandboxExecutionPlan::from_persistence_json(&legacy_json).unwrap();
    assert_eq!(
        legacy_restored.execution_plan_digest(),
        legacy_plan.execution_plan_digest()
    );

    let mut updated_input = base;
    updated_input.environment = EnvironmentPolicy::new(
        ["ANIMATION_CLI_CONFIG_DIR".to_owned()],
        Vec::<String>::new(),
    )
    .unwrap();
    updated_input
        .environment_values
        .insert("ANIMATION_CLI_CONFIG_DIR".to_owned(), "/tmp/cfg".to_owned());
    updated_input.resources = updated_input
        .resources
        .with_max_file_size_bytes(512 * 1024 * 1024)
        .unwrap();

    let updated_plan = SandboxExecutionPlan::new(updated_input).unwrap();
    assert_ne!(
        updated_plan.execution_plan_digest(),
        legacy_plan.execution_plan_digest()
    );
    assert_eq!(
        updated_plan.resources().max_file_size_bytes(),
        Some(512 * 1024 * 1024)
    );
    assert_eq!(
        updated_plan.environment_values().get("ANIMATION_CLI_CONFIG_DIR"),
        Some(&"/tmp/cfg".to_owned())
    );

    let persisted = updated_plan.to_persistence_json().unwrap();
    let restored = SandboxExecutionPlan::from_persistence_json(&persisted).unwrap();
    assert_eq!(
        restored.execution_plan_digest(),
        updated_plan.execution_plan_digest()
    );
    assert_eq!(
        restored.resources().max_file_size_bytes(),
        Some(512 * 1024 * 1024)
    );
    assert_eq!(
        restored.environment_values(),
        updated_plan.environment_values()
    );
}

#[test]
fn environment_values_and_fsize_validation_fail_closed() {
    let base = base_plan_input();

    // Missing from EnvironmentPolicy.variable_names
    let mut missing_decl = base.clone();
    missing_decl
        .environment_values
        .insert("UNDECLARED".to_owned(), "val".to_owned());
    assert!(SandboxExecutionPlan::new(missing_decl).is_err());

    // Overlapping secret_references
    let mut secret_overlap = base.clone();
    secret_overlap.environment = EnvironmentPolicy::new(
        ["API_TOKEN".to_owned()],
        ["API_TOKEN".to_owned()],
    )
    .unwrap();
    secret_overlap
        .environment_values
        .insert("API_TOKEN".to_owned(), "plaintext-leak".to_owned());
    assert!(SandboxExecutionPlan::new(secret_overlap).is_err());

    // Control characters in value
    let mut control_char = base.clone();
    control_char.environment =
        EnvironmentPolicy::new(["SAFE_VAR".to_owned()], Vec::<String>::new()).unwrap();
    control_char
        .environment_values
        .insert("SAFE_VAR".to_owned(), "bad\nvalue".to_owned());
    assert!(SandboxExecutionPlan::new(control_char).is_err());

    // Oversized value (> 4096 bytes)
    let mut oversized = base.clone();
    oversized.environment =
        EnvironmentPolicy::new(["SAFE_VAR".to_owned()], Vec::<String>::new()).unwrap();
    oversized
        .environment_values
        .insert("SAFE_VAR".to_owned(), "x".repeat(4097));
    assert!(SandboxExecutionPlan::new(oversized).is_err());

    // Invalid env name
    let mut bad_name = base.clone();
    bad_name
        .environment_values
        .insert("bad-name".to_owned(), "ok".to_owned());
    assert!(SandboxExecutionPlan::new(bad_name).is_err());

    // FSIZE bounds & monotonicity
    let defaults = ResourceLimits::bounded_defaults();
    assert!(defaults
        .clone()
        .with_max_file_size_bytes(defaults.max_output_bytes() - 1)
        .is_err());
    assert!(defaults
        .clone()
        .with_max_file_size_bytes(2 * 1024 * 1024 * 1024 + 1)
        .is_err());

    let bounded = defaults.clone().with_max_file_size_bytes(10 * 1024 * 1024).unwrap();
    let higher = defaults.clone().with_max_file_size_bytes(20 * 1024 * 1024).unwrap();
    assert!(defaults.is_within(&defaults));
    assert!(defaults.is_within(&bounded));
    assert!(!bounded.is_within(&defaults));
    assert!(bounded.is_within(&higher));
    assert!(!higher.is_within(&bounded));

    // Serde deserialization enforces max_file_size_bytes range invariants.
    let mut raw_limits: serde_json::Value = serde_json::to_value(&defaults).unwrap();
    raw_limits["max_file_size_bytes"] = serde_json::json!(defaults.max_output_bytes() - 1);
    assert!(serde_json::from_value::<ResourceLimits>(raw_limits.clone()).is_err());
    raw_limits["max_file_size_bytes"] = serde_json::json!(2_u64 * 1024 * 1024 * 1024 + 1);
    assert!(serde_json::from_value::<ResourceLimits>(raw_limits).is_err());
}

fn native_binding(backend: BackendKind, path: &str, id: u64) -> ResourceBinding {
    let identity = match backend {
        BackendKind::WindowsNative => {
            ResourceIdentity::windows(42, format!("{id:032x}"), None, Some(digest('a'))).unwrap()
        }
        BackendKind::LinuxNative => {
            ResourceIdentity::linux(1, 8, 1, id, Some(digest('a'))).unwrap()
        }
        _ => ResourceIdentity::snapshot(digest('a')).unwrap(),
    };
    ResourceBinding::new(path, identity).unwrap()
}

fn fixed_program_grant_input(
    now: OffsetDateTime,
    backend: BackendKind,
    scope: ApprovalScope,
) -> GrantScopeInput {
    let (root_path, exec_path) = if backend == BackendKind::WindowsNative {
        ("C:/repo", "C:/tools/anim.exe")
    } else {
        ("/workspace", "/usr/local/bin/anim")
    };
    let root = native_binding(backend, root_path, 1);
    let executable = native_binding(backend, exec_path, 2);
    GrantScopeInput {
        schema_revision: 1,
        policy_revision: "v0.30.0-fixed-program-read-session-v1".to_owned(),
        scope,
        session_id: Some("550e8400-e29b-41d4-a716-446655440001".to_owned()),
        workspace_id: "ws-personal".to_owned(),
        allowed_tool_family: "native.program.run:anim:read".to_owned(),
        allowed_tool_family_digest: digest('1'),
        process_operation: Some(ProcessOperationKind::FixedProgram),
        process_executable: Some(executable),
        process_contract_digest: Some(digest('2')),
        allowed_risk_classes: BTreeSet::from([RiskClass::Read, RiskClass::ProcessExecute]),
        approval_ceiling: ApprovalMode::Approve,
        backend,
        backend_trust_revision: "native-local-v1".to_owned(),
        authorization_root: root.clone(),
        mount_ceiling: vec![MountRule::new(
            root,
            "/workspace",
            MountAccess::ReadOnly,
            None,
            None,
        )
        .unwrap()],
        network_ceiling: NetworkMode::None,
        environment_ceiling: EnvironmentPolicy::empty(),
        resource_ceiling: ResourceLimits::bounded_defaults()
            .with_max_file_size_bytes(512 * 1024 * 1024)
            .unwrap(),
        brokered_writeback: false,
        normalized_action_digest: (scope == ApprovalScope::ExactRule).then(|| digest('3')),
        expires_at: now + Duration::seconds(3600),
    }
}

#[test]
fn fixed_program_grant_allows_read_session_and_rejects_write_or_wrong_scope_or_backend() {
    let now = OffsetDateTime::now_utc();
    let ttl_policy = ApprovalTtlPolicy::new(600, 28_800, 86_400).unwrap();

    for backend in [BackendKind::LinuxNative, BackendKind::WindowsNative] {
        let valid = fixed_program_grant_input(now, backend, ApprovalScope::Session);
        let grant = GrantScope::new(valid, now, &ttl_policy).expect("read session grant valid");

        let covered_req = grant.coverage_request();
        assert_eq!(grant.covers(&covered_req, now, false), GrantCoverage::Covered);

        let mut widened_risk = covered_req.clone();
        widened_risk.risk_classes.insert(RiskClass::WorkspaceWrite);
        assert_eq!(
            grant.covers(&widened_risk, now, false),
            GrantCoverage::AuthorityWidening
        );

        let mut widened_fsize = covered_req.clone();
        widened_fsize.resources = ResourceLimits::bounded_defaults()
            .with_max_file_size_bytes(1024 * 1024 * 1024)
            .unwrap();
        assert_eq!(
            grant.covers(&widened_fsize, now, false),
            GrantCoverage::AuthorityWidening
        );

        let mut downgraded_decision = covered_req.clone();
        downgraded_decision.resolved_decision = ApprovalMode::ApproveOnce;
        assert_eq!(
            grant.covers(&downgraded_decision, now, false),
            GrantCoverage::AuthorityWidening
        );

        let mut rw_requested = covered_req.clone();
        let rw_root = native_binding(
            backend,
            if backend == BackendKind::WindowsNative {
                "C:/repo"
            } else {
                "/workspace"
            },
            1,
        );
        rw_requested.requested_mounts = vec![MountRule::new(
            rw_root,
            "/workspace",
            MountAccess::ReadWrite,
            Some(1024 * 1024),
            Some(10),
        )
        .unwrap()];
        assert_eq!(
            grant.covers(&rw_requested, now, false),
            GrantCoverage::AuthorityWidening
        );

        let mut changed_contract = covered_req.clone();
        changed_contract.process_contract_digest = Some(digest('9'));
        assert_eq!(
            grant.covers(&changed_contract, now, false),
            GrantCoverage::StructuredScopeMismatch
        );
    }

    let mut bad_family = fixed_program_grant_input(now, BackendKind::LinuxNative, ApprovalScope::Session);
    bad_family.allowed_tool_family = "native.program.run".to_owned();
    assert!(GrantScope::new(bad_family, now, &ttl_policy).is_err());

    let mut snapshot_exec = fixed_program_grant_input(now, BackendKind::LinuxNative, ApprovalScope::Session);
    snapshot_exec.process_executable = Some(snapshot_binding("/usr/local/bin/anim", digest('a')));
    assert!(GrantScope::new(snapshot_exec, now, &ttl_policy).is_err());

    let mut write_risk = fixed_program_grant_input(now, BackendKind::LinuxNative, ApprovalScope::Session);
    write_risk.allowed_risk_classes.insert(RiskClass::WorkspaceWrite);
    assert!(GrantScope::new(write_risk, now, &ttl_policy).is_err());

    let exact_rule = fixed_program_grant_input(now, BackendKind::LinuxNative, ApprovalScope::ExactRule);
    assert!(GrantScope::new(exact_rule, now, &ttl_policy).is_err());

    let docker_backend = fixed_program_grant_input(now, BackendKind::Docker, ApprovalScope::Session);
    assert!(GrantScope::new(docker_backend, now, &ttl_policy).is_err());

    let mut writeback = fixed_program_grant_input(now, BackendKind::LinuxNative, ApprovalScope::Session);
    writeback.brokered_writeback = true;
    assert!(GrantScope::new(writeback, now, &ttl_policy).is_err());

    let mut rw_mount = fixed_program_grant_input(now, BackendKind::WindowsNative, ApprovalScope::Session);
    let root = native_binding(BackendKind::WindowsNative, "C:/repo", 1);
    rw_mount.mount_ceiling = vec![MountRule::new(
        root,
        "/workspace",
        MountAccess::ReadWrite,
        Some(1024 * 1024),
        Some(10),
    )
    .unwrap()];
    assert!(GrantScope::new(rw_mount, now, &ttl_policy).is_err());

    let mut missing_exec = fixed_program_grant_input(now, BackendKind::LinuxNative, ApprovalScope::Session);
    missing_exec.process_executable = None;
    assert!(GrantScope::new(missing_exec, now, &ttl_policy).is_err());

    let mut missing_contract = fixed_program_grant_input(now, BackendKind::LinuxNative, ApprovalScope::Session);
    missing_contract.process_contract_digest = None;
    assert!(GrantScope::new(missing_contract, now, &ttl_policy).is_err());
}

#[test]
fn zen_agent_profile_files_are_marked_sensitive_without_blocking_skills() {
    for sensitive in [
        ".zen-agent/programs.toml",
        "./.zen-agent/service.json",
        ".ZEN-AGENT/SECRET.KEK",
        "nested/.zen-agent/state.sqlite3-wal",
        ".zen-agent/secrets.enc",
        ".zen-agent\\programs.toml",
        ".zen-agent/knowledge/fs.toml",
        ".zen-agent/sub/service.json",
        ".zen-agent/sub/secret.kek",
        ".zen-agent/sub/state.sqlite3-wal",
        ".zen-agent/skills/.zen-agent/programs.toml",
        "a/.zen-agent/b/.zen-agent/service.json",
    ] {
        assert!(
            is_sensitive_workspace_path(sensitive),
            "expected sensitive path: {sensitive}"
        );
    }
    for allowed in [
        ".zen-agent/skills/anim/references/guide.md",
        ".zen-agent/skills/anim/SKILL.md",
        "docs/config.toml",
    ] {
        assert!(
            !is_sensitive_workspace_path(allowed),
            "expected non-sensitive path: {allowed}"
        );
    }
}

fn native_controls(backend: BackendKind) -> CapabilitySet {
    let mut controls = vec![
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
    ];
    match backend {
        BackendKind::WindowsNative => controls.push(SandboxControl::RestrictedIdentity),
        BackendKind::LinuxNative => {
            controls.push(SandboxControl::NoNewPrivileges);
            controls.push(SandboxControl::RunAsNonRoot);
        }
        _ => {}
    }
    CapabilitySet::new(controls)
}

fn fixed_program_plan_input(backend: BackendKind) -> SandboxExecutionPlanInput {
    let (root_path, exec_path) = if backend == BackendKind::WindowsNative {
        ("C:/repo", "C:/tools/anim.exe")
    } else {
        ("/workspace", "/usr/local/bin/anim")
    };
    let root = native_binding(backend, root_path, 1);
    let executable = native_binding(backend, exec_path, 2);
    SandboxExecutionPlanInput {
        execution_id: ExecutionIdentity::parse("00000000-0000-4000-8000-000000000002").unwrap(),
        schema_revision: 1,
        policy_revision: "v0.30.0-fixed-program-read-session-v1".to_owned(),
        workspace_id: "ws-personal".to_owned(),
        session_id: "session-1".to_owned(),
        task_id: "task-1".to_owned(),
        origin: ExecutionOrigin::LocalInteractive,
        tool_name: "native.program.run:anim:read".to_owned(),
        tool_descriptor_digest: digest('1'),
        backend,
        backend_version: "native-local-v1".to_owned(),
        backend_attestation_digest: digest('2'),
        authorization_root: root.clone(),
        working_directory: root.clone(),
        executable,
        inputs: Vec::new(),
        request_identity: SandboxRequestIdentity::from_normalized(
            &[exec_path, "--json", "doctor"],
            digest('d'),
            0,
        )
        .unwrap(),
        mounts: vec![MountRule::new(root, "/workspace", MountAccess::ReadOnly, None, None).unwrap()],
        network: NetworkMode::None,
        environment: EnvironmentPolicy::empty(),
        environment_values: BTreeMap::new(),
        resources: ResourceLimits::bounded_defaults(),
        process: ProcessPolicy {
            operation: ProcessOperationKind::FixedProgram,
            mode: ExecutionMode::OneShot,
            allow_children: true,
            kill_process_tree: true,
        },
        process_session_ttl_seconds: None,
        normalized_action_digest: digest('3'),
        risk: RiskAssessment::new([RiskClass::Read, RiskClass::ProcessExecute], ["program.read"])
            .unwrap(),
        approval_mode: ApprovalMode::Approve,
        legal_approval_scopes: BTreeSet::from([ApprovalScope::Once, ApprovalScope::Session]),
        required_controls: native_controls(backend),
    }
}

#[test]
fn fixed_program_plan_enforces_native_local_oneshot_and_write_once_invariants() {
    for backend in [BackendKind::LinuxNative, BackendKind::WindowsNative] {
        assert!(SandboxExecutionPlan::new(fixed_program_plan_input(backend)).is_ok());
    }

    let mut acp = fixed_program_plan_input(BackendKind::LinuxNative);
    acp.origin = ExecutionOrigin::Acp;
    assert!(SandboxExecutionPlan::new(acp).is_ok());

    let mut non_local_origin = fixed_program_plan_input(BackendKind::LinuxNative);
    non_local_origin.origin = ExecutionOrigin::Channel;
    assert!(SandboxExecutionPlan::new(non_local_origin).is_err());

    let mut docker_backend = fixed_program_plan_input(BackendKind::LinuxNative);
    docker_backend.backend = BackendKind::Docker;
    docker_backend.authorization_root = snapshot_binding("/workspace", digest('e'));
    docker_backend.working_directory = snapshot_binding("/workspace", digest('e'));
    docker_backend.executable = snapshot_binding("/usr/local/bin/anim", digest('9'));
    docker_backend.mounts = vec![MountRule::new(
        snapshot_binding("/workspace", digest('e')),
        "/workspace",
        MountAccess::ReadOnly,
        None,
        None,
    )
    .unwrap()];
    docker_backend.required_controls = required_docker_controls();
    assert!(SandboxExecutionPlan::new(docker_backend).is_err());

    let mut process_session = fixed_program_plan_input(BackendKind::LinuxNative);
    process_session.process.mode = ExecutionMode::ProcessSession;
    process_session.process_session_ttl_seconds = Some(60);
    assert!(SandboxExecutionPlan::new(process_session).is_err());

    let mut allow_mode = fixed_program_plan_input(BackendKind::LinuxNative);
    allow_mode.approval_mode = ApprovalMode::Allow;
    allow_mode.legal_approval_scopes.clear();
    assert!(SandboxExecutionPlan::new(allow_mode).is_err());

    let mut exact_rule = fixed_program_plan_input(BackendKind::LinuxNative);
    exact_rule.legal_approval_scopes.insert(ApprovalScope::ExactRule);
    assert!(SandboxExecutionPlan::new(exact_rule).is_err());

    let mut write_session = fixed_program_plan_input(BackendKind::LinuxNative);
    write_session.risk = RiskAssessment::new(
        [
            RiskClass::Read,
            RiskClass::WorkspaceWrite,
            RiskClass::ProcessExecute,
        ],
        ["program.write"],
    )
    .unwrap();
    assert!(SandboxExecutionPlan::new(write_session).is_err());

    let mut read_rw_mount = fixed_program_plan_input(BackendKind::WindowsNative);
    read_rw_mount.mounts = vec![MountRule::new(
        native_binding(BackendKind::WindowsNative, "C:/repo", 1),
        "/workspace",
        MountAccess::ReadWrite,
        Some(1024 * 1024),
        Some(10),
    )
    .unwrap()];
    assert!(SandboxExecutionPlan::new(read_rw_mount).is_err());
}

#[test]
fn program_contract_spec_deserializes_minimal_defaults() {
    let spec: ProgramContractSpec = serde_json::from_str(r#"{"envelope_mode":"raw"}"#).unwrap();
    assert_eq!(spec.envelope_mode, ProgramEnvelopeMode::Raw);
    assert_eq!(spec.schema_version_pointer, None);
    assert_eq!(spec.next_actions_pointer, None);
}
