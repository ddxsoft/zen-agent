use anyhow::Result;
use async_trait::async_trait;
use time::{Duration, OffsetDateTime};
use zen_agent_domain::{
    FollowUpTask, FollowUpTaskId, GoalMemoryLink, ScheduleIntent, ScheduleIntentId,
    ScheduleRetryPolicy, ScheduledAutomationExecutionRecord, ScheduledAutomationRun,
    ScheduledAutomationRunId, SchedulerClaim, SchedulerFailureClass, SchedulerMutationOutcome,
    SchedulerRetryDisposition, StewardshipGoal, StewardshipGoalId, TaskId, WatchTrigger,
    WatchTriggerId,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecurringTriggerOccurrenceReservationRequest {
    pub watch_trigger_id: WatchTriggerId,
    pub expected_run_count: u32,
    pub occurrence_due_at: OffsetDateTime,
    pub next_due_at: OffsetDateTime,
    pub fired_at: OffsetDateTime,
    pub fire_reason: String,
    pub degraded_reason: String,
    pub reservation: ScheduledAutomationRun,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RecurringTriggerOccurrenceReservationOutcome {
    Reserved {
        trigger: WatchTrigger,
        run: ScheduledAutomationRun,
    },
    Existing {
        trigger: WatchTrigger,
        run: ScheduledAutomationRun,
    },
    StaleTrigger,
    NotFound,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScheduledAutomationClaimRequest {
    pub workspace_id: Option<String>,
    pub holder_id: String,
    /// Latest due time eligible in this tick.
    pub due_before: OffsetDateTime,
    /// Time of this claim, used for its lease and execution deadline.
    pub now: OffsetDateTime,
    pub limit: usize,
    pub max_attempts: u32,
    pub lease_ttl: Duration,
    pub execution_timeout: Duration,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClaimedScheduledAutomationRun {
    pub run: ScheduledAutomationRun,
    pub claim: SchedulerClaim,
    pub execution: ScheduledAutomationExecutionRecord,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScheduledAutomationLeaseRenewRequest {
    pub claim: SchedulerClaim,
    pub now: OffsetDateTime,
    pub renewed_until: OffsetDateTime,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScheduledAutomationCompletionRequest {
    pub claim: SchedulerClaim,
    pub completed_at: OffsetDateTime,
    pub outcome: ScheduledAutomationRun,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScheduledAutomationFailureRequest {
    pub claim: SchedulerClaim,
    pub failed_at: OffsetDateTime,
    pub retry_policy: ScheduleRetryPolicy,
    pub error_code: String,
    pub sanitized_error: String,
    pub failure_class: SchedulerFailureClass,
    pub retry_disposition: SchedulerRetryDisposition,
    pub next_attempt_at: Option<OffsetDateTime>,
    pub recovery_note: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScheduledAutomationRecoveryRequest {
    pub now: OffsetDateTime,
    pub limit: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ScheduledAutomationRecoverySummary {
    pub retry_scheduled_count: usize,
    pub reconciled_count: usize,
    pub recovery_required_count: usize,
    pub dead_lettered_count: usize,
}
#[async_trait]
pub trait StewardshipStorePort: Send + Sync {
    async fn upsert_goal(&self, goal: StewardshipGoal) -> Result<StewardshipGoal>;
    async fn get_goal(&self, goal_id: &StewardshipGoalId) -> Result<Option<StewardshipGoal>>;
    async fn list_goals(&self, state: Option<&str>, limit: usize) -> Result<Vec<StewardshipGoal>>;

    async fn upsert_follow_up(&self, follow_up: FollowUpTask) -> Result<FollowUpTask>;
    async fn get_follow_up(
        &self,
        follow_up_task_id: &FollowUpTaskId,
    ) -> Result<Option<FollowUpTask>>;
    async fn list_follow_ups_for_goal(
        &self,
        goal_id: &StewardshipGoalId,
        limit: usize,
    ) -> Result<Vec<FollowUpTask>>;
    async fn list_ready_follow_ups(&self, limit: usize) -> Result<Vec<FollowUpTask>>;

    async fn upsert_watch_trigger(&self, trigger: WatchTrigger) -> Result<WatchTrigger>;
    async fn get_watch_trigger(
        &self,
        watch_trigger_id: &WatchTriggerId,
    ) -> Result<Option<WatchTrigger>>;
    async fn list_active_watch_triggers_due_before(
        &self,
        now: OffsetDateTime,
        limit: usize,
    ) -> Result<Vec<WatchTrigger>>;
    async fn list_active_channel_message_watch_triggers(
        &self,
        channel_adapter_id: &str,
        external_thread_id: &str,
        limit: usize,
    ) -> Result<Vec<WatchTrigger>>;
    async fn list_active_task_outcome_watch_triggers(
        &self,
        task_id: &TaskId,
        limit: usize,
    ) -> Result<Vec<WatchTrigger>>;
    async fn list_watch_triggers_for_goal(
        &self,
        goal_id: &StewardshipGoalId,
        limit: usize,
    ) -> Result<Vec<WatchTrigger>>;

    async fn upsert_schedule_intent(&self, intent: ScheduleIntent) -> Result<ScheduleIntent>;
    async fn get_schedule_intent(
        &self,
        intent_id: &ScheduleIntentId,
    ) -> Result<Option<ScheduleIntent>>;
    async fn list_schedule_intents(
        &self,
        workspace_id: &str,
        state: Option<&str>,
        limit: usize,
    ) -> Result<Vec<ScheduleIntent>>;
    async fn list_schedule_intents_for_goal(
        &self,
        goal_id: &StewardshipGoalId,
        limit: usize,
    ) -> Result<Vec<ScheduleIntent>>;

    async fn reserve_recurring_trigger_occurrence(
        &self,
        request: RecurringTriggerOccurrenceReservationRequest,
    ) -> Result<RecurringTriggerOccurrenceReservationOutcome>;

    async fn claim_scheduled_automation_runs(
        &self,
        request: ScheduledAutomationClaimRequest,
    ) -> Result<Vec<ClaimedScheduledAutomationRun>>;

    async fn get_scheduled_automation_execution(
        &self,
        run_id: &ScheduledAutomationRunId,
    ) -> Result<Option<ScheduledAutomationExecutionRecord>>;

    async fn begin_scheduled_automation_action(
        &self,
        claim: SchedulerClaim,
        now: OffsetDateTime,
    ) -> Result<SchedulerMutationOutcome>;

    async fn renew_scheduled_automation_lease(
        &self,
        request: ScheduledAutomationLeaseRenewRequest,
    ) -> Result<SchedulerMutationOutcome>;

    async fn complete_scheduled_automation_run(
        &self,
        request: ScheduledAutomationCompletionRequest,
    ) -> Result<SchedulerMutationOutcome>;

    async fn fail_scheduled_automation_run(
        &self,
        request: ScheduledAutomationFailureRequest,
    ) -> Result<SchedulerMutationOutcome>;

    async fn recover_expired_scheduled_automation_runs(
        &self,
        request: ScheduledAutomationRecoveryRequest,
    ) -> Result<ScheduledAutomationRecoverySummary>;
    async fn upsert_scheduled_automation_run(
        &self,
        run: ScheduledAutomationRun,
    ) -> Result<ScheduledAutomationRun>;
    async fn get_scheduled_automation_run_by_dedupe_key(
        &self,
        dedupe_key: &str,
    ) -> Result<Option<ScheduledAutomationRun>>;
    async fn list_scheduled_automation_runs_for_goal(
        &self,
        goal_id: &StewardshipGoalId,
        limit: usize,
    ) -> Result<Vec<ScheduledAutomationRun>>;
    async fn list_scheduled_automation_candidates(
        &self,
        workspace_id: &str,
        limit: usize,
    ) -> Result<Vec<WatchTrigger>>;

    async fn record_goal_memory_link(&self, link: GoalMemoryLink) -> Result<GoalMemoryLink>;
    async fn list_goal_memory_links(
        &self,
        goal_id: &StewardshipGoalId,
        limit: usize,
    ) -> Result<Vec<GoalMemoryLink>>;
}
