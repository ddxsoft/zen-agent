use anyhow::Result;
use async_trait::async_trait;
use time::OffsetDateTime;
use zen_agent_domain::{
    ApprovalTtlPolicy, ExecutionAuditState, ExecutionIdentity, LeaseNonce, LeaseOwnerToken,
    PreparedEvidenceRecord, ScopedApprovalRequestId, ScopedApprovalRequestRecord, SecurityDigest,
};
use zen_agent_ports::{
    validate_recovery_candidate_limit, AdvanceExecutionCommand, AdvanceExecutionOutcome,
    ApprovalAuthorityStorePort, BeginExecutionIntentCommand, BeginExecutionIntentOutcome,
    BreakerMutationOutcome, CreateScopedApprovalOutcome, DecideScopedApprovalCommand,
    DecideScopedApprovalOutcome, EffectAdmissionOutcome, EffectAdmissionSnapshot,
    ExecutionAuthority, GrantRevocationOutcome, OpenAuditBreakerCommand,
    PendingBrokeredOutputBinding, RepairAuditBreakerCommand, ReusableGrantOutcome,
    ReusableGrantQuery, RevokeGrantCommand, TransitionScopedRequestCommand,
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

    async fn create_scoped_output_request(
        &self,
        _request: ScopedApprovalRequestRecord,
        _binding: PendingBrokeredOutputBinding,
    ) -> Result<CreateScopedApprovalOutcome> {
        unimplemented!()
    }

    async fn get_pending_output_binding(
        &self,
        _request_id: &ScopedApprovalRequestId,
    ) -> Result<Option<PendingBrokeredOutputBinding>> {
        unimplemented!()
    }

    async fn list_live_output_bindings(
        &self,
        _limit: usize,
        _now: OffsetDateTime,
    ) -> Result<Vec<PendingBrokeredOutputBinding>> {
        unimplemented!()
    }
    async fn list_expired_pending_output_requests(
        &self,
        _limit: usize,
        _now: OffsetDateTime,
    ) -> Result<Vec<ScopedApprovalRequestRecord>> {
        unimplemented!()
    }
    async fn retire_expired_output_binding(
        &self,
        _request_id: &ScopedApprovalRequestId,
    ) -> Result<bool> {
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

#[test]
fn approval_commands_debug_redacts_owner_token_and_prepared_bytes() {
    let owner_secret = "abcdef0123456789abcdef0123456789";
    let owner_token = LeaseOwnerToken::parse(owner_secret).unwrap();
    let request_id =
        ScopedApprovalRequestId::parse("550e8400-e29b-41d4-a716-446655440001").unwrap();
    let execution_id = ExecutionIdentity::parse("550e8400-e29b-41d4-a716-446655440000").unwrap();
    let digest = SecurityDigest::parse(
        "sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
    )
    .unwrap();
    let begin = BeginExecutionIntentCommand {
        trusted_actor: None,
        authority: ExecutionAuthority::Once { request_id },
        execution_id: execution_id.clone(),
        effect_kind: zen_agent_domain::ExecutionEffectKind::SandboxProcess,
        execution_plan_digest: digest,
        expected_grant_scope_digest: None,
        reusable_coverage: None,
        lease_nonce: LeaseNonce::parse("0123456789abcdef0123456789abcdef").unwrap(),
        owner_token,
        expected_breaker_epoch: 1,
        ttl_policy: ApprovalTtlPolicy::new(600, 28_800, 86_400).unwrap(),
        now: OffsetDateTime::UNIX_EPOCH,
    };
    let prepared_bytes = b"EVIDENCE_SENTINEL".to_vec();
    let prepared = PreparedEvidenceRecord::from_persisted_parts(
        prepared_bytes.clone(),
        &SecurityDigest::parse(
            "sha256:dc981418d3227d6dfd1c5fbcd84a86b01f380b88959ddc5e8cfdde3e76c85331",
        )
        .unwrap(),
    )
    .unwrap();
    let advance = AdvanceExecutionCommand {
        execution_id,
        expected_state: ExecutionAuditState::Intent,
        expected_revision: 0,
        next_state: ExecutionAuditState::Prepared,
        prepared_evidence: Some(prepared),
        reason_code: None,
        activation_admission_epoch: None,
        now: OffsetDateTime::UNIX_EPOCH,
    };

    let raw_bytes_debug = format!("{prepared_bytes:?}");
    for debug in [format!("{begin:?}"), format!("{advance:?}")] {
        assert!(!debug.contains(owner_secret));
        assert!(!debug.contains(&raw_bytes_debug));
    }
}
