use anyhow::{Error, Result};
use async_trait::async_trait;
use zen_agent_domain::{
    ChatCompletionRequest, ChatCompletionResult, CompactionCheckpointRecord, ModelMessage,
    NormalizedProviderError, ReactiveRetryAttemptRecordedPayload, SessionRecord, TaskEventRecord,
    TaskRecord, ToolSpec,
};
use zen_agent_ports::ChatModelCapabilityMetadata;

use crate::session::workflow::compression::PreparedReactiveRetryCompaction;

pub(crate) struct ModelCompletionRetryInput {
    pub session: SessionRecord,
    pub executing_task: TaskRecord,
    pub messages: Vec<ModelMessage>,
    pub metadata: ChatModelCapabilityMetadata,
    pub tools: Vec<ToolSpec>,
}

#[async_trait(?Send)]
pub(crate) trait ModelCompletionRetryRuntimePort {
    async fn execute_model_completion_request(
        &self,
        session: &SessionRecord,
        executing_task: &TaskRecord,
        next_sequence_no: &mut i64,
        metadata: &ChatModelCapabilityMetadata,
        request: ChatCompletionRequest,
    ) -> Result<ChatCompletionResult>;

    async fn record_provider_error_classified(
        &self,
        session: &SessionRecord,
        executing_task: &TaskRecord,
        next_sequence_no: &mut i64,
        metadata: &ChatModelCapabilityMetadata,
        normalized: &NormalizedProviderError,
    ) -> Result<()>;

    async fn fail_model_completion_task(
        &self,
        executing_task: TaskRecord,
        task_events: &mut Vec<TaskEventRecord>,
    );

    async fn latest_reactive_retry_checkpoint(
        &self,
        session: &SessionRecord,
    ) -> Option<CompactionCheckpointRecord>;

    fn prepare_reactive_retry_compaction(
        &self,
        session: &SessionRecord,
        executing_task: &TaskRecord,
        normalized: &NormalizedProviderError,
        latest_checkpoint: Option<&CompactionCheckpointRecord>,
        messages: &[ModelMessage],
    ) -> Result<PreparedReactiveRetryCompaction>;

    async fn apply_reactive_retry_compaction(
        &self,
        session: &SessionRecord,
        prepared_retry: &mut PreparedReactiveRetryCompaction,
    ) -> Result<()>;

    async fn store_reactive_retry_checkpoint(
        &self,
        prepared_retry: &PreparedReactiveRetryCompaction,
    );

    async fn record_reactive_retry_attempt(
        &self,
        session: &SessionRecord,
        next_sequence_no: &mut i64,
        payload: ReactiveRetryAttemptRecordedPayload,
    ) -> Result<()>;

    async fn record_retry_model_call_started(
        &self,
        session: &SessionRecord,
        executing_task: &TaskRecord,
        next_sequence_no: &mut i64,
        metadata: &ChatModelCapabilityMetadata,
    ) -> Result<()>;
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
        R: ModelCompletionRetryRuntimePort,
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
                runtime
                    .record_provider_error_classified(
                        &session,
                        &executing_task,
                        next_sequence_no,
                        &metadata,
                        &normalized,
                    )
                    .await?;
                if !ModelCompletionRetryOrchestrator::should_reactive_retry(&normalized) {
                    runtime
                        .fail_model_completion_task(executing_task, task_events)
                        .await;
                    return Err(error);
                }

                let latest_checkpoint = runtime.latest_reactive_retry_checkpoint(&session).await;
                let mut prepared_retry = runtime.prepare_reactive_retry_compaction(
                    &session,
                    &executing_task,
                    &normalized,
                    latest_checkpoint.as_ref(),
                    &messages,
                )?;
                runtime
                    .apply_reactive_retry_compaction(&session, &mut prepared_retry)
                    .await?;
                runtime
                    .store_reactive_retry_checkpoint(&prepared_retry)
                    .await;
                runtime
                    .record_reactive_retry_attempt(
                        &session,
                        next_sequence_no,
                        prepared_retry.prepared_payload.clone(),
                    )
                    .await?;
                runtime
                    .record_retry_model_call_started(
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
        R: ModelCompletionRetryRuntimePort,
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
                runtime
                    .record_reactive_retry_attempt(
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
                runtime
                    .record_provider_error_classified(
                        session,
                        &executing_task,
                        next_sequence_no,
                        &metadata,
                        &retry_normalized,
                    )
                    .await?;
                runtime
                    .record_reactive_retry_attempt(
                        session,
                        next_sequence_no,
                        prepared_retry.result_payload("failed"),
                    )
                    .await?;
                runtime
                    .fail_model_completion_task(executing_task, task_events)
                    .await;
                Err(retry_error)
            }
        }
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
}
