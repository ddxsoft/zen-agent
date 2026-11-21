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
        RuntimeArchitecture::create_stewardship_goal(self, request).await
    }

    async fn list_stewardship_goals(
        &self,
        state: Option<String>,
        limit: usize,
    ) -> anyhow::Result<Vec<StewardshipGoalSnapshot>> {
        RuntimeArchitecture::list_stewardship_goals(self, state, limit).await
    }

    async fn get_stewardship_goal(
        &self,
        goal_id: &str,
    ) -> anyhow::Result<Option<StewardshipGoalSnapshot>> {
        RuntimeArchitecture::get_stewardship_goal(self, goal_id).await
    }

    async fn close_stewardship_goal(
        &self,
        goal_id: &str,
        close_reason: String,
    ) -> anyhow::Result<Option<StewardshipGoalSnapshot>> {
        RuntimeArchitecture::close_stewardship_goal(self, goal_id, close_reason).await
    }

    async fn create_follow_up(
        &self,
        request: crate::stewardship::api::CreateFollowUpRequest,
    ) -> anyhow::Result<FollowUpTaskSnapshot> {
        RuntimeArchitecture::create_follow_up(self, request).await
    }

    async fn create_schedule_intent(
        &self,
        request: crate::stewardship::api::CreateScheduleIntentRequest,
    ) -> anyhow::Result<ScheduleIntentSnapshot> {
        RuntimeArchitecture::create_schedule_intent(self, request).await
    }

    async fn list_schedule_intents(
        &self,
        workspace_id: &str,
        state: Option<String>,
        limit: usize,
    ) -> anyhow::Result<Vec<ScheduleIntentSnapshot>> {
        RuntimeArchitecture::list_schedule_intents(self, workspace_id, state, limit).await
    }

    async fn get_schedule_intent(
        &self,
        schedule_intent_id: &str,
    ) -> anyhow::Result<Option<ScheduleIntentSnapshot>> {
        RuntimeArchitecture::get_schedule_intent(self, schedule_intent_id).await
    }

    async fn preview_schedule(
        &self,
        request: crate::stewardship::api::PreviewScheduleRequest,
    ) -> anyhow::Result<Option<ScheduleRunPreviewSnapshot>> {
        RuntimeArchitecture::preview_schedule(self, request).await
    }

    async fn list_upcoming_schedules(
        &self,
        request: crate::stewardship::api::ListUpcomingSchedulesRequest,
    ) -> anyhow::Result<Vec<ScheduleRunPreviewSnapshot>> {
        RuntimeArchitecture::list_upcoming_schedules(self, request).await
    }

    async fn cancel_schedule_intent(
        &self,
        schedule_intent_id: &str,
        reason: String,
    ) -> anyhow::Result<Option<ScheduleIntentSnapshot>> {
        RuntimeArchitecture::cancel_schedule_intent(self, schedule_intent_id, reason).await
    }

    async fn approve_schedule_intent(
        &self,
        schedule_intent_id: &str,
        review_note: String,
    ) -> anyhow::Result<Option<ScheduleIntentSnapshot>> {
        RuntimeArchitecture::approve_schedule_intent(self, schedule_intent_id, review_note).await
    }

    async fn reject_schedule_intent(
        &self,
        request: crate::stewardship::api::RejectScheduleIntentRequest,
    ) -> anyhow::Result<Option<ScheduleIntentSnapshot>> {
        RuntimeArchitecture::reject_schedule_intent(self, request).await
    }

    async fn activate_schedule_intent(
        &self,
        request: crate::stewardship::api::ActivateScheduleIntentRequest,
    ) -> anyhow::Result<crate::stewardship::api::ActivateScheduleIntentResult> {
        RuntimeArchitecture::activate_schedule_intent(self, request).await
    }

    async fn list_follow_ups_for_goal(
        &self,
        goal_id: &str,
        limit: usize,
    ) -> anyhow::Result<Vec<FollowUpTaskSnapshot>> {
        RuntimeArchitecture::list_follow_ups_for_goal(self, goal_id, limit).await
    }

    async fn get_follow_up(
        &self,
        follow_up_task_id: &str,
    ) -> anyhow::Result<Option<FollowUpTaskSnapshot>> {
        RuntimeArchitecture::get_follow_up(self, follow_up_task_id).await
    }

    async fn cancel_follow_up(
        &self,
        follow_up_task_id: &str,
        reason: String,
    ) -> anyhow::Result<Option<FollowUpTaskSnapshot>> {
        RuntimeArchitecture::cancel_follow_up(self, follow_up_task_id, reason)
            .await
            .map(Some)
    }

    async fn explain_follow_up(&self, follow_up_task_id: &str) -> anyhow::Result<String> {
        RuntimeArchitecture::explain_follow_up(self, follow_up_task_id).await
    }

    async fn create_watch_trigger(
        &self,
        request: crate::stewardship::api::CreateWatchTriggerRequest,
    ) -> anyhow::Result<WatchTriggerSnapshot> {
        RuntimeArchitecture::create_watch_trigger(self, request).await
    }

    async fn list_watch_triggers_for_goal(
        &self,
        goal_id: &str,
        limit: usize,
    ) -> anyhow::Result<Vec<WatchTriggerSnapshot>> {
        RuntimeArchitecture::list_watch_triggers_for_goal(self, goal_id, limit).await
    }

    async fn get_watch_trigger(
        &self,
        watch_trigger_id: &str,
    ) -> anyhow::Result<Option<WatchTriggerSnapshot>> {
        RuntimeArchitecture::get_watch_trigger(self, watch_trigger_id).await
    }

    async fn pause_recurring_trigger(
        &self,
        request: crate::stewardship::api::PauseRecurringTriggerRequest,
    ) -> anyhow::Result<Option<WatchTriggerSnapshot>> {
        RuntimeArchitecture::pause_recurring_trigger(self, request).await
    }

    async fn resume_recurring_trigger(
        &self,
        request: crate::stewardship::api::ResumeRecurringTriggerRequest,
    ) -> anyhow::Result<Option<WatchTriggerSnapshot>> {
        RuntimeArchitecture::resume_recurring_trigger(self, request).await
    }

    async fn cancel_recurring_trigger(
        &self,
        request: crate::stewardship::api::CancelRecurringTriggerRequest,
    ) -> anyhow::Result<Option<WatchTriggerSnapshot>> {
        RuntimeArchitecture::cancel_recurring_trigger(self, request).await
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
        RuntimeArchitecture::list_scheduled_automation_runs_for_goal(
            self,
            goal_id.to_owned(),
            limit,
        )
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
        RuntimeArchitecture::list_ready_follow_ups(self, limit).await
    }

    async fn link_task_to_goal_memory(
        &self,
        goal_id: &str,
        task_id: &str,
        source_description: String,
    ) -> anyhow::Result<GoalMemoryLinkSnapshot> {
        RuntimeArchitecture::link_task_to_goal_memory(self, goal_id, task_id, source_description)
            .await
    }

    async fn link_experience_to_goal_memory(
        &self,
        goal_id: &str,
        experience_id: &str,
        source_description: String,
    ) -> anyhow::Result<GoalMemoryLinkSnapshot> {
        RuntimeArchitecture::link_experience_to_goal_memory(
            self,
            goal_id,
            experience_id,
            source_description,
        )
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
        RuntimeArchitecture::link_profile_fact_to_goal_memory(
            self,
            goal_id,
            profile_fact_id,
            source_description,
        )
        .await
    }

    async fn link_skill_version_to_goal_memory(
        &self,
        goal_id: &str,
        skill_version_id: &str,
        source_description: String,
    ) -> anyhow::Result<GoalMemoryLinkSnapshot> {
        RuntimeArchitecture::link_skill_version_to_goal_memory(
            self,
            goal_id,
            skill_version_id,
            source_description,
        )
        .await
    }

    async fn list_goal_memory_links(
        &self,
        goal_id: &str,
        limit: usize,
    ) -> anyhow::Result<Vec<GoalMemoryLinkSnapshot>> {
        RuntimeArchitecture::list_goal_memory_links(self, goal_id, limit).await
    }
}
