use time::OffsetDateTime;
use zen_agent_domain::{
    SchedulerExecutionState, SchedulerFailureClass, SchedulerOperationResultCode,
    SchedulerRecoveryReasonCode, SchedulerRetryDisposition, SchedulerWorkKind, SchedulerWorkRef,
};

use super::{SchedulerWorkerKind, SchedulerWorkerState};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SchedulerHealthState {
    Disabled,
    Healthy,
    Degraded,
    Stalled,
    RecoveryRequired,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SchedulerHealthReason {
    pub code: String,
    pub worker_kind: Option<SchedulerWorkerKind>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SchedulerLeaseState {
    None,
    Active,
    Expired,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SchedulerWorkerStatusSnapshot {
    pub kind: SchedulerWorkerKind,
    pub state: SchedulerWorkerState,
    pub last_tick_at: Option<OffsetDateTime>,
    pub last_success_at: Option<OffsetDateTime>,
    pub last_heartbeat_at: Option<OffsetDateTime>,
    pub last_error_code: Option<String>,
    pub last_duration_ms: Option<u64>,
    pub completed_tick_count: u64,
    pub failed_tick_count: u64,
    pub skipped_overlap_count: u64,
    pub throttle_multiplier: u8,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SchedulerQueueMetricsSnapshot {
    pub due_count: u64,
    pub running_count: u64,
    pub retry_scheduled_count: u64,
    pub recovery_required_count: u64,
    pub dead_lettered_count: u64,
    pub oldest_due_age_ms: Option<u64>,
    pub active_lease_count: u64,
    pub expired_lease_count: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SchedulerProcessMetricsSnapshot {
    pub continued_count: u64,
    pub claimed_count: u64,
    pub executed_count: u64,
    pub failed_count: u64,
    pub retry_scheduled_count: u64,
    pub dead_lettered_count: u64,
    pub recovery_required_count: u64,
    pub stale_fence_count: u64,
    pub claim_conflict_count: u64,
    pub deduplicated_count: u64,
    pub skipped_overlap_count: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SchedulerStatusSnapshot {
    pub observed_at: OffsetDateTime,
    pub health: SchedulerHealthState,
    pub health_reasons: Vec<SchedulerHealthReason>,
    pub enabled: bool,
    pub started_at: Option<OffsetDateTime>,
    pub workers: Vec<SchedulerWorkerStatusSnapshot>,
    pub queue: SchedulerQueueMetricsSnapshot,
    pub process: SchedulerProcessMetricsSnapshot,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SchedulerQueueFilter {
    pub kind: Option<SchedulerWorkKind>,
    pub execution_state: Option<SchedulerExecutionState>,
    pub limit: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SchedulerQueueItemSnapshot {
    pub work: SchedulerWorkRef,
    pub execution_state: SchedulerExecutionState,
    pub business_state_code: String,
    pub action_state_code: Option<String>,
    pub effective_due_at: Option<OffsetDateTime>,
    pub attempt_count: u32,
    pub max_attempts: u32,
    pub lease_state: SchedulerLeaseState,
    pub lease_expires_at: Option<OffsetDateTime>,
    pub last_heartbeat_at: Option<OffsetDateTime>,
    pub last_error_code: Option<String>,
    pub failure_class: Option<SchedulerFailureClass>,
    pub recovery_note_code: Option<String>,
    pub updated_at: OffsetDateTime,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SchedulerWorkDetailSnapshot {
    pub item: SchedulerQueueItemSnapshot,
    pub safe_summary: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SchedulerRetryRequest {
    pub work: SchedulerWorkRef,
    pub expected_state: SchedulerExecutionState,
    pub expected_updated_at: OffsetDateTime,
    pub operator_reason: String,
}

pub type SchedulerCancelRequest = SchedulerRetryRequest;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SchedulerRecoveryPreviewSnapshot {
    pub preview_token: String,
    pub work: SchedulerWorkRef,
    pub expected_state: SchedulerExecutionState,
    pub expected_updated_at: OffsetDateTime,
    pub recovery_reason: SchedulerRecoveryReasonCode,
    pub proposed_disposition: SchedulerRetryDisposition,
    pub expires_at: OffsetDateTime,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SchedulerOperationSnapshot {
    pub code: SchedulerOperationResultCode,
    pub work: Option<SchedulerWorkDetailSnapshot>,
}
