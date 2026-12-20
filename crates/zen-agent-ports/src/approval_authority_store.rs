//! Single persistence facade for v0.20.0 approval authority and audit state.

use anyhow::{bail, Result};
use async_trait::async_trait;
use std::path::{Path, PathBuf};
use time::OffsetDateTime;
use zen_agent_domain::{
    ApprovalGrantId, ApprovalGrantRecord, ApprovalRequestLifecycle, ApprovalScope,
    ApprovalTtlPolicy, AuditBreakerHealth, BrokeredOutputCandidateEvidence, ExecutionAuditState,
    ExecutionIdentity, ExecutionIntentRecord, GrantCoverageRequest, LeaseNonce, LeaseOwnerToken,
    PolicyToolReplayInput, PreparedEvidenceRecord, ScopedApprovalRequestId,
    ScopedApprovalRequestRecord, SecurityDigest, SessionId, TaskId, ToolCallId,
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

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingBrokeredOutputBinding {
    request_id: ScopedApprovalRequestId,
    candidate: BrokeredOutputCandidateEvidence,
    workspace_id: String,
    workspace_root: PathBuf,
    session_id: SessionId,
    task_id: TaskId,
    process_tool_call_id: ToolCallId,
    provider_tool_call_id: Option<String>,
    completion_mode: String,
    expires_at: OffsetDateTime,
}

impl PendingBrokeredOutputBinding {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        request_id: ScopedApprovalRequestId,
        candidate: BrokeredOutputCandidateEvidence,
        workspace_id: String,
        workspace_root: PathBuf,
        session_id: SessionId,
        task_id: TaskId,
        process_tool_call_id: ToolCallId,
        provider_tool_call_id: Option<String>,
        completion_mode: String,
        expires_at: OffsetDateTime,
    ) -> Result<Self> {
        if workspace_id.is_empty()
            || workspace_id.len() > 256
            || workspace_id.trim() != workspace_id
            || workspace_id.chars().any(char::is_control)
            || workspace_root.to_str().is_none()
            || !(workspace_root.is_absolute()
                || workspace_root
                    .to_str()
                    .is_some_and(|path| path.starts_with('/')))
            || !matches!(completion_mode.as_str(), "tool_prompt" | "model_turn_loop")
            || provider_tool_call_id.as_ref().is_some_and(|id| {
                id.is_empty() || id.len() > 256 || id.chars().any(char::is_control)
            })
        {
            bail!("pending output binding has invalid workspace identity");
        }
        Ok(Self {
            request_id,
            candidate,
            workspace_id,
            workspace_root,
            session_id,
            task_id,
            process_tool_call_id,
            provider_tool_call_id,
            completion_mode,
            expires_at,
        })
    }

    pub fn validate_request(&self, request: &ScopedApprovalRequestRecord) -> Result<()> {
        if request.request_id != self.request_id
            || request.session_id != self.session_id
            || request.task_id != self.task_id
            || request.expires_at != self.expires_at
            || request.tool_name != "brokered.output.apply"
        {
            bail!("pending output binding does not match scoped request");
        }
        Ok(())
    }

    pub fn request_id(&self) -> &ScopedApprovalRequestId {
        &self.request_id
    }
    pub fn candidate(&self) -> &BrokeredOutputCandidateEvidence {
        &self.candidate
    }
    pub fn workspace_id(&self) -> &str {
        &self.workspace_id
    }
    pub fn workspace_root(&self) -> &Path {
        &self.workspace_root
    }
    pub fn session_id(&self) -> &SessionId {
        &self.session_id
    }
    pub fn task_id(&self) -> &TaskId {
        &self.task_id
    }
    pub fn process_tool_call_id(&self) -> &ToolCallId {
        &self.process_tool_call_id
    }
    pub fn provider_tool_call_id(&self) -> Option<&str> {
        self.provider_tool_call_id.as_deref()
    }
    pub fn completion_mode(&self) -> &str {
        &self.completion_mode
    }
    pub fn expires_at(&self) -> OffsetDateTime {
        self.expires_at
    }
}

/// Outcome of atomically consuming an approved policy tool request. Only
/// `Consumed` carries the persisted replay input and may be dispatched.
#[derive(Clone)]
pub enum ConsumePolicyToolOutcome {
    Consumed(zen_agent_domain::PolicyToolReplayInput),
    AlreadyConsumed,
    Expired,
    Rejected { reason_code: String },
}

/// Outcome of atomically consuming an approved, bindingless explicit
/// `approval:` prompt. There is no replay input: the prompt authorizes nothing
/// beyond completing its own task confirmation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConsumePromptOutcome {
    Consumed,
    AlreadyConsumed,
    Expired,
    Rejected { reason_code: String },
}

#[derive(Debug, Clone)]
pub struct DecideScopedApprovalCommand {
    pub trusted_actor: Option<zen_agent_domain::ActorContext>,
    pub request_id: ScopedApprovalRequestId,
    pub expected_updated_at: OffsetDateTime,
    pub decision: ApprovalDecision,
    pub selected_scope: ApprovalScope,
    pub actor: String,
    pub note: String,
    /// Present only for a `v0.28.0` `trusted_session` auto-approval; persisted
    /// with the decision so the trust binding is durable and typed.
    pub trust_binding: Option<zen_agent_domain::TrustedSessionApprovalBinding>,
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
    pub trusted_actor: Option<zen_agent_domain::ActorContext>,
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
    async fn authorize_approval_decision(
        &self,
        _request_id: &ScopedApprovalRequestId,
        _actor: Option<&zen_agent_domain::ActorContext>,
        _decision: ApprovalDecision,
    ) -> Result<()> {
        bail!("approval.route_authorization_unsupported")
    }

    async fn create_scoped_request(
        &self,
        request: ScopedApprovalRequestRecord,
    ) -> Result<CreateScopedApprovalOutcome>;
    async fn create_scoped_process_request(
        &self,
        _request: ScopedApprovalRequestRecord,
        _continuation: zen_agent_domain::PersistedScopedContinuation,
    ) -> Result<CreateScopedApprovalOutcome> {
        bail!("scoped process continuation requires the fenced approval authority store")
    }
    async fn get_scoped_process_continuation(
        &self,
        _request_id: &ScopedApprovalRequestId,
    ) -> Result<Option<zen_agent_domain::PersistedScopedContinuation>> {
        bail!("scoped process continuation requires the fenced approval authority store")
    }
    async fn retire_scoped_process_continuation(
        &self,
        _request_id: &ScopedApprovalRequestId,
    ) -> Result<bool> {
        bail!("scoped process continuation requires the fenced approval authority store")
    }
    async fn retire_scoped_process_continuations_for_turn(
        &self,
        _session_id: &SessionId,
        _turn_id: &str,
    ) -> Result<u64> {
        bail!("scoped process continuation requires the fenced approval authority store")
    }
    async fn create_scoped_output_request(
        &self,
        request: ScopedApprovalRequestRecord,
        binding: PendingBrokeredOutputBinding,
    ) -> Result<CreateScopedApprovalOutcome>;
    async fn get_pending_output_binding(
        &self,
        request_id: &ScopedApprovalRequestId,
    ) -> Result<Option<PendingBrokeredOutputBinding>>;
    async fn list_live_output_bindings(
        &self,
        limit: usize,
        now: OffsetDateTime,
    ) -> Result<Vec<PendingBrokeredOutputBinding>>;
    async fn list_expired_pending_output_requests(
        &self,
        limit: usize,
        now: OffsetDateTime,
    ) -> Result<Vec<ScopedApprovalRequestRecord>>;
    async fn retire_expired_output_binding(
        &self,
        request_id: &ScopedApprovalRequestId,
    ) -> Result<bool>;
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
    async fn get_latest_scoped_request_for_session(
        &self,
        _session_id: &SessionId,
    ) -> Result<Option<ScopedApprovalRequestRecord>> {
        Ok(None)
    }
    async fn create_policy_tool_request(
        &self,
        _request: ScopedApprovalRequestRecord,
        _binding: zen_agent_domain::PolicyToolReplayInput,
    ) -> Result<CreateScopedApprovalOutcome> {
        bail!("policy tool approval requires the fenced approval authority store")
    }
    /// Create a policy-tool approval whose candidate is a reusable
    /// workspace-write Session grant. The existing Once path remains unchanged.
    async fn create_policy_tool_workspace_session_request(
        &self,
        _request: ScopedApprovalRequestRecord,
        _binding: PolicyToolReplayInput,
    ) -> Result<CreateScopedApprovalOutcome> {
        bail!("workspace session policy tool approval requires the fenced approval authority store")
    }

    async fn get_policy_tool_binding(
        &self,
        _request_id: &ScopedApprovalRequestId,
    ) -> Result<Option<zen_agent_domain::PolicyToolReplayInput>> {
        bail!("policy tool approval requires the fenced approval authority store")
    }
    async fn consume_policy_tool_request(
        &self,
        _command: zen_agent_domain::ConsumePolicyToolCommand,
    ) -> Result<ConsumePolicyToolOutcome> {
        Ok(ConsumePolicyToolOutcome::Rejected {
            reason_code: "approval.policy_tool.unsupported".to_owned(),
        })
    }
    /// Atomically approve and consume a pending workspace-session policy-tool
    /// request from an existing, still-covering reusable grant. Returns `None`
    /// when no active grant covers the request, so the caller can fall back to
    /// asking the operator.
    async fn authorize_policy_tool_workspace_session_from_grant(
        &self,
        _request_id: &ScopedApprovalRequestId,
        _now: OffsetDateTime,
    ) -> Result<Option<PolicyToolReplayInput>> {
        Ok(None)
    }

    /// Consume the first execution of an approved workspace-write Session
    /// request. The request itself is consumed once; later executions reuse its grant.
    async fn consume_policy_tool_workspace_session_request(
        &self,
        _command: zen_agent_domain::ConsumePolicyToolCommand,
    ) -> Result<ConsumePolicyToolOutcome> {
        Ok(ConsumePolicyToolOutcome::Rejected {
            reason_code: "approval.workspace_session.unsupported".to_owned(),
        })
    }

    /// Consume one sealed R2 call with trusted owner and Session-config coverage.
    async fn consume_session_program_request(
        &self,
        _command: zen_agent_domain::ConsumePolicyToolCommand,
        _coverage: GrantCoverageRequest,
    ) -> Result<ConsumePolicyToolOutcome> {
        Ok(ConsumePolicyToolOutcome::Rejected {
            reason_code: "approval.session_program.unsupported".into(),
        })
    }

    /// Consume an approved bindingless explicit `approval:` prompt exactly once.
    /// Shares the same atomic Once transaction as policy tool consumption but
    /// carries no replay input and refuses binding-backed requests.
    async fn consume_prompt_request(
        &self,
        _command: zen_agent_domain::ConsumePolicyToolCommand,
    ) -> Result<ConsumePromptOutcome> {
        Ok(ConsumePromptOutcome::Rejected {
            reason_code: "approval.prompt.unsupported".to_owned(),
        })
    }
    async fn list_consumed_policy_tool_requests_without_terminal_call(
        &self,
        _limit: usize,
    ) -> Result<Vec<ScopedApprovalRequestRecord>> {
        bail!("policy tool approval requires the fenced approval authority store")
    }
    async fn list_expired_scoped_requests(
        &self,
        _limit: usize,
        _now: OffsetDateTime,
    ) -> Result<Vec<ScopedApprovalRequestRecord>> {
        bail!("policy tool approval requires the fenced approval authority store")
    }
    /// Already-EXPIRED policy/prompt Once requests whose task is still
    /// `WaitingApproval`. Used to settle tasks when a prior sweep transitioned a
    /// request to EXPIRED but crashed before finalizing the task.
    async fn list_expired_once_requests_needing_finalization(
        &self,
        _limit: usize,
    ) -> Result<Vec<ScopedApprovalRequestRecord>> {
        Ok(Vec::new())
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
    async fn get_grant(&self, _grant_id: &ApprovalGrantId) -> Result<Option<ApprovalGrantRecord>> {
        Ok(None)
    }
    async fn list_active_grants(
        &self,
        _limit: usize,
        _now: OffsetDateTime,
    ) -> Result<Vec<ApprovalGrantRecord>> {
        Ok(Vec::new())
    }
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
