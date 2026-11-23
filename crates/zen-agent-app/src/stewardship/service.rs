use crate::app::services::stewardship::StewardshipService;
use anyhow::Result;
use async_trait::async_trait;

use crate::stewardship::{
    api::{
        ActivateScheduleIntentRequest, ActivateScheduleIntentResult, CancelRecurringTriggerRequest,
        CreateFollowUpRequest, CreateScheduleIntentRequest, CreateStewardshipGoalRequest,
        CreateWatchTriggerRequest, DraftFollowUpResumeRequest,
        ExecuteScheduledAutomationRunsRequest, ListUpcomingSchedulesRequest,
        PauseRecurringTriggerRequest, PreviewScheduleRequest, RejectScheduleIntentRequest,
        ResumeRecurringTriggerRequest,
    },
    snapshot::{
        DraftFollowUpResumeSnapshot, FollowUpSchedulerTickResult, FollowUpTaskSnapshot,
        GoalMemoryLinkSnapshot, ScheduleIntentSnapshot, ScheduleRunPreviewSnapshot,
        ScheduledAutomationRunSnapshot, ScheduledAutomationTickResult, StewardshipGoalSnapshot,
        WatchTriggerSnapshot,
    },
    workflow::schedules::{DraftFollowUpResumeHandoff, ScheduledAutomationHandoff},
};

#[async_trait]
pub(crate) trait StewardshipRuntimeBoundary: Send + Sync {
    async fn link_memory_evidence_chunk_to_goal_memory(
        &self,
        goal_id: &str,
        chunk_id: &str,
    ) -> Result<GoalMemoryLinkSnapshot>;
}

#[derive(Clone, Copy)]
pub struct StewardshipAppService<'a> {
    service: &'a StewardshipService,
    runtime: &'a dyn StewardshipRuntimeBoundary,
    scheduled_automation_handoff: &'a dyn ScheduledAutomationHandoff,
    draft_resume_handoff: &'a dyn DraftFollowUpResumeHandoff,
}

impl<'a> StewardshipAppService<'a> {
    pub(crate) fn new(
        service: &'a StewardshipService,
        runtime: &'a dyn StewardshipRuntimeBoundary,
        scheduled_automation_handoff: &'a dyn ScheduledAutomationHandoff,
        draft_resume_handoff: &'a dyn DraftFollowUpResumeHandoff,
    ) -> Self {
        Self {
            service,
            runtime,
            scheduled_automation_handoff,
            draft_resume_handoff,
        }
    }

    pub async fn create_stewardship_goal(
        &self,
        request: CreateStewardshipGoalRequest,
    ) -> Result<StewardshipGoalSnapshot> {
        self.service.create_stewardship_goal(request).await
    }

    pub async fn list_stewardship_goals(
        &self,
        state: Option<String>,
        limit: usize,
    ) -> Result<Vec<StewardshipGoalSnapshot>> {
        self.service.list_stewardship_goals(state, limit).await
    }

    pub async fn get_stewardship_goal(
        &self,
        goal_id: &str,
    ) -> Result<Option<StewardshipGoalSnapshot>> {
        self.service.get_stewardship_goal(goal_id).await
    }

    pub async fn close_stewardship_goal(
        &self,
        goal_id: &str,
        close_reason: String,
    ) -> Result<Option<StewardshipGoalSnapshot>> {
        self.service
            .close_stewardship_goal(goal_id, close_reason)
            .await
    }

    pub async fn create_follow_up(
        &self,
        request: CreateFollowUpRequest,
    ) -> Result<FollowUpTaskSnapshot> {
        self.service.create_follow_up(request).await
    }

    pub async fn create_schedule_intent(
        &self,
        request: CreateScheduleIntentRequest,
    ) -> Result<ScheduleIntentSnapshot> {
        self.service.create_schedule_intent(request).await
    }

    pub async fn list_schedule_intents(
        &self,
        workspace_id: &str,
        state: Option<String>,
        limit: usize,
    ) -> Result<Vec<ScheduleIntentSnapshot>> {
        self.service
            .list_schedule_intents(workspace_id, state, limit)
            .await
    }

    pub async fn get_schedule_intent(
        &self,
        schedule_intent_id: &str,
    ) -> Result<Option<ScheduleIntentSnapshot>> {
        self.service.get_schedule_intent(schedule_intent_id).await
    }

    pub async fn preview_schedule(
        &self,
        request: PreviewScheduleRequest,
    ) -> Result<Option<ScheduleRunPreviewSnapshot>> {
        self.service.preview_schedule(request).await
    }

    pub async fn list_upcoming_schedules(
        &self,
        request: ListUpcomingSchedulesRequest,
    ) -> Result<Vec<ScheduleRunPreviewSnapshot>> {
        self.service.list_upcoming_schedules(request).await
    }

    pub async fn cancel_schedule_intent(
        &self,
        schedule_intent_id: &str,
        reason: String,
    ) -> Result<Option<ScheduleIntentSnapshot>> {
        self.service
            .cancel_schedule_intent(schedule_intent_id, reason)
            .await
    }

    pub async fn approve_schedule_intent(
        &self,
        schedule_intent_id: &str,
        review_note: String,
    ) -> Result<Option<ScheduleIntentSnapshot>> {
        self.service
            .approve_schedule_intent(schedule_intent_id, review_note)
            .await
    }

    pub async fn reject_schedule_intent(
        &self,
        request: RejectScheduleIntentRequest,
    ) -> Result<Option<ScheduleIntentSnapshot>> {
        self.service.reject_schedule_intent(request).await
    }

    pub async fn activate_schedule_intent(
        &self,
        request: ActivateScheduleIntentRequest,
    ) -> Result<ActivateScheduleIntentResult> {
        self.service.activate_schedule_intent(request).await
    }

    pub async fn list_follow_ups_for_goal(
        &self,
        goal_id: &str,
        limit: usize,
    ) -> Result<Vec<FollowUpTaskSnapshot>> {
        self.service.list_follow_ups_for_goal(goal_id, limit).await
    }

    pub async fn get_follow_up(
        &self,
        follow_up_task_id: &str,
    ) -> Result<Option<FollowUpTaskSnapshot>> {
        self.service.get_follow_up(follow_up_task_id).await
    }

    pub async fn cancel_follow_up(
        &self,
        follow_up_task_id: &str,
        reason: String,
    ) -> Result<Option<FollowUpTaskSnapshot>> {
        self.service
            .cancel_follow_up(follow_up_task_id, reason)
            .await
            .map(Some)
    }

    pub async fn explain_follow_up(&self, follow_up_task_id: &str) -> Result<String> {
        self.service.explain_follow_up(follow_up_task_id).await
    }

    pub async fn create_watch_trigger(
        &self,
        request: CreateWatchTriggerRequest,
    ) -> Result<WatchTriggerSnapshot> {
        self.service.create_watch_trigger(request).await
    }

    pub async fn list_watch_triggers_for_goal(
        &self,
        goal_id: &str,
        limit: usize,
    ) -> Result<Vec<WatchTriggerSnapshot>> {
        self.service
            .list_watch_triggers_for_goal(goal_id, limit)
            .await
    }

    pub async fn get_watch_trigger(
        &self,
        watch_trigger_id: &str,
    ) -> Result<Option<WatchTriggerSnapshot>> {
        self.service.get_watch_trigger(watch_trigger_id).await
    }

    pub async fn pause_recurring_trigger(
        &self,
        request: PauseRecurringTriggerRequest,
    ) -> Result<Option<WatchTriggerSnapshot>> {
        self.service.pause_recurring_trigger(request).await
    }

    pub async fn resume_recurring_trigger(
        &self,
        request: ResumeRecurringTriggerRequest,
    ) -> Result<Option<WatchTriggerSnapshot>> {
        self.service.resume_recurring_trigger(request).await
    }

    pub async fn cancel_recurring_trigger(
        &self,
        request: CancelRecurringTriggerRequest,
    ) -> Result<Option<WatchTriggerSnapshot>> {
        self.service.cancel_recurring_trigger(request).await
    }

    pub async fn evaluate_follow_up_triggers(
        &self,
        now: time::OffsetDateTime,
        limit: usize,
    ) -> Result<FollowUpSchedulerTickResult> {
        self.service.evaluate_follow_up_triggers(now, limit).await
    }

    pub async fn execute_scheduled_automation_runs(
        &self,
        request: ExecuteScheduledAutomationRunsRequest,
    ) -> Result<ScheduledAutomationTickResult> {
        self.service
            .execute_scheduled_automation_runs(self.scheduled_automation_handoff, request)
            .await
    }

    pub async fn list_scheduled_automation_runs_for_goal(
        &self,
        goal_id: &str,
        limit: usize,
    ) -> Result<Vec<ScheduledAutomationRunSnapshot>> {
        self.service
            .list_scheduled_automation_runs_for_goal(goal_id, limit)
            .await
    }

    pub async fn manual_resume_follow_up(
        &self,
        follow_up_task_id: &str,
        reason: String,
    ) -> Result<FollowUpTaskSnapshot> {
        self.service
            .manual_resume_follow_up(follow_up_task_id, reason)
            .await
    }

    pub async fn draft_resume_follow_up(
        &self,
        request: DraftFollowUpResumeRequest,
    ) -> Result<DraftFollowUpResumeSnapshot> {
        self.service
            .draft_resume_follow_up(self.draft_resume_handoff, request)
            .await
    }

    pub async fn list_ready_follow_ups(&self, limit: usize) -> Result<Vec<FollowUpTaskSnapshot>> {
        self.service.list_ready_follow_ups(limit).await
    }

    pub async fn link_task_to_goal_memory(
        &self,
        goal_id: &str,
        task_id: &str,
        source_description: String,
    ) -> Result<GoalMemoryLinkSnapshot> {
        self.service
            .link_task_to_goal_memory(goal_id, task_id, source_description)
            .await
    }

    pub async fn link_experience_to_goal_memory(
        &self,
        goal_id: &str,
        experience_id: &str,
        source_description: String,
    ) -> Result<GoalMemoryLinkSnapshot> {
        self.service
            .link_experience_to_goal_memory(goal_id, experience_id, source_description)
            .await
    }

    pub async fn link_memory_evidence_chunk_to_goal_memory(
        &self,
        goal_id: &str,
        chunk_id: &str,
    ) -> Result<GoalMemoryLinkSnapshot> {
        self.runtime
            .link_memory_evidence_chunk_to_goal_memory(goal_id, chunk_id)
            .await
    }

    pub async fn link_profile_fact_to_goal_memory(
        &self,
        goal_id: &str,
        profile_fact_id: &str,
        source_description: String,
    ) -> Result<GoalMemoryLinkSnapshot> {
        self.service
            .link_profile_fact_to_goal_memory(goal_id, profile_fact_id, source_description)
            .await
    }

    pub async fn link_skill_version_to_goal_memory(
        &self,
        goal_id: &str,
        skill_version_id: &str,
        source_description: String,
    ) -> Result<GoalMemoryLinkSnapshot> {
        self.service
            .link_skill_version_to_goal_memory(goal_id, skill_version_id, source_description)
            .await
    }

    pub async fn list_goal_memory_links(
        &self,
        goal_id: &str,
        limit: usize,
    ) -> Result<Vec<GoalMemoryLinkSnapshot>> {
        self.service.list_goal_memory_links(goal_id, limit).await
    }
}
