use std::marker::PhantomData;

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
        ScheduledAutomationTickResult, StewardshipGoalSnapshot, WatchTriggerSnapshot,
    },
};

#[async_trait]
pub(crate) trait StewardshipRuntimeFacade: Send + Sync {
    async fn create_stewardship_goal(
        &self,
        request: CreateStewardshipGoalRequest,
    ) -> Result<StewardshipGoalSnapshot>;
    async fn list_stewardship_goals(
        &self,
        state: Option<String>,
        limit: usize,
    ) -> Result<Vec<StewardshipGoalSnapshot>>;
    async fn get_stewardship_goal(&self, goal_id: &str) -> Result<Option<StewardshipGoalSnapshot>>;
    async fn close_stewardship_goal(
        &self,
        goal_id: &str,
        close_reason: String,
    ) -> Result<Option<StewardshipGoalSnapshot>>;
    async fn create_follow_up(
        &self,
        request: CreateFollowUpRequest,
    ) -> Result<FollowUpTaskSnapshot>;
    async fn create_schedule_intent(
        &self,
        request: CreateScheduleIntentRequest,
    ) -> Result<ScheduleIntentSnapshot>;
    async fn list_schedule_intents(
        &self,
        workspace_id: &str,
        state: Option<String>,
        limit: usize,
    ) -> Result<Vec<ScheduleIntentSnapshot>>;
    async fn get_schedule_intent(
        &self,
        schedule_intent_id: &str,
    ) -> Result<Option<ScheduleIntentSnapshot>>;
    async fn preview_schedule(
        &self,
        request: PreviewScheduleRequest,
    ) -> Result<Option<ScheduleRunPreviewSnapshot>>;
    async fn list_upcoming_schedules(
        &self,
        request: ListUpcomingSchedulesRequest,
    ) -> Result<Vec<ScheduleRunPreviewSnapshot>>;
    async fn cancel_schedule_intent(
        &self,
        schedule_intent_id: &str,
        reason: String,
    ) -> Result<Option<ScheduleIntentSnapshot>>;
    async fn approve_schedule_intent(
        &self,
        schedule_intent_id: &str,
        review_note: String,
    ) -> Result<Option<ScheduleIntentSnapshot>>;
    async fn reject_schedule_intent(
        &self,
        request: RejectScheduleIntentRequest,
    ) -> Result<Option<ScheduleIntentSnapshot>>;
    async fn activate_schedule_intent(
        &self,
        request: ActivateScheduleIntentRequest,
    ) -> Result<ActivateScheduleIntentResult>;
    async fn list_follow_ups_for_goal(
        &self,
        goal_id: &str,
        limit: usize,
    ) -> Result<Vec<FollowUpTaskSnapshot>>;
    async fn get_follow_up(&self, follow_up_task_id: &str) -> Result<Option<FollowUpTaskSnapshot>>;
    async fn cancel_follow_up(
        &self,
        follow_up_task_id: &str,
        reason: String,
    ) -> Result<Option<FollowUpTaskSnapshot>>;
    async fn explain_follow_up(&self, follow_up_task_id: &str) -> Result<String>;
    async fn create_watch_trigger(
        &self,
        request: CreateWatchTriggerRequest,
    ) -> Result<WatchTriggerSnapshot>;
    async fn list_watch_triggers_for_goal(
        &self,
        goal_id: &str,
        limit: usize,
    ) -> Result<Vec<WatchTriggerSnapshot>>;
    async fn get_watch_trigger(
        &self,
        watch_trigger_id: &str,
    ) -> Result<Option<WatchTriggerSnapshot>>;
    async fn pause_recurring_trigger(
        &self,
        request: PauseRecurringTriggerRequest,
    ) -> Result<Option<WatchTriggerSnapshot>>;
    async fn resume_recurring_trigger(
        &self,
        request: ResumeRecurringTriggerRequest,
    ) -> Result<Option<WatchTriggerSnapshot>>;
    async fn cancel_recurring_trigger(
        &self,
        request: CancelRecurringTriggerRequest,
    ) -> Result<Option<WatchTriggerSnapshot>>;
    async fn evaluate_follow_up_triggers(
        &self,
        now: time::OffsetDateTime,
        limit: usize,
    ) -> Result<FollowUpSchedulerTickResult>;
    async fn execute_scheduled_automation_runs(
        &self,
        request: ExecuteScheduledAutomationRunsRequest,
    ) -> Result<ScheduledAutomationTickResult>;
    async fn manual_resume_follow_up(
        &self,
        follow_up_task_id: &str,
        reason: String,
    ) -> Result<FollowUpTaskSnapshot>;
    async fn draft_resume_follow_up(
        &self,
        request: DraftFollowUpResumeRequest,
    ) -> Result<DraftFollowUpResumeSnapshot>;
    async fn list_ready_follow_ups(&self, limit: usize) -> Result<Vec<FollowUpTaskSnapshot>>;
    async fn link_task_to_goal_memory(
        &self,
        goal_id: &str,
        task_id: &str,
        source_description: String,
    ) -> Result<GoalMemoryLinkSnapshot>;
    async fn link_experience_to_goal_memory(
        &self,
        goal_id: &str,
        experience_id: &str,
        source_description: String,
    ) -> Result<GoalMemoryLinkSnapshot>;
    async fn link_memory_evidence_chunk_to_goal_memory(
        &self,
        goal_id: &str,
        chunk_id: &str,
    ) -> Result<GoalMemoryLinkSnapshot>;
    async fn link_profile_fact_to_goal_memory(
        &self,
        goal_id: &str,
        profile_fact_id: &str,
        source_description: String,
    ) -> Result<GoalMemoryLinkSnapshot>;
    async fn link_skill_version_to_goal_memory(
        &self,
        goal_id: &str,
        skill_version_id: &str,
        source_description: String,
    ) -> Result<GoalMemoryLinkSnapshot>;
    async fn list_goal_memory_links(
        &self,
        goal_id: &str,
        limit: usize,
    ) -> Result<Vec<GoalMemoryLinkSnapshot>>;
}

#[derive(Clone, Copy)]
pub struct StewardshipAppService<
    'a,
    S,
    E,
    T,
    TE,
    TC,
    AR,
    BJ,
    N,
    P,
    R,
    X,
    M,
    Y,
    Z,
    Q,
    K,
    H,
    I,
    J,
    L,
    G,
    U,
> {
    facade: &'a dyn StewardshipRuntimeFacade,
    _marker: PhantomData<(
        S,
        E,
        T,
        TE,
        TC,
        AR,
        BJ,
        N,
        P,
        R,
        X,
        M,
        Y,
        Z,
        Q,
        K,
        H,
        I,
        J,
        L,
        G,
        U,
    )>,
}

impl<'a, S, E, T, TE, TC, AR, BJ, N, P, R, X, M, Y, Z, Q, K, H, I, J, L, G, U>
    StewardshipAppService<'a, S, E, T, TE, TC, AR, BJ, N, P, R, X, M, Y, Z, Q, K, H, I, J, L, G, U>
{
    pub(crate) fn new(facade: &'a dyn StewardshipRuntimeFacade) -> Self {
        Self {
            facade,
            _marker: PhantomData,
        }
    }

    pub async fn create_stewardship_goal(
        &self,
        request: CreateStewardshipGoalRequest,
    ) -> Result<StewardshipGoalSnapshot> {
        self.facade.create_stewardship_goal(request).await
    }

    pub async fn list_stewardship_goals(
        &self,
        state: Option<String>,
        limit: usize,
    ) -> Result<Vec<StewardshipGoalSnapshot>> {
        self.facade.list_stewardship_goals(state, limit).await
    }

    pub async fn get_stewardship_goal(
        &self,
        goal_id: &str,
    ) -> Result<Option<StewardshipGoalSnapshot>> {
        self.facade.get_stewardship_goal(goal_id).await
    }

    pub async fn close_stewardship_goal(
        &self,
        goal_id: &str,
        close_reason: String,
    ) -> Result<Option<StewardshipGoalSnapshot>> {
        self.facade
            .close_stewardship_goal(goal_id, close_reason)
            .await
    }

    pub async fn create_follow_up(
        &self,
        request: CreateFollowUpRequest,
    ) -> Result<FollowUpTaskSnapshot> {
        self.facade.create_follow_up(request).await
    }

    pub async fn create_schedule_intent(
        &self,
        request: CreateScheduleIntentRequest,
    ) -> Result<ScheduleIntentSnapshot> {
        self.facade.create_schedule_intent(request).await
    }

    pub async fn list_schedule_intents(
        &self,
        workspace_id: &str,
        state: Option<String>,
        limit: usize,
    ) -> Result<Vec<ScheduleIntentSnapshot>> {
        self.facade
            .list_schedule_intents(workspace_id, state, limit)
            .await
    }

    pub async fn get_schedule_intent(
        &self,
        schedule_intent_id: &str,
    ) -> Result<Option<ScheduleIntentSnapshot>> {
        self.facade.get_schedule_intent(schedule_intent_id).await
    }

    pub async fn preview_schedule(
        &self,
        request: PreviewScheduleRequest,
    ) -> Result<Option<ScheduleRunPreviewSnapshot>> {
        self.facade.preview_schedule(request).await
    }

    pub async fn list_upcoming_schedules(
        &self,
        request: ListUpcomingSchedulesRequest,
    ) -> Result<Vec<ScheduleRunPreviewSnapshot>> {
        self.facade.list_upcoming_schedules(request).await
    }

    pub async fn cancel_schedule_intent(
        &self,
        schedule_intent_id: &str,
        reason: String,
    ) -> Result<Option<ScheduleIntentSnapshot>> {
        self.facade
            .cancel_schedule_intent(schedule_intent_id, reason)
            .await
    }

    pub async fn approve_schedule_intent(
        &self,
        schedule_intent_id: &str,
        review_note: String,
    ) -> Result<Option<ScheduleIntentSnapshot>> {
        self.facade
            .approve_schedule_intent(schedule_intent_id, review_note)
            .await
    }

    pub async fn reject_schedule_intent(
        &self,
        request: RejectScheduleIntentRequest,
    ) -> Result<Option<ScheduleIntentSnapshot>> {
        self.facade.reject_schedule_intent(request).await
    }

    pub async fn activate_schedule_intent(
        &self,
        request: ActivateScheduleIntentRequest,
    ) -> Result<ActivateScheduleIntentResult> {
        self.facade.activate_schedule_intent(request).await
    }

    pub async fn list_follow_ups_for_goal(
        &self,
        goal_id: &str,
        limit: usize,
    ) -> Result<Vec<FollowUpTaskSnapshot>> {
        self.facade.list_follow_ups_for_goal(goal_id, limit).await
    }

    pub async fn get_follow_up(
        &self,
        follow_up_task_id: &str,
    ) -> Result<Option<FollowUpTaskSnapshot>> {
        self.facade.get_follow_up(follow_up_task_id).await
    }

    pub async fn cancel_follow_up(
        &self,
        follow_up_task_id: &str,
        reason: String,
    ) -> Result<Option<FollowUpTaskSnapshot>> {
        self.facade
            .cancel_follow_up(follow_up_task_id, reason)
            .await
    }

    pub async fn explain_follow_up(&self, follow_up_task_id: &str) -> Result<String> {
        self.facade.explain_follow_up(follow_up_task_id).await
    }

    pub async fn create_watch_trigger(
        &self,
        request: CreateWatchTriggerRequest,
    ) -> Result<WatchTriggerSnapshot> {
        self.facade.create_watch_trigger(request).await
    }

    pub async fn list_watch_triggers_for_goal(
        &self,
        goal_id: &str,
        limit: usize,
    ) -> Result<Vec<WatchTriggerSnapshot>> {
        self.facade
            .list_watch_triggers_for_goal(goal_id, limit)
            .await
    }

    pub async fn get_watch_trigger(
        &self,
        watch_trigger_id: &str,
    ) -> Result<Option<WatchTriggerSnapshot>> {
        self.facade.get_watch_trigger(watch_trigger_id).await
    }

    pub async fn pause_recurring_trigger(
        &self,
        request: PauseRecurringTriggerRequest,
    ) -> Result<Option<WatchTriggerSnapshot>> {
        self.facade.pause_recurring_trigger(request).await
    }

    pub async fn resume_recurring_trigger(
        &self,
        request: ResumeRecurringTriggerRequest,
    ) -> Result<Option<WatchTriggerSnapshot>> {
        self.facade.resume_recurring_trigger(request).await
    }

    pub async fn cancel_recurring_trigger(
        &self,
        request: CancelRecurringTriggerRequest,
    ) -> Result<Option<WatchTriggerSnapshot>> {
        self.facade.cancel_recurring_trigger(request).await
    }

    pub async fn evaluate_follow_up_triggers(
        &self,
        now: time::OffsetDateTime,
        limit: usize,
    ) -> Result<FollowUpSchedulerTickResult> {
        self.facade.evaluate_follow_up_triggers(now, limit).await
    }

    pub async fn execute_scheduled_automation_runs(
        &self,
        request: ExecuteScheduledAutomationRunsRequest,
    ) -> Result<ScheduledAutomationTickResult> {
        self.facade.execute_scheduled_automation_runs(request).await
    }

    pub async fn manual_resume_follow_up(
        &self,
        follow_up_task_id: &str,
        reason: String,
    ) -> Result<FollowUpTaskSnapshot> {
        self.facade
            .manual_resume_follow_up(follow_up_task_id, reason)
            .await
    }

    pub async fn draft_resume_follow_up(
        &self,
        request: DraftFollowUpResumeRequest,
    ) -> Result<DraftFollowUpResumeSnapshot> {
        self.facade.draft_resume_follow_up(request).await
    }

    pub async fn list_ready_follow_ups(&self, limit: usize) -> Result<Vec<FollowUpTaskSnapshot>> {
        self.facade.list_ready_follow_ups(limit).await
    }

    pub async fn link_task_to_goal_memory(
        &self,
        goal_id: &str,
        task_id: &str,
        source_description: String,
    ) -> Result<GoalMemoryLinkSnapshot> {
        self.facade
            .link_task_to_goal_memory(goal_id, task_id, source_description)
            .await
    }

    pub async fn link_experience_to_goal_memory(
        &self,
        goal_id: &str,
        experience_id: &str,
        source_description: String,
    ) -> Result<GoalMemoryLinkSnapshot> {
        self.facade
            .link_experience_to_goal_memory(goal_id, experience_id, source_description)
            .await
    }

    pub async fn link_memory_evidence_chunk_to_goal_memory(
        &self,
        goal_id: &str,
        chunk_id: &str,
    ) -> Result<GoalMemoryLinkSnapshot> {
        self.facade
            .link_memory_evidence_chunk_to_goal_memory(goal_id, chunk_id)
            .await
    }

    pub async fn link_profile_fact_to_goal_memory(
        &self,
        goal_id: &str,
        profile_fact_id: &str,
        source_description: String,
    ) -> Result<GoalMemoryLinkSnapshot> {
        self.facade
            .link_profile_fact_to_goal_memory(goal_id, profile_fact_id, source_description)
            .await
    }

    pub async fn link_skill_version_to_goal_memory(
        &self,
        goal_id: &str,
        skill_version_id: &str,
        source_description: String,
    ) -> Result<GoalMemoryLinkSnapshot> {
        self.facade
            .link_skill_version_to_goal_memory(goal_id, skill_version_id, source_description)
            .await
    }

    pub async fn list_goal_memory_links(
        &self,
        goal_id: &str,
        limit: usize,
    ) -> Result<Vec<GoalMemoryLinkSnapshot>> {
        self.facade.list_goal_memory_links(goal_id, limit).await
    }
}
