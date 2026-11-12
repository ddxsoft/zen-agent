use std::fmt;

use tokio_util::sync::CancellationToken;
use zen_agent_domain::{
    ApprovalTtlPolicy, BrokeredOutputCandidateEvidence, ExecutionIntentRecord, LeaseNonce,
    LeaseOwnerToken, ProcessSessionHandle, SandboxErrorCode, SandboxExecRequest, SandboxExecResult,
    SandboxExecutionPlan, SandboxLease, SecurityDigest, WorkspaceOutputApplyResult,
};
use zen_agent_ports::ExecutionAuthority;

pub const REASON_ADMISSION_DENIED: &str = "approval.execution_admission_denied";
pub const REASON_AUDIT_UNAVAILABLE: &str = "approval.execution_audit_unavailable";
pub const REASON_RECOVERY_REQUIRED: &str = "approval.execution_recovery_required";
pub const REASON_RECOVERY_FAILED: &str = "approval.execution_recovery_failed";
pub const REASON_RECOVERED_ABORTED: &str = "approval.execution_recovered_aborted";
pub const REASON_STATE_CONFLICT: &str = "approval.execution_state_conflict";
pub const REASON_CANCELLED: &str = "execution.cancelled";
pub const REASON_CLEANUP_FAILED: &str = "approval.execution_cleanup_failed";
pub const REASON_NONZERO_EXIT: &str = "execution.nonzero_exit";
pub const REASON_RUNTIME_FAILED: &str = "execution.runtime_failed";
pub const REASON_START_AMBIGUOUS: &str = "execution.start_ambiguous";
pub const REASON_TERMINAL_AUDIT_FAILED: &str = "approval.execution_terminal_audit_failed";
pub const REASON_OUTPUT_APPLY_CONFLICT: &str = "output.apply_conflict";

pub struct CoordinateExecutionRequest {
    pub trusted_actor: Option<zen_agent_domain::ActorContext>,
    pub authority: ExecutionAuthority,
    pub plan: SandboxExecutionPlan,
    pub exec: SandboxExecRequest,
    pub expected_grant_scope_digest: Option<SecurityDigest>,
    pub reusable_coverage: Option<zen_agent_domain::GrantCoverageRequest>,
    pub lease_nonce: LeaseNonce,
    pub owner_token: LeaseOwnerToken,
    pub expected_breaker_epoch: u64,
    pub ttl_policy: ApprovalTtlPolicy,
    pub cancellation: CancellationToken,
}

impl fmt::Debug for CoordinateExecutionRequest {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("CoordinateExecutionRequest")
            .field("execution_id", self.plan.execution_id())
            .field("execution_plan_digest", self.plan.execution_plan_digest())
            .field("expected_breaker_epoch", &self.expected_breaker_epoch)
            .field("owner_token", &"[REDACTED]")
            .field("cancellation_requested", &self.cancellation.is_cancelled())
            .finish()
    }
}

pub struct CoordinatedOneShotResult {
    pub execution: ExecutionIntentRecord,
    pub output: SandboxExecResult,
    pub output_candidate: Option<BrokeredOutputCandidateEvidence>,
}

#[derive(Debug, Clone)]
pub struct CoordinatedOutputApplyResult {
    pub execution: ExecutionIntentRecord,
    pub output: WorkspaceOutputApplyResult,
}

impl fmt::Debug for CoordinatedOneShotResult {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("CoordinatedOneShotResult")
            .field("execution", &self.execution)
            .field("exit_code", &self.output.exit_code())
            .field(
                "output_bytes",
                &(self.output.stdout().len() + self.output.stderr().len()),
            )
            .field(
                "output_candidate",
                &self.output_candidate.as_ref().map(|candidate| {
                    (candidate.source_execution_id(), candidate.evidence_digest())
                }),
            )
            .finish()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CoordinatorErrorCode {
    AdmissionDenied,
    AuthorityUnavailable,
    AlreadyRecorded,
    StateConflict,
    Runtime(SandboxErrorCode),
    AuditUnavailable,
    RecoveryRequired,
}

#[derive(Clone, PartialEq, Eq)]
pub struct CoordinatorError {
    code: CoordinatorErrorCode,
    reason_code: &'static str,
}

impl CoordinatorError {
    pub(crate) const fn new(code: CoordinatorErrorCode, reason_code: &'static str) -> Self {
        Self { code, reason_code }
    }

    pub const fn code(&self) -> CoordinatorErrorCode {
        self.code
    }

    pub const fn reason_code(&self) -> &'static str {
        self.reason_code
    }
}

impl fmt::Debug for CoordinatorError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("CoordinatorError")
            .field("code", &self.code)
            .field("reason_code", &self.reason_code)
            .finish()
    }
}

impl fmt::Display for CoordinatorError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}", self.reason_code)
    }
}

impl std::error::Error for CoordinatorError {}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct StartupRecoverySummary {
    pub scanned: u64,
    pub recovered: u64,
    pub retained: u64,
    pub disposed_unclaimed: u64,
    pub breaker_open: bool,
    pub more_work: bool,
    pub startup_complete: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StartupRecoveryFailure {
    summary: StartupRecoverySummary,
    error: CoordinatorError,
}

impl StartupRecoveryFailure {
    pub(crate) const fn new(summary: StartupRecoverySummary, error: CoordinatorError) -> Self {
        Self { summary, error }
    }

    pub const fn summary(&self) -> &StartupRecoverySummary {
        &self.summary
    }

    pub const fn error(&self) -> &CoordinatorError {
        &self.error
    }
}

impl fmt::Display for StartupRecoveryFailure {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.error.fmt(formatter)
    }
}

impl std::error::Error for StartupRecoveryFailure {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(&self.error)
    }
}

// Session ownership remains crate-internal until the M5 registry wires production callers.
#[allow(dead_code)]
pub struct CoordinatedProcessSession {
    pub(crate) execution: ExecutionIntentRecord,
    pub(crate) lease: SandboxLease,
    pub(crate) handle: ProcessSessionHandle,
    pub(crate) admission_epoch: u64,
}

impl CoordinatedProcessSession {
    pub fn execution_id(&self) -> &zen_agent_domain::ExecutionIdentity {
        &self.execution.execution_id
    }

    pub const fn execution_state(&self) -> zen_agent_domain::ExecutionAuditState {
        self.execution.state
    }

    pub fn expires_at(&self) -> time::OffsetDateTime {
        self.handle.expires_at()
    }

    pub fn backend_identity(&self) -> &str {
        self.handle.backend_identity()
    }
}

impl fmt::Debug for CoordinatedProcessSession {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("CoordinatedProcessSession")
            .field("execution_id", &self.execution.execution_id)
            .field("state", &self.execution.state)
            .field("expires_at", &self.handle.expires_at())
            .field("backend_identity", &self.handle.backend_identity())
            .finish()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProcessSessionDisposition {
    Succeeded,
    Failed,
    Aborted,
}
