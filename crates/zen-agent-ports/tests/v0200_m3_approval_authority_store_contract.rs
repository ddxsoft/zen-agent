use anyhow::Result;
use async_trait::async_trait;
use time::OffsetDateTime;
use zen_agent_domain::{ExecutionIdentity, ScopedApprovalRequestId, ScopedApprovalRequestRecord};
use zen_agent_ports::{
    validate_recovery_candidate_limit, AdvanceExecutionCommand, AdvanceExecutionOutcome,
    ApprovalAuthorityStorePort, BeginExecutionIntentCommand, BeginExecutionIntentOutcome,
    BreakerMutationOutcome, CreateScopedApprovalOutcome, DecideScopedApprovalCommand,
    DecideScopedApprovalOutcome, EffectAdmissionOutcome, EffectAdmissionSnapshot,
    GrantRevocationOutcome, OpenAuditBreakerCommand, RepairAuditBreakerCommand,
    ReusableGrantOutcome, ReusableGrantQuery, RevokeGrantCommand, TransitionScopedRequestCommand,
    TransitionScopedRequestOutcome, MAX_RECOVERY_CANDIDATE_LIMIT,
};

struct ContractStore;

#[async_trait]
impl ApprovalAuthorityStorePort for ContractStore {
    async fn create_scoped_request(
        &self,
        _request: ScopedApprovalRequestRecord,
    ) -> Result<CreateScopedApprovalOutcome> {
        unimplemented!()
    }

    async fn get_scoped_request(
        &self,
        _request_id: &ScopedApprovalRequestId,
    ) -> Result<Option<ScopedApprovalRequestRecord>> {
        unimplemented!()
    }

    async fn decide_scoped_request(
        &self,
        _command: DecideScopedApprovalCommand,
    ) -> Result<DecideScopedApprovalOutcome> {
        unimplemented!()
    }

    async fn transition_scoped_request(
        &self,
        _command: TransitionScopedRequestCommand,
    ) -> Result<TransitionScopedRequestOutcome> {
        unimplemented!()
    }

    async fn find_reusable_grant(
        &self,
        _query: ReusableGrantQuery,
    ) -> Result<ReusableGrantOutcome> {
        unimplemented!()
    }

    async fn revoke_grant(&self, _command: RevokeGrantCommand) -> Result<GrantRevocationOutcome> {
        unimplemented!()
    }

    async fn begin_execution_intent(
        &self,
        _command: BeginExecutionIntentCommand,
    ) -> Result<BeginExecutionIntentOutcome> {
        unimplemented!()
    }

    async fn get_execution_intent(
        &self,
        _execution_id: &ExecutionIdentity,
    ) -> Result<Option<zen_agent_domain::ExecutionIntentRecord>> {
        unimplemented!()
    }

    async fn advance_execution(
        &self,
        _command: AdvanceExecutionCommand,
    ) -> Result<AdvanceExecutionOutcome> {
        unimplemented!()
    }

    async fn list_recovery_candidates(
        &self,
        _limit: usize,
    ) -> Result<Vec<zen_agent_domain::ExecutionIntentRecord>> {
        unimplemented!()
    }

    async fn load_effect_admission(&self) -> Result<EffectAdmissionSnapshot> {
        unimplemented!()
    }

    async fn verify_startup_audit_health(
        &self,
        _expected_epoch: u64,
        _now: OffsetDateTime,
    ) -> Result<BreakerMutationOutcome> {
        unimplemented!()
    }

    async fn check_effect_admission(
        &self,
        _expected_epoch: u64,
        _now: OffsetDateTime,
    ) -> Result<EffectAdmissionOutcome> {
        unimplemented!()
    }

    async fn open_audit_breaker(
        &self,
        _command: OpenAuditBreakerCommand,
    ) -> Result<BreakerMutationOutcome> {
        unimplemented!()
    }

    async fn repair_audit_breaker(
        &self,
        _command: RepairAuditBreakerCommand,
    ) -> Result<BreakerMutationOutcome> {
        unimplemented!()
    }
}

#[test]
fn authority_store_is_one_object_safe_facade_without_default_success_paths() {
    fn accepts_object_safe_port(_: &dyn ApprovalAuthorityStorePort) {}
    accepts_object_safe_port(&ContractStore);
}

#[test]
fn recovery_query_limit_is_explicitly_bounded() {
    assert_eq!(MAX_RECOVERY_CANDIDATE_LIMIT, 256);
    assert!(validate_recovery_candidate_limit(1).is_ok());
    assert!(validate_recovery_candidate_limit(256).is_ok());
    assert!(validate_recovery_candidate_limit(0).is_err());
    assert!(validate_recovery_candidate_limit(257).is_err());
}
