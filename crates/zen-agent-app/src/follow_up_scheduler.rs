use time::OffsetDateTime;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CreateWatchTriggerRequest {
    pub goal_id: String,
    pub follow_up_task_id: String,
    pub kind: String,
    pub due_at: Option<OffsetDateTime>,
    pub channel_adapter_id: Option<String>,
    pub external_thread_id: Option<String>,
    pub task_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FollowUpSchedulerTickResult {
    pub fired_trigger_count: usize,
    pub ready_follow_up_count: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NonTimeTriggerFireResult {
    pub fired_trigger_count: usize,
    pub ready_follow_up_count: usize,
    pub conflict_trigger_count: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ManualFollowUpResumeRequest {
    pub follow_up_task_id: String,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DraftFollowUpResumeRequest {
    pub follow_up_task_id: String,
    pub operator_reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DraftFollowUpResumeSnapshot {
    pub follow_up_task_id: String,
    pub goal_id: String,
    pub source_session_id: String,
    pub draft_task_id: String,
    pub status: String,
    pub autonomy_decision_kind: String,
    pub blocked_reason: String,
    pub delegation_scope_id: String,
    pub channel_adapter_id: String,
    pub external_thread_id: String,
    pub source_channel_message_id: String,
    pub trigger_evidence: String,
}
