use std::sync::Arc;

use anyhow::Result;

use super::composition::RuntimeServices;
use super::contracts::PromptSubmitExecutor;
use crate::session::{
    api::{
        AdmitSubmitPromptProbe, InterruptSessionResult, ResumeSessionResult, StartSessionInput,
        SubmitPromptDispatchMode, SubmitPromptInput, SubmitPromptResult,
    },
    snapshot::{
        RuntimeEventDeltaSnapshot, SessionListSnapshot, SessionRuntimeSnapshot,
        SessionTranscriptSnapshot,
    },
};

#[derive(Clone)]
pub(crate) struct RuntimeCoordinator {
    services: Arc<RuntimeServices>,
}

impl RuntimeCoordinator {
    pub(crate) fn new(services: Arc<RuntimeServices>) -> Self {
        Self { services }
    }

    pub(crate) fn service_names(&self) -> Vec<&'static str> {
        self.services.service_names()
    }

    pub(crate) const fn business_command_count(&self) -> usize {
        9
    }

    pub(crate) async fn start_session(&self) -> Result<SessionRuntimeSnapshot> {
        self.services.session.start_session().await
    }

    pub(crate) async fn start_session_with_input(
        &self,
        input: StartSessionInput,
    ) -> Result<SessionRuntimeSnapshot> {
        self.services.session.start_session_with_input(input).await
    }

    pub(crate) async fn interrupt_session(
        &self,
        session_id: String,
    ) -> Result<InterruptSessionResult> {
        self.services.session.interrupt_session(session_id).await
    }

    pub(crate) async fn resume_session(&self, session_id: String) -> Result<ResumeSessionResult> {
        self.services.session.resume_session(session_id).await
    }

    #[allow(dead_code)] // convenience wrapper; prefer submit_prompt_with_input
    pub(crate) async fn submit_prompt(
        &self,
        executor: &dyn PromptSubmitExecutor,
        session_id: String,
        prompt_text: String,
    ) -> Result<SubmitPromptResult> {
        self.services
            .prompt_execution
            .execute_submit(executor, session_id, prompt_text)
            .await
    }

    #[allow(dead_code)] // convenience wrapper; prefer submit_prompt_with_input
    pub(crate) async fn submit_prompt_with_skills(
        &self,
        executor: &dyn PromptSubmitExecutor,
        session_id: String,
        prompt_text: String,
        skill_names: Vec<String>,
    ) -> Result<SubmitPromptResult> {
        self.services
            .prompt_execution
            .execute_submit_with_skills(executor, session_id, prompt_text, skill_names)
            .await
    }

    #[allow(dead_code)] // retained for non-RA callers; production uses ModeAware on RuntimeArchitecture
    pub(crate) async fn submit_prompt_with_input(
        &self,
        executor: &dyn PromptSubmitExecutor,
        input: SubmitPromptInput,
    ) -> Result<SubmitPromptResult> {
        self.services
            .prompt_execution
            .execute_submit_with_input(executor, input)
            .await
    }

    pub(crate) async fn admit_submit_prompt_for_test(
        &self,
        executor: &dyn PromptSubmitExecutor,
        input: SubmitPromptInput,
    ) -> Result<AdmitSubmitPromptProbe> {
        let admitted = self
            .services
            .prompt_execution
            .admit_foreground_submit(executor, input)
            .await?;
        executor.abandon_foreground_turn(&admitted.prepared.turn_context);
        Ok(AdmitSubmitPromptProbe {
            mode: admitted.mode,
            ack: admitted.ack,
            continuation_pending: matches!(
                admitted.mode,
                SubmitPromptDispatchMode::AckOnAccept
            ),
        })
    }

    pub(crate) async fn execute_scheduled_automation_runs(
        &self,
        handoff: &dyn crate::stewardship::workflow::schedules::ScheduledAutomationHandoff,
        request: crate::stewardship::api::ExecuteScheduledAutomationRunsRequest,
    ) -> Result<crate::stewardship::snapshot::ScheduledAutomationTickResult> {
        self.services
            .stewardship
            .execute_scheduled_automation_runs(handoff, request)
            .await
    }

    pub(crate) async fn manual_resume_follow_up(
        &self,
        follow_up_task_id: &str,
        reason: String,
    ) -> Result<crate::stewardship::snapshot::FollowUpTaskSnapshot> {
        self.services
            .stewardship
            .manual_resume_follow_up(follow_up_task_id, reason)
            .await
    }

    pub(crate) async fn draft_resume_follow_up(
        &self,
        handoff: &dyn crate::stewardship::workflow::schedules::DraftFollowUpResumeHandoff,
        request: crate::stewardship::api::DraftFollowUpResumeRequest,
    ) -> Result<crate::stewardship::snapshot::DraftFollowUpResumeSnapshot> {
        self.services
            .stewardship
            .draft_resume_follow_up(handoff, request)
            .await
    }

    pub(crate) async fn evaluate_follow_up_triggers(
        &self,
        now: time::OffsetDateTime,
        limit: usize,
    ) -> Result<crate::stewardship::snapshot::FollowUpSchedulerTickResult> {
        self.services
            .stewardship
            .evaluate_follow_up_triggers(now, limit)
            .await
    }

    pub(crate) async fn fire_channel_message_watch_triggers(
        &self,
        channel_adapter_id: &str,
        external_thread_id: &str,
        external_message_id: &str,
        now: time::OffsetDateTime,
    ) -> Result<crate::stewardship::api::NonTimeTriggerFireResult> {
        self.services
            .stewardship
            .fire_channel_message_watch_triggers(
                channel_adapter_id,
                external_thread_id,
                external_message_id,
                now,
            )
            .await
    }

    pub(crate) async fn fire_task_outcome_watch_triggers(
        &self,
        task_id: &zen_agent_domain::TaskId,
        task_state: &zen_agent_domain::TaskLifecycleState,
        now: time::OffsetDateTime,
    ) -> Result<crate::stewardship::api::NonTimeTriggerFireResult> {
        self.services
            .stewardship
            .fire_task_outcome_watch_triggers(task_id, task_state, now)
            .await
    }

    pub(crate) async fn get_session_transcript(
        &self,
        session_id: String,
    ) -> Result<SessionTranscriptSnapshot> {
        self.services
            .session
            .get_session_transcript(session_id)
            .await
    }

    pub(crate) async fn list_sessions(
        &self,
        limit: usize,
        status_filter: Option<String>,
    ) -> Result<SessionListSnapshot> {
        self.services
            .session
            .list_sessions(limit, status_filter)
            .await
    }

    pub(crate) async fn list_runtime_events_after(
        &self,
        session_id: String,
        after_sequence_no: i64,
    ) -> Result<Vec<RuntimeEventDeltaSnapshot>> {
        self.services
            .session
            .list_runtime_events_after(session_id, after_sequence_no)
            .await
    }

    pub(crate) async fn list_runtime_events_after_bounded(
        &self,
        session_id: String,
        after_sequence_no: i64,
        limit: usize,
    ) -> Result<Vec<RuntimeEventDeltaSnapshot>> {
        self.services
            .session
            .list_runtime_events_after_bounded(session_id, after_sequence_no, limit)
            .await
    }
}

impl std::fmt::Debug for RuntimeCoordinator {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("RuntimeCoordinator")
            .field("service_names", &self.service_names())
            .finish()
    }
}
