#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApprovalResponseResult {
    pub approval_request_id: String,
    pub approval_state: String,
    pub task_id: String,
    pub task_lifecycle_state: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RespondApprovalOptions {
    pub remember_for_profile: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ExpirePendingApprovalsInput {
    pub now: OffsetDateTime,
    pub limit: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ApprovalExpirySweepResult {
    pub expired_count: usize,
    pub completed_count: usize,
    pub failed_count: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SchedulerTickResult {
    pub executed_job_count: usize,
    pub failed_job_count: usize,
    pub claimed_job_count: usize,
    pub retry_scheduled_count: usize,
    pub dead_lettered_count: usize,
    pub recovery_required_count: usize,
    pub stale_fence_count: usize,
}
use time::OffsetDateTime;
