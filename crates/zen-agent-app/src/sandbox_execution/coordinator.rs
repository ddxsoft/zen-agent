use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};

use time::OffsetDateTime;
use zen_agent_domain::{
    BoundedStdioExchange, BoundedStdioReply, ExecutionAuditState, ExecutionEffectKind,
    ExecutionIntentRecord, ExecutionMode, LeaseNonce, LeaseOwnerToken, ReconcileOutcome,
    ReconcileRequest, SandboxErrorCode, SandboxLease, SandboxLeaseId, SandboxPrepareRequest,
    SandboxRuntimeError, SandboxTermination, WorkspaceOutputApplyRuntimeRequest,
};
use zen_agent_ports::{
    AdvanceExecutionCommand, AdvanceExecutionOutcome, ApprovalAuthorityStorePort,
    BeginExecutionIntentCommand, BeginExecutionIntentOutcome, EffectAdmissionOutcome,
    OpenAuditBreakerCommand, SandboxRuntimePort, WorkspaceOutputApplyPort,
};

use super::contracts::{
    CoordinateExecutionRequest, CoordinatedOneShotResult, CoordinatedOutputApplyResult,
    CoordinatedProcessSession, CoordinatorError, CoordinatorErrorCode, ProcessSessionDisposition,
    REASON_ADMISSION_DENIED, REASON_AUDIT_UNAVAILABLE, REASON_CANCELLED, REASON_CLEANUP_FAILED,
    REASON_NONZERO_EXIT, REASON_OUTPUT_APPLY_CONFLICT, REASON_RECOVERY_REQUIRED,
    REASON_RUNTIME_FAILED, REASON_START_AMBIGUOUS, REASON_STATE_CONFLICT,
    REASON_TERMINAL_AUDIT_FAILED,
};
#[cfg(test)]
use super::output_broker::{
    prepare_brokered_output_approval, BrokeredOutputApprovalContext, PreparedBrokeredOutputApproval,
};
use super::output_broker::BrokeredOutputApplyRequest;

/// Extra time granted to a cancelled fixed-program adapter to complete its
/// two-phase interrupt (graceful signal, child state persistence, then force
/// kill) after the plan's wall clock has elapsed.
const CANCELLATION_ACTIVATION_GRACE: std::time::Duration = std::time::Duration::from_secs(10);

pub(crate) struct EffectAdmissionGate {
    startup_complete: AtomicBool,
    incident_blocked: AtomicBool,
    pub(crate) transition: tokio::sync::Mutex<()>,
}

impl EffectAdmissionGate {
    // The composition root and startup recovery wire these in M5 and T5 respectively.
    #[allow(dead_code)]
    pub(crate) fn new() -> Self {
        Self {
            startup_complete: AtomicBool::new(false),
            incident_blocked: AtomicBool::new(false),
            transition: tokio::sync::Mutex::new(()),
        }
    }

    pub(crate) fn effects_admitted(&self) -> bool {
        self.startup_complete.load(Ordering::Acquire)
            && !self.incident_blocked.load(Ordering::Acquire)
    }

    #[allow(dead_code)]
    pub(crate) fn mark_startup_complete_after_empty_recovery(&self) {
        self.startup_complete.store(true, Ordering::Release);
    }

    pub(crate) fn block_incident(&self) {
        self.incident_blocked.store(true, Ordering::Release);
    }
}

pub struct CrashSafeExecutionCoordinator {
    pub(crate) authority: Arc<dyn ApprovalAuthorityStorePort>,
    pub(crate) runtime: Arc<dyn SandboxRuntimePort>,
    pub(crate) output: Option<Arc<dyn WorkspaceOutputApplyPort>>,
    pub(crate) gate: Arc<EffectAdmissionGate>,
}

impl CrashSafeExecutionCoordinator {
    // M4 freezes the coordinator API before M5 migrates production executors.
    #[allow(dead_code)]
    pub(crate) fn new(
        authority: Arc<dyn ApprovalAuthorityStorePort>,
        runtime: Arc<dyn SandboxRuntimePort>,
        gate: Arc<EffectAdmissionGate>,
    ) -> Self {
        Self {
            authority,
            runtime,
            output: None,
            gate,
        }
    }

    // M5 tests the exact-plan broker; M6 owns its production approval handoff.
    pub(crate) fn with_output_broker(mut self, output: Arc<dyn WorkspaceOutputApplyPort>) -> Self {
        self.output = Some(output);
        self
    }

    pub async fn apply_brokered_output(
        &self,
        request: BrokeredOutputApplyRequest,
    ) -> Result<CoordinatedOutputApplyResult, CoordinatorError> {
        request
            .validate_approved_authority(self.authority.as_ref(), OffsetDateTime::now_utc())
            .await?;
        self.require_local_admission()?;
        self.check_persistent_admission(request.expected_breaker_epoch)
            .await?;
        let output = self.output.clone().ok_or_else(|| {
            coordinator_error(
                CoordinatorErrorCode::Runtime(SandboxErrorCode::BackendUnavailable),
                REASON_RUNTIME_FAILED,
            )
        })?;
        let lease_nonce =
            LeaseNonce::parse(uuid::Uuid::new_v4().simple().to_string()).map_err(runtime_error)?;
        let owner_token = LeaseOwnerToken::parse(uuid::Uuid::new_v4().simple().to_string())
            .map_err(runtime_error)?;
        let runtime_request = WorkspaceOutputApplyRuntimeRequest::new(
            request.candidate.clone(),
            request.plan.clone(),
        )
        .map_err(|_| {
            coordinator_error(CoordinatorErrorCode::StateConflict, REASON_STATE_CONFLICT)
        })?;
        let evidence = request
            .candidate
            .persistence_record(
                &request.execution_id,
                request.plan.execution_plan_digest(),
                &lease_nonce,
                &owner_token,
            )
            .map_err(runtime_error)?;
        let intent = self
            .authority
            .begin_execution_intent(BeginExecutionIntentCommand {
                trusted_actor: request.trusted_actor.clone(),
                authority: request.authority.clone(),
                execution_id: request.execution_id.clone(),
                effect_kind: ExecutionEffectKind::BrokeredOutputApply,
                execution_plan_digest: request.plan.execution_plan_digest().clone(),
                expected_grant_scope_digest: request
                    .reusable_coverage
                    .as_ref()
                    .map(|c| c.presented_grant_scope_digest.clone()),
                reusable_coverage: request.reusable_coverage.clone(),
                lease_nonce: lease_nonce.clone(),
                owner_token: owner_token.clone(),
                expected_breaker_epoch: request.expected_breaker_epoch,
                ttl_policy: request.ttl_policy.clone(),
                now: OffsetDateTime::now_utc(),
            })
            .await
            .map_err(|_| {
                coordinator_error(
                    CoordinatorErrorCode::AuthorityUnavailable,
                    REASON_AUDIT_UNAVAILABLE,
                )
            })?;
        let intent = match intent {
            BeginExecutionIntentOutcome::Created(record) => record,
            BeginExecutionIntentOutcome::Duplicate(record) if record.state.is_terminal() => {
                return Err(coordinator_error(
                    CoordinatorErrorCode::AlreadyRecorded,
                    REASON_RECOVERY_REQUIRED,
                ));
            }
            BeginExecutionIntentOutcome::Duplicate(_) => {
                return Err(coordinator_error(
                    CoordinatorErrorCode::RecoveryRequired,
                    REASON_RECOVERY_REQUIRED,
                ));
            }
            BeginExecutionIntentOutcome::AdmissionDenied(_) => {
                return Err(coordinator_error(
                    CoordinatorErrorCode::AdmissionDenied,
                    REASON_ADMISSION_DENIED,
                ));
            }
            BeginExecutionIntentOutcome::AuthorityUnavailable
            | BeginExecutionIntentOutcome::Expired
            | BeginExecutionIntentOutcome::Revoked
            | BeginExecutionIntentOutcome::DigestMismatch => {
                return Err(coordinator_error(
                    CoordinatorErrorCode::AuthorityUnavailable,
                    REASON_AUDIT_UNAVAILABLE,
                ));
            }
            BeginExecutionIntentOutcome::Conflict => {
                return Err(coordinator_error(
                    CoordinatorErrorCode::StateConflict,
                    REASON_STATE_CONFLICT,
                ));
            }
        };
        let prepared = match self
            .advance(
                &intent,
                ExecutionAuditState::Prepared,
                Some(evidence),
                None,
                None,
            )
            .await
        {
            Ok(record) => record,
            Err(_) => {
                if output.discard(&request.candidate).await.is_err() {
                    return Err(self
                        .fail_closed(
                            Some(intent.execution_id.clone()),
                            None,
                            request.expected_breaker_epoch,
                            REASON_CLEANUP_FAILED,
                        )
                        .await);
                }
                return Err(coordinator_error(
                    CoordinatorErrorCode::AuditUnavailable,
                    REASON_AUDIT_UNAVAILABLE,
                ));
            }
        };
        if request.cancellation.is_cancelled() {
            if output.discard(&request.candidate).await.is_err() {
                return Err(self
                    .fail_closed(
                        Some(prepared.execution_id.clone()),
                        None,
                        request.expected_breaker_epoch,
                        REASON_CLEANUP_FAILED,
                    )
                    .await);
            }
            self.record_terminal(
                &prepared,
                ExecutionAuditState::Aborted,
                Some(REASON_CANCELLED),
                request.expected_breaker_epoch,
            )
            .await?;
            return Err(coordinator_error(
                CoordinatorErrorCode::StateConflict,
                REASON_CANCELLED,
            ));
        }
        let starting = match self
            .begin_starting(&prepared, request.expected_breaker_epoch)
            .await
        {
            Ok(record) => record,
            Err(error) if error.code() == CoordinatorErrorCode::RecoveryRequired => {
                return Err(error);
            }
            Err(error) => {
                if output.discard(&request.candidate).await.is_err() {
                    return Err(self
                        .fail_closed(
                            Some(prepared.execution_id.clone()),
                            None,
                            request.expected_breaker_epoch,
                            REASON_CLEANUP_FAILED,
                        )
                        .await);
                }
                self.record_terminal(
                    &prepared,
                    ExecutionAuditState::Aborted,
                    Some(REASON_STATE_CONFLICT),
                    request.expected_breaker_epoch,
                )
                .await?;
                return Err(error);
            }
        };
        match output.apply_once(runtime_request).await {
            Ok(result) => {
                let applied_paths_match = result.applied_paths().len()
                    == request.plan.mutations().len()
                    && result
                        .applied_paths()
                        .iter()
                        .zip(request.plan.mutations())
                        .all(|(applied, mutation)| applied == mutation.relative_path());
                if !applied_paths_match {
                    let ambiguous = self
                        .record_terminal(
                            &starting,
                            ExecutionAuditState::StartAmbiguous,
                            Some(REASON_START_AMBIGUOUS),
                            request.expected_breaker_epoch,
                        )
                        .await?;
                    return Err(self
                        .fail_closed(
                            Some(ambiguous.execution_id),
                            Some(ExecutionAuditState::StartAmbiguous),
                            request.expected_breaker_epoch,
                            REASON_START_AMBIGUOUS,
                        )
                        .await);
                }
                let running = match self.record_running(&starting).await {
                    Ok(record) => record,
                    Err(_) => {
                        return Err(self
                            .fail_closed(
                                Some(starting.execution_id.clone()),
                                Some(ExecutionAuditState::Running),
                                request.expected_breaker_epoch,
                                REASON_TERMINAL_AUDIT_FAILED,
                            )
                            .await);
                    }
                };
                let execution = self
                    .record_terminal(
                        &running,
                        ExecutionAuditState::Succeeded,
                        None,
                        request.expected_breaker_epoch,
                    )
                    .await?;
                Ok(CoordinatedOutputApplyResult {
                    execution,
                    output: result,
                })
            }
            Err(error) if error.code() == SandboxErrorCode::OutputApplyAmbiguous => {
                let ambiguous = self
                    .record_terminal(
                        &starting,
                        ExecutionAuditState::StartAmbiguous,
                        Some(REASON_START_AMBIGUOUS),
                        request.expected_breaker_epoch,
                    )
                    .await?;
                return Err(self
                    .fail_closed(
                        Some(ambiguous.execution_id),
                        Some(ExecutionAuditState::StartAmbiguous),
                        request.expected_breaker_epoch,
                        REASON_START_AMBIGUOUS,
                    )
                    .await);
            }
            Err(error) => {
                if output.discard(&request.candidate).await.is_err() {
                    return Err(self
                        .fail_closed(
                            Some(starting.execution_id.clone()),
                            Some(ExecutionAuditState::Failed),
                            request.expected_breaker_epoch,
                            REASON_CLEANUP_FAILED,
                        )
                        .await);
                }
                let reason = if error.code() == SandboxErrorCode::OutputApplyConflict {
                    REASON_OUTPUT_APPLY_CONFLICT
                } else {
                    REASON_RUNTIME_FAILED
                };
                self.record_terminal(
                    &starting,
                    ExecutionAuditState::Failed,
                    Some(reason),
                    request.expected_breaker_epoch,
                )
                .await?;
                Err(runtime_error(error))
            }
        }
    }

    // Task 5 wires the typed protocol projection to this Task 4 backend entrypoint.
    #[allow(dead_code)]
    #[cfg(test)]
    pub(crate) async fn prepare_brokered_output_approval(
        &self,
        candidate: zen_agent_domain::BrokeredOutputCandidateEvidence,
        context: BrokeredOutputApprovalContext,
    ) -> Result<PreparedBrokeredOutputApproval, CoordinatorError> {
        let output = self.output.clone().ok_or_else(|| {
            coordinator_error(
                CoordinatorErrorCode::Runtime(SandboxErrorCode::BackendUnavailable),
                REASON_RUNTIME_FAILED,
            )
        })?;
        prepare_brokered_output_approval(output, candidate, context).await
    }

    pub async fn execute_one_shot(
        &self,
        request: CoordinateExecutionRequest,
    ) -> Result<CoordinatedOneShotResult, CoordinatorError> {
        validate_one_shot_binding(&request)?;
        if request.plan.process().operation
            == zen_agent_domain::ProcessOperationKind::DocumentRender
        {
            super::document_export::validate_document_authority(&request, self.authority.as_ref())
                .await?;
        }
        if request.cancellation.is_cancelled() {
            return Err(coordinator_error(
                CoordinatorErrorCode::StateConflict,
                REASON_CANCELLED,
            ));
        }
        self.require_local_admission()?;
        self.check_persistent_admission(request.expected_breaker_epoch)
            .await?;

        let execution_id = request.plan.execution_id().clone();
        let execution_plan_digest = request.plan.execution_plan_digest().clone();
        let intent = self
            .authority
            .begin_execution_intent(BeginExecutionIntentCommand {
                trusted_actor: request.trusted_actor.clone(),
                authority: request.authority,
                execution_id: execution_id.clone(),
                effect_kind: zen_agent_domain::ExecutionEffectKind::SandboxProcess,
                execution_plan_digest,
                expected_grant_scope_digest: request.expected_grant_scope_digest,
                reusable_coverage: request.reusable_coverage.clone(),
                lease_nonce: request.lease_nonce.clone(),
                owner_token: request.owner_token.clone(),
                expected_breaker_epoch: request.expected_breaker_epoch,
                ttl_policy: request.ttl_policy,
                now: OffsetDateTime::now_utc(),
            })
            .await
            .map_err(|_| {
                coordinator_error(
                    CoordinatorErrorCode::AuthorityUnavailable,
                    REASON_AUDIT_UNAVAILABLE,
                )
            })?;
        let intent = match intent {
            BeginExecutionIntentOutcome::Created(record) => record,
            BeginExecutionIntentOutcome::Duplicate(record) if record.state.is_terminal() => {
                return Err(coordinator_error(
                    CoordinatorErrorCode::AlreadyRecorded,
                    REASON_RECOVERY_REQUIRED,
                ));
            }
            BeginExecutionIntentOutcome::Duplicate(_) => {
                return Err(coordinator_error(
                    CoordinatorErrorCode::RecoveryRequired,
                    REASON_RECOVERY_REQUIRED,
                ));
            }
            BeginExecutionIntentOutcome::AdmissionDenied(_) => {
                return Err(coordinator_error(
                    CoordinatorErrorCode::AdmissionDenied,
                    REASON_ADMISSION_DENIED,
                ));
            }
            BeginExecutionIntentOutcome::AuthorityUnavailable
            | BeginExecutionIntentOutcome::Expired
            | BeginExecutionIntentOutcome::Revoked
            | BeginExecutionIntentOutcome::DigestMismatch => {
                return Err(coordinator_error(
                    CoordinatorErrorCode::AuthorityUnavailable,
                    REASON_AUDIT_UNAVAILABLE,
                ));
            }
            BeginExecutionIntentOutcome::Conflict => {
                return Err(coordinator_error(
                    CoordinatorErrorCode::StateConflict,
                    REASON_STATE_CONFLICT,
                ));
            }
        };

        let cancellation = request.cancellation.clone();
        // v0.31.2: native `FixedProgram`, `OpaqueShell` and `ShellReadOnly`
        // executions receive the cancellation token through the
        // `ProgramExecutionObserverHub` and perform a two-phase graceful interrupt
        // themselves. Docker stays fail-closed and every other operation keeps the
        // immediate-return cancellation contract.
        let cooperative_interrupt = matches!(
            request.plan.backend(),
            zen_agent_domain::BackendKind::LinuxNative
                | zen_agent_domain::BackendKind::WindowsNative
        ) && matches!(
            request.plan.process().operation,
            zen_agent_domain::ProcessOperationKind::FixedProgram
                | zen_agent_domain::ProcessOperationKind::OpaqueShell
                | zen_agent_domain::ProcessOperationKind::ShellReadOnly
        );
        let prepare = self.runtime.prepare(
            request.plan,
            SandboxPrepareRequest::new(
                SandboxLeaseId::new(),
                request.lease_nonce,
                request.owner_token,
            ),
        );
        tokio::pin!(prepare);
        let mut cancelled_during_prepare = false;
        let prepared = tokio::select! {
            result = &mut prepare => result,
            _ = cancellation.cancelled() => {
                cancelled_during_prepare = true;
                prepare.await
            }
        };
        let mut lease = match prepared {
            Ok(lease) => lease,
            Err(error) => {
                if matches!(
                    error.code(),
                    SandboxErrorCode::ReconcileFailed | SandboxErrorCode::TerminationFailed
                ) {
                    return Err(self
                        .fail_closed(
                            None,
                            None,
                            request.expected_breaker_epoch,
                            REASON_CLEANUP_FAILED,
                        )
                        .await);
                }
                self.record_terminal(
                    &intent,
                    ExecutionAuditState::Aborted,
                    Some(REASON_RUNTIME_FAILED),
                    request.expected_breaker_epoch,
                )
                .await?;
                return Err(runtime_error(error));
            }
        };
        if cancelled_during_prepare || cancellation.is_cancelled() {
            if self.terminate_proven(&mut lease).await.is_err() {
                return Err(self
                    .fail_closed(
                        None,
                        None,
                        request.expected_breaker_epoch,
                        REASON_CLEANUP_FAILED,
                    )
                    .await);
            }
            self.record_terminal(
                &intent,
                ExecutionAuditState::Aborted,
                Some(REASON_CANCELLED),
                request.expected_breaker_epoch,
            )
            .await?;
            return Err(coordinator_error(
                CoordinatorErrorCode::StateConflict,
                REASON_CANCELLED,
            ));
        }

        let prepared = match self.advance_prepared(&intent, &lease).await {
            Ok(record) => record,
            Err(_) => {
                let _ = self.terminate_proven(&mut lease).await;
                return Err(self
                    .fail_closed(
                        None,
                        None,
                        request.expected_breaker_epoch,
                        REASON_AUDIT_UNAVAILABLE,
                    )
                    .await);
            }
        };
        let starting = match self
            .begin_starting(&prepared, request.expected_breaker_epoch)
            .await
        {
            Ok(record) => record,
            Err(error) => {
                if self.terminate_proven(&mut lease).await.is_err() {
                    return Err(self
                        .fail_closed(
                            None,
                            None,
                            request.expected_breaker_epoch,
                            REASON_CLEANUP_FAILED,
                        )
                        .await);
                }
                if error.code() != CoordinatorErrorCode::RecoveryRequired {
                    self.record_terminal(
                        &prepared,
                        ExecutionAuditState::Aborted,
                        Some(REASON_STATE_CONFLICT),
                        request.expected_breaker_epoch,
                    )
                    .await?;
                }
                return Err(error);
            }
        };

        let activation = {
            let activation = self.runtime.activate_one_shot(&mut lease, request.exec);
            tokio::pin!(activation);
            tokio::select! {
                result = &mut activation => result,
                _ = cancellation.cancelled() => {
                    if !cooperative_interrupt {
                        Err(SandboxRuntimeError::from_code(SandboxErrorCode::StartAmbiguous))
                    } else {
                        // The token was handed to the adapter, so it is already
                        // performing the two-phase interrupt. Dropping the
                        // activation future here would abort that work and
                        // report `StartAmbiguous` for a process that is in fact
                        // cleaning up; keep awaiting it, bounded by the interrupt
                        // grace period, and use the adapter's real result
                        // (`interrupted`, 130 vs 124).
                        let bound = CANCELLATION_ACTIVATION_GRACE;
                        match tokio::time::timeout(bound, &mut activation).await {
                            Ok(result) => result,
                            Err(_) => Err(SandboxRuntimeError::from_code(
                                SandboxErrorCode::StartAmbiguous,
                            )),
                        }
                    }
                }
            }
        };
        match activation {
            Ok(output) => {
                let running = match self.record_running(&starting).await {
                    Ok(record) => record,
                    Err(_) => {
                        let _ = self.terminate_proven(&mut lease).await;
                        return Err(self
                            .fail_closed(
                                None,
                                None,
                                request.expected_breaker_epoch,
                                REASON_AUDIT_UNAVAILABLE,
                            )
                            .await);
                    }
                };
                let output_candidate = if output.exit_code() == 0 {
                    match self
                        .runtime
                        .collect_successful_output_candidate(&mut lease)
                        .await
                    {
                        Ok(candidate) => candidate,
                        Err(error) => {
                            if self.terminate_proven(&mut lease).await.is_err() {
                                return Err(self
                                    .fail_closed(
                                        None,
                                        None,
                                        request.expected_breaker_epoch,
                                        REASON_CLEANUP_FAILED,
                                    )
                                    .await);
                            }
                            self.record_terminal(
                                &running,
                                ExecutionAuditState::Failed,
                                Some(REASON_RUNTIME_FAILED),
                                request.expected_breaker_epoch,
                            )
                            .await?;
                            return Err(runtime_error(error));
                        }
                    }
                } else {
                    None
                };
                if self.terminate_proven(&mut lease).await.is_err() {
                    if let (Some(output), Some(candidate)) =
                        (self.output.as_ref(), output_candidate.as_ref())
                    {
                        let _ = output.discard(candidate).await;
                    }
                    return Err(self
                        .fail_closed(
                            None,
                            None,
                            request.expected_breaker_epoch,
                            REASON_CLEANUP_FAILED,
                        )
                        .await);
                }
                let terminal_state = if output.exit_code() == 0 {
                    ExecutionAuditState::Succeeded
                } else {
                    ExecutionAuditState::Failed
                };
                let reason =
                    (terminal_state == ExecutionAuditState::Failed).then_some(REASON_NONZERO_EXIT);
                let execution = match self
                    .record_terminal(
                        &running,
                        terminal_state,
                        reason,
                        request.expected_breaker_epoch,
                    )
                    .await
                {
                    Ok(execution) => execution,
                    Err(error) => {
                        if let (Some(output), Some(candidate)) =
                            (self.output.as_ref(), output_candidate.as_ref())
                        {
                            let _ = output.discard(candidate).await;
                        }
                        return Err(error);
                    }
                };
                Ok(CoordinatedOneShotResult {
                    execution,
                    output,
                    output_candidate,
                })
            }
            Err(error) => {
                if self.terminate_proven(&mut lease).await.is_err() {
                    return Err(self
                        .fail_closed(
                            None,
                            None,
                            request.expected_breaker_epoch,
                            REASON_CLEANUP_FAILED,
                        )
                        .await);
                }
                let terminal = if error.code() == SandboxErrorCode::StartAmbiguous {
                    ExecutionAuditState::StartAmbiguous
                } else {
                    ExecutionAuditState::Failed
                };
                let reason = if terminal == ExecutionAuditState::StartAmbiguous {
                    REASON_START_AMBIGUOUS
                } else {
                    REASON_RUNTIME_FAILED
                };
                self.record_terminal(
                    &starting,
                    terminal,
                    Some(reason),
                    request.expected_breaker_epoch,
                )
                .await?;
                Err(runtime_error(error))
            }
        }
    }

    // M4 freezes session orchestration without wiring production MCP callers.
    #[allow(dead_code)]
    pub(crate) async fn start_process_session(
        &self,
        request: CoordinateExecutionRequest,
    ) -> Result<CoordinatedProcessSession, CoordinatorError> {
        validate_process_session_binding(&request)?;
        if request.cancellation.is_cancelled() {
            return Err(coordinator_error(
                CoordinatorErrorCode::StateConflict,
                REASON_CANCELLED,
            ));
        }
        self.require_local_admission()?;
        self.check_persistent_admission(request.expected_breaker_epoch)
            .await?;
        let intent = self
            .authority
            .begin_execution_intent(BeginExecutionIntentCommand {
                trusted_actor: request.trusted_actor.clone(),
                authority: request.authority,
                execution_id: request.plan.execution_id().clone(),
                effect_kind: zen_agent_domain::ExecutionEffectKind::SandboxProcess,
                execution_plan_digest: request.plan.execution_plan_digest().clone(),
                expected_grant_scope_digest: request.expected_grant_scope_digest,
                reusable_coverage: request.reusable_coverage.clone(),
                lease_nonce: request.lease_nonce.clone(),
                owner_token: request.owner_token.clone(),
                expected_breaker_epoch: request.expected_breaker_epoch,
                ttl_policy: request.ttl_policy,
                now: OffsetDateTime::now_utc(),
            })
            .await
            .map_err(|_| {
                coordinator_error(
                    CoordinatorErrorCode::AuthorityUnavailable,
                    REASON_AUDIT_UNAVAILABLE,
                )
            })?;
        let intent = match intent {
            BeginExecutionIntentOutcome::Created(record) => record,
            BeginExecutionIntentOutcome::Duplicate(record) if record.state.is_terminal() => {
                return Err(coordinator_error(
                    CoordinatorErrorCode::AlreadyRecorded,
                    REASON_RECOVERY_REQUIRED,
                ));
            }
            BeginExecutionIntentOutcome::Duplicate(_) => {
                return Err(coordinator_error(
                    CoordinatorErrorCode::RecoveryRequired,
                    REASON_RECOVERY_REQUIRED,
                ));
            }
            BeginExecutionIntentOutcome::AdmissionDenied(_) => {
                return Err(coordinator_error(
                    CoordinatorErrorCode::AdmissionDenied,
                    REASON_ADMISSION_DENIED,
                ));
            }
            BeginExecutionIntentOutcome::Conflict => {
                return Err(coordinator_error(
                    CoordinatorErrorCode::StateConflict,
                    REASON_STATE_CONFLICT,
                ));
            }
            _ => {
                return Err(coordinator_error(
                    CoordinatorErrorCode::AuthorityUnavailable,
                    REASON_AUDIT_UNAVAILABLE,
                ));
            }
        };
        let cancellation = request.cancellation;
        let prepare = self.runtime.prepare(
            request.plan,
            SandboxPrepareRequest::new(
                SandboxLeaseId::new(),
                request.lease_nonce,
                request.owner_token,
            ),
        );
        tokio::pin!(prepare);
        let mut cancelled = false;
        let prepared = tokio::select! {
            result = &mut prepare => result,
            _ = cancellation.cancelled() => {
                cancelled = true;
                prepare.await
            }
        };
        let mut lease = match prepared {
            Ok(lease) => lease,
            Err(error) => {
                if matches!(
                    error.code(),
                    SandboxErrorCode::ReconcileFailed | SandboxErrorCode::TerminationFailed
                ) {
                    return Err(self
                        .fail_closed(
                            None,
                            None,
                            request.expected_breaker_epoch,
                            REASON_CLEANUP_FAILED,
                        )
                        .await);
                }
                self.record_terminal(
                    &intent,
                    ExecutionAuditState::Aborted,
                    Some(REASON_RUNTIME_FAILED),
                    request.expected_breaker_epoch,
                )
                .await?;
                return Err(runtime_error(error));
            }
        };
        if cancelled || cancellation.is_cancelled() {
            if self.terminate_proven(&mut lease).await.is_err() {
                return Err(self
                    .fail_closed(
                        None,
                        None,
                        request.expected_breaker_epoch,
                        REASON_CLEANUP_FAILED,
                    )
                    .await);
            }
            self.record_terminal(
                &intent,
                ExecutionAuditState::Aborted,
                Some(REASON_CANCELLED),
                request.expected_breaker_epoch,
            )
            .await?;
            return Err(coordinator_error(
                CoordinatorErrorCode::StateConflict,
                REASON_CANCELLED,
            ));
        }
        let prepared = match self.advance_prepared(&intent, &lease).await {
            Ok(record) => record,
            Err(_) => {
                let _ = self.terminate_proven(&mut lease).await;
                return Err(self
                    .fail_closed(
                        None,
                        None,
                        request.expected_breaker_epoch,
                        REASON_AUDIT_UNAVAILABLE,
                    )
                    .await);
            }
        };
        let starting = match self
            .begin_starting(&prepared, request.expected_breaker_epoch)
            .await
        {
            Ok(record) => record,
            Err(error) => {
                if self.terminate_proven(&mut lease).await.is_err() {
                    return Err(self
                        .fail_closed(
                            None,
                            None,
                            request.expected_breaker_epoch,
                            REASON_CLEANUP_FAILED,
                        )
                        .await);
                }
                if error.code() != CoordinatorErrorCode::RecoveryRequired {
                    self.record_terminal(
                        &prepared,
                        ExecutionAuditState::Aborted,
                        Some(REASON_STATE_CONFLICT),
                        request.expected_breaker_epoch,
                    )
                    .await?;
                }
                return Err(error);
            }
        };
        let activation = if cancellation.is_cancelled() {
            Err(SandboxRuntimeError::from_code(
                SandboxErrorCode::StartAmbiguous,
            ))
        } else {
            let activation = self
                .runtime
                .activate_process_session(&mut lease, request.exec);
            tokio::pin!(activation);
            tokio::select! {
                result = &mut activation => result,
                _ = cancellation.cancelled() => {
                    Err(SandboxRuntimeError::from_code(SandboxErrorCode::StartAmbiguous))
                }
            }
        };
        let activation = if cancellation.is_cancelled() {
            Err(SandboxRuntimeError::from_code(
                SandboxErrorCode::StartAmbiguous,
            ))
        } else {
            activation
        };
        let handle = match activation {
            Ok(handle) => handle,
            Err(error) => {
                if self.terminate_proven(&mut lease).await.is_err() {
                    return Err(self
                        .fail_closed(
                            None,
                            None,
                            request.expected_breaker_epoch,
                            REASON_CLEANUP_FAILED,
                        )
                        .await);
                }
                let terminal = if error.code() == SandboxErrorCode::StartAmbiguous {
                    ExecutionAuditState::StartAmbiguous
                } else {
                    ExecutionAuditState::Failed
                };
                self.record_terminal(
                    &starting,
                    terminal,
                    Some(if terminal == ExecutionAuditState::StartAmbiguous {
                        REASON_START_AMBIGUOUS
                    } else {
                        REASON_RUNTIME_FAILED
                    }),
                    request.expected_breaker_epoch,
                )
                .await?;
                return Err(runtime_error(error));
            }
        };
        let execution = match self.record_running(&starting).await {
            Ok(record) => record,
            Err(_) => {
                let _ = self.terminate_proven(&mut lease).await;
                return Err(self
                    .fail_closed(
                        None,
                        None,
                        request.expected_breaker_epoch,
                        REASON_AUDIT_UNAVAILABLE,
                    )
                    .await);
            }
        };
        Ok(CoordinatedProcessSession {
            execution,
            lease,
            handle,
            admission_epoch: request.expected_breaker_epoch,
        })
    }

    #[allow(dead_code)]
    pub(crate) async fn exchange_process_session(
        &self,
        session: &CoordinatedProcessSession,
        request: BoundedStdioExchange,
    ) -> Result<BoundedStdioReply, CoordinatorError> {
        self.require_local_admission()?;
        self.check_persistent_admission(session.admission_epoch)
            .await?;
        session
            .handle
            .allows_exchange(&request, OffsetDateTime::now_utc())
            .map_err(runtime_error)?;
        self.runtime
            .exchange(&session.handle, request)
            .await
            .map_err(runtime_error)
    }

    pub(crate) async fn validate_process_session(
        &self,
        session: &CoordinatedProcessSession,
    ) -> Result<(), CoordinatorError> {
        self.require_local_admission()?;
        self.check_persistent_admission(session.admission_epoch)
            .await?;
        if session.expires_at() <= OffsetDateTime::now_utc() {
            return Err(runtime_error(
                zen_agent_domain::SandboxRuntimeError::from_code(
                    zen_agent_domain::SandboxErrorCode::SessionExpired,
                ),
            ));
        }
        Ok(())
    }

    #[allow(dead_code)]
    pub(crate) async fn terminate_process_session(
        &self,
        session: &mut CoordinatedProcessSession,
        disposition: ProcessSessionDisposition,
    ) -> Result<ExecutionIntentRecord, CoordinatorError> {
        if session.execution.state.is_terminal() {
            return Ok(session.execution.clone());
        }
        if self.terminate_proven(&mut session.lease).await.is_err() {
            return Err(self
                .fail_closed(None, None, session.admission_epoch, REASON_CLEANUP_FAILED)
                .await);
        }
        let (terminal, reason) = match disposition {
            ProcessSessionDisposition::Succeeded => (ExecutionAuditState::Succeeded, None),
            ProcessSessionDisposition::Failed => {
                (ExecutionAuditState::Failed, Some(REASON_RUNTIME_FAILED))
            }
            ProcessSessionDisposition::Aborted => {
                (ExecutionAuditState::Aborted, Some(REASON_CANCELLED))
            }
        };
        let execution = self
            .record_terminal(
                &session.execution,
                terminal,
                reason,
                session.admission_epoch,
            )
            .await?;
        session.execution = execution.clone();
        Ok(execution)
    }

    fn require_local_admission(&self) -> Result<(), CoordinatorError> {
        if self.gate.effects_admitted() {
            Ok(())
        } else {
            Err(coordinator_error(
                CoordinatorErrorCode::RecoveryRequired,
                REASON_RECOVERY_REQUIRED,
            ))
        }
    }

    async fn check_persistent_admission(&self, epoch: u64) -> Result<(), CoordinatorError> {
        match self
            .authority
            .check_effect_admission(epoch, OffsetDateTime::now_utc())
            .await
        {
            Ok(EffectAdmissionOutcome::Admitted { epoch: admitted }) if admitted == epoch => Ok(()),
            Ok(_) => Err(coordinator_error(
                CoordinatorErrorCode::AdmissionDenied,
                REASON_ADMISSION_DENIED,
            )),
            Err(_) => Err(coordinator_error(
                CoordinatorErrorCode::AuditUnavailable,
                REASON_AUDIT_UNAVAILABLE,
            )),
        }
    }

    async fn advance_prepared(
        &self,
        intent: &ExecutionIntentRecord,
        lease: &SandboxLease,
    ) -> Result<ExecutionIntentRecord, CoordinatorError> {
        let evidence = lease
            .prepared_evidence()
            .persistence_record()
            .map_err(runtime_error)?;
        self.advance(
            intent,
            ExecutionAuditState::Prepared,
            Some(evidence),
            None,
            None,
        )
        .await
    }

    async fn begin_starting(
        &self,
        prepared: &ExecutionIntentRecord,
        expected_epoch: u64,
    ) -> Result<ExecutionIntentRecord, CoordinatorError> {
        self.require_local_admission()?;
        let _transition = self.gate.transition.lock().await;
        self.require_local_admission()?;
        self.check_persistent_admission(expected_epoch).await?;
        let outcome = self
            .authority
            .advance_execution(AdvanceExecutionCommand {
                execution_id: prepared.execution_id.clone(),
                expected_state: prepared.state,
                expected_revision: prepared.state_revision,
                next_state: ExecutionAuditState::Starting,
                prepared_evidence: None,
                reason_code: None,
                activation_admission_epoch: Some(expected_epoch),
                now: OffsetDateTime::now_utc(),
            })
            .await
            .map_err(|_| {
                coordinator_error(
                    CoordinatorErrorCode::AuditUnavailable,
                    REASON_AUDIT_UNAVAILABLE,
                )
            })?;
        match outcome {
            AdvanceExecutionOutcome::Advanced(record) => Ok(record),
            AdvanceExecutionOutcome::AlreadyApplied(_) => Err(coordinator_error(
                CoordinatorErrorCode::RecoveryRequired,
                REASON_RECOVERY_REQUIRED,
            )),
            AdvanceExecutionOutcome::Conflict | AdvanceExecutionOutcome::IllegalTransition => Err(
                coordinator_error(CoordinatorErrorCode::StateConflict, REASON_STATE_CONFLICT),
            ),
        }
    }

    async fn record_running(
        &self,
        starting: &ExecutionIntentRecord,
    ) -> Result<ExecutionIntentRecord, CoordinatorError> {
        self.advance(starting, ExecutionAuditState::Running, None, None, None)
            .await
    }

    async fn record_terminal(
        &self,
        current: &ExecutionIntentRecord,
        terminal: ExecutionAuditState,
        reason: Option<&'static str>,
        expected_epoch: u64,
    ) -> Result<ExecutionIntentRecord, CoordinatorError> {
        match self.advance(current, terminal, None, reason, None).await {
            Ok(record) => Ok(record),
            Err(_) => Err(self
                .fail_closed(
                    Some(current.execution_id.clone()),
                    Some(terminal),
                    expected_epoch,
                    REASON_TERMINAL_AUDIT_FAILED,
                )
                .await),
        }
    }

    async fn advance(
        &self,
        current: &ExecutionIntentRecord,
        next: ExecutionAuditState,
        prepared_evidence: Option<zen_agent_domain::PreparedEvidenceRecord>,
        reason: Option<&'static str>,
        activation_admission_epoch: Option<u64>,
    ) -> Result<ExecutionIntentRecord, CoordinatorError> {
        match self
            .authority
            .advance_execution(AdvanceExecutionCommand {
                execution_id: current.execution_id.clone(),
                expected_state: current.state,
                expected_revision: current.state_revision,
                next_state: next,
                prepared_evidence,
                reason_code: reason.map(str::to_owned),
                activation_admission_epoch,
                now: OffsetDateTime::now_utc(),
            })
            .await
        {
            Ok(AdvanceExecutionOutcome::Advanced(record)) => Ok(record),
            Ok(AdvanceExecutionOutcome::AlreadyApplied(_)) => Err(coordinator_error(
                CoordinatorErrorCode::RecoveryRequired,
                REASON_RECOVERY_REQUIRED,
            )),
            Ok(AdvanceExecutionOutcome::Conflict | AdvanceExecutionOutcome::IllegalTransition) => {
                Err(coordinator_error(
                    CoordinatorErrorCode::StateConflict,
                    REASON_STATE_CONFLICT,
                ))
            }
            Err(_) => Err(coordinator_error(
                CoordinatorErrorCode::AuditUnavailable,
                REASON_AUDIT_UNAVAILABLE,
            )),
        }
    }

    async fn terminate_proven(&self, lease: &mut SandboxLease) -> Result<(), SandboxRuntimeError> {
        match self.runtime.terminate(lease).await {
            Ok(SandboxTermination::Terminated | SandboxTermination::AlreadyTerminated) => Ok(()),
            Err(termination_error) => {
                let claim = ReconcileRequest::from_evidence(lease.prepared_evidence());
                match self.runtime.reconcile(claim).await {
                    Ok(ReconcileOutcome::NotFound | ReconcileOutcome::Terminated) => Ok(()),
                    _ => Err(termination_error),
                }
            }
        }
    }

    pub(crate) async fn fail_closed(
        &self,
        execution_id: Option<zen_agent_domain::ExecutionIdentity>,
        attempted_terminal_state: Option<ExecutionAuditState>,
        expected_epoch: u64,
        reason: &'static str,
    ) -> CoordinatorError {
        self.gate.block_incident();
        let _transition = self.gate.transition.lock().await;
        let _ = self
            .authority
            .open_audit_breaker(OpenAuditBreakerCommand {
                execution_id,
                attempted_terminal_state,
                reason_code: reason.to_owned(),
                expected_epoch,
                now: OffsetDateTime::now_utc(),
            })
            .await;
        coordinator_error(CoordinatorErrorCode::AuditUnavailable, reason)
    }
}

fn validate_one_shot_binding(request: &CoordinateExecutionRequest) -> Result<(), CoordinatorError> {
    if request.plan.process().mode != ExecutionMode::OneShot
        || request.plan.request_identity().request_digest() != request.exec.request_digest()
        || request.exec.max_output_bytes() > request.plan.resources().max_output_bytes()
    {
        return Err(coordinator_error(
            CoordinatorErrorCode::Runtime(SandboxErrorCode::ExecutionPlanStale),
            REASON_STATE_CONFLICT,
        ));
    }
    Ok(())
}

#[allow(dead_code)]
fn validate_process_session_binding(
    request: &CoordinateExecutionRequest,
) -> Result<(), CoordinatorError> {
    if request.plan.process().mode != ExecutionMode::ProcessSession
        || request.plan.request_identity().request_digest() != request.exec.request_digest()
        || request.exec.max_output_bytes() > request.plan.resources().max_output_bytes()
    {
        return Err(coordinator_error(
            CoordinatorErrorCode::Runtime(SandboxErrorCode::ExecutionPlanStale),
            REASON_STATE_CONFLICT,
        ));
    }
    Ok(())
}

fn runtime_error(error: SandboxRuntimeError) -> CoordinatorError {
    let stage = match error.detail() {
        "docker.one_shot.activation_delivery" => "activation_delivery",
        "docker.one_shot.reply_before_ready" => "reply_before_ready",
        "docker.one_shot.eof_before_ready" => "eof_before_ready",
        "docker.one_shot.reply_after_ready" => "reply_after_ready",
        "docker.one_shot.reply_after_output" => "reply_after_output",
        "docker.one_shot.terminal_deadline" => "terminal_deadline",
        _ => "unspecified",
    };
    tracing::warn!(
        sandbox_code = error.code().as_str(),
        stage,
        "sandbox execution failed"
    );
    coordinator_error(
        CoordinatorErrorCode::Runtime(error.code()),
        REASON_RUNTIME_FAILED,
    )
}

fn coordinator_error(code: CoordinatorErrorCode, reason: &'static str) -> CoordinatorError {
    CoordinatorError::new(code, reason)
}
