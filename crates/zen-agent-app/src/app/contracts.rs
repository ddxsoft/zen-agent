#![allow(dead_code)]

use anyhow::Result;
use async_trait::async_trait;
use zen_agent_domain::{
    RuntimeEventKind, RuntimeEventRecord, SessionId, SessionRecord, TaskRecord,
};

use super::core_types::{
    ApprovedToolContinuationInput, ExecuteToolCallInput, PolicyToolApprovalOutcome,
    PolicyToolApprovalRequest, PreparedBackgroundPromptSubmit, PreparedInlinePromptSubmit,
    PreparedModelCallStart, PreparedModelCompletionAttempt, PreparedModelCompletionAttemptResult,
    PreparedModelCompletionContinuation, PreparedModelPromptContext, PreparedModelPromptSubmit,
    PreparedPromptGuardInput, PreparedPromptGuardOutcome,
    PreparedSubmitEvidenceInput, PreparedSubmitEvidenceOutcome,
    PreparedSubmitPromptContextInput, PreparedSubmitPromptContextOutcome,
    PreparedSubmitSessionInput, PreparedSubmitSessionOutcome, PreparedSubmitSkillContextInput,
    PreparedSubmitUserPromptInput, PromptContextSourceData,
    PromptContextSourceRequest, PromptExecutionMode, RegisteredToolExecutionResult,
    RuntimeTaskTransitionOutcome, TaskExecutionState, TaskTransitionInput,
    TaskTransitionRecommendation, ToolCallExecutionOutcome, ToolTaskTransitionIntent,
};
use crate::session::api::SubmitPromptResult;
use crate::session::workflow::skill_attachment::SkillAttachmentResolution;
use crate::task::workflow::visible_tools::VisibleToolResolution;

#[async_trait]
pub(crate) trait RuntimeEventJournal: Send + Sync {
    async fn append(
        &self,
        session_id: &SessionId,
        next_sequence_no: &mut i64,
        event_kind: RuntimeEventKind,
        payload_json: String,
    ) -> Result<RuntimeEventRecord>;

    async fn list(&self, session_id: &SessionId) -> Result<Vec<RuntimeEventRecord>>;
}

#[async_trait]
pub(crate) trait SessionRuntimeReader: Send + Sync {
    async fn get_session(&self, session_id: &SessionId) -> Result<Option<SessionRecord>>;
}

#[async_trait]
pub(crate) trait TaskRuntime: Send + Sync {
    async fn create_prompt_task(
        &self,
        session: &SessionRecord,
        prompt_text: String,
    ) -> Result<TaskExecutionState>;

    async fn transition(&self, input: TaskTransitionInput) -> Result<TaskExecutionState>;

    async fn request_policy_tool_approval(
        &self,
        input: PolicyToolApprovalRequest,
    ) -> Result<PolicyToolApprovalOutcome>;
}

#[async_trait]
pub(crate) trait TaskCommands: Send + Sync {
    async fn create_prompt_task(
        &self,
        session: &SessionRecord,
        prompt_text: String,
    ) -> Result<TaskExecutionState>;

    async fn transition(&self, input: TaskTransitionInput) -> Result<TaskExecutionState>;

    async fn apply_task_transition(
        &self,
        task: TaskRecord,
        next: zen_agent_domain::TaskLifecycleState,
        reason: String,
    ) -> Result<TaskExecutionState>;

    async fn apply_runtime_transition(
        &self,
        session_id: &SessionId,
        task: TaskRecord,
        next: zen_agent_domain::TaskLifecycleState,
        reason: String,
        next_sequence_no: i64,
    ) -> Result<RuntimeTaskTransitionOutcome>;

    async fn mark_tool_requested(&self, task: TaskRecord) -> Result<TaskExecutionState>;

    async fn mark_tool_requested_with_runtime_event(
        &self,
        session_id: &SessionId,
        task: TaskRecord,
        next_sequence_no: i64,
    ) -> Result<RuntimeTaskTransitionOutcome>;

    async fn mark_tool_failed(
        &self,
        session_id: &SessionId,
        task: TaskRecord,
        reason: String,
        next_sequence_no: i64,
    ) -> Result<RuntimeTaskTransitionOutcome>;

    async fn mark_task_failed(
        &self,
        task: TaskRecord,
        reason: String,
    ) -> Result<TaskExecutionState>;
}

#[async_trait]
pub(crate) trait ApprovalCommands: Send + Sync {
    async fn request_policy_tool_approval(
        &self,
        input: PolicyToolApprovalRequest,
    ) -> Result<PolicyToolApprovalOutcome>;
}

#[async_trait]
pub(crate) trait ModelTurnGateway: Send + Sync {
    async fn load_prompt_context(
        &self,
        input: PromptContextSourceRequest,
    ) -> Result<PromptContextSourceData>;
}

#[async_trait]
pub(crate) trait ToolRuntime: Send + Sync {
    async fn visible_tools(&self, mode: PromptExecutionMode) -> Result<VisibleToolResolution>;

    async fn execute(&self, input: ExecuteToolCallInput) -> Result<ToolCallExecutionOutcome>;

    async fn execute_approved(
        &self,
        input: ApprovedToolContinuationInput,
    ) -> Result<RegisteredToolExecutionResult>;
}

#[async_trait]
pub(crate) trait PromptContextSources: Send + Sync {
    async fn load(&self, input: PromptContextSourceRequest) -> Result<PromptContextSourceData>;
}

#[async_trait(?Send)]
pub(crate) trait PromptSubmitExecutor {
    async fn prepare_submit_session(
        &self,
        input: PreparedSubmitSessionInput,
    ) -> Result<PreparedSubmitSessionOutcome>;

    async fn resolve_submit_skill_attachments(
        &self,
        session: &SessionRecord,
        skill_names: &[String],
    ) -> Result<SkillAttachmentResolution>;

    async fn load_submit_prompt_context(
        &self,
        input: PreparedSubmitPromptContextInput,
    ) -> Result<PreparedSubmitPromptContextOutcome>;

    async fn create_submit_prompt_task(
        &self,
        session: &SessionRecord,
        prompt_text: String,
    ) -> Result<TaskRecord>;

    async fn evaluate_prepared_submit_guard(
        &self,
        input: PreparedPromptGuardInput,
    ) -> Result<PreparedPromptGuardOutcome>;

    async fn record_submit_user_prompt(
        &self,
        input: PreparedSubmitUserPromptInput,
    ) -> Result<i64>;

    async fn record_submit_evidence(
        &self,
        input: PreparedSubmitEvidenceInput,
    ) -> Result<PreparedSubmitEvidenceOutcome>;

    async fn record_submit_skill_context(
        &self,
        input: PreparedSubmitSkillContextInput,
    ) -> Result<i64>;

    async fn prepare_inline_submit_task(
        &self,
        input: TaskTransitionInput,
    ) -> Result<TaskExecutionState>;

    async fn register_background_prompt(
        &self,
        input: PreparedBackgroundPromptSubmit,
    ) -> Result<SubmitPromptResult>;

    async fn execute_tool_prompt(
        &self,
        input: PreparedInlinePromptSubmit,
        tool_prompt: crate::task::workflow::tool_calls::ParsedToolPrompt,
    ) -> Result<SubmitPromptResult>;

    async fn reject_retired_tool_alias(
        &self,
        input: PreparedInlinePromptSubmit,
    ) -> Result<SubmitPromptResult>;

    async fn request_prompt_approval(
        &self,
        input: PreparedInlinePromptSubmit,
        requested_action: String,
    ) -> Result<SubmitPromptResult>;

    async fn prepare_model_prompt(
        &self,
        input: PreparedInlinePromptSubmit,
    ) -> Result<PreparedModelPromptContext>;

    async fn emit_model_context_signal(
        &self,
        input: &PreparedModelPromptContext,
        next_sequence_no: &mut i64,
    ) -> Result<()>;

    async fn append_inline_execution_started(
        &self,
        input: &PreparedModelPromptContext,
        next_sequence_no: &mut i64,
    ) -> Result<()>;

    async fn prepare_model_call_start(
        &self,
        input: PreparedModelPromptSubmit,
    ) -> Result<PreparedModelCallStart>;

    async fn record_model_call_started(
        &self,
        input: &PreparedModelCallStart,
        next_sequence_no: i64,
    ) -> Result<i64>;

    async fn resolve_visible_tools(
        &self,
        mode: PromptExecutionMode,
    ) -> Result<VisibleToolResolution>;

    async fn execute_tool_call(
        &self,
        input: ExecuteToolCallInput,
    ) -> Result<ToolCallExecutionOutcome>;

    async fn execute_approved_tool_call(
        &self,
        input: ApprovedToolContinuationInput,
    ) -> Result<RegisteredToolExecutionResult>;

    async fn observe_terminal_task(&self, task: &TaskRecord) -> Result<()>;

    async fn apply_recommended_tool_transition(
        &self,
        session_id: &SessionId,
        task: TaskRecord,
        recommendation: TaskTransitionRecommendation,
        next_sequence_no: i64,
    ) -> Result<RuntimeTaskTransitionOutcome>;

    async fn apply_tool_transition_intent(
        &self,
        intent: ToolTaskTransitionIntent,
    ) -> Result<TaskExecutionState>;

    async fn handle_unsupported_model_tools(
        &self,
        input: PreparedModelCallStart,
        next_sequence_no: i64,
    ) -> Result<SubmitPromptResult>;

    async fn execute_model_completion_with_reactive_retry(
        &self,
        input: PreparedModelCompletionAttempt,
    ) -> Result<PreparedModelCompletionAttemptResult>;

    async fn continue_model_completion_after_attempt(
        &self,
        input: PreparedModelCompletionContinuation,
    ) -> Result<SubmitPromptResult>;
}

#[async_trait]
pub(crate) trait RuntimeSideEffects: Send + Sync {
    async fn on_user_prompt_submitted(&self);

    async fn on_compaction_checkpoint(&self);

    async fn on_pre_tool_use(&self);

    async fn on_post_tool_use(&self);

    async fn on_assistant_turn_completed(&self);

    async fn on_prompt_completed(&self);
}

#[async_trait]
pub(crate) trait CoreRuntimeObservers: Send + Sync {
    async fn user_prompt_submitted(&self);

    async fn assistant_turn_completed(&self);

    async fn post_tool_use(&self);

    async fn compaction_checkpoint(&self);

    async fn task_terminal(&self, task: &TaskRecord) -> Result<()>;
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::{
        ApprovalCommands, CoreRuntimeObservers, ModelTurnGateway, PromptContextSources,
        RuntimeEventJournal, RuntimeSideEffects, SessionRuntimeReader, TaskCommands, TaskRuntime,
        ToolRuntime,
    };

    #[test]
    fn core_runtime_contracts_are_object_safe() {
        fn accepts_contracts(
            _journal: Option<Arc<dyn RuntimeEventJournal>>,
            _sessions: Option<Arc<dyn SessionRuntimeReader>>,
            _tasks: Option<Arc<dyn TaskRuntime>>,
            _task_commands: Option<Arc<dyn TaskCommands>>,
            _approval_commands: Option<Arc<dyn ApprovalCommands>>,
            _turns: Option<Arc<dyn ModelTurnGateway>>,
            _tools: Option<Arc<dyn ToolRuntime>>,
            _context: Option<Arc<dyn PromptContextSources>>,
            _side_effects: Option<Arc<dyn RuntimeSideEffects>>,
            _observers: Option<Arc<dyn CoreRuntimeObservers>>,
        ) {
        }

        accepts_contracts(None, None, None, None, None, None, None, None, None, None);
    }
}
