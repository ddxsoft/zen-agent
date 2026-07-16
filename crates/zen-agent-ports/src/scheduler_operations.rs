use anyhow::Result;
use async_trait::async_trait;
use time::OffsetDateTime;
use zen_agent_domain::{
    SchedulerExecutionState, SchedulerFailureClass, SchedulerOperationResultCode,
    SchedulerRecoveryReasonCode, SchedulerRetryDisposition, SchedulerWorkKind, SchedulerWorkRef,
};

pub const SCHEDULER_QUEUE_LIMIT_MAX: usize = 100;
pub const SCHEDULER_OPERATOR_REASON_MAX_CHARS: usize = 500;

pub fn validate_scheduler_queue_limit(limit: usize) -> Result<usize> {
    anyhow::ensure!(limit > 0, "scheduler queue limit must be positive");
    anyhow::ensure!(
        limit <= SCHEDULER_QUEUE_LIMIT_MAX,
        "scheduler queue limit exceeds {SCHEDULER_QUEUE_LIMIT_MAX}"
    );
    Ok(limit)
}

pub fn validate_scheduler_operator_reason(reason: &str) -> Result<String> {
    let reason = reason.trim();
    anyhow::ensure!(!reason.is_empty(), "scheduler operator reason is required");
    anyhow::ensure!(
        reason.chars().count() <= SCHEDULER_OPERATOR_REASON_MAX_CHARS,
        "scheduler operator reason exceeds {SCHEDULER_OPERATOR_REASON_MAX_CHARS} characters"
    );
    Ok(reason.to_owned())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SchedulerQueueQuery {
    pub kind: Option<SchedulerWorkKind>,
    pub execution_state: Option<SchedulerExecutionState>,
    pub now: OffsetDateTime,
    pub limit: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SchedulerQueueMetricsRecord {
    pub due_count: u64,
    pub running_count: u64,
    pub retry_scheduled_count: u64,
    pub recovery_required_count: u64,
    pub dead_lettered_count: u64,
    pub oldest_due_at: Option<OffsetDateTime>,
    pub active_lease_count: u64,
    pub expired_lease_count: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SchedulerOperationalRecord {
    pub work: SchedulerWorkRef,
    pub execution_state: SchedulerExecutionState,
    pub business_state_code: String,
    pub action_state_code: Option<String>,
    pub effective_due_at: Option<OffsetDateTime>,
    pub attempt_count: u32,
    pub max_attempts: u32,
    pub lease_expires_at: Option<OffsetDateTime>,
    pub last_heartbeat_at: Option<OffsetDateTime>,
    pub last_error_code: Option<String>,
    pub failure_class: Option<SchedulerFailureClass>,
    pub recovery_note_code: Option<String>,
    pub safe_summary: Option<String>,
    pub updated_at: OffsetDateTime,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SchedulerMutationRequest {
    pub work: SchedulerWorkRef,
    pub expected_state: SchedulerExecutionState,
    pub expected_updated_at: OffsetDateTime,
    pub operator_reason: String,
    pub now: OffsetDateTime,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SchedulerMutationResult {
    pub code: SchedulerOperationResultCode,
    pub observed: Option<SchedulerOperationalRecord>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SchedulerRecoveryPreviewRequest {
    pub kind: Option<SchedulerWorkKind>,
    pub now: OffsetDateTime,
    pub expires_at: OffsetDateTime,
    pub limit: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SchedulerRecoveryPreviewCandidate {
    pub preview_token: String,
    pub work: SchedulerWorkRef,
    pub expected_state: SchedulerExecutionState,
    pub expected_updated_at: OffsetDateTime,
    pub recovery_reason: SchedulerRecoveryReasonCode,
    pub proposed_disposition: SchedulerRetryDisposition,
    pub expires_at: OffsetDateTime,
}

#[async_trait]
pub trait SchedulerOperationsStorePort: Send + Sync {
    async fn scheduler_queue_metrics(
        &self,
        now: OffsetDateTime,
    ) -> Result<SchedulerQueueMetricsRecord>;
    async fn list_scheduler_queue(
        &self,
        query: SchedulerQueueQuery,
    ) -> Result<Vec<SchedulerOperationalRecord>>;
    async fn inspect_scheduler_work(
        &self,
        work: &SchedulerWorkRef,
    ) -> Result<Option<SchedulerOperationalRecord>>;
    async fn retry_scheduler_work(
        &self,
        request: SchedulerMutationRequest,
    ) -> Result<SchedulerMutationResult>;
    async fn cancel_scheduler_work(
        &self,
        request: SchedulerMutationRequest,
    ) -> Result<SchedulerMutationResult>;
    async fn preview_stale_scheduler_work(
        &self,
        request: SchedulerRecoveryPreviewRequest,
    ) -> Result<Vec<SchedulerRecoveryPreviewCandidate>>;
    async fn apply_stale_scheduler_recovery(
        &self,
        preview_token: &str,
        operator_reason: &str,
        now: OffsetDateTime,
    ) -> Result<SchedulerMutationResult>;
}
