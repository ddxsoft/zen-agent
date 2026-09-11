use serde::Deserialize;
use sha2::{Digest, Sha256};
use time::{Duration, OffsetDateTime};
use zen_agent_domain::{
    ApprovalMode, ApprovalScope, BackendFinding, BackendGeneration, BackendHealth,
    BoundedStdioExchange, BoundedStdioReply, CapabilitySet, EnvironmentPolicy, ExecutionIdentity,
    ExecutionMode, ExecutionOrigin, LeaseNonce, LeaseOwnerToken, MountAccess, MountRule,
    NetworkMode, PreparedResourceBinding, PreparedSandboxEvidence, ProcessOperationKind,
    ProcessPolicy, ProcessSessionHandle, ProcessSessionId, ReconcileOutcome, ReconcileRequest,
    ResourceBinding, ResourceIdentity, ResourceLimits, RiskAssessment, RiskClass,
    SandboxArtifactIdentity, SandboxAttestation, SandboxControl, SandboxErrorCode,
    SandboxExecRequest, SandboxExecResult, SandboxExecutionPlan, SandboxExecutionPlanInput,
    SandboxLease, SandboxLeaseId, SandboxLeaseState, SandboxPrepareRequest, SandboxRequestIdentity,
    SandboxRuntimeError, SandboxTermination, SecurityDigest,
};

fn digest(fill: char) -> SecurityDigest {
    SecurityDigest::parse(format!("sha256:{}", fill.to_string().repeat(64))).unwrap()
}

fn bytes_digest(bytes: &[u8]) -> SecurityDigest {
    let digest = Sha256::digest(bytes);
    SecurityDigest::parse(format!("sha256:{digest:x}")).unwrap()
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

fn attestation(supported: CapabilitySet, findings: Vec<BackendFinding>) -> SandboxAttestation {
    SandboxAttestation::new(
        zen_agent_domain::BackendKind::Docker,
        "docker-27.3.1".to_owned(),
        supported,
        Some(digest('9')),
        BackendGeneration::new(1).unwrap(),
        findings,
    )
    .unwrap()
}

fn build_plan(attestation: &SandboxAttestation, mode: ExecutionMode) -> SandboxExecutionPlan {
    let argv = ["/usr/bin/bash", "-lc", "cargo check"];
    SandboxExecutionPlan::new(SandboxExecutionPlanInput {
        execution_id: ExecutionIdentity::new(),
        schema_revision: 1,
        policy_revision: "policy-v1".to_owned(),
        workspace_id: "workspace-1".to_owned(),
        session_id: "session-1".to_owned(),
        task_id: "task-1".to_owned(),
        origin: ExecutionOrigin::LocalInteractive,
        tool_name: "native.shell.run".to_owned(),
        tool_descriptor_digest: digest('1'),
        backend: zen_agent_domain::BackendKind::Docker,
        backend_version: "docker-27.3.1".to_owned(),
        backend_attestation_digest: attestation.attestation_digest().clone(),
        authorization_root: binding("/workspace", 'a'),
        working_directory: binding("/workspace/src", 'b'),
        executable: binding("/usr/bin/bash", 'c'),
        inputs: Vec::new(),
        request_identity: SandboxRequestIdentity::from_normalized(&argv, bytes_digest(&[]), 0)
            .unwrap(),
        mounts: vec![MountRule::new(
            binding("/workspace", 'a'),
            "/workspace",
            MountAccess::ReadOnly,
            None,
            None,
        )
        .unwrap()],
        network: NetworkMode::None,
        environment: EnvironmentPolicy::empty(),
        resources: ResourceLimits::bounded_defaults(),
        process: ProcessPolicy {
            operation: if mode == ExecutionMode::ProcessSession {
                ProcessOperationKind::McpStdioServer
            } else {
                ProcessOperationKind::OpaqueShell
            },
            mode,
            allow_children: true,
            kill_process_tree: true,
        },
        process_session_ttl_seconds: (mode == ExecutionMode::ProcessSession).then_some(3600),
        normalized_action_digest: digest('2'),
        risk: RiskAssessment::new([RiskClass::ProcessExecute], ["sandbox.process"]).unwrap(),
        approval_mode: ApprovalMode::ApproveOnce,
        legal_approval_scopes: [ApprovalScope::Once].into_iter().collect(),
        required_controls: controls(),
    })
    .unwrap()
}

fn prepare_request() -> SandboxPrepareRequest {
    SandboxPrepareRequest::new(
        SandboxLeaseId::parse("00000000-0000-4000-8000-000000000101").unwrap(),
        LeaseNonce::parse("0123456789abcdef0123456789abcdef").unwrap(),
        LeaseOwnerToken::parse("fedcba9876543210fedcba9876543210").unwrap(),
    )
}

fn prepared_resources(plan: &SandboxExecutionPlan) -> Vec<PreparedResourceBinding> {
    plan.approved_resource_bindings()
        .into_iter()
        .enumerate()
        .map(|(index, approved)| {
            PreparedResourceBinding::new(approved.clone(), format!("handle-{index}")).unwrap()
        })
        .collect()
}

fn evidence(
    plan: &SandboxExecutionPlan,
    attestation: &SandboxAttestation,
) -> PreparedSandboxEvidence {
    PreparedSandboxEvidence::new(
        plan,
        attestation,
        prepare_request(),
        SandboxArtifactIdentity::parse("test-artifact-1").unwrap(),
        vec![BackendFinding::new("lease.ready", digest('8')).unwrap()],
        prepared_resources(plan),
    )
    .unwrap()
}

#[derive(Deserialize)]
struct ErrorFixture {
    schema_revision: String,
    codes: Vec<String>,
}

#[test]
fn error_code_registry_is_exact_and_details_are_bounded() {
    let fixture: ErrorFixture =
        serde_json::from_str(include_str!("fixtures/v0200-m1-sandbox-error-codes.json")).unwrap();
    assert_eq!(fixture.schema_revision, "v0.20.0-m1-sandbox-errors-v1");
    let codes = SandboxErrorCode::all()
        .iter()
        .map(|code| code.as_str().to_owned())
        .collect::<Vec<_>>();
    assert_eq!(codes, fixture.codes);
    let unique = codes.iter().collect::<std::collections::BTreeSet<_>>();
    assert_eq!(unique.len(), codes.len());

    assert!(SandboxRuntimeError::new(SandboxErrorCode::BackendUnavailable, " ready ").is_err());
    assert!(SandboxRuntimeError::new(SandboxErrorCode::BackendUnavailable, "bad\ndetail").is_err());
    assert!(
        SandboxRuntimeError::new(SandboxErrorCode::BackendUnavailable, "x".repeat(257)).is_err()
    );
    assert_eq!(
        SandboxRuntimeError::from_code(SandboxErrorCode::BackendUnavailable).code(),
        SandboxErrorCode::BackendUnavailable
    );
}

#[test]
fn attestation_digest_is_order_independent_and_binds_every_finding() {
    let a = BackendFinding::new("backend.a", digest('a')).unwrap();
    let b = BackendFinding::new("backend.b", digest('b')).unwrap();
    let first = attestation(controls(), vec![a.clone(), b.clone()]);
    let second = attestation(controls(), vec![b, a]);
    assert_eq!(first.attestation_digest(), second.attestation_digest());

    let changed = attestation(
        controls(),
        vec![BackendFinding::new("backend.a", digest('c')).unwrap()],
    );
    assert_ne!(first.attestation_digest(), changed.attestation_digest());
    let encoded = serde_json::to_string(&first).unwrap();
    let restored: SandboxAttestation = serde_json::from_str(&encoded).unwrap();
    assert_eq!(first, restored);
}

#[test]
fn prepare_verifies_attestation_controls_digest_and_complete_resource_handles() {
    let full = attestation(controls(), Vec::new());
    let plan = build_plan(&full, ExecutionMode::OneShot);
    let prepared = evidence(&plan, &full);
    assert_eq!(prepared.execution_id(), plan.execution_id());
    assert_eq!(
        prepared.execution_plan_digest(),
        plan.execution_plan_digest()
    );

    let mut missing_resources = prepared_resources(&plan);
    missing_resources.pop();
    let error = PreparedSandboxEvidence::new(
        &plan,
        &full,
        prepare_request(),
        SandboxArtifactIdentity::parse("test-artifact-1").unwrap(),
        Vec::new(),
        missing_resources,
    )
    .unwrap_err();
    assert_eq!(error.code(), SandboxErrorCode::ResourceIdentityChanged);

    let missing = attestation(
        CapabilitySet::new(
            controls()
                .iter()
                .filter(|control| *control != SandboxControl::NetworkIsolation),
        ),
        Vec::new(),
    );
    let missing_plan = build_plan(&missing, ExecutionMode::OneShot);
    assert_eq!(
        missing.verify_plan(&missing_plan).unwrap_err().code(),
        SandboxErrorCode::CapabilityMismatch
    );
    assert_eq!(
        full.verify_plan(&missing_plan).unwrap_err().code(),
        SandboxErrorCode::ExecutionPlanStale
    );
}

#[test]
fn resource_revalidation_and_activation_reject_changed_or_replayed_requests() {
    let attestation = attestation(controls(), Vec::new());
    let plan = build_plan(&attestation, ExecutionMode::OneShot);
    let prepared = evidence(&plan, &attestation);
    let mut observed = plan
        .approved_resource_bindings()
        .into_iter()
        .cloned()
        .collect::<Vec<_>>();
    observed[0] = binding("/changed", 'f');
    assert_eq!(
        prepared.revalidate_resources(&observed).unwrap_err().code(),
        SandboxErrorCode::ResourceIdentityChanged
    );

    let mut lease = SandboxLease::prepared(prepared);
    let changed = SandboxExecRequest::new(
        vec![
            "/usr/bin/bash".to_owned(),
            "-lc".to_owned(),
            "cargo test".to_owned(),
        ],
        Vec::new(),
        65_536,
    )
    .unwrap();
    assert_eq!(
        lease
            .authorize_activation(ExecutionMode::OneShot, &changed)
            .unwrap_err()
            .code(),
        SandboxErrorCode::ExecutionPlanStale
    );

    let request = SandboxExecRequest::new(
        vec![
            "/usr/bin/bash".to_owned(),
            "-lc".to_owned(),
            "cargo check".to_owned(),
        ],
        Vec::new(),
        65_536,
    )
    .unwrap();
    assert_eq!(
        lease
            .authorize_activation(ExecutionMode::ProcessSession, &request)
            .unwrap_err()
            .code(),
        SandboxErrorCode::ExecutionPlanStale
    );
    lease
        .authorize_activation(ExecutionMode::OneShot, &request)
        .unwrap();
    assert_eq!(lease.state(), SandboxLeaseState::Starting);
    assert_eq!(
        lease
            .authorize_activation(ExecutionMode::OneShot, &request)
            .unwrap_err()
            .code(),
        SandboxErrorCode::LeaseStateInvalid
    );
}

#[test]
fn process_session_bounds_expiry_and_termination_are_enforced() {
    let attestation = attestation(controls(), Vec::new());
    let plan = build_plan(&attestation, ExecutionMode::ProcessSession);
    let prepared = evidence(&plan, &attestation);
    let mut lease = SandboxLease::prepared(prepared);
    let request = SandboxExecRequest::new(
        vec![
            "/usr/bin/bash".to_owned(),
            "-lc".to_owned(),
            "cargo check".to_owned(),
        ],
        Vec::new(),
        65_536,
    )
    .unwrap();
    lease
        .authorize_activation(ExecutionMode::ProcessSession, &request)
        .unwrap();
    lease.mark_running().unwrap();
    let now = OffsetDateTime::UNIX_EPOCH;
    let session = ProcessSessionHandle::from_running_lease(
        ProcessSessionId::new(),
        &lease,
        "container-1".to_owned(),
        now,
        1024,
        2048,
    )
    .unwrap();
    assert_eq!(session.expires_at(), now + Duration::seconds(3600));
    let exchange = BoundedStdioExchange::new(vec![1; 1024], 1000, 2048).unwrap();
    assert!(session.allows_exchange(&exchange, now).is_ok());
    assert_eq!(
        session
            .allows_exchange(&exchange, now + Duration::seconds(3600))
            .unwrap_err()
            .code(),
        SandboxErrorCode::SessionExpired
    );

    assert_eq!(lease.mark_terminated(), SandboxTermination::Terminated);
    assert_eq!(
        lease.mark_terminated(),
        SandboxTermination::AlreadyTerminated
    );
    assert!(ProcessSessionHandle::from_running_lease(
        ProcessSessionId::new(),
        &lease,
        "container-1".to_owned(),
        now,
        1024,
        2048
    )
    .is_err());
}

#[test]
fn bounded_results_replies_reconcile_and_health_are_unambiguous() {
    assert!(SandboxExecResult::new(0, vec![0; 5], vec![0; 6], false, 10).is_err());
    assert!(BoundedStdioReply::new(vec![0; 11], false, 10).is_err());

    let attestation = attestation(controls(), Vec::new());
    let plan = build_plan(&attestation, ExecutionMode::OneShot);
    let prepared = evidence(&plan, &attestation);
    let request = ReconcileRequest::from_evidence(&prepared);
    let encoded = serde_json::to_string(&request).unwrap();
    let restored: ReconcileRequest = serde_json::from_str(&encoded).unwrap();
    assert_eq!(request, restored);
    let outcomes = [
        ReconcileOutcome::NotFound,
        ReconcileOutcome::Prepared,
        ReconcileOutcome::Running,
        ReconcileOutcome::Terminated,
        ReconcileOutcome::IdentityMismatch,
    ];
    for outcome in outcomes {
        let encoded = serde_json::to_string(&outcome).unwrap();
        let restored: ReconcileOutcome = serde_json::from_str(&encoded).unwrap();
        assert_eq!(outcome, restored);
    }

    let health = BackendHealth::Unavailable(SandboxRuntimeError::from_code(
        SandboxErrorCode::BackendUnavailable,
    ));
    assert!(!health.is_ready());
}

#[test]
fn persisted_runtime_security_values_are_revalidated_on_deserialize() {
    let invalid_error = r#"{"code":"sandbox.backend_unavailable","detail":" bad "}"#;
    assert!(serde_json::from_str::<SandboxRuntimeError>(invalid_error).is_err());

    let attestation = attestation(controls(), Vec::new());
    let plan = build_plan(&attestation, ExecutionMode::OneShot);
    let prepared = evidence(&plan, &attestation);
    let mut evidence_json = serde_json::to_value(&prepared).unwrap();
    evidence_json["schema_revision"] = serde_json::json!(2);
    assert!(serde_json::from_value::<PreparedSandboxEvidence>(evidence_json).is_err());

    let mut reconcile_json =
        serde_json::to_value(ReconcileRequest::from_evidence(&prepared)).unwrap();
    reconcile_json["schema_revision"] = serde_json::json!(2);
    assert!(serde_json::from_value::<ReconcileRequest>(reconcile_json).is_err());
}
