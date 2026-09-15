use std::fmt;

use time::OffsetDateTime;
use tokio_util::sync::CancellationToken;
use zen_agent_domain::{
    ApprovalRequestLifecycle, ApprovalScope, ApprovalTtlPolicy, BackendKind,
    BrokeredOutputApplyPlan, BrokeredOutputCandidateEvidence, ExecutionIdentity, RiskClass,
};
use zen_agent_ports::{ApprovalAuthorityStorePort, ExecutionAuthority};

use super::contracts::{
    CoordinatorError, CoordinatorErrorCode, REASON_ADMISSION_DENIED, REASON_CANCELLED,
};

pub struct BrokeredOutputApplyRequest {
    pub authority: ExecutionAuthority,
    pub execution_id: ExecutionIdentity,
    pub plan: BrokeredOutputApplyPlan,
    pub candidate: BrokeredOutputCandidateEvidence,
    pub reusable_coverage: Option<zen_agent_domain::GrantCoverageRequest>,
    pub expected_breaker_epoch: u64,
    pub ttl_policy: ApprovalTtlPolicy,
    pub cancellation: CancellationToken,
}

impl BrokeredOutputApplyRequest {
    pub fn validate_before_intent(&self) -> Result<(), CoordinatorError> {
        if !matches!(self.authority, ExecutionAuthority::Once { .. })
            || self.reusable_coverage.is_some()
            || self.plan.source_execution_id() != self.candidate.source_execution_id()
            || self.plan.candidate_digest() != self.candidate.candidate_digest()
            || self.plan.candidate_evidence_digest() != self.candidate.evidence_digest()
            || self.plan.mutations().len() as u64 > self.candidate.max_entries()
            || self.plan.max_total_bytes() > self.candidate.max_total_bytes()
        {
            return Err(CoordinatorError::new(
                CoordinatorErrorCode::AdmissionDenied,
                REASON_ADMISSION_DENIED,
            ));
        }
        if self.cancellation.is_cancelled() {
            return Err(CoordinatorError::new(
                CoordinatorErrorCode::AdmissionDenied,
                REASON_CANCELLED,
            ));
        }
        Ok(())
    }

    pub(crate) async fn validate_approved_once(
        &self,
        store: &dyn ApprovalAuthorityStorePort,
        now: OffsetDateTime,
    ) -> Result<(), CoordinatorError> {
        self.validate_before_intent()?;
        let ExecutionAuthority::Once { request_id } = &self.authority else {
            return Err(admission_denied());
        };
        let approval = store
            .get_scoped_request(request_id)
            .await
            .map_err(|_| admission_denied())?
            .ok_or_else(admission_denied)?;
        if approval.validate(&self.ttl_policy).is_err()
            || approval.request_id != *request_id
            || approval.requested_execution_id != self.execution_id
            || approval.state != ApprovalRequestLifecycle::Approved
            || approval.requested_scope != ApprovalScope::Once
            || approval.effective_scope != Some(ApprovalScope::Once)
            || approval.execution_plan_digest != *self.plan.execution_plan_digest()
            || approval.risk_classes.len() != 1
            || !approval.risk_classes.contains(&RiskClass::WorkspaceWrite)
            || approval.backend != BackendKind::BrokeredInProcess
            || approval.tool_name != "brokered.output.apply"
            || approval.candidate_grant_scope_digest.is_some()
            || approval.candidate_grant_scope_json.is_some()
            || now >= approval.expires_at
        {
            return Err(admission_denied());
        }
        Ok(())
    }
}

fn admission_denied() -> CoordinatorError {
    CoordinatorError::new(
        CoordinatorErrorCode::AdmissionDenied,
        REASON_ADMISSION_DENIED,
    )
}

impl fmt::Debug for BrokeredOutputApplyRequest {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("BrokeredOutputApplyRequest")
            .field("execution_id", &self.execution_id)
            .field("execution_plan_digest", self.plan.execution_plan_digest())
            .field(
                "candidate_evidence_digest",
                self.candidate.evidence_digest(),
            )
            .field("expected_breaker_epoch", &self.expected_breaker_epoch)
            .field("cancellation_requested", &self.cancellation.is_cancelled())
            .finish()
    }
}
