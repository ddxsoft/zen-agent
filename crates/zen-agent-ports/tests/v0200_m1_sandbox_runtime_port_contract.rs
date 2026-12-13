use std::collections::BTreeMap;
use async_trait::async_trait;
use sha2::{Digest, Sha256};
use zen_agent_domain::{
    ApprovalMode, ApprovalScope, BackendGeneration, BackendHealth, BackendKind,
    BoundedStdioExchange, BoundedStdioReply, CapabilitySet, EnvironmentPolicy, ExecutionIdentity,
    ExecutionMode, ExecutionOrigin, LeaseNonce, LeaseOwnerToken, MountAccess, MountRule,
    NetworkMode, PreparedResourceBinding, PreparedSandboxEvidence, ProcessOperationKind,
    ProcessPolicy, ProcessSessionHandle, ReconcileOutcome, ReconcileRequest, ResourceBinding,
    ResourceIdentity, ResourceLimits, RiskAssessment, RiskClass, SandboxArtifactIdentity,
    SandboxAttestation, SandboxControl, SandboxErrorCode, SandboxExecRequest, SandboxExecResult,
    SandboxExecutionPlan, SandboxExecutionPlanInput, SandboxLease, SandboxLeaseId,
    SandboxPrepareRequest, SandboxProbeRequest, SandboxRequestIdentity, SandboxRuntimeError,
    SandboxStartupReconcileReport, SandboxStartupReconcileRequest, SandboxTermination,
    SecurityDigest,
};
use zen_agent_ports::SandboxRuntimePort;

struct UnavailableRuntime;

#[async_trait]
impl SandboxRuntimePort for UnavailableRuntime {
    async fn probe(
        &self,
        request: SandboxProbeRequest,
    ) -> Result<SandboxAttestation, SandboxRuntimeError> {
        Err(SandboxRuntimeError::new(
            SandboxErrorCode::BackendUnavailable,
            format!("{} unavailable", request.backend.as_str()),
        )?)
    }

    async fn prepare(
        &self,
        _plan: SandboxExecutionPlan,
        _request: SandboxPrepareRequest,
    ) -> Result<SandboxLease, SandboxRuntimeError> {
        Err(SandboxRuntimeError::from_code(
            SandboxErrorCode::BackendUnavailable,
        ))
    }

    async fn activate_one_shot(
        &self,
        _lease: &mut SandboxLease,
        _request: SandboxExecRequest,
    ) -> Result<SandboxExecResult, SandboxRuntimeError> {
        Err(SandboxRuntimeError::from_code(
            SandboxErrorCode::BackendUnavailable,
        ))
    }

    async fn collect_successful_output_candidate(
        &self,
        _: &mut SandboxLease,
    ) -> Result<Option<zen_agent_domain::BrokeredOutputCandidateEvidence>, SandboxRuntimeError>
    {
        Err(SandboxRuntimeError::from_code(
            SandboxErrorCode::BackendUnavailable,
        ))
    }

    async fn activate_process_session(
        &self,
        _lease: &mut SandboxLease,
        _request: SandboxExecRequest,
    ) -> Result<ProcessSessionHandle, SandboxRuntimeError> {
        Err(SandboxRuntimeError::from_code(
            SandboxErrorCode::BackendUnavailable,
        ))
    }

    async fn exchange(
        &self,
        _session: &ProcessSessionHandle,
        _request: BoundedStdioExchange,
    ) -> Result<BoundedStdioReply, SandboxRuntimeError> {
        Err(SandboxRuntimeError::from_code(
            SandboxErrorCode::BackendUnavailable,
        ))
    }

    async fn terminate(
        &self,
        lease: &mut SandboxLease,
    ) -> Result<SandboxTermination, SandboxRuntimeError> {
        Ok(lease.mark_terminated())
    }

    async fn reconcile(
        &self,
        _request: ReconcileRequest,
    ) -> Result<ReconcileOutcome, SandboxRuntimeError> {
        Ok(ReconcileOutcome::NotFound)
    }

    async fn reconcile_startup(
        &self,
        _request: SandboxStartupReconcileRequest,
    ) -> Result<SandboxStartupReconcileReport, SandboxRuntimeError> {
        Err(SandboxRuntimeError::from_code(
            SandboxErrorCode::BackendUnavailable,
        ))
    }

    async fn health(&self) -> BackendHealth {
        BackendHealth::Unavailable(SandboxRuntimeError::from_code(
            SandboxErrorCode::BackendUnavailable,
        ))
    }
}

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

fn lease_fixture() -> SandboxLease {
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
        execution_id: ExecutionIdentity::new(),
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
        normalized_action_digest: digest('2'),
        risk: RiskAssessment::new([RiskClass::ProcessExecute], ["sandbox.process"]).unwrap(),
        approval_mode: ApprovalMode::ApproveOnce,
        legal_approval_scopes: [ApprovalScope::Once].into_iter().collect(),
        required_controls: controls(),
    })
    .unwrap();
    let resources = plan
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
            SandboxLeaseId::parse("00000000-0000-4000-8000-000000000101").unwrap(),
            LeaseNonce::parse("0123456789abcdef0123456789abcdef").unwrap(),
            LeaseOwnerToken::parse("fedcba9876543210fedcba9876543210").unwrap(),
        ),
        SandboxArtifactIdentity::parse("test-artifact-1").unwrap(),
        Vec::new(),
        resources,
    )
    .unwrap();
    SandboxLease::prepared(evidence)
}

#[tokio::test]
async fn unavailable_runtime_is_explicit_object_safe_and_never_falls_back() {
    let runtime = UnavailableRuntime;
    let object: &dyn SandboxRuntimePort = &runtime;
    let error = object
        .probe(SandboxProbeRequest {
            backend: BackendKind::Docker,
            required_controls: controls(),
        })
        .await
        .unwrap_err();
    assert_eq!(error.code(), SandboxErrorCode::BackendUnavailable);
    assert!(!object.health().await.is_ready());

    let mut lease = lease_fixture();
    let reconcile = ReconcileRequest::from_evidence(lease.prepared_evidence());
    assert_eq!(
        object.reconcile(reconcile).await.unwrap(),
        ReconcileOutcome::NotFound
    );
    let error = object
        .reconcile_startup(SandboxStartupReconcileRequest::new(Vec::new()).unwrap())
        .await
        .unwrap_err();
    assert_eq!(error.code(), SandboxErrorCode::BackendUnavailable);
    assert_eq!(
        object.terminate(&mut lease).await.unwrap(),
        SandboxTermination::Terminated
    );
    assert_eq!(
        object.terminate(&mut lease).await.unwrap(),
        SandboxTermination::AlreadyTerminated
    );
}
