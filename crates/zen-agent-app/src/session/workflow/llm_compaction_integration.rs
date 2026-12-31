use anyhow::Result;
use async_trait::async_trait;
use std::sync::Arc;
use time::OffsetDateTime;
use zen_agent_domain::{
    CompactionCheckpointId, CompressionLayer, LlmCompactionAttemptId, LlmCompactionAttemptRecord,
    LlmCompactionAttemptState, LlmCompactionBreakerPolicy, LlmCompactionBreakerReason,
    LlmCompactionMode, LlmCompactionPolicy, LlmCompactionValidationFailure, SessionId,
};
use zen_agent_ports::ChatModelPort;
use zen_agent_ports::ContextProjectionStorePort;

use crate::session::context_planning::estimator::{
    CharFallbackContextUnitEstimator, ContextUnitEstimator,
};
use crate::session::workflow::compression::{
    deterministic_compaction_summary, stub_llm_compaction_summary, CompactionSummarizerRequest,
    CompactionSummarizerResult,
};
use crate::session::workflow::llm_compaction_breaker::{
    apply_llm_compaction_attempt, plan_llm_compaction_attempt, LlmCompactionAttemptDisposition,
};

#[async_trait]
pub trait LlmCompactionSummarizer: Send + Sync {
    async fn summarize(
        &self,
        request: CompactionSummarizerRequest,
    ) -> Result<CompactionSummarizerResult>;
}

#[derive(Debug, Clone, Default)]
pub struct DeterministicCompactionSummarizer;

#[async_trait]
impl LlmCompactionSummarizer for DeterministicCompactionSummarizer {
    async fn summarize(
        &self,
        request: CompactionSummarizerRequest,
    ) -> Result<CompactionSummarizerResult> {
        deterministic_compaction_summary(&request)
    }
}

#[derive(Debug, Clone)]
pub struct StubLlmCompactionSummarizer {
    output: String,
}

impl StubLlmCompactionSummarizer {
    pub fn new(output: impl Into<String>) -> Self {
        Self {
            output: output.into(),
        }
    }
}

#[async_trait]
impl LlmCompactionSummarizer for StubLlmCompactionSummarizer {
    async fn summarize(
        &self,
        request: CompactionSummarizerRequest,
    ) -> Result<CompactionSummarizerResult> {
        stub_llm_compaction_summary(&request, &self.output)
    }
}

pub struct ChatModelLlmCompactionSummarizer<'a> {
    chat_model: &'a dyn ChatModelPort,
    token_owner: Option<zen_agent_domain::UserId>,
}

impl<'a> ChatModelLlmCompactionSummarizer<'a> {
    pub fn new(chat_model: &'a dyn ChatModelPort) -> Self {
        Self {
            chat_model,
            token_owner: None,
        }
    }
}

#[derive(Clone)]
pub struct OwnedChatModelLlmCompactionSummarizer {
    chat_model: Arc<dyn ChatModelPort>,
    token_owner: Option<zen_agent_domain::UserId>,
}

impl OwnedChatModelLlmCompactionSummarizer {
    pub fn new(chat_model: Arc<dyn ChatModelPort>) -> Self {
        Self {
            chat_model,
            token_owner: None,
        }
    }
    pub fn for_owner(chat_model: Arc<dyn ChatModelPort>, owner: zen_agent_domain::UserId) -> Self {
        Self {
            chat_model,
            token_owner: Some(owner),
        }
    }
}

#[async_trait]
impl LlmCompactionSummarizer for OwnedChatModelLlmCompactionSummarizer {
    async fn summarize(
        &self,
        request: CompactionSummarizerRequest,
    ) -> Result<CompactionSummarizerResult> {
        ChatModelLlmCompactionSummarizer {
            chat_model: self.chat_model.as_ref(),
            token_owner: self.token_owner,
        }
        .summarize(request)
        .await
    }
}

// Transcript and tool policies cap the source payload. A reactive retry caps
// the entire auxiliary request, including the wrapper and protocol reserve.
fn summary_request(
    request: &CompactionSummarizerRequest,
) -> Result<(zen_agent_domain::ChatCompletionRequest, u32)> {
    let source = request.source_summaries.join("\n");
    let estimator = CharFallbackContextUnitEstimator;
    anyhow::ensure!(
        estimator.estimate_text(&source) <= request.max_input_units
            && !crate::session::workflow::frontier::contains_secret_like(&source),
        "compaction.source_rejected"
    );
    let prompt = format!(
        "COMPACTION SUMMARIZER REQUEST\nlayer={}\nsource_range={}..{}\nretention_policy={}\ndropped_policy={}\nmax_output_units={}\nmodel_label={}\nsource_summaries:\n{}",
        request.layer.as_str(),
        request.source_sequence_start,
        request.source_sequence_end,
        request.retention_policy,
        request.dropped_policy,
        request.max_output_units,
        request.model_label.as_deref().unwrap_or("unspecified"),
        source
    );
    let chat = zen_agent_domain::ChatCompletionRequest {
        messages: vec![
            zen_agent_domain::ModelMessage::system(
                "Summarize only the provided bounded context. Do not request tools.",
            ),
            zen_agent_domain::ModelMessage::user(prompt),
        ],
        tools: Vec::new(),
    };
    let units = estimator.estimate_request(&chat, 128).total_input_units;
    anyhow::ensure!(
        matches!(
            request.layer,
            CompressionLayer::PromptReplay | CompressionLayer::ToolOutputCompaction
        ) || units <= request.max_input_units,
        "compaction.input_budget"
    );
    Ok((chat, units))
}

#[async_trait]
impl LlmCompactionSummarizer for ChatModelLlmCompactionSummarizer<'_> {
    async fn summarize(
        &self,
        request: CompactionSummarizerRequest,
    ) -> Result<CompactionSummarizerResult> {
        request.validate()?;
        let (chat, estimated_input) = summary_request(&request)?;
        let route = self.chat_model.primary_route();
        anyhow::ensure!(
            route.max_context_units.is_none_or(|window| {
                u64::from(estimated_input) + u64::from(request.max_output_units)
                    <= u64::from(window)
            }),
            "compaction.route_budget"
        );
        let id = uuid::Uuid::new_v4().to_string();
        let mut attempt = zen_agent_ports::ModelAttemptContext::for_route(
            &id,
            format!("compaction:{id}"),
            1,
            1,
            None,
            &route,
        );
        attempt.token_owner = self.token_owner;
        attempt.approved_route_fingerprint = self.chat_model.delegated_route_fingerprint(None)?;
        let response = if self.chat_model.supports_bounded_attempts() {
            self.chat_model
                .complete_bounded_attempt(chat, &attempt, request.max_output_units)
                .await?
        } else {
            // Older custom models only implement the original completion port.
            self.chat_model
                .complete_attempt_with_usage(chat, &attempt)
                .await?
        };
        let input_units = response
            .usage
            .as_ref()
            .and_then(|usage| usage.input_tokens)
            .filter(|units| *units > 0)
            .unwrap_or(estimated_input);
        let (summary_text, requested_tool_call) = match response.completion.outcome {
            zen_agent_domain::ChatCompletionOutcome::FinalAssistantMessage {
                assistant_message,
            } => (
                assistant_message.content,
                !assistant_message.tool_calls.is_empty(),
            ),
            zen_agent_domain::ChatCompletionOutcome::ToolCalls { .. } => (String::new(), true),
        };
        let estimated_output = CharFallbackContextUnitEstimator.estimate_text(&summary_text);
        let output_units = response
            .usage
            .and_then(|usage| usage.output_tokens)
            .filter(|units| *units > 0)
            .unwrap_or(estimated_output);
        let mut result = CompactionSummarizerResult {
            mode: LlmCompactionMode::LlmAssisted,
            attempt_state: LlmCompactionAttemptState::Succeeded,
            summary_text,
            retained_fact_count: request.source_summaries.len(),
            dropped_noise_count: 1,
            input_units,
            output_units,
            provider_label: Some(route.provider),
            model_label: Some(route.model),
            fallback_reason: None,
            validation_failure: None,
            requested_tool_call,
        };
        // The checkpoint format cannot represent expansion. Validate the
        // complete response before any text is passed to the renderer.
        let limit = request.max_output_units.min(input_units);
        let validation = if requested_tool_call {
            Err(LlmCompactionValidationFailure::ToolCallRequested)
        } else if estimated_output > limit || result.summary_text.len() > 2 * 1024 {
            Err(LlmCompactionValidationFailure::OutputOversize)
        } else {
            result.validate(limit)
        };
        if let Err(failure) = validation {
            result = fallback_result(
                &request,
                input_units,
                failure.as_str(),
                Some(failure),
                deterministic_compaction_summary(&request)?.summary_text,
            );
        }
        Ok(result)
    }
}

pub struct ApplyLlmCompactionInput<'a> {
    pub session_id: SessionId,
    pub decision_layer: CompressionLayer,
    pub checkpoint_id: Option<CompactionCheckpointId>,
    pub deterministic_summary_text: String,
    pub summarizer_request: CompactionSummarizerRequest,
    pub policy: &'a LlmCompactionPolicy,
    pub breaker_policy: &'a LlmCompactionBreakerPolicy,
    pub provider_label: Option<String>,
    pub model_label: Option<String>,
    pub now: OffsetDateTime,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApplyLlmCompactionOutput {
    pub summary_text: String,
    pub mode: LlmCompactionMode,
    pub attempt_id: Option<LlmCompactionAttemptId>,
    pub fallback_reason: Option<String>,
    pub validation_failure: Option<LlmCompactionValidationFailure>,
}

pub async fn apply_llm_compaction_summary<P, S>(
    store: &P,
    summarizer: &S,
    input: ApplyLlmCompactionInput<'_>,
) -> Result<ApplyLlmCompactionOutput>
where
    P: ContextProjectionStorePort + ?Sized,
    S: LlmCompactionSummarizer + ?Sized,
{
    input.policy.validate()?;
    input.breaker_policy.validate()?;
    input.summarizer_request.validate()?;

    // Previously persisted checkpoint metadata can predate today's checks.
    // Screen the exact joined source before recording any provider attempt.
    if !input.policy.enabled
        || input.summarizer_request.max_input_units > input.policy.max_input_units
        || input.summarizer_request.max_output_units > input.policy.max_output_units
    {
        return Ok(deterministic_output(input.deterministic_summary_text));
    }
    let Ok((_, estimated_input)) = summary_request(&input.summarizer_request) else {
        return Ok(deterministic_output(input.deterministic_summary_text));
    };

    let current = store.get_llm_compaction_breaker(&input.session_id).await?;
    let plan = plan_llm_compaction_attempt(
        input.policy,
        input.breaker_policy,
        current.as_ref(),
        input.session_id.clone(),
        input.now,
    )?;
    store
        .upsert_llm_compaction_breaker(plan.breaker.clone())
        .await?;

    if matches!(
        plan.disposition,
        LlmCompactionAttemptDisposition::SkipDisabled | LlmCompactionAttemptDisposition::SkipOpen
    ) {
        return Ok(ApplyLlmCompactionOutput {
            summary_text: input.deterministic_summary_text,
            mode: LlmCompactionMode::Fallback,
            attempt_id: None,
            fallback_reason: plan.fallback_reason,
            validation_failure: None,
        });
    }

    let result = match summarizer.summarize(input.summarizer_request.clone()).await {
        Ok(result) => result,
        Err(_) => fallback_result(
            &input.summarizer_request,
            estimated_input,
            "provider_unavailable",
            None,
            input.deterministic_summary_text.clone(),
        ),
    };
    let result = match result.validate(input.summarizer_request.max_output_units) {
        Ok(()) => result,
        Err(failure) => fallback_result(
            &input.summarizer_request,
            estimated_input,
            failure.as_str(),
            Some(failure),
            input.deterministic_summary_text.clone(),
        ),
    };

    let breaker_reason = if result.fallback_reason.as_deref() == Some("provider_unavailable") {
        Some(LlmCompactionBreakerReason::ProviderUnavailable)
    } else {
        None
    };
    let attempt = LlmCompactionAttemptRecord::new(
        input.session_id,
        input.decision_layer,
        result.mode,
        result.provider_label.clone().or(input.provider_label),
        result.model_label.clone().or(input.model_label),
        result.input_units,
        result.output_units,
        result.attempt_state,
        result.fallback_reason.clone(),
        result.validation_failure,
        breaker_reason,
        None,
        input.checkpoint_id,
    )?;
    let attempt = store.insert_llm_compaction_attempt(attempt).await?;
    let next_breaker =
        apply_llm_compaction_attempt(input.breaker_policy, &plan.breaker, &attempt, input.now)?;
    store.upsert_llm_compaction_breaker(next_breaker).await?;

    Ok(ApplyLlmCompactionOutput {
        summary_text: result.summary_text,
        mode: result.mode,
        attempt_id: Some(attempt.attempt_id),
        fallback_reason: result.fallback_reason,
        validation_failure: result.validation_failure,
    })
}

fn deterministic_output(summary_text: String) -> ApplyLlmCompactionOutput {
    ApplyLlmCompactionOutput {
        summary_text,
        mode: LlmCompactionMode::Deterministic,
        attempt_id: None,
        fallback_reason: None,
        validation_failure: None,
    }
}

fn fallback_result(
    request: &CompactionSummarizerRequest,
    input_units: u32,
    fallback_reason: &str,
    validation_failure: Option<LlmCompactionValidationFailure>,
    deterministic_summary_text: String,
) -> CompactionSummarizerResult {
    CompactionSummarizerResult {
        mode: LlmCompactionMode::Fallback,
        attempt_state: LlmCompactionAttemptState::FellBack,
        summary_text: deterministic_summary_text,
        input_units,
        // No model-generated text survived validation.
        output_units: 0,
        provider_label: request.provider_label.clone(),
        model_label: request.model_label.clone(),
        fallback_reason: Some(fallback_reason.to_owned()),
        validation_failure,
        retained_fact_count: request.source_summaries.len(),
        dropped_noise_count: 0,
        requested_tool_call: false,
    }
}

#[cfg(test)]
mod provider_accounting {
    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering};
    use zen_agent_domain::{
        ChatCompletionOutcome, ChatCompletionRequest, ChatCompletionResult, ModelMessage, UserId,
    };
    use zen_agent_ports::{ChatCompletionWithUsage, ModelAttemptContext, NormalizedProviderUsage};

    #[derive(Default)]
    struct Model {
        cap: AtomicU32,
    }

    #[async_trait]
    impl ChatModelPort for Model {
        fn supports_bounded_attempts(&self) -> bool {
            true
        }

        async fn complete(&self, _: ChatCompletionRequest) -> Result<ChatCompletionResult> {
            anyhow::bail!("missing output limit")
        }

        async fn complete_bounded_attempt(
            &self,
            request: ChatCompletionRequest,
            attempt: &ModelAttemptContext,
            max_output_tokens: u32,
        ) -> Result<ChatCompletionWithUsage> {
            assert_eq!(attempt.token_owner, Some(UserId::local_single_user()));
            assert!(request.tools.is_empty());
            assert_eq!(self.cap.swap(max_output_tokens, Ordering::SeqCst), 0);
            Ok(ChatCompletionWithUsage {
                completion: ChatCompletionResult {
                    outcome: ChatCompletionOutcome::FinalAssistantMessage {
                        assistant_message: ModelMessage::assistant("retained"),
                    },
                },
                usage: Some(NormalizedProviderUsage {
                    input_tokens: Some(243),
                    output_tokens: Some(3),
                    total_tokens: Some(246),
                }),
            })
        }
    }

    #[tokio::test]
    async fn auxiliary_summary_honors_limits_and_uses_provider_accounting() -> Result<()> {
        let model = Arc::new(Model::default());
        let summarizer = OwnedChatModelLlmCompactionSummarizer::for_owner(
            model.clone(),
            UserId::local_single_user(),
        );
        let mut request = CompactionSummarizerRequest {
            layer: CompressionLayer::ReactiveRetryCompaction,
            source_sequence_start: 1,
            source_sequence_end: 2,
            source_summaries: vec!["earlier event".into()],
            retention_policy: "keep task".into(),
            dropped_policy: "omit noise".into(),
            max_input_units: 64,
            max_output_units: 32,
            provider_label: None,
            model_label: None,
        };

        assert!(summarizer.summarize(request.clone()).await.is_err());
        assert_eq!(model.cap.load(Ordering::SeqCst), 0);
        request.max_input_units = 1024;
        let result = summarizer.summarize(request).await?;
        assert_eq!(model.cap.load(Ordering::SeqCst), 32);
        assert_eq!((result.input_units, result.output_units), (243, 3));
        assert_eq!(result.provider_label.as_deref(), Some("configured"));
        assert_eq!(result.summary_text, "retained");
        Ok(())
    }
}
