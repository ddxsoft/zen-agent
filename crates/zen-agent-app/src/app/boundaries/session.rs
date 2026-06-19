use async_trait::async_trait;
use zen_agent_domain::{RuntimeEventRecord, SessionId};

use crate::{
    app::contracts::{AggregatedDiagnosticsReader, PromptSubmitExecutor, SessionDiagnosticsReader},
    session::{
        api::{InterruptSessionResult, ResumeSessionResult, SubmitPromptResult},
        service::SessionAppRuntimeBoundary,
        snapshot::{RuntimeEventDeltaSnapshot, SessionRuntimeSnapshot, SessionTranscriptSnapshot},
    },
    stewardship::snapshot::AggregatedDiagnosticsSnapshot,
};

use super::RuntimeArchitecture;

#[async_trait]
impl SessionDiagnosticsReader for RuntimeArchitecture {
    async fn read_session_diagnostics_base(
        &self,
        session_id: &str,
        after_sequence_no: i64,
        limit: usize,
    ) -> anyhow::Result<crate::app::contracts::SessionDiagnosticsBaseInput> {
        RuntimeArchitecture::read_session_diagnostics_base(
            self,
            session_id,
            after_sequence_no,
            limit,
        )
        .await
    }

    async fn inspect_session_diagnostics(
        &self,
        session_id: &str,
    ) -> anyhow::Result<crate::session::snapshot::SessionDiagnosticsSnapshot> {
        RuntimeArchitecture::inspect_session_diagnostics(self, session_id).await
    }

    async fn read_session_runtime_events(
        &self,
        session_id: &SessionId,
    ) -> anyhow::Result<Vec<RuntimeEventRecord>> {
        self.session_service()
            .read_session_runtime_events(session_id)
            .await
    }
}

#[async_trait]
impl AggregatedDiagnosticsReader for RuntimeArchitecture {
    async fn inspect_aggregated_diagnostics_for_session(
        &self,
        session_id: String,
        limit: usize,
    ) -> anyhow::Result<AggregatedDiagnosticsSnapshot> {
        RuntimeArchitecture::inspect_aggregated_diagnostics(
            self,
            self,
            crate::stewardship::api::AggregatedDiagnosticsRequest {
                session_id: Some(session_id),
                goal_id: None,
                channel_adapter_id: None,
                limit,
            },
        )
        .await
    }
}

#[async_trait(?Send)]
impl SessionAppRuntimeBoundary for RuntimeArchitecture {
    async fn get_session(
        &self,
        session_id: String,
    ) -> anyhow::Result<Option<SessionRuntimeSnapshot>> {
        RuntimeArchitecture::get_session(self, session_id).await
    }

    async fn submit_prompt(
        &self,
        executor: &dyn PromptSubmitExecutor,
        session_id: String,
        prompt_text: String,
    ) -> anyhow::Result<SubmitPromptResult> {
        RuntimeArchitecture::submit_prompt(self, executor, session_id, prompt_text).await
    }

    async fn submit_prompt_with_skills(
        &self,
        executor: &dyn PromptSubmitExecutor,
        session_id: String,
        prompt_text: String,
        skill_names: Vec<String>,
    ) -> anyhow::Result<SubmitPromptResult> {
        RuntimeArchitecture::submit_prompt_with_skills(
            self,
            executor,
            session_id,
            prompt_text,
            skill_names,
        )
        .await
    }

    async fn interrupt_session(
        &self,
        session_id: String,
    ) -> anyhow::Result<InterruptSessionResult> {
        RuntimeArchitecture::interrupt_session(self, session_id).await
    }

    async fn resume_session(&self, session_id: String) -> anyhow::Result<ResumeSessionResult> {
        RuntimeArchitecture::resume_session(self, session_id).await
    }

    async fn get_session_transcript(
        &self,
        session_id: String,
    ) -> anyhow::Result<SessionTranscriptSnapshot> {
        RuntimeArchitecture::get_session_transcript(self, session_id).await
    }

    async fn list_runtime_events_after(
        &self,
        session_id: String,
        after_sequence_no: i64,
    ) -> anyhow::Result<Vec<RuntimeEventDeltaSnapshot>> {
        RuntimeArchitecture::list_runtime_events_after(self, session_id, after_sequence_no).await
    }

    async fn list_runtime_events_after_bounded(
        &self,
        session_id: String,
        after_sequence_no: i64,
        limit: usize,
    ) -> anyhow::Result<Vec<RuntimeEventDeltaSnapshot>> {
        RuntimeArchitecture::list_runtime_events_after_bounded(
            self,
            session_id,
            after_sequence_no,
            limit,
        )
        .await
    }

    async fn get_session_budget_usage(
        &self,
        session_id: String,
    ) -> anyhow::Result<crate::session::snapshot::BudgetUsageAppSnapshot> {
        RuntimeArchitecture::read_session_budget_usage(self, &session_id).await
    }

    async fn inspect_session(
        &self,
        session_id: String,
        after_sequence_no: i64,
        limit: usize,
    ) -> anyhow::Result<crate::session::snapshot::SessionDiagnosticsSnapshot> {
        RuntimeArchitecture::inspect_session(self, &session_id, after_sequence_no, limit).await
    }

    async fn inspect_session_diagnostics(
        &self,
        session_id: &str,
    ) -> anyhow::Result<crate::session::snapshot::SessionDiagnosticsSnapshot> {
        RuntimeArchitecture::inspect_session_diagnostics(self, session_id).await
    }
}
