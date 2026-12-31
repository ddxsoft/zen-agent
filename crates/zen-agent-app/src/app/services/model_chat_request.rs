use anyhow::{anyhow, Result};
use async_trait::async_trait;
use tokio_stream::StreamExt;
use zen_agent_domain::{
    ChatCompletionOutcome, ChatCompletionRequest, ChatCompletionResult, ChatModelStreamEvent,
    ModelMessage, ModelOutputEvidence, ModelToolCall, NormalizedProviderError,
    ProviderUsageEstimateEvidence, RuntimeEventKind, SessionId, SessionRecord, TaskRecord,
    ToolNameProjectionSnapshot, ToolNameResolutionDisposition,
};
use zen_agent_ports::{
    ChatCompletionWithUsage, ChatModelCapabilityMetadata, ChatModelStream, ModelAttemptContext,
    ModelDispatchAuthorization, NormalizedProviderUsage,
};

use crate::{
    channel::workflow::stream::{ChannelStreamSupervisorOutcome, ChannelStreamSupervisorSession},
    session::{
        context_planning::estimator::{CharFallbackContextUnitEstimator, ContextUnitEstimator},
        workflow::{
            prompt_execution::PromptExecutionWorkflow, skill_attachment::SkillAttachmentResolution,
        },
    },
};

pub(crate) struct PendingSkillDecision<'a> {
    pub session: &'a SessionRecord,
    pub task: &'a TaskRecord,
    pub resolution: &'a SkillAttachmentResolution,
    pub slots: &'a [usize],
    pub recorded: &'a mut bool,
}

pub(crate) struct ModelChatRequestInput<'a> {
    pub session_id: SessionId,
    pub task_id: String,
    pub turn_id: String,
    pub metadata: ChatModelCapabilityMetadata,
    pub request: ChatCompletionRequest,
    pub attempt: ModelAttemptContext,
    pub tool_name_projection: ToolNameProjectionSnapshot,
    pub buffer_assistant_output: bool,
    pub bounded_output_tokens: Option<u32>,
    pub authorize_bounded_dispatch: Option<ModelDispatchAuthorization<'a>>,
    pub pending_skills: Option<PendingSkillDecision<'a>>,
}

#[derive(Debug)]
pub(crate) struct ModelChatAttemptFailure {
    pub source: anyhow::Error,
    pub evidence: ModelOutputEvidence,
    pub partial_text: String,
    pub completed_tool_calls: Vec<ModelToolCall>,
}

impl std::fmt::Display for ModelChatAttemptFailure {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            formatter,
            "{}; visible_text_units={}; completed_tool_calls={}; incomplete_tool_fragment={}",
            self.source,
            self.evidence.visible_text_units,
            self.evidence.completed_tool_calls,
            self.evidence.incomplete_tool_fragment
        )
    }
}

impl std::error::Error for ModelChatAttemptFailure {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(self.source.as_ref())
    }
}

#[async_trait]
pub(crate) trait ModelChatRequestRuntimePort: Sync {
    fn model_supports_streaming(&self) -> bool;

    async fn record_dispatched_skills(
        &self,
        decision: PendingSkillDecision<'_>,
        attempt: &ModelAttemptContext,
        next_sequence_no: &mut i64,
    ) -> Result<()>;

    async fn complete_model_request(
        &self,
        request: ChatCompletionRequest,
        attempt: &ModelAttemptContext,
        authorize: Option<ModelDispatchAuthorization<'_>>,
    ) -> Result<ChatCompletionWithUsage>;

    async fn complete_bounded_model_request(
        &self, _request: ChatCompletionRequest, _attempt: &ModelAttemptContext, _max_output: u32,
        _authorize: Option<ModelDispatchAuthorization<'_>>,
    ) -> Result<ChatCompletionWithUsage> {
        anyhow::bail!("subagent.model_route_unavailable")
    }

    async fn stream_model_request(
        &self,
        request: ChatCompletionRequest,
        attempt: &ModelAttemptContext,
        authorize: Option<ModelDispatchAuthorization<'_>>,
    ) -> Result<ChatModelStream>;

    async fn record_stream_assistant_delta(
        &self,
        session_id: &SessionId,
        task_id: &str,
        turn_id: &str,
        next_sequence_no: &mut i64,
        delta: String,
        delta_index: u32,
    ) -> Result<()>;

    async fn record_stream_assistant_thinking_delta(
        &self,
        session_id: &SessionId,
        task_id: &str,
        next_sequence_no: &mut i64,
        delta: String,
        delta_index: u32,
    ) -> Result<()>;

    async fn record_stream_provider_usage(
        &self,
        session_id: &SessionId,
        task_id: &str,
        next_sequence_no: &mut i64,
        metadata: &ChatModelCapabilityMetadata,
        calibration_estimate: &ProviderUsageEstimateEvidence,
        input_tokens: Option<u32>,
        output_tokens: Option<u32>,
        total_tokens: Option<u32>,
    ) -> Result<()>;

    async fn begin_channel_stream_supervisor(
        &self,
        session_id: &SessionId,
        task_id: &str,
    ) -> Result<Option<ChannelStreamSupervisorSession>>;

    async fn finalize_channel_stream_supervisor(
        &self,
        supervisor: ChannelStreamSupervisorSession,
        final_text: String,
    ) -> Result<ChannelStreamSupervisorOutcome>;

    async fn abandon_channel_stream_supervisor(
        &self,
        supervisor: ChannelStreamSupervisorSession,
    ) -> Result<ChannelStreamSupervisorOutcome>;
}

#[async_trait]
pub(crate) trait ModelChatRequestEventRecorderPort: Sync {
    async fn append_model_chat_runtime_event(
        &self,
        session_id: &SessionId,
        next_sequence_no: &mut i64,
        event_kind: RuntimeEventKind,
        payload_json: String,
    ) -> Result<()>;
}

pub(crate) struct ModelChatRequestService;

// Construct this only for a dispatch with work to commit. The mutable event
// cursor returns to the stream processor after admission, before the first delta.
fn dispatch_authorization<'a>(
    runtime: &'a impl ModelChatRequestRuntimePort,
    attempt: &'a ModelAttemptContext,
    next_sequence_no: &'a mut i64,
    prior: Option<ModelDispatchAuthorization<'a>>,
    pending: Option<PendingSkillDecision<'a>>,
) -> Option<ModelDispatchAuthorization<'a>> {
    let Some(decision) = pending else {
        return prior;
    };
    Some(Box::pin(async move {
        if let Some(authorize) = prior {
            authorize.await?;
        }
        runtime
            .record_dispatched_skills(decision, attempt, next_sequence_no)
            .await
    }))
}

fn validated_completed_tool_call(
    projection: &ToolNameProjectionSnapshot,
    mut tool_call: ModelToolCall,
) -> Option<ModelToolCall> {
    if !serde_json::from_str::<serde_json::Value>(&tool_call.arguments_json)
        .is_ok_and(|value| value.is_object())
    {
        return None;
    }
    let resolution = projection.resolve_returned_name(&tool_call.tool_name);
    if resolution.disposition == ToolNameResolutionDisposition::Unresolved {
        return None;
    }
    tool_call.tool_name = resolution.canonical_or_raw_name;
    Some(tool_call)
}

impl ModelChatRequestService {
    pub(crate) async fn execute_chat_model_request<R>(
        runtime: &R,
        input: ModelChatRequestInput<'_>,
        next_sequence_no: &mut i64,
    ) -> Result<ChatCompletionResult>
    where
        R: ModelChatRequestRuntimePort,
    {
        let effective_metadata = ChatModelCapabilityMetadata {
            provider: input.attempt.route.provider.clone(),
            model: input.attempt.route.model.clone(),
            streaming_state: input.metadata.streaming_state.clone(),
            streaming_unsupported_reason: input.metadata.streaming_unsupported_reason.clone(),
            tool_calls_state: input.metadata.tool_calls_state.clone(),
            tool_calls_unsupported_reason: input.metadata.tool_calls_unsupported_reason.clone(),
            max_context_units: input.attempt.route.max_context_units,
        };
        let request_estimate = CharFallbackContextUnitEstimator.estimate_request(&input.request, 0);
        let calibration_estimate = ProviderUsageEstimateEvidence {
            provider_id: effective_metadata.provider.clone(),
            model_id: effective_metadata.model.clone(),
            estimator_revision: request_estimate.estimator_revision,
            invocation_id: input.attempt.identity.attempt_id.clone(),
            estimated_input_units: request_estimate.total_input_units,
        };
        if input.bounded_output_tokens.is_some()
            || !input.attempt.route.supports_streaming
            || !runtime.model_supports_streaming()
        {
            let completed = {
                let authorize = dispatch_authorization(
                    runtime,
                    &input.attempt,
                    next_sequence_no,
                    input.authorize_bounded_dispatch,
                    input.pending_skills,
                );
                match input.bounded_output_tokens {
                    Some(cap) => {
                        runtime
                            .complete_bounded_model_request(
                                input.request,
                                &input.attempt,
                                cap,
                                authorize,
                            )
                            .await?
                    }
                    None => {
                        runtime
                            .complete_model_request(input.request, &input.attempt, authorize)
                            .await?
                    }
                }
            };
            if let Some(usage) = completed.usage {
                runtime
                    .record_stream_provider_usage(
                        &input.session_id,
                        &input.task_id,
                        next_sequence_no,
                        &effective_metadata,
                        &calibration_estimate,
                        usage.input_tokens,
                        usage.output_tokens,
                        usage.total_tokens,
                    )
                    .await?;
            }
            return Ok(completed.completion);
        }

        let ModelChatRequestInput {
            session_id,
            task_id,
            attempt,
            turn_id,
            metadata: _,
            request,
            tool_name_projection,
            buffer_assistant_output,
            bounded_output_tokens: _,
            authorize_bounded_dispatch,
            pending_skills,
        } = input;
        let mut stream = {
            let authorize = dispatch_authorization(
                runtime,
                &attempt,
                next_sequence_no,
                authorize_bounded_dispatch,
                pending_skills,
            );
            runtime
                .stream_model_request(request, &attempt, authorize)
                .await?
        };
        let mut channel_stream_supervisor = if buffer_assistant_output {
            None
        } else {
            runtime
                .begin_channel_stream_supervisor(&session_id, &task_id)
                .await?
        };
        let mut assistant_text = String::new();
        let mut text_delta_index = 0_u32;
        let mut thinking_delta_index = 0_u32;
        let mut tool_calls = Vec::<ModelToolCall>::new();
        let mut active_tool_call_id: Option<String> = None;
        let mut active_tool_call_name: Option<String> = None;
        let mut active_tool_call_arguments = String::new();
        let mut provider_usage: Option<NormalizedProviderUsage> = None;

        let stream_result: Result<()> = async {
            loop {
                let next_event = tokio::time::timeout(attempt.stream_idle_timeout, stream.next())
                    .await
                    .map_err(|_| {
                        NormalizedProviderError::timeout(format!(
                            "model stream idle timeout after {} ms",
                            attempt.stream_idle_timeout.as_millis()
                        ))
                    })?;
                let Some(event) = next_event else {
                    break;
                };
                match event? {
                    ChatModelStreamEvent::MessageStarted => {}
                    ChatModelStreamEvent::AssistantTextDelta { delta } => {
                        if buffer_assistant_output {
                            anyhow::ensure!(
                                assistant_text.len().saturating_add(delta.len())
                                    <= crate::retrieval::research_evidence::MAX_DRAFT_BYTES,
                                "research.citation_invalid"
                            );
                            assistant_text.push_str(&delta);
                            continue;
                        }
                        let recorded_at = time::OffsetDateTime::now_utc();
                        runtime
                            .record_stream_assistant_delta(
                                &session_id,
                                &task_id,
                                &turn_id,
                                next_sequence_no,
                                delta.clone(),
                                text_delta_index,
                            )
                            .await?;
                        text_delta_index += 1;
                        assistant_text.push_str(&delta);
                        if let Some(supervisor) = channel_stream_supervisor.as_mut() {
                            supervisor.push_delta(delta.clone(), recorded_at).await?;
                        }
                    }
                    ChatModelStreamEvent::ThinkingDelta { delta } => {
                        if buffer_assistant_output {
                            continue;
                        }
                        runtime
                            .record_stream_assistant_thinking_delta(
                                &session_id,
                                &task_id,
                                next_sequence_no,
                                delta,
                                thinking_delta_index,
                            )
                            .await?;
                        thinking_delta_index += 1;
                    }
                    ChatModelStreamEvent::ToolCallStarted { id, name } => {
                        active_tool_call_id = Some(id);
                        active_tool_call_name = Some(name);
                        active_tool_call_arguments.clear();
                    }
                    ChatModelStreamEvent::ToolCallArgumentsDelta { id, delta } => {
                        if active_tool_call_id.as_deref() == Some(id.as_str()) {
                            active_tool_call_arguments.push_str(&delta);
                        }
                    }
                    ChatModelStreamEvent::ToolCallEnded { id } => {
                        if active_tool_call_id.as_deref() == Some(id.as_str()) {
                            let tool_name = active_tool_call_name.take().ok_or_else(|| {
                                anyhow!("streamed tool call ended without tool name")
                            })?;
                            let arguments_json = active_tool_call_arguments.clone();
                            active_tool_call_id = None;
                            active_tool_call_arguments.clear();
                            if let Some(tool_call) = validated_completed_tool_call(
                                &tool_name_projection,
                                ModelToolCall {
                                    tool_call_id: id,
                                    tool_name,
                                    arguments_json,
                                },
                            ) {
                                tool_calls.push(tool_call);
                            }
                        }
                    }
                    ChatModelStreamEvent::ToolCallsReady {
                        tool_calls: ready_tool_calls,
                    } => {
                        tool_calls.extend(ready_tool_calls.into_iter().filter_map(|tool_call| {
                            validated_completed_tool_call(&tool_name_projection, tool_call)
                        }));
                    }
                    ChatModelStreamEvent::Usage {
                        input_tokens,
                        output_tokens,
                        total_tokens,
                    } => {
                        provider_usage = Some(NormalizedProviderUsage {
                            input_tokens,
                            output_tokens,
                            total_tokens,
                        });
                    }
                    ChatModelStreamEvent::MessageEnded { .. } => {}
                }
            }
            Ok(())
        }
        .await;
        let usage_record_result = match provider_usage {
            Some(usage) => {
                runtime
                    .record_stream_provider_usage(
                        &session_id,
                        &task_id,
                        next_sequence_no,
                        &effective_metadata,
                        &calibration_estimate,
                        usage.input_tokens,
                        usage.output_tokens,
                        usage.total_tokens,
                    )
                    .await
            }
            None => Ok(()),
        };
        if let Err(error) = stream_result {
            if let Some(supervisor) = channel_stream_supervisor.take() {
                let _ = runtime.abandon_channel_stream_supervisor(supervisor).await;
            }
            let failure = ModelChatAttemptFailure {
                source: error,
                evidence: ModelOutputEvidence {
                    visible_text_units: if buffer_assistant_output { 0 } else { assistant_text.chars().count() },
                    completed_tool_calls: tool_calls.len(),
                    incomplete_tool_fragment: active_tool_call_id.is_some(),
                },
                partial_text: if buffer_assistant_output { String::new() } else { assistant_text },
                completed_tool_calls: tool_calls,
            };
            return Err(failure.into());
        }
        usage_record_result?;

        if let Some(supervisor) = channel_stream_supervisor.take() {
            runtime
                .finalize_channel_stream_supervisor(supervisor, assistant_text.clone())
                .await?;
        }

        Ok(ModelChatRequestOrchestrator::complete_streamed_response(
            assistant_text,
            tool_calls,
        ))
    }

    pub(crate) async fn record_stream_assistant_delta<R>(
        runtime: &R,
        session_id: &SessionId,
        task_id: &str,
        turn_id: &str,
        next_sequence_no: &mut i64,
        delta: String,
        delta_index: u32,
    ) -> Result<()>
    where
        R: ModelChatRequestEventRecorderPort,
    {
        runtime
            .append_model_chat_runtime_event(
                session_id,
                next_sequence_no,
                RuntimeEventKind::AssistantDelta,
                serde_json::to_string(&PromptExecutionWorkflow::assistant_delta_payload(
                    task_id.to_owned(),
                    turn_id.to_owned(),
                    delta,
                    delta_index,
                    false,
                ))?,
            )
            .await
    }

    pub(crate) async fn record_stream_assistant_thinking_delta<R>(
        runtime: &R,
        session_id: &SessionId,
        task_id: &str,
        next_sequence_no: &mut i64,
        delta: String,
        delta_index: u32,
    ) -> Result<()>
    where
        R: ModelChatRequestEventRecorderPort,
    {
        runtime
            .append_model_chat_runtime_event(
                session_id,
                next_sequence_no,
                RuntimeEventKind::AssistantThinkingDelta,
                serde_json::to_string(&PromptExecutionWorkflow::assistant_thinking_delta_payload(
                    task_id.to_owned(),
                    delta,
                    delta_index,
                ))?,
            )
            .await
    }
}

pub(crate) struct ModelChatRequestOrchestrator;

impl ModelChatRequestOrchestrator {
    pub(crate) fn complete_streamed_response(
        assistant_text: String,
        tool_calls: Vec<ModelToolCall>,
    ) -> ChatCompletionResult {
        if !tool_calls.is_empty() {
            return ChatCompletionResult {
                outcome: ChatCompletionOutcome::ToolCalls { tool_calls },
            };
        }

        ChatCompletionResult {
            outcome: ChatCompletionOutcome::FinalAssistantMessage {
                assistant_message: ModelMessage::assistant(assistant_text),
            },
        }
    }
}
