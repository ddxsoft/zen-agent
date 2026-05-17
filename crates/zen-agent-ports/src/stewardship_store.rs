use anyhow::Result;
use async_trait::async_trait;
use time::OffsetDateTime;
use zen_agent_domain::{
    FollowUpTask, FollowUpTaskId, GoalMemoryLink, ScheduleIntent, ScheduleIntentId,
    ScheduledAutomationRun, StewardshipGoal, StewardshipGoalId, TaskId, WatchTrigger,
    WatchTriggerId,
};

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
