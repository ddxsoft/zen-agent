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

#[async_trait]
impl LlmCompactionSummarizer for ChatModelLlmCompactionSummarizer<'_> {
    async fn summarize(
        &self,
        request: CompactionSummarizerRequest,
    ) -> Result<CompactionSummarizerResult> {
        let prompt = format!(
            "COMPACTION SUMMARIZER REQUEST\nlayer={}\nsource_range={}..{}\nretention_policy={}\ndropped_policy={}\nmax_output_units={}\nmodel_label={}\nsource_summaries:\n{}",
            request.layer.as_str(),
            request.source_sequence_start,
            request.source_sequence_end,
            request.retention_policy,
            request.dropped_policy,
            request.max_output_units,
            request.model_label.as_deref().unwrap_or("unspecified"),
            request.source_summaries.join("\n")
        );
        let id = uuid::Uuid::new_v4().to_string();
        let mut attempt = zen_agent_ports::ModelAttemptContext::for_route(
            &id,
            format!("compaction:{id}"),
            1,
            1,
            None,
            &self.chat_model.primary_route(),
        );
        attempt.token_owner = self.token_owner;
        let result = self
            .chat_model
            .complete_attempt_with_usage(
                zen_agent_domain::ChatCompletionRequest {
                    messages: vec![
                        zen_agent_domain::ModelMessage::system(
                            "Summarize only the provided bounded context. Do not request tools.",
                        ),
                        zen_agent_domain::ModelMessage::user(prompt),
                    ],
                    tools: Vec::new(),
                },
                &attempt,
            )
            .await?;

        match result.completion.outcome {
            zen_agent_domain::ChatCompletionOutcome::FinalAssistantMessage {
                assistant_message,
            } => stub_llm_compaction_summary(&request, &assistant_message.content),
            zen_agent_domain::ChatCompletionOutcome::ToolCalls { .. } => {
                Ok(CompactionSummarizerResult {
                    mode: LlmCompactionMode::Fallback,
                    attempt_state: LlmCompactionAttemptState::FellBack,
                    summary_text:
                        "DETERMINISTIC COMPACTION CHECKPOINT\n- fallback=tool_call_requested"
                            .to_owned(),
                    retained_fact_count: request.source_summaries.len().max(1),
                    dropped_noise_count: 1,
                    input_units: request.max_input_units,
                    output_units: 1,
                    provider_label: request.provider_label.clone(),
                    model_label: request.model_label.clone(),
                    fallback_reason: Some("tool_call_requested".to_owned()),
                    validation_failure: Some(LlmCompactionValidationFailure::ToolCallRequested),
                    requested_tool_call: false,
                })
            }
        }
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
        || crate::session::workflow::frontier::contains_secret_like(
            &input.summarizer_request.source_summaries.join("\n"),
        )
    {
        return Ok(deterministic_output(input.deterministic_summary_text));
    }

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
            "provider_unavailable",
            None,
            input.deterministic_summary_text.clone(),
        )?,
    };
    let result = match result.validate(input.summarizer_request.max_output_units) {
        Ok(()) => result,
        Err(failure) => fallback_result(
            &input.summarizer_request,
            failure.as_str(),
            Some(failure),
            input.deterministic_summary_text.clone(),
        )?,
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
    fallback_reason: &str,
    validation_failure: Option<LlmCompactionValidationFailure>,
    deterministic_summary_text: String,
) -> Result<CompactionSummarizerResult> {
    let mut fallback = deterministic_compaction_summary(request)?;
    fallback.mode = LlmCompactionMode::Fallback;
    fallback.attempt_state = LlmCompactionAttemptState::FellBack;
    fallback.summary_text = deterministic_summary_text;
    fallback.output_units = fallback.output_units.min(fallback.input_units);
    fallback.fallback_reason = Some(fallback_reason.to_owned());
    fallback.validation_failure = validation_failure;
    Ok(fallback)
}
