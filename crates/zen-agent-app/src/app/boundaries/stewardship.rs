use async_trait::async_trait;

use crate::stewardship::{
    service::StewardshipRuntimeBoundary,
    snapshot::{
        FollowUpTaskSnapshot, GoalMemoryLinkSnapshot, ScheduleIntentSnapshot,
        ScheduleRunPreviewSnapshot, StewardshipGoalSnapshot, WatchTriggerSnapshot,
    },
};

use super::RuntimeArchitecture;

#[async_trait]
impl StewardshipRuntimeBoundary for RuntimeArchitecture {
    async fn create_stewardship_goal(
        &self,
        request: crate::stewardship::api::CreateStewardshipGoalRequest,
    ) -> anyhow::Result<StewardshipGoalSnapshot> {
        self.stewardship_service()
            .create_stewardship_goal(request)
            .await
    }

    async fn list_stewardship_goals(
        &self,
        state: Option<String>,
        limit: usize,
    ) -> anyhow::Result<Vec<StewardshipGoalSnapshot>> {
        self.stewardship_service()
            .list_stewardship_goals(state, limit)
            .await
    }

    async fn get_stewardship_goal(
        &self,
        goal_id: &str,
    ) -> anyhow::Result<Option<StewardshipGoalSnapshot>> {
        self.stewardship_service()
            .get_stewardship_goal(goal_id)
            .await
    }

    async fn close_stewardship_goal(
        &self,
        goal_id: &str,
        close_reason: String,
    ) -> anyhow::Result<Option<StewardshipGoalSnapshot>> {
        self.stewardship_service()
            .close_stewardship_goal(goal_id, close_reason)
            .await
    }

    async fn create_follow_up(
        &self,
        request: crate::stewardship::api::CreateFollowUpRequest,
    ) -> anyhow::Result<FollowUpTaskSnapshot> {
        self.stewardship_service().create_follow_up(request).await
    }

    async fn create_schedule_intent(
        &self,
        request: crate::stewardship::api::CreateScheduleIntentRequest,
    ) -> anyhow::Result<ScheduleIntentSnapshot> {
        self.stewardship_service()
            .create_schedule_intent(request)
            .await
    }

    async fn list_schedule_intents(
        &self,
        workspace_id: &str,
        state: Option<String>,
        limit: usize,
    ) -> anyhow::Result<Vec<ScheduleIntentSnapshot>> {
        self.stewardship_service()
            .list_schedule_intents(workspace_id, state, limit)
            .await
    }

    async fn get_schedule_intent(
        &self,
        schedule_intent_id: &str,
    ) -> anyhow::Result<Option<ScheduleIntentSnapshot>> {
        self.stewardship_service()
            .get_schedule_intent(schedule_intent_id)
            .await
    }

    async fn preview_schedule(
        &self,
        request: crate::stewardship::api::PreviewScheduleRequest,
    ) -> anyhow::Result<Option<ScheduleRunPreviewSnapshot>> {
        self.stewardship_service().preview_schedule(request).await
    }

    async fn list_upcoming_schedules(
        &self,
        request: crate::stewardship::api::ListUpcomingSchedulesRequest,
    ) -> anyhow::Result<Vec<ScheduleRunPreviewSnapshot>> {
        self.stewardship_service()
            .list_upcoming_schedules(request)
            .await
    }

    async fn cancel_schedule_intent(
        &self,
        schedule_intent_id: &str,
        reason: String,
    ) -> anyhow::Result<Option<ScheduleIntentSnapshot>> {
        self.stewardship_service()
            .cancel_schedule_intent(schedule_intent_id, reason)
            .await
    }

    async fn approve_schedule_intent(
        &self,
        schedule_intent_id: &str,
        review_note: String,
    ) -> anyhow::Result<Option<ScheduleIntentSnapshot>> {
        self.stewardship_service()
            .approve_schedule_intent(schedule_intent_id, review_note)
            .await
    }

    async fn reject_schedule_intent(
        &self,
        request: crate::stewardship::api::RejectScheduleIntentRequest,
    ) -> anyhow::Result<Option<ScheduleIntentSnapshot>> {
        self.stewardship_service()
            .reject_schedule_intent(request)
            .await
    }

    async fn activate_schedule_intent(
        &self,
        request: crate::stewardship::api::ActivateScheduleIntentRequest,
    ) -> anyhow::Result<crate::stewardship::api::ActivateScheduleIntentResult> {
        self.stewardship_service()
            .activate_schedule_intent(request)
            .await
    }

    async fn list_follow_ups_for_goal(
        &self,
        goal_id: &str,
        limit: usize,
    ) -> anyhow::Result<Vec<FollowUpTaskSnapshot>> {
        self.stewardship_service()
            .list_follow_ups_for_goal(goal_id, limit)
            .await
    }

    async fn get_follow_up(
        &self,
        follow_up_task_id: &str,
    ) -> anyhow::Result<Option<FollowUpTaskSnapshot>> {
        self.stewardship_service()
            .get_follow_up(follow_up_task_id)
            .await
    }

    async fn cancel_follow_up(
        &self,
        follow_up_task_id: &str,
        reason: String,
    ) -> anyhow::Result<Option<FollowUpTaskSnapshot>> {
        self.stewardship_service()
            .cancel_follow_up(follow_up_task_id, reason)
            .await
            .map(Some)
    }

    async fn explain_follow_up(&self, follow_up_task_id: &str) -> anyhow::Result<String> {
        self.stewardship_service()
            .explain_follow_up(follow_up_task_id)
            .await
    }

    async fn create_watch_trigger(
        &self,
        request: crate::stewardship::api::CreateWatchTriggerRequest,
    ) -> anyhow::Result<WatchTriggerSnapshot> {
        self.stewardship_service()
            .create_watch_trigger(request)
            .await
    }

    async fn list_watch_triggers_for_goal(
        &self,
        goal_id: &str,
        limit: usize,
    ) -> anyhow::Result<Vec<WatchTriggerSnapshot>> {
        self.stewardship_service()
            .list_watch_triggers_for_goal(goal_id, limit)
            .await
    }

    async fn get_watch_trigger(
        &self,
        watch_trigger_id: &str,
    ) -> anyhow::Result<Option<WatchTriggerSnapshot>> {
        self.stewardship_service()
            .get_watch_trigger(watch_trigger_id)
            .await
    }

    async fn pause_recurring_trigger(
        &self,
        request: crate::stewardship::api::PauseRecurringTriggerRequest,
    ) -> anyhow::Result<Option<WatchTriggerSnapshot>> {
        self.stewardship_service()
            .pause_recurring_trigger(request)
            .await
    }

    async fn resume_recurring_trigger(
        &self,
        request: crate::stewardship::api::ResumeRecurringTriggerRequest,
    ) -> anyhow::Result<Option<WatchTriggerSnapshot>> {
        self.stewardship_service()
            .resume_recurring_trigger(request)
            .await
    }

    async fn cancel_recurring_trigger(
        &self,
        request: crate::stewardship::api::CancelRecurringTriggerRequest,
    ) -> anyhow::Result<Option<WatchTriggerSnapshot>> {
        self.stewardship_service()
            .cancel_recurring_trigger(request)
            .await
    }

    async fn evaluate_follow_up_triggers(
        &self,
        now: time::OffsetDateTime,
        limit: usize,
    ) -> anyhow::Result<crate::stewardship::snapshot::FollowUpSchedulerTickResult> {
        RuntimeArchitecture::evaluate_follow_up_triggers(self, now, limit).await
    }

    async fn execute_scheduled_automation_runs(
        &self,
        handoff: &dyn crate::stewardship::workflow::schedules::ScheduledAutomationHandoff,
        request: crate::stewardship::api::ExecuteScheduledAutomationRunsRequest,
    ) -> anyhow::Result<crate::stewardship::snapshot::ScheduledAutomationTickResult> {
        RuntimeArchitecture::execute_scheduled_automation_runs(self, handoff, request).await
    }

    async fn list_scheduled_automation_runs_for_goal(
        &self,
        goal_id: &str,
        limit: usize,
    ) -> anyhow::Result<Vec<crate::stewardship::snapshot::ScheduledAutomationRunSnapshot>> {
        self.stewardship_service()
            .list_scheduled_automation_runs_for_goal(goal_id, limit)
            .await
    }

    async fn manual_resume_follow_up(
        &self,
        follow_up_task_id: &str,
        reason: String,
    ) -> anyhow::Result<FollowUpTaskSnapshot> {
        RuntimeArchitecture::manual_resume_follow_up(self, follow_up_task_id, reason).await
    }

    async fn draft_resume_follow_up(
        &self,
        handoff: &dyn crate::stewardship::workflow::schedules::DraftFollowUpResumeHandoff,
        request: crate::stewardship::api::DraftFollowUpResumeRequest,
    ) -> anyhow::Result<crate::stewardship::snapshot::DraftFollowUpResumeSnapshot> {
        RuntimeArchitecture::draft_resume_follow_up(self, handoff, request).await
    }

    async fn list_ready_follow_ups(
        &self,
        limit: usize,
    ) -> anyhow::Result<Vec<FollowUpTaskSnapshot>> {
        self.stewardship_service()
            .list_ready_follow_ups(limit)
            .await
    }

    async fn link_task_to_goal_memory(
        &self,
        goal_id: &str,
        task_id: &str,
        source_description: String,
    ) -> anyhow::Result<GoalMemoryLinkSnapshot> {
        self.stewardship_service()
            .link_task_to_goal_memory(goal_id, task_id, source_description)
            .await
    }

    async fn link_experience_to_goal_memory(
        &self,
        goal_id: &str,
        experience_id: &str,
        source_description: String,
    ) -> anyhow::Result<GoalMemoryLinkSnapshot> {
        self.stewardship_service()
            .link_experience_to_goal_memory(goal_id, experience_id, source_description)
            .await
    }

    async fn link_memory_evidence_chunk_to_goal_memory(
        &self,
        goal_id: &str,
        chunk_id: &str,
    ) -> anyhow::Result<GoalMemoryLinkSnapshot> {
        self.memory_service()
            .link_memory_evidence_chunk_to_goal_memory(goal_id, chunk_id)
            .await
    }

    async fn link_profile_fact_to_goal_memory(
        &self,
        goal_id: &str,
        profile_fact_id: &str,
        source_description: String,
    ) -> anyhow::Result<GoalMemoryLinkSnapshot> {
        self.stewardship_service()
            .link_profile_fact_to_goal_memory(goal_id, profile_fact_id, source_description)
            .await
    }

    async fn link_skill_version_to_goal_memory(
        &self,
        goal_id: &str,
        skill_version_id: &str,
        source_description: String,
    ) -> anyhow::Result<GoalMemoryLinkSnapshot> {
        self.stewardship_service()
            .link_skill_version_to_goal_memory(goal_id, skill_version_id, source_description)
            .await
    }

    async fn list_goal_memory_links(
        &self,
        goal_id: &str,
        limit: usize,
    ) -> anyhow::Result<Vec<GoalMemoryLinkSnapshot>> {
        self.stewardship_service()
            .list_goal_memory_links(goal_id, limit)
            .await
    }
}
