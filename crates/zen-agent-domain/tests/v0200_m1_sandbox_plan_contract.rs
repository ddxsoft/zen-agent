use std::collections::{BTreeMap, BTreeSet};

use serde::Deserialize;
use zen_agent_domain::{
    canonical_bytes, domain_digest, ApprovalMode, ApprovalScope, BackendKind, CapabilitySet,
    EnvironmentPolicy, ExecutionIdentity, ExecutionMode, ExecutionOrigin, MountAccess, MountRule,
    NetworkMode, ProcessOperationKind, ProcessPolicy, ResourceBinding, ResourceIdentity,
    ResourceLimits, RiskAssessment, RiskClass, SandboxControl, SandboxExecutionPlan,
    SandboxExecutionPlanInput, SandboxRequestIdentity, SecurityDigest, EXECUTION_PLAN_DOMAIN_V1,
    MAX_PROCESS_SESSION_TTL_SECONDS,
};

type PlanInputMutationCase = (&'static str, Box<dyn Fn(&mut SandboxExecutionPlanInput)>);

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

fn readonly_workspace_mount() -> MountRule {
    MountRule::new(
        snapshot_binding("/workspace", digest('e')),
        "/workspace",
        MountAccess::ReadOnly,
        None,
        None,
    )
    .unwrap()
}

fn base_input() -> SandboxExecutionPlanInput {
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
        mounts: vec![readonly_workspace_mount()],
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
        legal_approval_scopes: [ApprovalScope::Once].into_iter().collect(),
        required_controls: required_docker_controls(),
    }
}

fn plan_digest(input: SandboxExecutionPlanInput) -> SecurityDigest {
    SandboxExecutionPlan::new(input)
        .unwrap()
        .execution_plan_digest()
        .clone()
}

fn changed_limits(field: &str) -> ResourceLimits {
    let mib = 1024 * 1024;
    let mut values = [
        1_000_u64,
        512 * mib,
        32,
        64 * mib,
        64 * mib,
        512 * mib,
        64 * mib,
        120_000,
        mib,
        65_536,
    ];
    let index = [
        "cpu_millis",
        "memory_bytes",
        "pids",
        "tmpfs_bytes",
        "writable_layer_bytes",
        "scratch_bytes",
        "output_root_bytes",
        "wall_clock_ms",
        "max_input_bytes",
        "max_output_bytes",
    ]
    .iter()
    .position(|candidate| *candidate == field)
    .unwrap();
    values[index] -= 1;
    ResourceLimits::new(
        values[0] as u32,
        values[1],
        values[2] as u32,
        values[3],
        values[4],
        values[5],
        values[6],
        values[7],
        values[8],
        values[9],
    )
    .unwrap()
}

#[test]
fn valid_plan_is_immutable_and_binds_unique_execution_and_request_identity() {
    let plan = SandboxExecutionPlan::new(base_input()).unwrap();
    assert_eq!(
        plan.execution_id().to_string(),
        "00000000-0000-4000-8000-000000000001"
    );
    assert_eq!(plan.request_identity().argc(), 3);
    assert_eq!(plan.request_identity().stdin_bytes(), 0);
    assert_eq!(
        domain_digest(
            EXECUTION_PLAN_DOMAIN_V1,
            &canonical_bytes(&plan.to_canonical_value()).unwrap()
        )
        .unwrap(),
        *plan.execution_plan_digest()
    );

    let first = plan.execution_plan_digest().clone();
    let mut second = base_input();
    second.execution_id = ExecutionIdentity::new();
    assert_ne!(first, plan_digest(second));
}

#[test]
fn every_top_level_authority_dimension_changes_the_plan_digest() {
    let baseline = plan_digest(base_input());
    let mut mutations: Vec<PlanInputMutationCase> = vec![
        (
            "execution_id",
            Box::new(|v| v.execution_id = ExecutionIdentity::new()),
        ),
        (
            "policy_revision",
            Box::new(|v| v.policy_revision = "policy-v2".to_owned()),
        ),
        (
            "workspace_id",
            Box::new(|v| v.workspace_id = "workspace-2".to_owned()),
        ),
        (
            "session_id",
            Box::new(|v| v.session_id = "session-2".to_owned()),
        ),
        ("task_id", Box::new(|v| v.task_id = "task-2".to_owned())),
        ("origin", Box::new(|v| v.origin = ExecutionOrigin::Acp)),
        (
            "tool_name",
            Box::new(|v| v.tool_name = "native.shell.other".to_owned()),
        ),
        (
            "tool_descriptor_digest",
            Box::new(|v| v.tool_descriptor_digest = digest('1')),
        ),
        (
            "backend_version",
            Box::new(|v| v.backend_version = "docker-27.3.2".to_owned()),
        ),
        (
            "backend_attestation_digest",
            Box::new(|v| v.backend_attestation_digest = digest('2')),
        ),
        (
            "authorization_root",
            Box::new(|v| v.authorization_root = snapshot_binding("/workspace", digest('3'))),
        ),
        (
            "working_directory",
            Box::new(|v| v.working_directory = snapshot_binding("/workspace/lib", digest('4'))),
        ),
        (
            "executable",
            Box::new(|v| v.executable = snapshot_binding("/usr/bin/bash", digest('5'))),
        ),
        (
            "inputs",
            Box::new(|v| v.inputs = vec![snapshot_binding("/workspace/input", digest('6'))]),
        ),
        (
            "argv_identity",
            Box::new(|v| {
                v.request_identity = SandboxRequestIdentity::from_normalized(
                    &["/usr/bin/bash", "-lc", "cargo test"],
                    digest('d'),
                    0,
                )
                .unwrap()
            }),
        ),
        (
            "stdin_digest",
            Box::new(|v| {
                v.request_identity = SandboxRequestIdentity::from_normalized(
                    &["/usr/bin/bash", "-lc", "cargo check"],
                    digest('7'),
                    0,
                )
                .unwrap()
            }),
        ),
        (
            "stdin_length",
            Box::new(|v| {
                v.request_identity = SandboxRequestIdentity::from_normalized(
                    &["/usr/bin/bash", "-lc", "cargo check"],
                    digest('d'),
                    1,
                )
                .unwrap()
            }),
        ),
        (
            "mount_source",
            Box::new(|v| {
                v.mounts[0] = MountRule::new(
                    snapshot_binding("/workspace", digest('7')),
                    "/workspace",
                    MountAccess::ReadOnly,
                    None,
                    None,
                )
                .unwrap()
            }),
        ),
        (
            "mount_target",
            Box::new(|v| {
                v.mounts[0] = MountRule::new(
                    snapshot_binding("/workspace", digest('e')),
                    "/sandbox-workspace",
                    MountAccess::ReadOnly,
                    None,
                    None,
                )
                .unwrap()
            }),
        ),
        (
            "mount_access_and_quotas",
            Box::new(|v| {
                v.mounts[0] = MountRule::new(
                    snapshot_binding("/workspace", digest('e')),
                    "/workspace",
                    MountAccess::ReadWrite,
                    Some(1024),
                    Some(10),
                )
                .unwrap()
            }),
        ),
        (
            "environment_variables",
            Box::new(|v| v.environment = EnvironmentPolicy::new(["PATH".to_owned()], []).unwrap()),
        ),
        (
            "environment_secrets",
            Box::new(|v| {
                v.environment = EnvironmentPolicy::new([], ["API_TOKEN".to_owned()]).unwrap()
            }),
        ),
        (
            "process_operation",
            Box::new(|v| v.process.operation = ProcessOperationKind::LocalSkillExecutable),
        ),
        (
            "allow_children",
            Box::new(|v| v.process.allow_children = false),
        ),
        (
            "kill_process_tree",
            Box::new(|v| v.process.kill_process_tree = false),
        ),
        (
            "normalized_action_digest",
            Box::new(|v| v.normalized_action_digest = digest('8')),
        ),
        (
            "risk_reason",
            Box::new(|v| {
                v.risk = RiskAssessment::new(
                    [RiskClass::ProcessExecute, RiskClass::WorkspaceWrite],
                    ["sandbox.changed_reason"],
                )
                .unwrap()
            }),
        ),
        (
            "risk_class",
            Box::new(|v| {
                v.risk = RiskAssessment::new(
                    [
                        RiskClass::Read,
                        RiskClass::ProcessExecute,
                        RiskClass::WorkspaceWrite,
                    ],
                    ["sandbox.opaque_shell"],
                )
                .unwrap()
            }),
        ),
        (
            "required_controls",
            Box::new(|v| {
                v.required_controls = CapabilitySet::new(
                    required_docker_controls()
                        .iter()
                        .chain([SandboxControl::RestrictedIdentity]),
                )
            }),
        ),
    ];

    for field in [
        "cpu_millis",
        "memory_bytes",
        "pids",
        "tmpfs_bytes",
        "writable_layer_bytes",
        "scratch_bytes",
        "output_root_bytes",
        "wall_clock_ms",
        "max_input_bytes",
        "max_output_bytes",
    ] {
        mutations.push((
            field,
            Box::new(move |v| v.resources = changed_limits(field)),
        ));
    }

    for (name, mutate) in mutations {
        let mut input = base_input();
        mutate(&mut input);
        assert_ne!(
            baseline,
            plan_digest(input),
            "authority field {name} was not bound"
        );
    }
}

#[test]
fn coupled_authority_dimensions_are_bound_and_invalid_partial_changes_fail_closed() {
    let baseline = plan_digest(base_input());

    let mut approval = base_input();
    approval.approval_mode = ApprovalMode::Approve;
    assert_ne!(
        baseline,
        plan_digest(approval),
        "approval mode was not bound"
    );

    let mut scope_once = base_input();
    scope_once.process.operation = ProcessOperationKind::LocalSkillExecutable;
    scope_once.risk =
        RiskAssessment::new([RiskClass::ProcessExecute], ["sandbox.local_skill"]).unwrap();
    scope_once.approval_mode = ApprovalMode::Approve;
    let scope_once_digest = plan_digest(scope_once);
    let mut scope_exact = base_input();
    scope_exact.process.operation = ProcessOperationKind::LocalSkillExecutable;
    scope_exact.risk =
        RiskAssessment::new([RiskClass::ProcessExecute], ["sandbox.local_skill"]).unwrap();
    scope_exact.approval_mode = ApprovalMode::Approve;
    scope_exact.legal_approval_scopes = [ApprovalScope::ExactRule].into_iter().collect();
    assert_ne!(
        scope_once_digest,
        plan_digest(scope_exact),
        "legal approval scopes were not bound"
    );

    let mut read_write = base_input();
    read_write.mounts[0] = MountRule::new(
        snapshot_binding("/workspace", digest('e')),
        "/workspace",
        MountAccess::ReadWrite,
        Some(8_192),
        Some(100),
    )
    .unwrap();
    let read_write_digest = plan_digest(read_write);
    assert_ne!(baseline, read_write_digest, "mount access was not bound");
    for (field, max_bytes, max_files) in [
        ("mount.max_bytes", 8_191, 100),
        ("mount.max_files", 8_192, 99),
    ] {
        let mut changed = base_input();
        changed.mounts[0] = MountRule::new(
            snapshot_binding("/workspace", digest('e')),
            "/workspace",
            MountAccess::ReadWrite,
            Some(max_bytes),
            Some(max_files),
        )
        .unwrap();
        assert_ne!(
            read_write_digest,
            plan_digest(changed),
            "{field} was not bound"
        );
    }

    let mut one_shot_mcp = base_input();
    one_shot_mcp.process.operation = ProcessOperationKind::McpStdioServer;
    let one_shot_mcp_digest = plan_digest(one_shot_mcp);
    let mut process_session = base_input();
    process_session.process.operation = ProcessOperationKind::McpStdioServer;
    process_session.process.mode = ExecutionMode::ProcessSession;
    process_session.process_session_ttl_seconds = Some(3_600);
    let process_session_digest = plan_digest(process_session);
    assert_ne!(
        one_shot_mcp_digest, process_session_digest,
        "process mode was not bound"
    );
    let mut changed_ttl = base_input();
    changed_ttl.process.operation = ProcessOperationKind::McpStdioServer;
    changed_ttl.process.mode = ExecutionMode::ProcessSession;
    changed_ttl.process_session_ttl_seconds = Some(3_599);
    assert_ne!(
        process_session_digest,
        plan_digest(changed_ttl),
        "process session TTL was not bound"
    );

    let linux_binding = |path: &str, mount_id: u64, inode: u64, fill: char| {
        ResourceBinding::new(
            path,
            ResourceIdentity::linux(mount_id, 8, 1, inode, Some(digest(fill))).unwrap(),
        )
        .unwrap()
    };
    let mut linux = base_input();
    linux.backend = BackendKind::LinuxNative;
    linux.backend_version = "linux-6.6".to_owned();
    linux.authorization_root = linux_binding("/workspace", 1, 100, 'e');
    linux.working_directory = linux_binding("/workspace/src", 1, 101, 'f');
    linux.executable = linux_binding("/usr/bin/bash", 2, 200, '9');
    linux.mounts[0] = MountRule::new(
        linux_binding("/workspace", 1, 100, 'e'),
        "/workspace",
        MountAccess::ReadOnly,
        None,
        None,
    )
    .unwrap();
    assert_ne!(baseline, plan_digest(linux), "backend kind was not bound");

    let invalid_partial_changes: Vec<PlanInputMutationCase> = vec![
        ("schema_revision", Box::new(|v| v.schema_revision = 2)),
        (
            "backend_kind",
            Box::new(|v| v.backend = BackendKind::LinuxNative),
        ),
        (
            "process_mode",
            Box::new(|v| v.process.mode = ExecutionMode::ProcessSession),
        ),
        (
            "approval_scopes",
            Box::new(|v| v.legal_approval_scopes.clear()),
        ),
    ];
    for (field, mutate) in invalid_partial_changes {
        let mut input = base_input();
        mutate(&mut input);
        assert!(
            SandboxExecutionPlan::new(input).is_err(),
            "invalid partial {field} change was accepted"
        );
    }
}

#[test]
fn schema_paths_resources_and_content_identities_fail_closed() {
    let mut input = base_input();
    input.schema_revision = 2;
    assert!(SandboxExecutionPlan::new(input).is_err());

    let mut input = base_input();
    input.working_directory = snapshot_binding("/other", digest('f'));
    assert!(SandboxExecutionPlan::new(input).is_err());

    assert!(ResourceBinding::new(
        "/workspace/../other",
        ResourceIdentity::snapshot(digest('f')).unwrap()
    )
    .is_err());

    let mut input = base_input();
    input.mounts.push(readonly_workspace_mount());
    assert!(SandboxExecutionPlan::new(input).is_err());

    assert!(ResourceLimits::new(
        0,
        512 * 1024 * 1024,
        32,
        64 * 1024 * 1024,
        64 * 1024 * 1024,
        512 * 1024 * 1024,
        64 * 1024 * 1024,
        120_000,
        1024 * 1024,
        65_536
    )
    .is_err());
    assert!(EnvironmentPolicy::new(["bad-name".to_owned()], []).is_err());

    let native_without_content = ResourceBinding::new(
        "C:/tool.exe",
        ResourceIdentity::windows(42, "0123456789abcdef0123456789abcdef", None, None).unwrap(),
    )
    .unwrap();
    let mut input = base_input();
    input.executable = native_without_content;
    assert!(SandboxExecutionPlan::new(input).is_err());
}

#[test]
fn backend_origin_identity_and_control_rules_are_closed() {
    for origin in [
        ExecutionOrigin::Channel,
        ExecutionOrigin::Scheduler,
        ExecutionOrigin::LocalExecutable,
        ExecutionOrigin::McpStdio,
    ] {
        let mut input = base_input();
        input.origin = origin;
        input.backend = BackendKind::WindowsNative;
        assert!(SandboxExecutionPlan::new(input).is_err());
    }
    for origin in [ExecutionOrigin::RemoteHttp, ExecutionOrigin::RemoteSse] {
        let mut input = base_input();
        input.origin = origin;
        assert!(SandboxExecutionPlan::new(input).is_err());
    }
    for backend in [
        BackendKind::BrokeredInProcess,
        BackendKind::RemoteEgress,
        BackendKind::HostElevated,
    ] {
        let mut input = base_input();
        input.backend = backend;
        assert!(SandboxExecutionPlan::new(input).is_err());
    }

    let mut input = base_input();
    input.required_controls = CapabilitySet::new([SandboxControl::FilesystemPolicy]);
    assert!(SandboxExecutionPlan::new(input).is_err());
}

#[test]
fn approval_scope_and_session_mode_rules_prevent_reusable_opaque_writes() {
    let mut reusable = base_input();
    reusable.approval_mode = ApprovalMode::Approve;
    reusable.legal_approval_scopes = [ApprovalScope::Session].into_iter().collect();
    assert!(SandboxExecutionPlan::new(reusable).is_err());

    let mut one_shot_with_ttl = base_input();
    one_shot_with_ttl.process_session_ttl_seconds = Some(1);
    assert!(SandboxExecutionPlan::new(one_shot_with_ttl).is_err());

    let mut session = base_input();
    session.process.operation = ProcessOperationKind::McpStdioServer;
    session.process.mode = ExecutionMode::ProcessSession;
    session.process_session_ttl_seconds = Some(MAX_PROCESS_SESSION_TTL_SECONDS);
    assert!(SandboxExecutionPlan::new(session).is_ok());

    let mut expired_session = base_input();
    expired_session.process.operation = ProcessOperationKind::McpStdioServer;
    expired_session.process.mode = ExecutionMode::ProcessSession;
    expired_session.process_session_ttl_seconds = Some(MAX_PROCESS_SESSION_TTL_SECONDS + 1);
    assert!(SandboxExecutionPlan::new(expired_session).is_err());
}

#[derive(Deserialize)]
struct IdentityFixture {
    schema_revision: String,
    vectors: Vec<IdentityVector>,
}

#[derive(Deserialize)]
struct IdentityVector {
    id: String,
    canonical: String,
    digest: String,
}

#[test]
fn platform_resource_identity_vectors_are_stable_and_path_is_not_identity() {
    let fixture: IdentityFixture = serde_json::from_str(include_str!(
        "fixtures/v0200-m1-resource-identity-vectors.json"
    ))
    .unwrap();
    assert_eq!(fixture.schema_revision, "v0.20.0-m1-resource-identity-v1");
    let bindings = [
        ResourceBinding::new(
            "/workspace",
            ResourceIdentity::linux(42, 8, 1, 100, None).unwrap(),
        )
        .unwrap(),
        ResourceBinding::new(
            "/workspace",
            ResourceIdentity::windows(42, "0123456789abcdef0123456789abcdef", None, None).unwrap(),
        )
        .unwrap(),
    ];
    let mut observed = BTreeSet::new();
    for (vector, binding) in fixture.vectors.iter().zip(bindings) {
        let bytes = canonical_bytes(&binding.to_canonical_value()).unwrap();
        assert_eq!(
            String::from_utf8(bytes.clone()).unwrap(),
            vector.canonical,
            "{}",
            vector.id
        );
        let digest = domain_digest(EXECUTION_PLAN_DOMAIN_V1, &bytes).unwrap();
        assert_eq!(digest.as_str(), vector.digest);
        observed.insert(digest.as_str().to_owned());
    }
    assert_eq!(observed.len(), 2);
}

#[test]
fn linux_identity_accepts_real_device_numbers_with_one_zero_component() {
    assert!(ResourceIdentity::linux(42, 0, 1, 100, None).is_ok());
    assert!(ResourceIdentity::linux(42, 8, 0, 100, None).is_ok());
    assert!(ResourceIdentity::linux(42, 0, 0, 100, None).is_err());
}

#[test]
fn mount_targets_and_persisted_plan_values_cannot_bypass_validation() {
    let source = snapshot_binding("/workspace", digest('a'));
    assert!(MountRule::new(
        source.clone(),
        "/workspace/../escape",
        MountAccess::ReadOnly,
        None,
        None,
    )
    .is_err());
    assert!(MountRule::new(
        source.clone(),
        "/workspace//src",
        MountAccess::ReadOnly,
        None,
        None,
    )
    .is_err());
    assert!(MountRule::new(
        source.clone(),
        "c:/workspace",
        MountAccess::ReadOnly,
        None,
        None,
    )
    .is_err());

    let valid_identity = ResourceIdentity::snapshot(digest('a')).unwrap();
    let mut identity_json = serde_json::to_value(&valid_identity).unwrap();
    identity_json["content_digest"] = serde_json::json!(digest('b'));
    assert!(serde_json::from_value::<ResourceIdentity>(identity_json).is_err());

    let mut binding_json = serde_json::to_value(&source).unwrap();
    binding_json["display_path"] = serde_json::json!("/workspace/../escape");
    assert!(serde_json::from_value::<ResourceBinding>(binding_json).is_err());

    let valid_mount = readonly_workspace_mount();
    let mut mount_json = serde_json::to_value(&valid_mount).unwrap();
    mount_json["target"] = serde_json::json!("/workspace/../escape");
    assert!(serde_json::from_value::<MountRule>(mount_json).is_err());

    assert!(
        serde_json::from_value::<EnvironmentPolicy>(serde_json::json!({
            "variable_names": ["bad-name"],
            "secret_references": []
        }))
        .is_err()
    );

    let limits = ResourceLimits::bounded_defaults();
    let mut limits_json = serde_json::to_value(&limits).unwrap();
    limits_json["cpu_millis"] = serde_json::json!(0);
    assert!(serde_json::from_value::<ResourceLimits>(limits_json).is_err());
}
