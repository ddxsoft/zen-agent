use std::collections::{BTreeMap, BTreeSet};

use zen_agent_domain::{
    ApprovalMode, ApprovalScope, BackendKind, CapabilitySet, EnvironmentPolicy,
    ExecutionIdentity, ExecutionMode, ExecutionOrigin, MountAccess, MountRule, NetworkMode,
    ProcessOperationKind, ProcessPolicy, ResourceBinding, ResourceIdentity, ResourceLimits,
    RiskAssessment, RiskClass, SandboxControl, SandboxExecutionPlan, SandboxExecutionPlanInput,
    SandboxRequestIdentity, SecurityDigest,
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
}
