//! Trusted document admission. No wire type can supply origin, argv or authority.
use anyhow::{ensure, Result};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    sync::Arc,
};
use zen_agent_adapters::document_delivery::staging::{
    document_workload_digest, DocumentExecutionStaging,
};
use zen_agent_domain::{document_delivery::*, mobile_access::OutputRecord, *};

#[derive(Clone, PartialEq, Eq)]
pub struct DocumentWorkloadRegistration {
    pub bundle_root: PathBuf,
    pub staging_root: PathBuf,
    pub image_platform: String,
    pub engine: DocumentEngineIdentity,
}
pub struct PreparedDocumentExport {
    plan: Arc<SandboxExecutionPlan>,
    exec: SandboxExecRequest,
    staging: DocumentExecutionStaging,
    view_digest: SecurityDigest,
    registration: DocumentWorkloadRegistration,
    manifest_sha256: String,
}
impl PreparedDocumentExport {
    pub fn plan(&self) -> &SandboxExecutionPlan {
        &self.plan
    }
    pub fn exec(&self) -> &SandboxExecRequest {
        &self.exec
    }
    pub fn revalidate(
        &self,
        registration: &DocumentWorkloadRegistration,
        attestation: &SandboxAttestation,
    ) -> Result<()> {
        ensure!(
            registration == &self.registration
                && document_workload_digest(
                    &registration.bundle_root,
                    &self.registration.engine.worker_sha256
                )? == self.manifest_sha256
                && self.staging.digest()? == self.view_digest,
            "document.setup_needed"
        );
        attestation.verify_plan(&self.plan)?;
        ensure!(
            attestation.image_digest()
                == Some(&SecurityDigest::parse(
                    &self.registration.engine.image_digest
                )?),
            "document.setup_needed"
        );
        verify_abi(&self.staging.bundle(), &registration.image_platform)?;
        Ok(())
    }
}
/// `task_id` is resolved from the original output turn by the application, never HTTP input.
pub fn prepare_document_export(
    input: &DocumentEngineInput,
    output: &OutputRecord,
    task_id: &str,
    registration: &DocumentWorkloadRegistration,
    attestation: &SandboxAttestation,
) -> Result<PreparedDocumentExport> {
    input.validate().map_err(|e| anyhow::anyhow!(e.code))?;
    uuid::Uuid::parse_str(task_id)?;
    let report = crate::document_delivery::projection::project_report(output)
        .map_err(|e| anyhow::anyhow!(e.code))?;
    let expected = DocumentEngineInput::new(
        input.export_id.clone(),
        &report,
        output.frozen.sha256().into(),
        crate::document_delivery::projection::report_projection_identity(),
        registration.engine.clone(),
        input.created_at,
    )
    .map_err(|e| anyhow::anyhow!(e.code))?;
    ensure!(
        input.digest().map_err(|e| anyhow::anyhow!(e.code))?
            == expected.digest().map_err(|e| anyhow::anyhow!(e.code))?,
        "document.input.binding_mismatch"
    );
    ensure!(
        attestation.backend() == BackendKind::Docker
            && attestation.image_digest()
                == Some(&SecurityDigest::parse(&registration.engine.image_digest)?),
        "document.setup_needed"
    );
    let manifest_sha256 =
        document_workload_digest(&registration.bundle_root, &input.engine.worker_sha256)?;
    let bytes = serde_json::to_vec(input)?;
    let staging = DocumentExecutionStaging::prepare(
        &registration.staging_root,
        &registration.bundle_root,
        &input.engine.worker_sha256,
        &bytes,
    )?;
    verify_abi(&staging.bundle(), &registration.image_platform)?;
    let view_digest = staging.digest()?;
    let root = binding(staging.root(), view_digest.clone())?;
    let working = binding(&staging.root().join("input"), staging.input_digest()?)?;
    let argv = vec!["/.zen-bundle/zen-agent-document-worker".to_string()];
    let resources = document_resource_limits();
    let exec = SandboxExecRequest::new(argv.clone(), vec![], resources.max_output_bytes())?;
    let descriptor = digest_tree_input(&serde_json::to_vec(
        &serde_json::json!({"policy":DOCUMENT_EXECUTION_POLICY,"engine":input.engine,"manifest_sha256":manifest_sha256}),
    )?)?;
    let plan = Arc::new(SandboxExecutionPlan::new(SandboxExecutionPlanInput {
        execution_id: ExecutionIdentity::new(),
        schema_revision: 1,
        policy_revision: DOCUMENT_EXECUTION_POLICY.into(),
        workspace_id: format!("document:{}", output.output_id),
        session_id: output.session_id.clone(),
        task_id: task_id.into(),
        origin: ExecutionOrigin::RemoteHttp,
        tool_name: "document.export".into(),
        tool_descriptor_digest: descriptor,
        backend: BackendKind::Docker,
        backend_version: attestation.backend_version().into(),
        backend_attestation_digest: attestation.attestation_digest().clone(),
        authorization_root: root.clone(),
        working_directory: working.clone(),
        executable: binding(
            &staging.bundle().join("zen-agent-document-worker"),
            SecurityDigest::parse(format!("sha256:{}", input.engine.worker_sha256))?,
        )?,
        inputs: vec![binding(
            &staging.root().join("input/report.json"),
            digest_tree_input(&bytes)?,
        )?],
        request_identity: SandboxRequestIdentity::from_normalized(
            &argv,
            digest_tree_input(&[])?,
            0,
        )?,
        mounts: vec![
            MountRule::new(working, "/input", MountAccess::ReadOnly, None, None)?,
            MountRule::new(
                root,
                "/output",
                MountAccess::ReadWrite,
                Some(DOCUMENT_BUNDLE_MAX),
                Some(22),
            )?,
        ],
        network: NetworkMode::None,
        environment: EnvironmentPolicy::empty(),
        environment_values: BTreeMap::new(),
        resources,
        process: ProcessPolicy {
            operation: ProcessOperationKind::DocumentRender,
            mode: ExecutionMode::OneShot,
            allow_children: true,
            kill_process_tree: true,
        },
        process_session_ttl_seconds: None,
        normalized_action_digest: digest_tree_input(&bytes)?,
        risk: RiskAssessment::new(
            BTreeSet::from([RiskClass::Read, RiskClass::ProcessExecute]),
            ["sandbox.document_render"],
        )?,
        approval_mode: ApprovalMode::ApproveOnce,
        legal_approval_scopes: BTreeSet::from([ApprovalScope::Once]),
        required_controls: attestation.supported_controls().clone(),
    })?);
    attestation.verify_plan(&plan)?;
    let prepared = PreparedDocumentExport {
        plan,
        exec,
        staging,
        view_digest,
        registration: registration.clone(),
        manifest_sha256,
    };
    prepared.revalidate(registration, attestation)?;
    Ok(prepared)
}
fn digest_tree_input(bytes: &[u8]) -> Result<SecurityDigest> {
    SecurityDigest::parse(format!("sha256:{}", document_sha256(bytes)))
}
fn binding(path: &Path, digest: SecurityDigest) -> Result<ResourceBinding> {
    ResourceBinding::new(
        path.to_string_lossy()
            .strip_prefix(r"\\?\")
            .unwrap_or(&path.to_string_lossy())
            .replace('\\', "/"),
        ResourceIdentity::snapshot(digest)?,
    )
}
fn verify_abi(bundle: &Path, platform: &str) -> Result<()> {
    ensure!(platform == "linux/amd64", "document.setup_needed");
    let manifest = zen_agent_sandbox_protocol::WorkloadBundleManifest::load_and_verify_linux_abi(
        bundle, platform,
    )
    .map_err(|_| anyhow::anyhow!("document.setup_needed"))?;
    ensure!(
        manifest.entry == "zen-agent-document-worker"
            && manifest.interpreter.is_none()
            && manifest.dependencies.is_empty(),
        "document.setup_needed"
    );
    Ok(())
}

pub(crate) async fn validate_document_authority(
    request: &super::CoordinateExecutionRequest,
    store: &dyn zen_agent_ports::ApprovalAuthorityStorePort,
) -> std::result::Result<(), super::CoordinatorError> {
    use zen_agent_ports::ExecutionAuthority;
    let denied = || {
        super::CoordinatorError::new(
            super::CoordinatorErrorCode::AdmissionDenied,
            super::REASON_ADMISSION_DENIED,
        )
    };
    let ExecutionAuthority::Once { request_id } = &request.authority else {
        return Err(denied());
    };
    if request.expected_grant_scope_digest.is_some() || request.reusable_coverage.is_some() {
        return Err(denied());
    }
    let approval = store
        .get_scoped_request(request_id)
        .await
        .map_err(|_| denied())?
        .ok_or_else(denied)?;
    let plan = &request.plan;
    let now = time::OffsetDateTime::now_utc();
    if approval.validate(&request.ttl_policy).is_err()
        || approval.request_id != *request_id
        || approval.requested_execution_id != *plan.execution_id()
        || approval.session_id.0.to_string() != plan.session_id()
        || approval.task_id.0.to_string() != plan.task_id()
        || approval.state != ApprovalRequestLifecycle::Approved
        || approval.requested_scope != ApprovalScope::Once
        || approval.effective_scope != Some(ApprovalScope::Once)
        || approval.legal_scopes != BTreeSet::from([ApprovalScope::Once])
        || approval.candidate_grant_scope_digest.is_some()
        || approval.candidate_grant_scope_json.is_some()
        || approval.origin != ExecutionOrigin::RemoteHttp
        || approval.backend != BackendKind::Docker
        || approval.tool_name != plan.tool_name()
        || approval.tool_descriptor_digest != *plan.tool_descriptor_digest()
        || approval.execution_plan_digest != *plan.execution_plan_digest()
        || approval.risk_classes != *plan.risk().classes()
        || approval.policy_revision != plan.policy_revision()
        || now >= approval.expires_at
        || approval.created_at > now
        || approval.expires_at - approval.created_at > time::Duration::minutes(15)
    {
        return Err(denied());
    }
    Ok(())
}
