/// Decision view intentionally carries no owner Task/Session identifiers or output.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApprovalDecisionSummary {
    pub approval_request_id: String,
    pub approval_state: String,
    pub approver_route: String,
    pub target_project_id: String,
    pub safe_action: String,
    pub argument_shape_json: String,
    pub expires_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApprovalResponseResult {
    pub approval_request_id: String,
    pub approval_state: String,
    pub task_id: String,
    pub task_lifecycle_state: String,
    pub session_id: String,
    pub turn_id: String,
    pub tool_call_id: String,
    pub request_id: String,
    pub effective_scope: zen_agent_domain::ApprovalScope,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RespondApprovalOptions {
    pub expected_updated_at: Option<time::OffsetDateTime>,
    pub remember_for_profile: bool,
    pub requested_scope: Option<zen_agent_domain::ApprovalScope>,
    pub session_id: Option<String>,
    pub turn_id: Option<String>,
    pub tool_call_id: Option<String>,
    pub request_id: Option<String>,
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
