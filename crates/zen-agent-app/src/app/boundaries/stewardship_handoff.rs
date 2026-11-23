use async_trait::async_trait;
use zen_agent_domain::{
    scheduled_action_uuid, AutonomyActionKind, AutonomyLevel, DelegationScope, FollowUpTask,
    RuntimeEventKind, ScheduleIntent, ScheduledAutomationRun, SessionId, StewardshipGoal,
    StewardshipGoalId, TaskId, WatchTrigger,
};

use crate::{
    app::{
        core_types::PreparedSubmitForSessionInput,
        services::stewardship::DraftFollowUpResumeExecutionPort,
    },
    autonomy::{api::AutonomyDecisionRequest, snapshot::AutonomyDecisionSnapshot},
    channel::snapshot::ChannelPromptEvidenceSnapshot,
    session::api::SubmitPromptResult,
    stewardship::{
        api::DraftFollowUpResumeRequest,
        snapshot::DraftFollowUpResumeSnapshot,
        workflow::schedules::{
            DraftFollowUpResumeHandoff, ScheduledActionContext, ScheduledAutomationHandoff,
        },
    },
    task::diagnostics::latest_channel_prompt_evidence,
};

use super::RuntimeArchitecture;

#[async_trait]
impl DraftFollowUpResumeExecutionPort for RuntimeArchitecture {
    async fn latest_draft_resume_channel_evidence(
        &self,
        session_id: &SessionId,
    ) -> anyhow::Result<Option<ChannelPromptEvidenceSnapshot>> {
        let events = self
            .repos
            .core
            .runtime_events
            .list_session_events(session_id)
            .await?;
        Ok(latest_channel_prompt_evidence(&events, None))
    }

    async fn find_matching_draft_delegation(
        &self,
        workspace_id: &str,
        goal_id: &StewardshipGoalId,
        channel_adapter_id: Option<&str>,
    ) -> anyhow::Result<Option<DelegationScope>> {
        let now = time::OffsetDateTime::now_utc();
        let level = self
            .repos
            .channel_and_stewardship
            .autonomy
            .get_workspace_autonomy_level(workspace_id)
            .await?;
        if level != AutonomyLevel::ScopedAutoAction {
            return Ok(None);
        }
        let scopes = self
            .repos
            .channel_and_stewardship
            .autonomy
            .list_active_delegations_for_goal(goal_id, now)
            .await?;
        Ok(scopes.into_iter().find(|scope| {
            scope.covers_action(
                &AutonomyActionKind::DraftResponse,
                channel_adapter_id,
                None,
                now,
            )
        }))
    }

    async fn decide_draft_resume_autonomy(
        &self,
        request: AutonomyDecisionRequest,
    ) -> anyhow::Result<AutonomyDecisionSnapshot> {
        self.autonomy_service().decide_autonomy(request).await
    }

    async fn execute_draft_resume_prepared_submit(
        &self,
        input: PreparedSubmitForSessionInput,
    ) -> anyhow::Result<SubmitPromptResult> {
        RuntimeArchitecture::execute_prepared_submit_for_session(self, self, input).await
    }

    async fn append_draft_resume_runtime_event(
        &self,
        session_id: &SessionId,
        event_kind: RuntimeEventKind,
        payload_json: String,
    ) -> anyhow::Result<()> {
        let events = self
            .repos
            .core
            .runtime_events
            .list_session_events(session_id)
            .await?;
        let mut next_sequence_no = events
            .last()
            .map(|event| event.sequence_no + 1)
            .unwrap_or(1);
        self.append_runtime_event(session_id, &mut next_sequence_no, event_kind, payload_json)
            .await?;
        Ok(())
    }
}

#[async_trait]
impl DraftFollowUpResumeHandoff for RuntimeArchitecture {
    async fn execute_draft_resume(
        &self,
        follow_up: FollowUpTask,
        goal: StewardshipGoal,
        request: DraftFollowUpResumeRequest,
    ) -> anyhow::Result<DraftFollowUpResumeSnapshot> {
        self.stewardship_service()
            .execute_draft_resume_handoff(self, follow_up, goal, request, None)
            .await
    }
}

#[async_trait]
impl ScheduledAutomationHandoff for RuntimeArchitecture {
    async fn execute_scheduled_draft_resume(
        &self,
        context: &ScheduledActionContext,
        follow_up: FollowUpTask,
        goal: StewardshipGoal,
        request: DraftFollowUpResumeRequest,
    ) -> anyhow::Result<DraftFollowUpResumeSnapshot> {
        self.stewardship_service()
            .execute_draft_resume_handoff(
                self,
                follow_up,
                goal,
                request,
                Some(TaskId(scheduled_action_uuid(
                    &context.action_identity,
                    "draft-task",
                ))),
            )
            .await
    }
    async fn create_scheduled_automation_approval_request(
        &self,
        goal: &StewardshipGoal,
        follow_up: &FollowUpTask,
        trigger: &WatchTrigger,
        schedule_intent: Option<&ScheduleIntent>,
        context: &ScheduledActionContext,
        now: time::OffsetDateTime,
    ) -> anyhow::Result<String> {
        RuntimeArchitecture::create_scheduled_automation_approval_request(
            self,
            goal,
            follow_up,
            trigger,
            schedule_intent,
            context,
            now,
        )
        .await
    }

    async fn execute_scoped_scheduled_channel_send(
        &self,
        goal: &StewardshipGoal,
        follow_up: &FollowUpTask,
        trigger: &WatchTrigger,
        schedule_intent: &ScheduleIntent,
        context: &ScheduledActionContext,
        now: time::OffsetDateTime,
    ) -> anyhow::Result<ScheduledAutomationRun> {
        RuntimeArchitecture::execute_scoped_scheduled_channel_send(
            self,
            goal,
            follow_up,
            trigger,
            schedule_intent,
            context,
            now,
        )
        .await
    }

    async fn execute_scoped_scheduled_tool_execution(
        &self,
        goal: &StewardshipGoal,
        follow_up: &FollowUpTask,
        trigger: &WatchTrigger,
        schedule_intent: &ScheduleIntent,
        context: &ScheduledActionContext,
        now: time::OffsetDateTime,
    ) -> anyhow::Result<ScheduledAutomationRun> {
        RuntimeArchitecture::execute_scoped_scheduled_tool_execution(
            self,
            self,
            self,
            goal,
            follow_up,
            trigger,
            schedule_intent,
            context,
            now,
        )
        .await
    }
}
