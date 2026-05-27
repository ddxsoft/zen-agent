#![allow(unused_imports)]

use anyhow::Result;
use zen_agent_ports::{
    ApprovalRequestStorePort, AutonomyStorePort, BackgroundJobStorePort, BudgetLedgerPort,
    ChannelStorePort, ChatModelPort, ContextProjectionStorePort, ExperienceRecordStorePort,
    ExtensionCatalogPort, GatewayBindingStorePort, LearningIntentStorePort,
    MemoryEvidenceStorePort, MemoryStorePort, PolicyEvaluatorPort, ProfileFactStorePort,
    RuntimeEventStorePort, SandboxProfileCatalogPort, SessionStorePort, SkillCandidateStorePort,
    SkillRegistryStorePort, StewardshipStorePort, TaskEventStorePort, TaskStorePort,
    ToolCallStorePort, ToolExecutorPort, ToolRegistryPort,
};

use crate::{
    session_runtime::SessionRuntimeAppService,
    stewardship::api::{
        ActivateScheduleIntentRequest, ActivateScheduleIntentResult, CancelRecurringTriggerRequest,
        CreateFollowUpRequest, CreateScheduleIntentRequest, CreateStewardshipGoalRequest,
        CreateWatchTriggerRequest, DraftFollowUpResumeRequest,
        ExecuteScheduledAutomationRunsRequest, ListUpcomingSchedulesRequest,
        ManualFollowUpResumeRequest, PauseRecurringTriggerRequest, PreviewScheduleRequest,
        RejectScheduleIntentRequest, ResumeRecurringTriggerRequest,
    },
    stewardship::snapshot::{
        DraftFollowUpResumeSnapshot, FollowUpSchedulerTickResult, FollowUpTaskSnapshot,
        GoalMemoryLinkSnapshot, ScheduleIntentSnapshot, ScheduleRunPreviewSnapshot,
        ScheduledAutomationTickResult, StewardshipGoalSnapshot, WatchTriggerSnapshot,
    },
};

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
    runtime: &'a SessionRuntimeAppService<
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
    >,
}

impl<'a, S, E, T, TE, TC, AR, BJ, N, P, R, X, M, Y, Z, Q, K, H, I, J, L, G, U>
    StewardshipAppService<'a, S, E, T, TE, TC, AR, BJ, N, P, R, X, M, Y, Z, Q, K, H, I, J, L, G, U>
where
    S: SessionStorePort,
    E: RuntimeEventStorePort,
    T: TaskStorePort,
    TE: TaskEventStorePort,
    TC: ToolCallStorePort,
    AR: ApprovalRequestStorePort,
    BJ: BackgroundJobStorePort,
    N: MemoryStorePort + MemoryEvidenceStorePort,
    P: ContextProjectionStorePort,
    R: ToolRegistryPort,
    X: ToolExecutorPort,
    M: ChatModelPort,
    Y: PolicyEvaluatorPort,
    Z: BudgetLedgerPort,
    Q: SandboxProfileCatalogPort,
    K: ExtensionCatalogPort,
    H: ExperienceRecordStorePort + LearningIntentStorePort,
    I: ProfileFactStorePort,
    J: SkillCandidateStorePort,
    L: SkillRegistryStorePort,
    G: GatewayBindingStorePort + ChannelStorePort,
    U: StewardshipStorePort + AutonomyStorePort,
{
    pub fn new(
        runtime: &'a SessionRuntimeAppService<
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
        >,
    ) -> Self {
        Self { runtime }
    }

    pub async fn create_stewardship_goal(
        &self,
        request: CreateStewardshipGoalRequest,
    ) -> Result<StewardshipGoalSnapshot> {
        self.runtime.create_stewardship_goal(request).await
    }

    pub async fn list_stewardship_goals(
        &self,
        state: Option<String>,
        limit: usize,
    ) -> Result<Vec<StewardshipGoalSnapshot>> {
        self.runtime.list_stewardship_goals(state, limit).await
    }

    pub async fn get_stewardship_goal(
        &self,
        goal_id: &str,
    ) -> Result<Option<StewardshipGoalSnapshot>> {
        self.runtime.get_stewardship_goal(goal_id).await
    }

    pub async fn close_stewardship_goal(
        &self,
        goal_id: &str,
        close_reason: String,
    ) -> Result<Option<StewardshipGoalSnapshot>> {
        self.runtime
            .close_stewardship_goal(goal_id, close_reason)
            .await
    }

    pub async fn create_follow_up(
        &self,
        request: CreateFollowUpRequest,
    ) -> Result<FollowUpTaskSnapshot> {
        self.runtime.create_follow_up(request).await
    }

    pub async fn create_schedule_intent(
        &self,
        request: CreateScheduleIntentRequest,
    ) -> Result<ScheduleIntentSnapshot> {
        self.runtime.create_schedule_intent(request).await
    }

    pub async fn list_schedule_intents(
        &self,
        workspace_id: &str,
        state: Option<String>,
        limit: usize,
    ) -> Result<Vec<ScheduleIntentSnapshot>> {
        self.runtime
            .list_schedule_intents(workspace_id, state, limit)
            .await
    }

    pub async fn get_schedule_intent(
        &self,
        schedule_intent_id: &str,
    ) -> Result<Option<ScheduleIntentSnapshot>> {
        self.runtime.get_schedule_intent(schedule_intent_id).await
    }

    pub async fn preview_schedule(
        &self,
        request: PreviewScheduleRequest,
    ) -> Result<Option<ScheduleRunPreviewSnapshot>> {
        self.runtime.preview_schedule(request).await
    }

    pub async fn list_upcoming_schedules(
        &self,
        request: ListUpcomingSchedulesRequest,
    ) -> Result<Vec<ScheduleRunPreviewSnapshot>> {
        self.runtime.list_upcoming_schedules(request).await
    }

    pub async fn cancel_schedule_intent(
        &self,
        schedule_intent_id: &str,
        reason: String,
    ) -> Result<Option<ScheduleIntentSnapshot>> {
        self.runtime
            .cancel_schedule_intent(schedule_intent_id, reason)
            .await
    }

    pub async fn approve_schedule_intent(
        &self,
        schedule_intent_id: &str,
        review_note: String,
    ) -> Result<Option<ScheduleIntentSnapshot>> {
        self.runtime
            .approve_schedule_intent(schedule_intent_id, review_note)
            .await
    }

    pub async fn reject_schedule_intent(
        &self,
        request: RejectScheduleIntentRequest,
    ) -> Result<Option<ScheduleIntentSnapshot>> {
        self.runtime.reject_schedule_intent(request).await
    }

    pub async fn activate_schedule_intent(
        &self,
        request: ActivateScheduleIntentRequest,
    ) -> Result<ActivateScheduleIntentResult> {
        self.runtime.activate_schedule_intent(request).await
    }

    pub async fn list_follow_ups_for_goal(
        &self,
        goal_id: &str,
        limit: usize,
    ) -> Result<Vec<FollowUpTaskSnapshot>> {
        self.runtime.list_follow_ups_for_goal(goal_id, limit).await
    }

    pub async fn get_follow_up(
        &self,
        follow_up_task_id: &str,
    ) -> Result<Option<FollowUpTaskSnapshot>> {
        self.runtime.get_follow_up(follow_up_task_id).await
    }

    pub async fn cancel_follow_up(
        &self,
        follow_up_task_id: &str,
        reason: String,
    ) -> Result<Option<FollowUpTaskSnapshot>> {
        self.runtime
            .cancel_follow_up(follow_up_task_id, reason)
            .await
            .map(Some)
    }

    pub async fn explain_follow_up(&self, follow_up_task_id: &str) -> Result<String> {
        self.runtime.explain_follow_up(follow_up_task_id).await
    }

    pub async fn create_watch_trigger(
        &self,
        request: CreateWatchTriggerRequest,
    ) -> Result<WatchTriggerSnapshot> {
        self.runtime.create_watch_trigger(request).await
    }

    pub async fn list_watch_triggers_for_goal(
        &self,
        goal_id: &str,
        limit: usize,
    ) -> Result<Vec<WatchTriggerSnapshot>> {
        self.runtime
            .list_watch_triggers_for_goal(goal_id, limit)
            .await
    }

    pub async fn get_watch_trigger(
        &self,
        watch_trigger_id: &str,
    ) -> Result<Option<WatchTriggerSnapshot>> {
        self.runtime.get_watch_trigger(watch_trigger_id).await
    }

    pub async fn pause_recurring_trigger(
        &self,
        request: PauseRecurringTriggerRequest,
    ) -> Result<Option<WatchTriggerSnapshot>> {
        self.runtime.pause_recurring_trigger(request).await
    }

    pub async fn resume_recurring_trigger(
        &self,
        request: ResumeRecurringTriggerRequest,
    ) -> Result<Option<WatchTriggerSnapshot>> {
        self.runtime.resume_recurring_trigger(request).await
    }

    pub async fn cancel_recurring_trigger(
        &self,
        request: CancelRecurringTriggerRequest,
    ) -> Result<Option<WatchTriggerSnapshot>> {
        self.runtime.cancel_recurring_trigger(request).await
    }

    pub async fn evaluate_follow_up_triggers(
        &self,
        now: time::OffsetDateTime,
        limit: usize,
    ) -> Result<FollowUpSchedulerTickResult> {
        self.runtime.evaluate_follow_up_triggers(now, limit).await
    }

    pub async fn execute_scheduled_automation_runs(
        &self,
        request: ExecuteScheduledAutomationRunsRequest,
    ) -> Result<ScheduledAutomationTickResult> {
        self.runtime
            .execute_scheduled_automation_runs(request)
            .await
    }

    pub async fn manual_resume_follow_up(
        &self,
        follow_up_task_id: &str,
        reason: String,
    ) -> Result<FollowUpTaskSnapshot> {
        self.runtime
            .manual_resume_follow_up(follow_up_task_id, reason)
            .await
    }

    pub async fn draft_resume_follow_up(
        &self,
        request: DraftFollowUpResumeRequest,
    ) -> Result<DraftFollowUpResumeSnapshot> {
        self.runtime.draft_resume_follow_up(request).await
    }

    pub async fn list_ready_follow_ups(&self, limit: usize) -> Result<Vec<FollowUpTaskSnapshot>> {
        self.runtime.list_ready_follow_ups(limit).await
    }

    pub async fn link_task_to_goal_memory(
        &self,
        goal_id: &str,
        task_id: &str,
        source_description: String,
    ) -> Result<GoalMemoryLinkSnapshot> {
        self.runtime
            .link_task_to_goal_memory(goal_id, task_id, source_description)
            .await
    }

    pub async fn link_experience_to_goal_memory(
        &self,
        goal_id: &str,
        experience_id: &str,
        source_description: String,
    ) -> Result<GoalMemoryLinkSnapshot> {
        self.runtime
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
        self.runtime
            .link_profile_fact_to_goal_memory(goal_id, profile_fact_id, source_description)
            .await
    }

    pub async fn link_skill_version_to_goal_memory(
        &self,
        goal_id: &str,
        skill_version_id: &str,
        source_description: String,
    ) -> Result<GoalMemoryLinkSnapshot> {
        self.runtime
            .link_skill_version_to_goal_memory(goal_id, skill_version_id, source_description)
            .await
    }

    pub async fn list_goal_memory_links(
        &self,
        goal_id: &str,
        limit: usize,
    ) -> Result<Vec<GoalMemoryLinkSnapshot>> {
        self.runtime.list_goal_memory_links(goal_id, limit).await
    }
}

impl<S, E, T, TE, TC, AR, BJ, N, P, R, X, M, Y, Z, Q, K, H, I, J, L, G, U>
    SessionRuntimeAppService<S, E, T, TE, TC, AR, BJ, N, P, R, X, M, Y, Z, Q, K, H, I, J, L, G, U>
where
    S: SessionStorePort,
    E: RuntimeEventStorePort,
    T: TaskStorePort,
    TE: TaskEventStorePort,
    TC: ToolCallStorePort,
    AR: ApprovalRequestStorePort,
    BJ: BackgroundJobStorePort,
    N: MemoryStorePort + MemoryEvidenceStorePort,
    P: ContextProjectionStorePort,
    R: ToolRegistryPort,
    X: ToolExecutorPort,
    M: ChatModelPort,
    Y: PolicyEvaluatorPort,
    Z: BudgetLedgerPort,
    Q: SandboxProfileCatalogPort,
    K: ExtensionCatalogPort,
    H: ExperienceRecordStorePort + LearningIntentStorePort,
    I: ProfileFactStorePort,
    J: SkillCandidateStorePort,
    L: SkillRegistryStorePort,
    G: GatewayBindingStorePort + ChannelStorePort,
    U: StewardshipStorePort + AutonomyStorePort,
{
    pub fn stewardship(
        &self,
    ) -> StewardshipAppService<
        '_,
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
        StewardshipAppService::new(self)
    }
}
