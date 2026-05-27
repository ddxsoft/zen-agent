#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CreateStewardshipGoalRequest {
    pub title: String,
    pub success_criteria: String,
    pub stewardship_scope: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CreateFollowUpRequest {
    pub goal_id: String,
    pub session_id: String,
    pub action_summary: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AggregatedDiagnosticsRequest {
    pub session_id: Option<String>,
    pub goal_id: Option<String>,
    pub channel_adapter_id: Option<String>,
    pub limit: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CreateWatchTriggerRequest {
    pub goal_id: String,
    pub follow_up_task_id: String,
    pub kind: String,
    pub due_at: Option<time::OffsetDateTime>,
    pub channel_adapter_id: Option<String>,
    pub external_thread_id: Option<String>,
    pub task_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExecuteScheduledAutomationRunsRequest {
    pub workspace_id: String,
    pub now: time::OffsetDateTime,
    pub limit: usize,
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
pub struct CreateScheduleIntentRequest {
    pub workspace_id: String,
    pub goal_id: Option<String>,
    pub natural_language: String,
    pub target_channel_id: Option<String>,
    pub allowed_tools: Vec<String>,
    pub required_autonomy_level: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreviewScheduleRequest {
    pub schedule_intent_id: String,
    pub now: time::OffsetDateTime,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RejectScheduleIntentRequest {
    pub schedule_intent_id: String,
    pub review_note: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListUpcomingSchedulesRequest {
    pub workspace_id: String,
    pub now: time::OffsetDateTime,
    pub limit: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActivateScheduleIntentRequest {
    pub schedule_intent_id: String,
    pub operator_note: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActivateScheduleIntentResult {
    pub schedule_intent: crate::stewardship::snapshot::ScheduleIntentSnapshot,
    pub follow_up_task_id: String,
    pub watch_trigger_id: String,
    pub created: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PauseRecurringTriggerRequest {
    pub watch_trigger_id: String,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResumeRecurringTriggerRequest {
    pub watch_trigger_id: String,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CancelRecurringTriggerRequest {
    pub watch_trigger_id: String,
    pub reason: String,
}
