use anyhow::Result;
use async_trait::async_trait;
use zen_agent_domain::{ChatCompletionRequest, ModelMessage};

use crate::session::{
    api::{InterruptSessionResult, ResumeSessionResult, SubmitPromptResult},
    snapshot::{
        BudgetUsageAppSnapshot, RuntimeEventDeltaSnapshot, SessionDiagnosticsSnapshot,
        SessionRuntimeSnapshot, SessionTranscriptSnapshot,
    },
};

#[derive(Clone, Copy)]
pub struct SessionAppService<'a, R: ?Sized> {
    runtime: &'a R,
}

#[async_trait(?Send)]
pub trait SessionAppRuntimePort {
    async fn get_session(&self, session_id: String) -> Result<Option<SessionRuntimeSnapshot>>;

    async fn submit_prompt(
        &self,
        session_id: String,
        prompt_text: String,
    ) -> Result<SubmitPromptResult>;

    async fn submit_prompt_with_skills(
        &self,
        session_id: String,
        prompt_text: String,
        skill_names: Vec<String>,
    ) -> Result<SubmitPromptResult>;

    async fn interrupt_session(&self, session_id: String) -> Result<InterruptSessionResult>;

    async fn resume_session(&self, session_id: String) -> Result<ResumeSessionResult>;

    async fn get_session_transcript(
        &self,
        session_id: String,
    ) -> Result<SessionTranscriptSnapshot>;

    async fn list_runtime_events_after(
        &self,
        session_id: String,
        after_sequence_no: i64,
    ) -> Result<Vec<RuntimeEventDeltaSnapshot>>;

    async fn list_runtime_events_after_bounded(
        &self,
        session_id: String,
        after_sequence_no: i64,
        limit: usize,
    ) -> Result<Vec<RuntimeEventDeltaSnapshot>>;

    async fn get_session_budget_usage(&self, session_id: String)
        -> Result<BudgetUsageAppSnapshot>;

    async fn inspect_session(
        &self,
        session_id: String,
        after_sequence_no: i64,
        limit: usize,
    ) -> Result<SessionDiagnosticsSnapshot>;

    async fn inspect_session_diagnostics(
        &self,
        session_id: &str,
    ) -> Result<SessionDiagnosticsSnapshot>;

    fn disable_skill_package_for_test(&self, skill_name: String);
}

#[async_trait(?Send)]
pub trait SessionCaptureRuntimePort {
    async fn submit_prompt_and_capture_messages(
        &self,
        session_id: String,
        prompt_text: String,
    ) -> Result<Vec<ModelMessage>>;

    fn captured_messages_for_test(&self) -> Vec<ModelMessage>;

    fn captured_requests_for_test(&self) -> Vec<ChatCompletionRequest>;
}

impl<'a, R: ?Sized> SessionAppService<'a, R> {
    pub fn new(runtime: &'a R) -> Self {
        Self { runtime }
    }
}

impl<R> SessionAppService<'_, R>
where
    R: SessionAppRuntimePort + ?Sized,
{
    pub async fn get_session(&self, session_id: String) -> Result<Option<SessionRuntimeSnapshot>> {
        self.runtime.get_session(session_id).await
    }

    pub async fn submit_prompt(
        &self,
        session_id: String,
        prompt_text: String,
    ) -> Result<SubmitPromptResult> {
        self.runtime.submit_prompt(session_id, prompt_text).await
    }

    pub async fn submit_prompt_with_skills(
        &self,
        session_id: String,
        prompt_text: String,
        skill_names: Vec<String>,
    ) -> Result<SubmitPromptResult> {
        self.runtime
            .submit_prompt_with_skills(session_id, prompt_text, skill_names)
            .await
    }

    pub async fn interrupt_session(&self, session_id: String) -> Result<InterruptSessionResult> {
        self.runtime.interrupt_session(session_id).await
    }

    pub async fn resume_session(&self, session_id: String) -> Result<ResumeSessionResult> {
        self.runtime.resume_session(session_id).await
    }

    pub async fn get_session_transcript(
        &self,
        session_id: String,
    ) -> Result<SessionTranscriptSnapshot> {
        self.runtime.get_session_transcript(session_id).await
    }

    pub async fn list_runtime_events_after(
        &self,
        session_id: String,
        after_sequence_no: i64,
    ) -> Result<Vec<RuntimeEventDeltaSnapshot>> {
        self.runtime
            .list_runtime_events_after(session_id, after_sequence_no)
            .await
    }

    pub async fn list_runtime_events_after_bounded(
        &self,
        session_id: String,
        after_sequence_no: i64,
        limit: usize,
    ) -> Result<Vec<RuntimeEventDeltaSnapshot>> {
        self.runtime
            .list_runtime_events_after_bounded(session_id, after_sequence_no, limit)
            .await
    }

    pub async fn get_session_budget_usage(
        &self,
        session_id: String,
    ) -> Result<BudgetUsageAppSnapshot> {
        self.runtime.get_session_budget_usage(session_id).await
    }

    pub async fn inspect_session(
        &self,
        session_id: String,
        after_sequence_no: i64,
        limit: usize,
    ) -> Result<SessionDiagnosticsSnapshot> {
        self.runtime
            .inspect_session(session_id, after_sequence_no, limit)
            .await
    }

    pub async fn inspect_session_diagnostics(
        &self,
        session_id: &str,
    ) -> Result<SessionDiagnosticsSnapshot> {
        self.runtime.inspect_session_diagnostics(session_id).await
    }

    pub fn disable_skill_package_for_test(&self, skill_name: impl Into<String>) {
        self.runtime
            .disable_skill_package_for_test(skill_name.into());
    }
}

impl<R> SessionAppService<'_, R>
where
    R: SessionCaptureRuntimePort + ?Sized,
{
    pub async fn submit_prompt_and_capture_messages(
        &self,
        session_id: String,
        prompt_text: String,
    ) -> Result<Vec<ModelMessage>> {
        self.runtime
            .submit_prompt_and_capture_messages(session_id, prompt_text)
            .await
    }

    pub fn captured_messages_for_test(&self) -> Vec<ModelMessage> {
        self.runtime.captured_messages_for_test()
    }

    pub fn captured_requests_for_test(&self) -> Vec<ChatCompletionRequest> {
        self.runtime.captured_requests_for_test()
    }
}
