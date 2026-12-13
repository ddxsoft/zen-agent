//! Server-only bridge to the original once authority and crash-safe coordinator.
use crate::{
    app::{
        sandbox_process_bridge::SandboxProcessBridge,
        scoped_approval_handoff::{
            ScopedApprovalAdmission, ScopedApprovalHandoff, ScopedApprovalHandoffInput,
        },
    },
    sandbox_execution::{
        document_export::{
            prepare_document_export, DocumentWorkloadRegistration, PreparedDocumentExport,
        },
        CoordinateExecutionRequest, CoordinatorErrorCode,
    },
};
use std::{collections::BTreeMap, sync::Arc};
use tokio::sync::Mutex;
use tokio_util::sync::CancellationToken;
use zen_agent_domain::{document_delivery::*, mobile_access::*, *};
use zen_agent_ports::{
    document_delivery::*, mobile_outputs::OutputStorePort, ExecutionAuthority, TaskStorePort,
};
struct Attempt {
    prepared: PreparedDocumentExport,
    admission: ScopedApprovalHandoffInput,
    request_id: Option<String>,
    finished: bool,
}
pub(crate) struct DocumentExecutionRuntime {
    owner: OwnerKey,
    store: Arc<dyn DocumentExportStorePort>,
    outputs: Arc<dyn OutputStorePort>,
    tasks: Arc<dyn TaskStorePort>,
    handoff: Arc<ScopedApprovalHandoff>,
    bridge: Arc<SandboxProcessBridge>,
    registration: DocumentWorkloadRegistration,
    attestation: SandboxAttestation,
    manifest_sha256: Option<String>,
    attempts: Mutex<BTreeMap<String, Arc<Mutex<Attempt>>>>,
}
impl DocumentExecutionRuntime {
    pub(crate) fn new(
        owner: OwnerKey,
        store: Arc<dyn DocumentExportStorePort>,
        outputs: Arc<dyn OutputStorePort>,
        tasks: Arc<dyn TaskStorePort>,
        handoff: Arc<ScopedApprovalHandoff>,
        bridge: Arc<SandboxProcessBridge>,
        registration: DocumentWorkloadRegistration,
        attestation: SandboxAttestation,
    ) -> Self {
        let manifest_sha256 =
            zen_agent_adapters::document_delivery::staging::document_workload_digest(
                &registration.bundle_root,
                &registration.engine.worker_sha256,
            )
            .ok();
        Self {
            owner,
            store,
            outputs,
            tasks,
            handoff,
            bridge,
            registration,
            attestation,
            manifest_sha256,
            attempts: Mutex::new(BTreeMap::new()),
        }
    }
    async fn execute_inner(
        &self,
        input: DocumentEngineInput,
        cancel: CancellationToken,
    ) -> AccessResult<DocumentExecutionOutcome> {
        input.validate()?;
        let record = self
            .store
            .get(&self.owner, &input.export_id)
            .await?
            .ok_or_else(AccessError::not_found)?;
        if record.execution_input_digest != input.digest()? {
            return Err(AccessError::invalid_input());
        }
        if record.cancel_requested || cancel.is_cancelled() {
            self.cancel_pending(&input).await?;
            return Ok(stopped(false, true, "export_cancelled"));
        }
        if record.phase.terminal() {
            return Ok(stopped(
                record.execution_blocked,
                false,
                "document_interrupted",
            ));
        }
        if self.identity()? != input.engine {
            return Err(setup_needed());
        }
        let BackendHealth::Ready(current) = self.bridge.backend_health().await else {
            return Err(setup_needed());
        };
        if current.attestation_digest() != self.attestation.attestation_digest()
            || !self.bridge.is_ready()
        {
            return Err(setup_needed());
        }
        let attempt = {
            let mut attempts = self.attempts.lock().await;
            if let Some(attempt) = attempts.get(&input.export_id) {
                attempt.clone()
            } else {
                // A restart cannot manufacture a new plan for a persisted request.
                if record.approval.is_some() {
                    return Ok(stopped(true, false, "document_interrupted"));
                }
                if attempts.len() >= 4 {
                    return Err(AccessError::new("export_quota_exceeded", 409, false));
                }
                let output = self
                    .outputs
                    .get_output(&self.owner, &record.output_id)
                    .await?
                    .ok_or_else(AccessError::not_found)?;
                let session = SessionId(
                    uuid::Uuid::parse_str(&output.session_id)
                        .map_err(|_| AccessError::invalid_result())?,
                );
                let task = self
                    .tasks
                    .get_task_for_turn(&session, &output.turn_id)
                    .await
                    .map_err(|_| AccessError::unavailable())?
                    .ok_or_else(AccessError::not_found)?;
                if task.lifecycle_state != TaskLifecycleState::Completed
                    || task.session_id != session
                    || task.turn_id != output.turn_id
                {
                    return Err(AccessError::invalid_result());
                }
                let prepared = prepare_document_export(
                    &input,
                    &output,
                    &task.task_id.0.to_string(),
                    &self.registration,
                    &current,
                )
                .map_err(|_| setup_needed())?;
                let admission = ScopedApprovalHandoffInput {
                    ingress: crate::TrustedIngressContext::remote_http(),
                    plan: Arc::new(prepared.plan().clone()),
                    exec: prepared.exec().clone(),
                    staging_spec: None,
                    turn_id: output.turn_id,
                    tool_call_id: input.export_id.clone(),
                    input_json: "{}".into(),
                    completion_mode: "document_export".into(),
                    sandbox_profile_name: "document".into(),
                    estimated_tool_units: 0,
                    execution_summary_override: None,
                    reusable_candidate: None,
                    reusable_coverage: None,
                    now: time::OffsetDateTime::now_utc(),
                };
                let attempt = Arc::new(Mutex::new(Attempt {
                    prepared,
                    admission,
                    request_id: None,
                    finished: false,
                }));
                attempts.insert(input.export_id.clone(), attempt.clone());
                attempt
            }
        };
        let mut attempt = attempt.lock().await;
        if attempt.finished {
            return Ok(stopped(true, false, "document_interrupted"));
        }
        attempt
            .prepared
            .revalidate(&self.registration, &current)
            .map_err(|_| setup_needed())?;
        if let Some(id) = &attempt.request_id {
            let request = self
                .handoff
                .get_scoped_request(id)
                .await
                .map_err(|_| AccessError::unavailable())?
                .ok_or_else(AccessError::not_found)?;
            if request.expires_at <= time::OffsetDateTime::now_utc() {
                self.handoff
                    .abandon_document_request(id, true)
                    .await
                    .map_err(|_| AccessError::unavailable())?;
                attempt.finished = true;
                drop(attempt);
                self.attempts.lock().await.remove(&input.export_id);
                return Ok(stopped(false, false, "approval_expired"));
            }
            if matches!(
                request.state,
                ApprovalRequestLifecycle::Denied
                    | ApprovalRequestLifecycle::Expired
                    | ApprovalRequestLifecycle::Stale
                    | ApprovalRequestLifecycle::Orphaned
            ) {
                attempt.finished = true;
                drop(attempt);
                self.attempts.lock().await.remove(&input.export_id);
                return Ok(stopped(false, false, "approval_denied"));
            }
        }
        attempt.admission.now = time::OffsetDateTime::now_utc();
        let admission = self
            .handoff
            .admit(attempt.admission.clone())
            .await
            .map_err(|_| AccessError::new("approval_denied", 403, false))?;
        match admission {
            ScopedApprovalAdmission::Waiting(snapshot) => {
                attempt.request_id = Some(snapshot.request_id.clone());
                let request = self
                    .handoff
                    .get_scoped_request(&snapshot.request_id)
                    .await
                    .map_err(|_| AccessError::unavailable())?
                    .ok_or_else(AccessError::not_found)?;
                let approval = DocumentApproval {
                    request_id: snapshot.request_id,
                    plan_digest: request
                        .execution_plan_digest
                        .as_str()
                        .strip_prefix("sha256:")
                        .ok_or_else(AccessError::invalid_result)?
                        .into(),
                    expires_at: request.expires_at,
                };
                super::supervisor::update_record(
                    self.store.as_ref(),
                    &self.owner,
                    &input.export_id,
                    |r| {
                        let mut update = super::supervisor::change(
                            r,
                            DocumentExportPhase::AwaitingApproval,
                            false,
                        );
                        update.approval = Some(approval.clone());
                        update
                    },
                )
                .await?;
                Ok(DocumentExecutionOutcome::AwaitingApproval(approval))
            }
            ScopedApprovalAdmission::Reusable(continuation) => {
                if !matches!(continuation.authority(), ExecutionAuthority::Once { .. })
                    || continuation.reusable_coverage().is_some()
                {
                    return Err(AccessError::invalid_result());
                }
                let record = super::supervisor::update_record(
                    self.store.as_ref(),
                    &self.owner,
                    &input.export_id,
                    |r| super::supervisor::change(r, DocumentExportPhase::Exporting, true),
                )
                .await?;
                if record.cancel_requested || record.phase.terminal() || cancel.is_cancelled() {
                    return Ok(stopped(false, true, "export_cancelled"));
                }
                attempt
                    .prepared
                    .revalidate(&self.registration, &current)
                    .map_err(|_| setup_needed())?;
                let request = CoordinateExecutionRequest {
                    trusted_actor: None,
                    authority: continuation.authority().clone(),
                    plan: continuation.plan().as_ref().clone(),
                    exec: continuation.exec().clone(),
                    expected_grant_scope_digest: None,
                    reusable_coverage: None,
                    lease_nonce: LeaseNonce::parse(uuid::Uuid::new_v4().simple().to_string())
                        .map_err(|_| AccessError::invalid_result())?,
                    owner_token: LeaseOwnerToken::parse(uuid::Uuid::new_v4().simple().to_string())
                        .map_err(|_| AccessError::invalid_result())?,
                    expected_breaker_epoch: self
                        .handoff
                        .current_breaker_epoch()
                        .await
                        .map_err(|_| AccessError::unavailable())?,
                    ttl_policy: self.handoff.ttl_policy().clone(),
                    cancellation: cancel.clone(),
                };
                let result = self.bridge.execute_one_shot(request).await;
                attempt.finished = true;
                drop(attempt);
                self.attempts.lock().await.remove(&input.export_id);
                match result {
                    Ok(result) => Ok(match result.output_candidate {
                        Some(candidate) => DocumentExecutionOutcome::Candidate(candidate),
                        None => stopped(false, false, "pdf_export_failed"),
                    }),
                    Err(error) => {
                        let blocked = matches!(
                            error.code(),
                            CoordinatorErrorCode::RecoveryRequired
                                | CoordinatorErrorCode::AuditUnavailable
                                | CoordinatorErrorCode::AlreadyRecorded
                                | CoordinatorErrorCode::StateConflict
                        ) || !matches!(
                            error.reason_code(),
                            "execution.cancelled"
                                | "execution.nonzero_exit"
                                | "execution.runtime_failed"
                                | "approval.execution_admission_denied"
                                | "approval.execution_audit_unavailable"
                        );
                        Ok(stopped(
                            blocked,
                            cancel.is_cancelled(),
                            if blocked {
                                "document_execution_uncertain"
                            } else {
                                "pdf_export_failed"
                            },
                        ))
                    }
                }
            }
        }
    }
}
#[async_trait::async_trait]
impl DocumentExecutionPort for DocumentExecutionRuntime {
    fn identity(&self) -> AccessResult<DocumentEngineIdentity> {
        self.registration
            .engine
            .validate()
            .map_err(|_| setup_needed())?;
        let digest = zen_agent_adapters::document_delivery::staging::document_workload_digest(
            &self.registration.bundle_root,
            &self.registration.engine.worker_sha256,
        )
        .map_err(|_| setup_needed())?;
        let manifest =
            zen_agent_sandbox_protocol::WorkloadBundleManifest::load_and_verify_linux_abi(
                &self.registration.bundle_root,
                &self.registration.image_platform,
            )
            .map_err(|_| setup_needed())?;
        if self.manifest_sha256.as_ref() != Some(&digest)
            || self.registration.image_platform != "linux/amd64"
            || manifest.entry != "zen-agent-document-worker"
            || manifest.interpreter.is_some()
            || !manifest.dependencies.is_empty()
            || self.attestation.backend() != BackendKind::Docker
            || self.attestation.image_digest().map(SecurityDigest::as_str)
                != Some(self.registration.engine.image_digest.as_str())
            || self.handoff.ttl_policy().request_ttl_seconds() > 900
        {
            return Err(setup_needed());
        }
        Ok(self.registration.engine.clone())
    }
    async fn cancel_pending(&self, input: &DocumentEngineInput) -> AccessResult<()> {
        let attempt = self.attempts.lock().await.get(&input.export_id).cloned();
        let id = if let Some(attempt) = &attempt {
            let attempt = attempt.lock().await;
            attempt.request_id.clone()
        } else {
            self.store
                .get(&self.owner, &input.export_id)
                .await?
                .and_then(|r| r.approval)
                .map(|a| a.request_id)
        };
        if let Some(id) = id {
            self.handoff
                .abandon_document_request(&id, false)
                .await
                .map_err(|_| AccessError::unavailable())?;
        }
        self.attempts.lock().await.remove(&input.export_id);
        Ok(())
    }
    async fn execute(
        &self,
        input: DocumentEngineInput,
        cancel: CancellationToken,
    ) -> AccessResult<DocumentExecutionOutcome> {
        let result = self.execute_inner(input.clone(), cancel).await;
        if (result.is_err() || matches!(result, Ok(DocumentExecutionOutcome::Stopped { .. })))
            && self.cancel_pending(&input).await.is_err()
        {
            return Ok(stopped(true, false, "document_execution_uncertain"));
        }
        result
    }
    async fn discard(&self, candidate: &BrokeredOutputCandidateEvidence) -> AccessResult<()> {
        self.bridge
            .discard_brokered_output_candidate(candidate)
            .await
            .map_err(|_| AccessError::unavailable())
    }
}
fn setup_needed() -> AccessError {
    AccessError::new("setup_needed", 503, false)
}
fn stopped(execution_blocked: bool, cancelled: bool, error_code: &str) -> DocumentExecutionOutcome {
    DocumentExecutionOutcome::Stopped {
        execution_blocked,
        cancelled,
        error_code: error_code.into(),
    }
}
#[cfg(test)]
#[path = "execution_tests.rs"]
mod tests;

impl crate::ZenAgentApp {
    /// Server composition supplies the fixed runtime and sealed broker. No HTTP
    /// data can replace authority, ingress, registration or execution limits.
    pub async fn document_delivery_engine(
        &self,
        owner: OwnerKey,
        store: Arc<dyn DocumentExportStorePort>,
        outputs: Arc<dyn OutputStorePort>,
        registration: DocumentWorkloadRegistration,
        runtime: Arc<dyn zen_agent_ports::SandboxRuntimePort>,
        broker: Arc<zen_agent_adapters::FilesystemWorkspaceOutputBroker>,
    ) -> AccessResult<Arc<dyn DocumentEnginePort>> {
        let architecture = self.architecture();
        let options = architecture.options();
        // Session mode renders in its own /workspace; never launch the legacy one-shot engine.
        if options.session_workspace.is_some() {
            return Err(AccessError::new(
                "document.session_workspace_required",
                409,
                false,
            ));
        }
        let handoff = options
            .scoped_approval_handoff
            .clone()
            .ok_or_else(setup_needed)?;
        let shared = options
            .sandbox_process_bridge
            .as_ref()
            .ok_or_else(setup_needed)?;
        if !shared.is_ready()
            || !handoff
                .effect_gate_ready()
                .await
                .map_err(|_| setup_needed())?
        {
            return Err(setup_needed());
        }
        let bridge = Arc::new(shared.document_bridge(runtime, broker.clone()));
        let BackendHealth::Ready(attestation) = bridge.backend_health().await else {
            return Err(setup_needed());
        };
        let execution = Arc::new(DocumentExecutionRuntime::new(
            owner,
            store,
            outputs,
            architecture.task_store_handle(),
            handoff,
            bridge,
            registration,
            attestation,
        ));
        execution.identity()?;
        Ok(Arc::new(
            zen_agent_adapters::document_delivery::engine::DocumentEngineAdapter::new(
                execution, broker,
            ),
        ))
    }
}
