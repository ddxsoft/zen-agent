use std::collections::BTreeMap;
use sha2::{Digest, Sha256};
use zen_agent_domain::{
    ApprovalMode, ApprovalScope, BackendGeneration, BackendKind, CapabilitySet, EnvironmentPolicy,
    ExecutionIdentity, ExecutionMode, ExecutionOrigin, LeaseNonce, LeaseOwnerToken, MountAccess,
    MountRule, PreparedResourceBinding, PreparedSandboxEvidence, ProcessOperationKind,
    ProcessPolicy, ReconcileRequest, ResourceBinding, ResourceIdentity, ResourceLimits,
    RiskAssessment, RiskClass, SandboxArtifactIdentity, SandboxAttestation, SandboxControl,
    SandboxExecutionPlan, SandboxExecutionPlanInput, SandboxLeaseId, SandboxPrepareRequest,
    SandboxRequestIdentity, SandboxStartupReconcileReport, SandboxStartupReconcileRequest,
    SecurityDigest, StartupClaimDisposition, StartupClaimOutcome, StartupRecoveryEntry,
    MAX_STARTUP_RECONCILE_ENTRIES,
};

fn digest(fill: char) -> SecurityDigest {
    SecurityDigest::parse(format!("sha256:{}", fill.to_string().repeat(64))).unwrap()
}

fn bytes_digest(bytes: &[u8]) -> SecurityDigest {
    SecurityDigest::parse(format!("sha256:{:x}", Sha256::digest(bytes))).unwrap()
}

fn binding(path: &str, fill: char) -> ResourceBinding {
    ResourceBinding::new(path, ResourceIdentity::snapshot(digest(fill)).unwrap()).unwrap()
}

fn controls() -> CapabilitySet {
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

fn evidence_fixture(
    execution_id: ExecutionIdentity,
    lease_id: &str,
    artifact_identity: &str,
) -> (SandboxExecutionPlan, PreparedSandboxEvidence) {
    let attestation = SandboxAttestation::new(
        BackendKind::Docker,
        "docker-27.3.1".to_owned(),
        controls(),
        Some(digest('9')),
        BackendGeneration::new(1).unwrap(),
        Vec::new(),
    )
    .unwrap();
    let plan = SandboxExecutionPlan::new(SandboxExecutionPlanInput {
        execution_id,
        schema_revision: 1,
        policy_revision: "policy-v1".to_owned(),
        workspace_id: "workspace-1".to_owned(),
        session_id: "session-1".to_owned(),
        task_id: "task-1".to_owned(),
        origin: ExecutionOrigin::LocalInteractive,
        tool_name: "native.shell.run".to_owned(),
        tool_descriptor_digest: digest('1'),
        backend: BackendKind::Docker,
        backend_version: "docker-27.3.1".to_owned(),
        backend_attestation_digest: attestation.attestation_digest().clone(),
        authorization_root: binding("/workspace", 'a'),
        working_directory: binding("/workspace/src", 'b'),
        executable: binding("/usr/bin/bash", 'c'),
        inputs: Vec::new(),
        request_identity: SandboxRequestIdentity::from_normalized(
            &["/usr/bin/bash", "-lc", "cargo check"],
            bytes_digest(&[]),
            0,
        )
        .unwrap(),
        mounts: vec![MountRule::new(
            binding("/workspace", 'a'),
            "/workspace",
            MountAccess::ReadOnly,
            None,
            None,
        )
        .unwrap()],
        network: zen_agent_domain::NetworkMode::None,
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
        normalized_action_digest: digest('2'),
        risk: RiskAssessment::new([RiskClass::ProcessExecute], ["sandbox.process"]).unwrap(),
        approval_mode: ApprovalMode::ApproveOnce,
        legal_approval_scopes: [ApprovalScope::Once].into_iter().collect(),
        required_controls: controls(),
    })
    .unwrap();
    let prepared_resources = plan
        .approved_resource_bindings()
        .into_iter()
        .enumerate()
        .map(|(index, approved)| {
            PreparedResourceBinding::new(approved.clone(), format!("handle-{index}")).unwrap()
        })
        .collect();
    let evidence = PreparedSandboxEvidence::new(
        &plan,
        &attestation,
        SandboxPrepareRequest::new(
            SandboxLeaseId::parse(lease_id).unwrap(),
            LeaseNonce::parse("0123456789abcdef0123456789abcdef").unwrap(),
            LeaseOwnerToken::parse("fedcba9876543210fedcba9876543210").unwrap(),
        ),
        SandboxArtifactIdentity::parse(artifact_identity).unwrap(),
        Vec::new(),
        prepared_resources,
    )
    .unwrap();
    (plan, evidence)
}

fn fixed_execution(last: u16) -> ExecutionIdentity {
    ExecutionIdentity::parse(&format!("00000000-0000-4000-8000-{last:012x}")).unwrap()
}

#[test]
fn startup_reconcile_entries_are_bounded_unique_and_debug_redacted() {
    let (_, first) = evidence_fixture(
        fixed_execution(1),
        "00000000-0000-4000-8000-000000000101",
        "artifact-1",
    );
    let (_, second) = evidence_fixture(
        fixed_execution(2),
        "00000000-0000-4000-8000-000000000102",
        "artifact-2",
    );
    let first_claim = ReconcileRequest::from_evidence(&first);
    let request = SandboxStartupReconcileRequest::new(vec![
        StartupRecoveryEntry::claimed(first_claim.clone()),
        StartupRecoveryEntry::claimed(ReconcileRequest::from_evidence(&second)),
        StartupRecoveryEntry::intent(fixed_execution(3)),
    ])
    .unwrap();

    assert_eq!(request.entries().len(), 3);
    assert_eq!(
        request.entries()[0].execution_id(),
        first_claim.execution_id()
    );
    assert!(request.entries()[0].claim().is_some());
    assert!(request.entries()[2].claim().is_none());
    let debug = format!("{request:?}");
    assert!(debug.contains("[REDACTED]"));
    assert!(!debug.contains("fedcba9876543210fedcba9876543210"));

    let too_many = (0..=MAX_STARTUP_RECONCILE_ENTRIES)
        .map(|index| StartupRecoveryEntry::intent(fixed_execution(index as u16 + 20)))
        .collect();
    assert!(SandboxStartupReconcileRequest::new(too_many).is_err());
    assert!(SandboxStartupReconcileRequest::new(vec![
        StartupRecoveryEntry::claimed(first_claim.clone()),
        StartupRecoveryEntry::intent(first_claim.execution_id().clone()),
    ])
    .is_err());

    let (_, same_lease) = evidence_fixture(
        fixed_execution(4),
        "00000000-0000-4000-8000-000000000101",
        "artifact-4",
    );
    assert!(SandboxStartupReconcileRequest::new(vec![
        StartupRecoveryEntry::claimed(first_claim.clone()),
        StartupRecoveryEntry::claimed(ReconcileRequest::from_evidence(&same_lease)),
    ])
    .is_err());

    let (_, same_artifact) = evidence_fixture(
        fixed_execution(5),
        "00000000-0000-4000-8000-000000000105",
        "artifact-1",
    );
    assert!(SandboxStartupReconcileRequest::new(vec![
        StartupRecoveryEntry::claimed(first_claim),
        StartupRecoveryEntry::claimed(ReconcileRequest::from_evidence(&same_artifact)),
    ])
    .is_err());
}

#[test]
fn opaque_evidence_restores_only_the_exact_intent_bound_claim() {
    let (plan, evidence) = evidence_fixture(
        fixed_execution(10),
        "00000000-0000-4000-8000-000000000110",
        "artifact-10",
    );
    let record = evidence.persistence_record().unwrap();
    let restored = record
        .restore_reconcile_request(
            plan.execution_id(),
            plan.execution_plan_digest(),
            evidence.nonce(),
            evidence.owner_token(),
        )
        .unwrap();
    assert_eq!(restored.execution_id(), plan.execution_id());
    assert_eq!(restored.lease_id(), evidence.lease_id());
    assert_eq!(restored.artifact_identity(), evidence.artifact_identity());

    assert!(record
        .restore_reconcile_request(
            &fixed_execution(11),
            plan.execution_plan_digest(),
            evidence.nonce(),
            evidence.owner_token(),
        )
        .is_err());
    assert!(record
        .restore_reconcile_request(
            plan.execution_id(),
            &digest('e'),
            evidence.nonce(),
            evidence.owner_token(),
        )
        .is_err());
    assert!(record
        .restore_reconcile_request(
            plan.execution_id(),
            plan.execution_plan_digest(),
            &LeaseNonce::parse("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa").unwrap(),
            evidence.owner_token(),
        )
        .is_err());
    assert!(record
        .restore_reconcile_request(
            plan.execution_id(),
            plan.execution_plan_digest(),
            evidence.nonce(),
            &LeaseOwnerToken::parse("bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb").unwrap(),
        )
        .is_err());

    assert!(
        zen_agent_domain::PreparedEvidenceRecord::from_persisted_parts(
            record.bytes().to_vec(),
            &digest('f'),
        )
        .is_err()
    );
    assert!(
        zen_agent_domain::PreparedEvidenceRecord::from_persisted_parts(
            vec![b' '; 65_537],
            &bytes_digest(&vec![b' '; 65_537]),
        )
        .is_err()
    );

    let mut invalid_schema = serde_json::to_value(&evidence).unwrap();
    invalid_schema["schema_revision"] = serde_json::json!(2);
    let invalid_schema = serde_json::to_vec(&invalid_schema).unwrap();
    let invalid_record = zen_agent_domain::PreparedEvidenceRecord::from_persisted_parts(
        invalid_schema.clone(),
        &bytes_digest(&invalid_schema),
    )
    .unwrap();
    assert!(invalid_record
        .restore_reconcile_request(
            plan.execution_id(),
            plan.execution_plan_digest(),
            evidence.nonce(),
            evidence.owner_token(),
        )
        .is_err());

    for field in ["lease_id", "artifact_identity"] {
        let mut tampered = record.bytes().to_vec();
        let target = if field == "lease_id" {
            b"00000000-0000-4000-8000-000000000110".as_slice()
        } else {
            b"artifact-10".as_slice()
        };
        let position = tampered
            .windows(target.len())
            .position(|window| window == target)
            .unwrap();
        tampered[position] ^= 1;
        assert!(
            zen_agent_domain::PreparedEvidenceRecord::from_persisted_parts(
                tampered,
                record.persistence_digest(),
            )
            .is_err(),
            "tampered {field} bytes passed digest validation"
        );
    }
}

#[test]
fn startup_success_disposition_proves_final_absence() {
    let (_, evidence) = evidence_fixture(
        fixed_execution(20),
        "00000000-0000-4000-8000-000000000120",
        "artifact-20",
    );
    let claimed = StartupRecoveryEntry::claimed(ReconcileRequest::from_evidence(&evidence));
    let request = SandboxStartupReconcileRequest::new(vec![
        claimed.clone(),
        StartupRecoveryEntry::intent(fixed_execution(21)),
    ])
    .unwrap();
    let report = SandboxStartupReconcileReport::new(
        &request,
        vec![StartupClaimOutcome::new(
            claimed.execution_id().clone(),
            StartupClaimDisposition::Terminated,
        )],
        1,
        1,
        0,
        0,
    )
    .unwrap();
    assert_eq!(report.claim_outcomes().len(), 1);
    assert_eq!(
        report.claim_outcomes()[0].disposition(),
        StartupClaimDisposition::Terminated
    );

    assert!(SandboxStartupReconcileReport::new(&request, Vec::new(), 1, 1, 0, 0).is_err());
    assert!(SandboxStartupReconcileReport::new(
        &request,
        vec![StartupClaimOutcome::new(
            fixed_execution(21),
            StartupClaimDisposition::NotFound,
        )],
        0,
        0,
        0,
        0,
    )
    .is_err());
    assert!(SandboxStartupReconcileReport::new(
        &request,
        vec![StartupClaimOutcome::new(
            claimed.execution_id().clone(),
            StartupClaimDisposition::NotFound,
        )],
        0,
        0,
        1,
        0,
    )
    .is_err());
    assert!(SandboxStartupReconcileReport::new(
        &request,
        vec![StartupClaimOutcome::new(
            claimed.execution_id().clone(),
            StartupClaimDisposition::NotFound,
        )],
        u64::MAX,
        0,
        0,
        0,
    )
    .is_err());
}

#[test]
fn reconcile_request_debug_redacts_owner_token() {
    let (_, evidence) = evidence_fixture(
        fixed_execution(30),
        "00000000-0000-4000-8000-000000000130",
        "artifact-30",
    );
    let debug = format!("{:?}", ReconcileRequest::from_evidence(&evidence));
    assert!(debug.contains("[REDACTED]"));
    assert!(!debug.contains("fedcba9876543210fedcba9876543210"));
}
