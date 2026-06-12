use anyhow::Result;
use async_trait::async_trait;
use zen_agent_domain::{NormalizedProviderError, SessionRecord, TaskEventRecord, TaskRecord};
use zen_agent_ports::ChatModelCapabilityMetadata;

use crate::{
    app::core_types::PromptExecutionMode, task::workflow::visible_tools::VisibleToolResolution,
};

pub(crate) struct ModelCallStartInput {
    pub session: SessionRecord,
    pub executing_task: TaskRecord,
    pub prompt_mode: PromptExecutionMode,
}

pub(crate) struct ModelCallStartOutcome {
    pub metadata: ChatModelCapabilityMetadata,
    pub tools: Vec<zen_agent_domain::ToolSpec>,
}

#[async_trait(?Send)]
pub(crate) trait ModelCallStartRuntimePort {
    fn model_call_capabilities(&self) -> (ChatModelCapabilityMetadata, bool);

    async fn record_model_call_started(
        &self,
        session: &SessionRecord,
        executing_task: &TaskRecord,
        metadata: &ChatModelCapabilityMetadata,
        next_sequence_no: &mut i64,
    ) -> Result<()>;

    async fn resolve_model_call_visible_tools(
        &self,
        prompt_mode: PromptExecutionMode,
    ) -> Result<VisibleToolResolution>;

    async fn fail_unsupported_model_call_tools(
        &self,
        session: &SessionRecord,
        executing_task: TaskRecord,
        task_events: &mut Vec<TaskEventRecord>,
        next_sequence_no: &mut i64,
        normalized: &NormalizedProviderError,
        metadata: &ChatModelCapabilityMetadata,
    ) -> Result<()>;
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
        R: ModelCallStartRuntimePort,
    {
        let ModelCallStartInput {
            session,
            executing_task,
            prompt_mode,
        } = input;
        let (metadata, model_supports_tools) = runtime.model_call_capabilities();
        runtime
            .record_model_call_started(&session, &executing_task, &metadata, next_sequence_no)
            .await?;
        let visible_tool_resolution = runtime
            .resolve_model_call_visible_tools(prompt_mode)
            .await?;
        if ModelCallStartOrchestrator::requires_tool_capability(
            &visible_tool_resolution,
            model_supports_tools,
        ) {
            let normalized = ModelCallStartOrchestrator::unsupported_tools_error(&metadata);
            runtime
                .fail_unsupported_model_call_tools(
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
