use async_trait::async_trait;
use time::OffsetDateTime;
use zen_agent_domain::{
    BackendHealth, BoundedStdioExchange, BoundedStdioReply, ExecutionAuditState, ExecutionIdentity,
    ProcessSessionHandle, ReconcileOutcome, ReconcileRequest, SandboxAttestation, SandboxErrorCode,
    SandboxExecRequest, SandboxExecResult, SandboxExecutionPlan, SandboxLease,
    SandboxPrepareRequest, SandboxProbeRequest, SandboxRuntimeError, SandboxStartupReconcileReport,
    SandboxStartupReconcileRequest, SandboxTermination,
};
use zen_agent_ports::{AdvanceExecutionCommand, SandboxRuntimePort};

struct UnavailableRuntime;

#[async_trait]
impl SandboxRuntimePort for UnavailableRuntime {
    async fn probe(
        &self,
        _: SandboxProbeRequest,
    ) -> Result<SandboxAttestation, SandboxRuntimeError> {
        unimplemented!()
    }
    async fn prepare(
        &self,
        _: SandboxExecutionPlan,
        _: SandboxPrepareRequest,
    ) -> Result<SandboxLease, SandboxRuntimeError> {
        unimplemented!()
    }
    async fn activate_one_shot(
        &self,
        _: &mut SandboxLease,
        _: SandboxExecRequest,
    ) -> Result<SandboxExecResult, SandboxRuntimeError> {
        unimplemented!()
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
        _: &mut SandboxLease,
        _: SandboxExecRequest,
    ) -> Result<ProcessSessionHandle, SandboxRuntimeError> {
        unimplemented!()
    }
    async fn exchange(
        &self,
        _: &ProcessSessionHandle,
        _: BoundedStdioExchange,
    ) -> Result<BoundedStdioReply, SandboxRuntimeError> {
        unimplemented!()
    }
    async fn terminate(
        &self,
        _: &mut SandboxLease,
    ) -> Result<SandboxTermination, SandboxRuntimeError> {
        unimplemented!()
    }
    async fn reconcile(
        &self,
        _: ReconcileRequest,
    ) -> Result<ReconcileOutcome, SandboxRuntimeError> {
        unimplemented!()
    }
    async fn reconcile_startup(
        &self,
        _: SandboxStartupReconcileRequest,
    ) -> Result<SandboxStartupReconcileReport, SandboxRuntimeError> {
        Err(SandboxRuntimeError::from_code(
            zen_agent_domain::SandboxErrorCode::BackendUnavailable,
        ))
    }
    async fn health(&self) -> BackendHealth {
        unimplemented!()
    }
}

fn command(next_state: ExecutionAuditState, epoch: Option<u64>) -> AdvanceExecutionCommand {
    AdvanceExecutionCommand {
        execution_id: ExecutionIdentity::new(),
        expected_state: ExecutionAuditState::Intent,
        expected_revision: 0,
        next_state,
        prepared_evidence: None,
        reason_code: None,
        activation_admission_epoch: epoch,
        now: OffsetDateTime::UNIX_EPOCH,
    }
}

#[test]
fn startup_reconciliation_is_object_safe_and_has_no_default_success() {
    fn accepts_object_safe_port(_: &dyn SandboxRuntimePort) {}
    accepts_object_safe_port(&UnavailableRuntime);
}

#[test]
fn activation_admission_epoch_is_valid_only_for_starting() {
    assert!(command(ExecutionAuditState::Starting, Some(7))
        .validate_activation_admission()
        .is_ok());
    assert!(command(ExecutionAuditState::Starting, None)
        .validate_activation_admission()
        .is_err());
    for state in [
        ExecutionAuditState::Intent,
        ExecutionAuditState::Prepared,
        ExecutionAuditState::Running,
        ExecutionAuditState::Succeeded,
        ExecutionAuditState::Failed,
        ExecutionAuditState::Aborted,
        ExecutionAuditState::StartAmbiguous,
    ] {
        assert!(command(state, None).validate_activation_admission().is_ok());
        assert!(command(state, Some(7))
            .validate_activation_admission()
            .is_err());
    }
}
