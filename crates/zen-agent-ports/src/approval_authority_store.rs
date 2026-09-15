//! Single persistence facade for v0.20.0 approval authority and audit state.

use anyhow::{bail, Result};
use async_trait::async_trait;
use time::OffsetDateTime;
use zen_agent_domain::{
    ApprovalGrantId, ApprovalGrantRecord, ApprovalRequestLifecycle, ApprovalScope,
    ApprovalTtlPolicy, AuditBreakerHealth, ExecutionAuditState, ExecutionIdentity,
    ExecutionIntentRecord, GrantCoverageRequest, LeaseNonce, LeaseOwnerToken,
    PreparedEvidenceRecord, ScopedApprovalRequestId, ScopedApprovalRequestRecord, SecurityDigest,
    TaskId,
};

pub const MAX_RECOVERY_CANDIDATE_LIMIT: usize = 256;

pub fn validate_recovery_candidate_limit(limit: usize) -> Result<()> {
    if !(1..=MAX_RECOVERY_CANDIDATE_LIMIT).contains(&limit) {
        bail!("recovery candidate limit must be 1..={MAX_RECOVERY_CANDIDATE_LIMIT}");
    }
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ApprovalDecision {
    Approve,
    Deny,
}

#[derive(Debug, Clone)]
pub enum CreateScopedApprovalOutcome {
    Created(ScopedApprovalRequestRecord),
    Duplicate(ScopedApprovalRequestRecord),
    Conflict,
}

#[derive(Debug, Clone)]
pub struct DecideScopedApprovalCommand {
    pub request_id: ScopedApprovalRequestId,
    pub expected_updated_at: OffsetDateTime,
    pub decision: ApprovalDecision,
    pub selected_scope: ApprovalScope,
    pub actor: String,
    pub note: String,
    pub ttl_policy: ApprovalTtlPolicy,
    pub now: OffsetDateTime,
}

#[derive(Debug, Clone)]
pub enum DecideScopedApprovalOutcome {
    Resolved(ScopedApprovalRequestRecord),
    AlreadyResolved(ScopedApprovalRequestRecord),
    Expired(ScopedApprovalRequestRecord),
    ScopeUnavailable,
    Conflict,
}

#[derive(Debug, Clone)]
pub struct TransitionScopedRequestCommand {
    pub request_id: ScopedApprovalRequestId,
    pub expected_state: ApprovalRequestLifecycle,
    pub expected_updated_at: OffsetDateTime,
    pub next_state: ApprovalRequestLifecycle,
    pub reason_code: String,
    pub now: OffsetDateTime,
}

#[derive(Debug, Clone)]
pub enum TransitionScopedRequestOutcome {
    Transitioned(ScopedApprovalRequestRecord),
    AlreadyApplied(ScopedApprovalRequestRecord),
    Conflict,
    IllegalTransition,
}

#[derive(Debug, Clone)]
pub struct ReusableGrantQuery {
    pub grant_scope_digest: SecurityDigest,
    pub coverage: GrantCoverageRequest,
    pub ttl_policy: ApprovalTtlPolicy,
    pub now: OffsetDateTime,
}

#[derive(Debug, Clone)]
// The covered record remains inline to preserve the frozen M3 port shape; this
// outcome crosses an async store boundary infrequently and is not a hot-path enum.
#[allow(clippy::large_enum_variant)]
pub enum ReusableGrantOutcome {
    Covered(ApprovalGrantRecord),
    NotFound,
    Expired,
    Revoked,
    DigestMismatch,
    StructuredScopeMismatch,
    AuthorityWidening,
}

#[derive(Debug, Clone)]
pub struct RevokeGrantCommand {
    pub grant_id: ApprovalGrantId,
    pub expected_updated_at: OffsetDateTime,
    pub actor: String,
    pub note: String,
    pub now: OffsetDateTime,
}

#[derive(Debug, Clone)]
pub enum GrantRevocationOutcome {
    Revoked(ApprovalGrantRecord),
    AlreadyRevoked(ApprovalGrantRecord),
    Expired(ApprovalGrantRecord),
    Conflict,
}

#[derive(Debug, Clone)]
pub enum ExecutionAuthority {
    Once {
        request_id: ScopedApprovalRequestId,
    },
    Reusable {
        request_id: ScopedApprovalRequestId,
        grant_id: ApprovalGrantId,
    },
}

#[derive(Debug, Clone)]
pub struct BeginExecutionIntentCommand {
    pub authority: ExecutionAuthority,
    pub execution_id: ExecutionIdentity,
    pub effect_kind: zen_agent_domain::ExecutionEffectKind,
    pub execution_plan_digest: SecurityDigest,
    pub expected_grant_scope_digest: Option<SecurityDigest>,
    pub reusable_coverage: Option<GrantCoverageRequest>,
    pub lease_nonce: LeaseNonce,
    pub owner_token: LeaseOwnerToken,
    pub expected_breaker_epoch: u64,
    pub ttl_policy: ApprovalTtlPolicy,
    pub now: OffsetDateTime,
}

#[derive(Debug, Clone)]
pub enum BeginExecutionIntentOutcome {
    Created(ExecutionIntentRecord),
    Duplicate(ExecutionIntentRecord),
    AuthorityUnavailable,
    Expired,
    Revoked,
    DigestMismatch,
    Conflict,
    AdmissionDenied(EffectAdmissionSnapshot),
}

#[derive(Debug, Clone)]
pub struct AdvanceExecutionCommand {
    pub execution_id: ExecutionIdentity,
    pub expected_state: ExecutionAuditState,
    pub expected_revision: u64,
    pub next_state: ExecutionAuditState,
    pub prepared_evidence: Option<PreparedEvidenceRecord>,
    pub reason_code: Option<String>,
    pub activation_admission_epoch: Option<u64>,
    pub now: OffsetDateTime,
}

impl AdvanceExecutionCommand {
    pub fn validate_activation_admission(&self) -> Result<()> {
        match (self.next_state, self.activation_admission_epoch) {
            (ExecutionAuditState::Starting, Some(_)) => Ok(()),
            (ExecutionAuditState::Starting, None) => bail!("STARTING requires admission epoch"),
            (_, None) => Ok(()),
            (_, Some(_)) => bail!("admission epoch is only valid for STARTING"),
        }
    }
}

#[derive(Debug, Clone)]
pub enum AdvanceExecutionOutcome {
    Advanced(ExecutionIntentRecord),
    AlreadyApplied(ExecutionIntentRecord),
    Conflict,
    IllegalTransition,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EffectAdmissionSnapshot {
    pub health: AuditBreakerHealth,
    pub epoch: u64,
    pub unresolved_incidents: u64,
    pub reason_code: Option<String>,
    pub updated_at: OffsetDateTime,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EffectAdmissionOutcome {
    Admitted { epoch: u64 },
    Unknown(EffectAdmissionSnapshot),
    Open(EffectAdmissionSnapshot),
    EpochChanged(EffectAdmissionSnapshot),
}

#[derive(Debug, Clone)]
pub struct OpenAuditBreakerCommand {
    pub execution_id: Option<ExecutionIdentity>,
    pub attempted_terminal_state: Option<ExecutionAuditState>,
    pub reason_code: String,
    pub expected_epoch: u64,
    pub now: OffsetDateTime,
}

impl OpenAuditBreakerCommand {
    pub fn validate(&self) -> Result<()> {
        if self.reason_code.is_empty()
            || self.reason_code.len() > 128
            || self.reason_code.trim() != self.reason_code
            || self.reason_code.chars().any(char::is_control)
        {
            bail!("audit breaker reason code must be trimmed, control-free, and 1..=128 bytes");
        }
        match (&self.execution_id, self.attempted_terminal_state) {
            (None, None) => Ok(()),
            (Some(_), Some(state)) if state.is_terminal() => Ok(()),
            _ => bail!("terminal audit failure requires execution identity and terminal state"),
        }
    }
}

#[derive(Debug, Clone)]
pub struct RepairAuditBreakerCommand {
    pub expected_epoch: u64,
    pub actor: String,
    pub note: String,
    pub now: OffsetDateTime,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BreakerMutationOutcome {
    Updated(EffectAdmissionSnapshot),
    AlreadyApplied(EffectAdmissionSnapshot),
    Conflict(EffectAdmissionSnapshot),
    UnresolvedIncidents(EffectAdmissionSnapshot),
}

#[async_trait]
pub trait ApprovalAuthorityStorePort: Send + Sync {
    async fn create_scoped_request(
        &self,
        request: ScopedApprovalRequestRecord,
    ) -> Result<CreateScopedApprovalOutcome>;
    async fn get_scoped_request(
        &self,
        request_id: &ScopedApprovalRequestId,
    ) -> Result<Option<ScopedApprovalRequestRecord>>;
    async fn get_latest_scoped_request_for_task(
        &self,
        _task_id: &TaskId,
    ) -> Result<Option<ScopedApprovalRequestRecord>> {
        Ok(None)
    }
    async fn decide_scoped_request(
        &self,
        command: DecideScopedApprovalCommand,
    ) -> Result<DecideScopedApprovalOutcome>;
    async fn transition_scoped_request(
        &self,
        command: TransitionScopedRequestCommand,
    ) -> Result<TransitionScopedRequestOutcome>;
    async fn find_reusable_grant(&self, query: ReusableGrantQuery) -> Result<ReusableGrantOutcome>;
    async fn revoke_grant(&self, command: RevokeGrantCommand) -> Result<GrantRevocationOutcome>;
    async fn begin_execution_intent(
        &self,
        command: BeginExecutionIntentCommand,
    ) -> Result<BeginExecutionIntentOutcome>;
    async fn get_execution_intent(
        &self,
        execution_id: &ExecutionIdentity,
    ) -> Result<Option<ExecutionIntentRecord>>;
    async fn advance_execution(
        &self,
        command: AdvanceExecutionCommand,
    ) -> Result<AdvanceExecutionOutcome>;
    async fn list_recovery_candidates(&self, limit: usize) -> Result<Vec<ExecutionIntentRecord>>;
    async fn load_effect_admission(&self) -> Result<EffectAdmissionSnapshot>;
    async fn verify_startup_audit_health(
        &self,
        expected_epoch: u64,
        now: OffsetDateTime,
    ) -> Result<BreakerMutationOutcome>;
    async fn check_effect_admission(
        &self,
        expected_epoch: u64,
        now: OffsetDateTime,
    ) -> Result<EffectAdmissionOutcome>;
    async fn open_audit_breaker(
        &self,
        command: OpenAuditBreakerCommand,
    ) -> Result<BreakerMutationOutcome>;
    async fn repair_audit_breaker(
        &self,
        command: RepairAuditBreakerCommand,
    ) -> Result<BreakerMutationOutcome>;
}
