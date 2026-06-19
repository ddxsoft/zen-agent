use anyhow::{Error, Result};
use async_trait::async_trait;
use zen_agent_domain::{
    ChatCompletionRequest, ChatCompletionResult, CompactionCheckpointId,
    CompactionCheckpointRecord, CompressionLayer, ModelMessage, NormalizedProviderError,
    ReactiveRetryAttemptRecordedPayload, RuntimeEventKind, SessionId, SessionRecord,
    TaskEventRecord, TaskId, TaskRecord, ToolSpec,
};
use zen_agent_ports::ChatModelCapabilityMetadata;

use crate::session::workflow::{
    compression::{
        prepare_reactive_retry_compaction, CompactionSummarizerRequest,
        PreparedReactiveRetryCompaction,
    },
    prompt_execution::PromptExecutionWorkflow,
};

pub(crate) struct ReactiveRetryLlmCompactionConfig {
    pub enabled: bool,
    pub max_input_units: u32,
    pub max_output_units: u32,
    pub provider_label: Option<String>,
    pub model_label: Option<String>,
}

pub(crate) struct ModelCompletionRetryInput {
    pub session: SessionRecord,
    pub executing_task: TaskRecord,
    pub messages: Vec<ModelMessage>,
    pub metadata: ChatModelCapabilityMetadata,
    pub tools: Vec<ToolSpec>,
}

#[async_trait]
pub(crate) trait ModelCompletionRetryRuntimePort: Sync {
    async fn execute_model_completion_request(
        &self,
        session: &SessionRecord,
        executing_task: &TaskRecord,
        next_sequence_no: &mut i64,
        metadata: &ChatModelCapabilityMetadata,
        request: ChatCompletionRequest,
    ) -> Result<ChatCompletionResult>;

    async fn append_completion_retry_runtime_event(
        &self,
        session_id: &SessionId,
        next_sequence_no: &mut i64,
        event_kind: RuntimeEventKind,
        payload_json: String,
    ) -> Result<()>;

    async fn transition_task_failed(
        &self,
        executing_task: TaskRecord,
        reason: &str,
    ) -> Result<Option<TaskRecord>>;

    async fn reload_task_events(&self, task_id: &TaskId) -> Result<Vec<TaskEventRecord>>;

    async fn latest_reactive_retry_checkpoint(
        &self,
        session: &SessionRecord,
    ) -> Option<CompactionCheckpointRecord>;

    fn reactive_retry_llm_compaction_config(&self) -> ReactiveRetryLlmCompactionConfig;

    async fn run_reactive_retry_llm_compaction_summary(
        &self,
        session: &SessionRecord,
        checkpoint_id: Option<CompactionCheckpointId>,
        deterministic_summary: String,
        summarizer_request: CompactionSummarizerRequest,
        stub_summarizer_output: String,
    ) -> Result<String>;

    async fn store_reactive_retry_checkpoint(
        &self,
        prepared_retry: &PreparedReactiveRetryCompaction,
    );
}

pub(crate) struct ModelCompletionRetryService;

impl ModelCompletionRetryService {
    pub(crate) async fn execute_model_completion_with_reactive_retry<R>(
        runtime: &R,
        input: ModelCompletionRetryInput,
        task_events: &mut Vec<TaskEventRecord>,
        next_sequence_no: &mut i64,
    ) -> Result<ChatCompletionResult>
    where
        R: ModelCompletionRetryRuntimePort + ?Sized,
    {
        let ModelCompletionRetryInput {
            session,
            executing_task,
            messages,
            metadata,
            tools,
        } = input;
        let request = ChatCompletionRequest {
            messages: messages.clone(),
            tools: tools.clone(),
        };
        match runtime
            .execute_model_completion_request(
                &session,
                &executing_task,
                next_sequence_no,
                &metadata,
                request,
            )
            .await
        {
            Ok(completion) => Ok(completion),
            Err(error) => {
                let normalized = ModelCompletionRetryOrchestrator::normalize_provider_error(&error);
                Self::record_provider_error_classified(
                    runtime,
                    &session,
                    &executing_task,
                    next_sequence_no,
                    &metadata,
                    &normalized,
                )
                .await?;
                if !ModelCompletionRetryOrchestrator::should_reactive_retry(&normalized) {
                    Self::fail_model_completion_task(runtime, executing_task, task_events).await;
                    return Err(error);
                }

                let latest_checkpoint = runtime.latest_reactive_retry_checkpoint(&session).await;
                let mut prepared_retry = Self::prepare_reactive_retry_compaction(
                    &session,
                    &executing_task,
                    &normalized,
                    latest_checkpoint.as_ref(),
                    &messages,
                )?;
                Self::apply_reactive_retry_compaction(runtime, &session, &mut prepared_retry)
                    .await?;
                runtime
                    .store_reactive_retry_checkpoint(&prepared_retry)
                    .await;
                Self::record_reactive_retry_attempt(
                    runtime,
                    &session,
                    next_sequence_no,
                    prepared_retry.prepared_payload.clone(),
                )
                .await?;
                Self::record_retry_model_call_started(
                    runtime,
                    &session,
                    &executing_task,
                    next_sequence_no,
                    &metadata,
                )
                .await?;

                Self::execute_retry_request(
                    runtime,
                    &session,
                    executing_task,
                    task_events,
                    next_sequence_no,
                    metadata,
                    tools,
                    prepared_retry,
                )
                .await
            }
        }
    }

    async fn execute_retry_request<R>(
        runtime: &R,
        session: &SessionRecord,
        executing_task: TaskRecord,
        task_events: &mut Vec<TaskEventRecord>,
        next_sequence_no: &mut i64,
        metadata: ChatModelCapabilityMetadata,
        tools: Vec<ToolSpec>,
        prepared_retry: PreparedReactiveRetryCompaction,
    ) -> Result<ChatCompletionResult>
    where
        R: ModelCompletionRetryRuntimePort + ?Sized,
    {
        let request = ChatCompletionRequest {
            messages: prepared_retry.retry_messages.clone(),
            tools,
        };
        match runtime
            .execute_model_completion_request(
                session,
                &executing_task,
                next_sequence_no,
                &metadata,
                request,
            )
            .await
        {
            Ok(completion) => {
                Self::record_reactive_retry_attempt(
                    runtime,
                    session,
                    next_sequence_no,
                    prepared_retry.result_payload("succeeded"),
                )
                .await?;
                Ok(completion)
            }
            Err(retry_error) => {
                let retry_normalized =
                    ModelCompletionRetryOrchestrator::normalize_provider_error(&retry_error);
                Self::record_provider_error_classified(
                    runtime,
                    session,
                    &executing_task,
                    next_sequence_no,
                    &metadata,
                    &retry_normalized,
                )
                .await?;
                Self::record_reactive_retry_attempt(
                    runtime,
                    session,
                    next_sequence_no,
                    prepared_retry.result_payload("failed"),
                )
                .await?;
                Self::fail_model_completion_task(runtime, executing_task, task_events).await;
                Err(retry_error)
            }
        }
    }

    pub(crate) async fn record_provider_error_classified<R>(
        runtime: &R,
        session: &SessionRecord,
        executing_task: &TaskRecord,
        next_sequence_no: &mut i64,
        metadata: &ChatModelCapabilityMetadata,
        normalized: &NormalizedProviderError,
    ) -> Result<()>
    where
        R: ModelCompletionRetryRuntimePort + ?Sized,
    {
        runtime
            .append_completion_retry_runtime_event(
                &session.session_id,
                next_sequence_no,
                RuntimeEventKind::ProviderErrorClassified,
                serde_json::to_string(
                    &PromptExecutionWorkflow::provider_error_classified_payload(
                        executing_task.task_id.0.to_string(),
                        metadata.provider.clone(),
                        metadata.model.clone(),
                        normalized,
                    ),
                )?,
            )
            .await
    }

    pub(crate) async fn record_retry_model_call_started<R>(
        runtime: &R,
        session: &SessionRecord,
        executing_task: &TaskRecord,
        next_sequence_no: &mut i64,
        metadata: &ChatModelCapabilityMetadata,
    ) -> Result<()>
    where
        R: ModelCompletionRetryRuntimePort + ?Sized,
    {
        runtime
            .append_completion_retry_runtime_event(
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

    pub(crate) async fn record_reactive_retry_attempt<R>(
        runtime: &R,
        session: &SessionRecord,
        next_sequence_no: &mut i64,
        payload: ReactiveRetryAttemptRecordedPayload,
    ) -> Result<()>
    where
        R: ModelCompletionRetryRuntimePort + ?Sized,
    {
        runtime
            .append_completion_retry_runtime_event(
                &session.session_id,
                next_sequence_no,
                RuntimeEventKind::ReactiveRetryAttemptRecorded,
                serde_json::to_string(&payload)?,
            )
            .await
    }

    pub(crate) async fn fail_model_completion_task<R>(
        runtime: &R,
        executing_task: TaskRecord,
        task_events: &mut Vec<TaskEventRecord>,
    ) where
        R: ModelCompletionRetryRuntimePort + ?Sized,
    {
        if let Ok(Some(updated)) = runtime
            .transition_task_failed(executing_task, "model completion failed")
            .await
        {
            if let Ok(updated_events) = runtime.reload_task_events(&updated.task_id).await {
                *task_events = updated_events;
            }
        }
    }

    fn prepare_reactive_retry_compaction(
        session: &SessionRecord,
        executing_task: &TaskRecord,
        normalized: &NormalizedProviderError,
        latest_checkpoint: Option<&CompactionCheckpointRecord>,
        messages: &[ModelMessage],
    ) -> Result<PreparedReactiveRetryCompaction> {
        prepare_reactive_retry_compaction(
            session.session_id.clone(),
            &executing_task.task_id.0.to_string(),
            &normalized.message,
            latest_checkpoint,
            messages,
        )
    }

    pub(crate) async fn apply_reactive_retry_compaction<R>(
        runtime: &R,
        session: &SessionRecord,
        prepared_retry: &mut PreparedReactiveRetryCompaction,
    ) -> Result<()>
    where
        R: ModelCompletionRetryRuntimePort + ?Sized,
    {
        let config = runtime.reactive_retry_llm_compaction_config();
        if !config.enabled {
            return Ok(());
        }
        let deterministic_summary =
            ModelCompletionRetryOrchestrator::reactive_retry_deterministic_summary(prepared_retry);
        let source_sequence_start = prepared_retry.checkpoint.evidence.source_sequence_start;
        let source_sequence_end = prepared_retry.checkpoint.evidence.source_sequence_end;
        let summarizer_request =
            ModelCompletionRetryOrchestrator::reactive_retry_compaction_summarizer_request(
                source_sequence_start,
                source_sequence_end,
                &deterministic_summary,
                &config,
            );
        let stub_summarizer_output =
            ModelCompletionRetryOrchestrator::reactive_retry_stub_summarizer_output(
                source_sequence_start,
                source_sequence_end,
            );
        let summary_text = runtime
            .run_reactive_retry_llm_compaction_summary(
                session,
                Some(prepared_retry.checkpoint.evidence.checkpoint_id.clone()),
                deterministic_summary.clone(),
                summarizer_request,
                stub_summarizer_output,
            )
            .await?;
        prepared_retry.replace_summary_text(&deterministic_summary, &summary_text);
        Ok(())
    }
}

pub(crate) struct ModelCompletionRetryOrchestrator;

impl ModelCompletionRetryOrchestrator {
    pub(crate) fn normalize_provider_error(error: &Error) -> NormalizedProviderError {
        if let Some(normalized) = error.downcast_ref::<NormalizedProviderError>() {
            return normalized.clone();
        }

        let message = error.to_string();
        if message.contains("missing api key env value") {
            NormalizedProviderError::auth_missing(
                message.rsplit(' ').next().unwrap_or("OPENAI_API_KEY"),
            )
        } else if message.contains("provider auth:") {
            NormalizedProviderError::auth_rejected(401)
        } else if message.contains("provider timeout:") {
            NormalizedProviderError::timeout(message)
        } else if message.contains("provider http:") {
            NormalizedProviderError::http_error(message)
        } else if message.contains("provider schema mismatch:") {
            NormalizedProviderError::schema_mismatch(message)
        } else if message.contains("unsupported provider capability") {
            NormalizedProviderError::unsupported_capability(message)
        } else if NormalizedProviderError::is_prompt_too_long_message(&message) {
            NormalizedProviderError::prompt_too_long(message)
        } else {
            NormalizedProviderError::unknown(message)
        }
    }

    pub(crate) fn should_reactive_retry(normalized: &NormalizedProviderError) -> bool {
        normalized.category == "prompt_too_long"
    }

    pub(crate) fn reactive_retry_deterministic_summary(
        prepared_retry: &PreparedReactiveRetryCompaction,
    ) -> String {
        prepared_retry
            .retry_messages
            .first()
            .and_then(|message| {
                message
                    .content
                    .split("REACTIVE RETRY COMPACTION")
                    .nth(1)
                    .map(|suffix| format!("REACTIVE RETRY COMPACTION{suffix}"))
            })
            .unwrap_or_else(|| "REACTIVE RETRY COMPACTION".to_owned())
    }

    pub(crate) fn reactive_retry_compaction_summarizer_request(
        source_sequence_start: i64,
        source_sequence_end: i64,
        deterministic_summary: &str,
        config: &ReactiveRetryLlmCompactionConfig,
    ) -> CompactionSummarizerRequest {
        CompactionSummarizerRequest {
            layer: CompressionLayer::ReactiveRetryCompaction,
            source_sequence_start,
            source_sequence_end,
            source_summaries: vec![deterministic_summary.to_owned()],
            retention_policy: "retain_checkpoint_context_for_single_retry".to_owned(),
            dropped_policy: "drop_redundant_prompt_context_for_retry".to_owned(),
            max_input_units: config.max_input_units,
            max_output_units: config.max_output_units,
            provider_label: config.provider_label.clone(),
            model_label: config.model_label.clone(),
        }
    }

    pub(crate) fn reactive_retry_stub_summarizer_output(
        source_sequence_start: i64,
        source_sequence_end: i64,
    ) -> String {
        format!(
            "LLM COMPACTION CHECKPOINT\n- layer=reactive_retry_compaction\n- source_range={}..{}\n- source=stub",
            source_sequence_start, source_sequence_end
        )
    }
}
