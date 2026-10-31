use anyhow::Result;
use async_trait::async_trait;
use zen_agent_domain::{
    NormalizedProviderError, RuntimeEventKind, SessionId, SessionRecord, TaskEventRecord,
    TaskRecord,
};
use zen_agent_ports::ChatModelCapabilityMetadata;

use crate::{
    app::core_types::PromptExecutionMode,
    session::workflow::prompt_execution::PromptExecutionWorkflow,
    task::workflow::visible_tools::VisibleToolResolution,
};

pub(crate) struct ModelCallStartInput {
    pub session: SessionRecord,
    pub executing_task: TaskRecord,
    pub prompt_mode: PromptExecutionMode,
    pub turn_context: crate::session::cancellation::TurnExecutionContext,
}

pub(crate) struct ModelCallStartOutcome {
    pub metadata: ChatModelCapabilityMetadata,
    pub tools: Vec<zen_agent_domain::ToolSpec>,
}

#[async_trait]
pub(crate) trait ModelCallStartRuntimePort: Sync {
    fn model_call_capabilities(&self) -> (ChatModelCapabilityMetadata, bool);

    async fn append_model_call_start_runtime_event(
        &self,
        session_id: &SessionId,
        next_sequence_no: &mut i64,
        event_kind: RuntimeEventKind,
        payload_json: String,
    ) -> Result<()>;

    async fn resolve_model_call_visible_tools(
        &self,
        prompt_mode: PromptExecutionMode,
        session: &SessionRecord,
        turn: &crate::session::cancellation::TurnExecutionContext,
    ) -> Result<VisibleToolResolution>;

    async fn transition_task_failed_with_runtime_effects(
        &self,
        executing_task: TaskRecord,
        reason: &str,
        task_events: &mut Vec<TaskEventRecord>,
    ) -> Result<TaskRecord>;
}

pub(crate) struct ModelCallStartService;

impl ModelCallStartService {
    pub(crate) async fn prepare_model_call_start<R>(
        runtime: &R,
        input: ModelCallStartInput,
        task_events: &mut Vec<TaskEventRecord>,
        next_sequence_no: &mut i64,
    ) -> Result<ModelCallStartOutcome>
    where
        R: ModelCallStartRuntimePort + ?Sized,
    {
        let ModelCallStartInput {
            session,
            executing_task,
            prompt_mode,
            turn_context,
        } = input;
        let (metadata, model_supports_tools) = runtime.model_call_capabilities();
        let visible_tool_resolution = runtime
            .resolve_model_call_visible_tools(prompt_mode, &session, &turn_context)
            .await?;
        if ModelCallStartOrchestrator::requires_tool_capability(
            &visible_tool_resolution,
            model_supports_tools,
        ) {
            Self::record_model_call_started(
                runtime,
                &session,
                &executing_task,
                &metadata,
                next_sequence_no,
            )
            .await?;
            let normalized = ModelCallStartOrchestrator::unsupported_tools_error(&metadata);
            Self::fail_unsupported_model_call_tools(
                runtime,
                &session,
                executing_task,
                task_events,
                next_sequence_no,
                &normalized,
                &metadata,
            )
            .await?;
            return Err(normalized.into());
        }
        Ok(ModelCallStartOutcome {
            metadata,
            tools: visible_tool_resolution.visible_tools,
        })
    }

    pub(crate) async fn record_model_call_started<R>(
        runtime: &R,
        session: &SessionRecord,
        executing_task: &TaskRecord,
        metadata: &ChatModelCapabilityMetadata,
        next_sequence_no: &mut i64,
    ) -> Result<()>
    where
        R: ModelCallStartRuntimePort + ?Sized,
    {
        runtime
            .append_model_call_start_runtime_event(
                &session.session_id,
                next_sequence_no,
                RuntimeEventKind::ModelCallStarted,
                serde_json::to_string(&PromptExecutionWorkflow::model_call_started_payload(
                    executing_task.task_id.0.to_string(),
                    metadata,
                ))?,
            )
            .await
    }

    pub(crate) async fn fail_unsupported_model_call_tools<R>(
        runtime: &R,
        session: &SessionRecord,
        executing_task: TaskRecord,
        task_events: &mut Vec<TaskEventRecord>,
        next_sequence_no: &mut i64,
        normalized: &NormalizedProviderError,
        metadata: &ChatModelCapabilityMetadata,
    ) -> Result<()>
    where
        R: ModelCallStartRuntimePort + ?Sized,
    {
        runtime
            .append_model_call_start_runtime_event(
                &session.session_id,
                next_sequence_no,
                RuntimeEventKind::ProviderErrorClassified,
                serde_json::to_string(
                    &PromptExecutionWorkflow::provider_error_classified_payload(
                        &executing_task,
                        metadata.provider.clone(),
                        metadata.model.clone(),
                        normalized,
                    ),
                )?,
            )
            .await?;

        if let Ok(updated) = runtime
            .transition_task_failed_with_runtime_effects(
                executing_task,
                &normalized.message,
                task_events,
            )
            .await
        {
            let _ = updated;
        }
        Ok(())
    }
}

pub(crate) struct ModelCallStartOrchestrator;

impl ModelCallStartOrchestrator {
    pub(crate) fn requires_tool_capability(
        visible_tool_resolution: &VisibleToolResolution,
        model_supports_tools: bool,
    ) -> bool {
        visible_tool_resolution.would_be_visible_without_model_capability_count > 0
            && !model_supports_tools
    }

    pub(crate) fn unsupported_tools_error(
        metadata: &ChatModelCapabilityMetadata,
    ) -> NormalizedProviderError {
        NormalizedProviderError::unsupported_capability(format!(
            "tool calls unsupported for active model {}/{}",
            metadata.provider, metadata.model
        ))
    }
}
