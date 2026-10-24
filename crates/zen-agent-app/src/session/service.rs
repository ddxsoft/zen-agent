use std::sync::Arc;

use anyhow::Result;
use async_trait::async_trait;
use zen_agent_domain::{ChatCompletionRequest, ModelMessage};

use crate::{
    app::contracts::PromptSubmitExecutor,
    memory::workflow::retrieval::CapturedMessagesPort,
    session::{
        api::{
            AdmitSubmitPromptProbe, CancelTurnInput, CancelTurnResult, InterruptSessionResult,
            ResumeSessionResult, StartSessionInput, SubmitPromptInput, SubmitPromptResult,
        },
        snapshot::{
            BudgetUsageAppSnapshot, RuntimeEventDeltaSnapshot, SessionDiagnosticsSnapshot,
            SessionListSnapshot, SessionRuntimeSnapshot, SessionTranscriptSnapshot,
        },
        workflow::skill_attachment::SkillAttachmentPolicySource,
    },
};

#[async_trait]
pub(crate) trait SessionAppRuntimeBoundary: Send + Sync {
    async fn start_session(&self) -> Result<SessionRuntimeSnapshot>;

    async fn start_session_with_input(
        &self,
        input: StartSessionInput,
    ) -> Result<SessionRuntimeSnapshot>;

    async fn get_session(&self, session_id: String) -> Result<Option<SessionRuntimeSnapshot>>;

    #[allow(dead_code)] // convenience; SessionFacade uses submit_prompt_with_input
    async fn submit_prompt(
        &self,
        executor: &dyn PromptSubmitExecutor,
        session_id: String,
        prompt_text: String,
    ) -> Result<SubmitPromptResult>;

    #[allow(dead_code)] // convenience; SessionFacade uses submit_prompt_with_input
    async fn submit_prompt_with_skills(
        &self,
        executor: &dyn PromptSubmitExecutor,
        session_id: String,
        prompt_text: String,
        skill_names: Vec<String>,
    ) -> Result<SubmitPromptResult>;

    async fn submit_prompt_with_input(
        &self,
        executor: &dyn PromptSubmitExecutor,
        input: SubmitPromptInput,
    ) -> Result<SubmitPromptResult>;

    async fn admit_submit_prompt_for_test(
        &self,
        executor: &dyn PromptSubmitExecutor,
        input: SubmitPromptInput,
    ) -> Result<AdmitSubmitPromptProbe>;

    async fn submit_prompt_from_ingress(
        &self,
        executor: &dyn PromptSubmitExecutor,
        input: SubmitPromptInput,
        ingress: crate::session::api::TrustedIngressContext,
    ) -> Result<SubmitPromptResult>;

    async fn admit_remote_prompt(
        &self,
        input: SubmitPromptInput,
        ingress: crate::session::api::TrustedIngressContext,
    ) -> Result<crate::mobile_access::remote_prompt::RemotePromptAdmission>;

    async fn interrupt_session(&self, session_id: String) -> Result<InterruptSessionResult>;

    async fn cancel_turn(&self, input: CancelTurnInput) -> Result<CancelTurnResult>;

    async fn resume_session(&self, session_id: String) -> Result<ResumeSessionResult>;

    async fn get_session_transcript(&self, session_id: String)
        -> Result<SessionTranscriptSnapshot>;

    async fn list_sessions(
        &self,
        limit: usize,
        status_filter: Option<String>,
    ) -> Result<SessionListSnapshot>;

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

    async fn get_session_budget_usage(&self, session_id: String) -> Result<BudgetUsageAppSnapshot>;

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
}

#[async_trait]
pub(crate) trait SessionEventWatchPort: Send + Sync {
    async fn get_session(&self, session_id: String) -> Result<Option<SessionRuntimeSnapshot>>;

    async fn list_runtime_events_after_bounded(
        &self,
        session_id: String,
        after_sequence_no: i64,
        limit: usize,
    ) -> Result<Vec<RuntimeEventDeltaSnapshot>>;
}

#[async_trait]
impl SessionEventWatchPort for crate::app::services::session::SessionService {
    async fn get_session(&self, session_id: String) -> Result<Option<SessionRuntimeSnapshot>> {
        crate::app::services::session::SessionService::get_session(self, session_id).await
    }

    async fn list_runtime_events_after_bounded(
        &self,
        session_id: String,
        after_sequence_no: i64,
        limit: usize,
    ) -> Result<Vec<RuntimeEventDeltaSnapshot>> {
        crate::app::services::session::SessionService::list_runtime_events_after_bounded(
            self,
            session_id,
            after_sequence_no,
            limit,
        )
        .await
    }
}

#[derive(Clone)]
pub struct SessionEventWatchRunner {
    reader: Arc<dyn SessionEventWatchPort>,
}

impl SessionEventWatchRunner {
    pub(crate) fn new(reader: Arc<dyn SessionEventWatchPort>) -> Self {
        Self { reader }
    }

    pub async fn get_session(&self, session_id: String) -> Result<Option<SessionRuntimeSnapshot>> {
        self.reader.get_session(session_id).await
    }

    pub async fn list_runtime_events_after_bounded(
        &self,
        session_id: String,
        after_sequence_no: i64,
        limit: usize,
    ) -> Result<Vec<RuntimeEventDeltaSnapshot>> {
        self.reader
            .list_runtime_events_after_bounded(session_id, after_sequence_no, limit)
            .await
    }
}

pub struct SessionAppService<'a, C: ?Sized> {
    runtime: &'a dyn SessionAppRuntimeBoundary,
    executor: &'a dyn PromptSubmitExecutor,
    skill_attachment_policy_source: &'a SkillAttachmentPolicySource,
    capture_model: &'a C,
}

impl<'a, C: ?Sized> SessionAppService<'a, C> {
    pub(crate) fn new(
        runtime: &'a dyn SessionAppRuntimeBoundary,
        executor: &'a dyn PromptSubmitExecutor,
        skill_attachment_policy_source: &'a SkillAttachmentPolicySource,
        capture_model: &'a C,
    ) -> Self {
        Self {
            runtime,
            executor,
            skill_attachment_policy_source,
            capture_model,
        }
    }

    pub async fn start_session(&self) -> Result<SessionRuntimeSnapshot> {
        self.runtime.start_session().await
    }

    pub async fn start_session_with_input(
        &self,
        input: StartSessionInput,
    ) -> Result<SessionRuntimeSnapshot> {
        self.runtime.start_session_with_input(input).await
    }

    pub async fn get_session(&self, session_id: String) -> Result<Option<SessionRuntimeSnapshot>> {
        self.runtime.get_session(session_id).await
    }

    pub async fn submit_prompt(
        &self,
        session_id: String,
        prompt_text: String,
    ) -> Result<SubmitPromptResult> {
        self.submit_prompt_with_input(SubmitPromptInput {
            session_id,
            turn_id: None,
            prompt_text,
            skill_names: Vec::new(),
        })
        .await
    }

    pub async fn submit_prompt_with_skills(
        &self,
        session_id: String,
        prompt_text: String,
        skill_names: Vec<String>,
    ) -> Result<SubmitPromptResult> {
        self.submit_prompt_with_input(SubmitPromptInput {
            session_id,
            turn_id: None,
            prompt_text,
            skill_names,
        })
        .await
    }

    pub async fn submit_prompt_with_input(
        &self,
        input: SubmitPromptInput,
    ) -> Result<SubmitPromptResult> {
        self.runtime
            .submit_prompt_with_input(self.executor, input)
            .await
    }

    pub async fn admit_submit_prompt_for_test(
        &self,
        input: SubmitPromptInput,
    ) -> Result<AdmitSubmitPromptProbe> {
        self.runtime
            .admit_submit_prompt_for_test(self.executor, input)
            .await
    }

    /// Server composition only; no wire-origin or actor arguments are accepted.
    pub async fn submit_prompt_from_ingress(
        &self,
        input: SubmitPromptInput,
        ingress: crate::session::api::TrustedIngressContext,
    ) -> Result<SubmitPromptResult> {
        self.runtime
            .submit_prompt_from_ingress(self.executor, input, ingress)
            .await
    }

    pub async fn admit_remote_prompt(
        &self,
        input: SubmitPromptInput,
        ingress: crate::session::api::TrustedIngressContext,
    ) -> Result<crate::mobile_access::remote_prompt::RemotePromptAdmission> {
        self.runtime.admit_remote_prompt(input, ingress).await
    }

    pub async fn interrupt_session(&self, session_id: String) -> Result<InterruptSessionResult> {
        self.runtime.interrupt_session(session_id).await
    }

    pub async fn cancel_turn(&self, input: CancelTurnInput) -> Result<CancelTurnResult> {
        self.runtime.cancel_turn(input).await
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

    pub async fn list_sessions(
        &self,
        limit: usize,
        status_filter: Option<String>,
    ) -> Result<SessionListSnapshot> {
        self.runtime.list_sessions(limit, status_filter).await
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
        self.skill_attachment_policy_source
            .disable_for_test(skill_name);
    }
}

impl<C: CapturedMessagesPort + ?Sized> SessionAppService<'_, C> {
    pub async fn submit_prompt_and_capture_messages(
        &self,
        session_id: String,
        prompt_text: String,
    ) -> Result<Vec<ModelMessage>> {
        self.submit_prompt(session_id, prompt_text).await?;
        Ok(self.capture_model.captured_messages())
    }

    pub fn captured_messages_for_test(&self) -> Vec<ModelMessage> {
        self.capture_model.captured_messages()
    }

    pub fn captured_requests_for_test(&self) -> Vec<ChatCompletionRequest> {
        self.capture_model.captured_requests()
    }
}
