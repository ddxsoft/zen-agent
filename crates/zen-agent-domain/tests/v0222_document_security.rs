use std::collections::{BTreeMap, BTreeSet};
use zen_agent_domain::*;

fn digest(c: char) -> SecurityDigest {
    SecurityDigest::parse(format!("sha256:{}", c.to_string().repeat(64))).unwrap()
}
fn binding(path: &str, c: char) -> ResourceBinding {
    ResourceBinding::new(path, ResourceIdentity::snapshot(digest(c)).unwrap()).unwrap()
}
fn operation() -> ProcessOperationKind {
    serde_json::from_str("\"document_render\"").expect("fixed document operation is recognized")
}
fn input() -> SandboxExecutionPlanInput {
    let controls = "[\"read_only_root\",\"filesystem_policy\",\"network_isolation\",\"environment_allowlist\",\"suspended_start\",\"process_tree_containment\",\"cpu_limit\",\"memory_limit\",\"pids_limit\",\"disk_limit\",\"writable_layer_limit\",\"scratch_limit\",\"wall_clock_limit\",\"input_limit\",\"output_limit\",\"resource_identity\",\"no_new_privileges\",\"run_as_non_root\"]";
    let root = binding("/private/export", 'a');
    let working = binding("/private/export/input", 'b');
    SandboxExecutionPlanInput {
        execution_id: ExecutionIdentity::new(),
        schema_revision: 1,
        policy_revision: "v0.22.2-document-delivery-v1".into(),
        workspace_id: "document-owner".into(),
        session_id: uuid::Uuid::new_v4().to_string(),
        task_id: uuid::Uuid::new_v4().to_string(),
        origin: ExecutionOrigin::RemoteHttp,
        tool_name: "document.export".into(),
        tool_descriptor_digest: digest('c'),
        backend: BackendKind::Docker,
        backend_version: "28.0.4".into(),
        backend_attestation_digest: digest('d'),
        authorization_root: root.clone(),
        working_directory: working.clone(),
        executable: binding("/private/export/workload/zen-agent-document-worker", 'e'),
        inputs: vec![binding("/private/export/input/report.json", 'f')],
        request_identity: SandboxRequestIdentity::from_normalized(
            &["/.zen-bundle/zen-agent-document-worker"],
            SecurityDigest::parse(
                "sha256:e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
            )
            .unwrap(),
            0,
        )
        .unwrap(),
        mounts: vec![
            MountRule::new(working, "/input", MountAccess::ReadOnly, None, None).unwrap(),
            MountRule::new(
                root,
                "/output",
                MountAccess::ReadWrite,
                Some(16 * 1024 * 1024),
                Some(22),
            )
            .unwrap(),
        ],
        network: NetworkMode::None,
        environment: EnvironmentPolicy::empty(),
        environment_values: BTreeMap::new(),
        resources: ResourceLimits::new(
            1000,
            512 * 1024 * 1024,
            64,
            32 * 1024 * 1024,
            1024 * 1024,
            32 * 1024 * 1024,
            16 * 1024 * 1024,
            30000,
            65536,
            65536,
        )
        .unwrap(),
        process: ProcessPolicy {
            operation: operation(),
            mode: ExecutionMode::OneShot,
            allow_children: true,
            kill_process_tree: true,
        },
        process_session_ttl_seconds: None,
        normalized_action_digest: digest('8'),
        risk: RiskAssessment::new(
            [RiskClass::Read, RiskClass::ProcessExecute],
            ["sandbox.document_render"],
        )
        .unwrap(),
        approval_mode: ApprovalMode::ApproveOnce,
        legal_approval_scopes: BTreeSet::from([ApprovalScope::Once]),
        required_controls: CapabilitySet::new(
            serde_json::from_str::<Vec<SandboxControl>>(controls).unwrap(),
        ),
    }
}
#[test]
fn document_operation_is_once_only_and_only_the_fixed_remote_contract_is_accepted() {
    assert_eq!(operation().as_str(), "document_render");
    assert!(SandboxExecutionPlan::new(input()).is_ok());
    let cases: Vec<Box<dyn Fn(&mut SandboxExecutionPlanInput)>> = vec![
        Box::new(|p| p.origin = ExecutionOrigin::LocalInteractive),
        Box::new(|p| p.origin = ExecutionOrigin::RemoteSse),
        Box::new(|p| p.process.operation = ProcessOperationKind::OpaqueShell),
        Box::new(|p| p.approval_mode = ApprovalMode::Allow),
        Box::new(|p| {
            p.approval_mode = ApprovalMode::Approve;
            p.legal_approval_scopes.insert(ApprovalScope::Session);
        }),
        Box::new(|p| p.tool_name = "native.shell.run".into()),
        Box::new(|p| p.policy_revision = "arbitrary".into()),
        Box::new(|p| p.environment = EnvironmentPolicy::new(["TOKEN".into()], []).unwrap()),
        Box::new(|p| p.resources = ResourceLimits::bounded_defaults()),
        Box::new(|p| p.process.kill_process_tree = false),
        Box::new(|p| p.process.allow_children = false),
        Box::new(|p| {
            p.mounts.push(
                MountRule::new(
                    p.authorization_root.clone(),
                    "/workspace",
                    MountAccess::ReadOnly,
                    None,
                    None,
                )
                .unwrap(),
            )
        }),
        Box::new(|p| p.inputs.clear()),
    ];
    for mutate in cases {
        let mut p = input();
        mutate(&mut p);
        assert!(SandboxExecutionPlan::new(p).is_err());
    }
}
#[test]
fn document_operation_cannot_become_a_reusable_grant() {
    let p = input();
    let now = time::OffsetDateTime::now_utc();
    let grant = GrantScopeInput {
        schema_revision: 1,
        policy_revision: p.policy_revision,
        scope: ApprovalScope::Session,
        session_id: Some(p.session_id),
        workspace_id: p.workspace_id,
        allowed_tool_family: p.tool_name,
        allowed_tool_family_digest: p.tool_descriptor_digest,
        process_operation: Some(operation()),
        process_executable: Some(p.executable),
        process_contract_digest: Some(p.normalized_action_digest),
        allowed_risk_classes: p.risk.classes().clone(),
        approval_ceiling: ApprovalMode::Approve,
        backend: BackendKind::Docker,
        backend_trust_revision: "fixed".into(),
        authorization_root: p.authorization_root,
        mount_ceiling: p.mounts,
        network_ceiling: p.network,
        environment_ceiling: p.environment,
        resource_ceiling: p.resources,
        brokered_writeback: false,
        normalized_action_digest: None,
        expires_at: now + time::Duration::seconds(60),
    };
    assert!(GrantScope::new(
        grant,
        now,
        &ApprovalTtlPolicy::new(600, 28800, 86400).unwrap()
    )
    .is_err());
}
