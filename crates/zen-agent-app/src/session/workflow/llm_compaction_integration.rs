use anyhow::Result;
use async_trait::async_trait;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};
use time::OffsetDateTime;
use zen_agent_domain::{
    CompactionCheckpointId, CompressionLayer, LlmCompactionAttemptId, LlmCompactionAttemptRecord,
    LlmCompactionAttemptState, LlmCompactionBreakerPolicy, LlmCompactionBreakerReason,
    LlmCompactionMode, LlmCompactionPolicy, LlmCompactionValidationFailure, SessionId,
};
use zen_agent_ports::{
    ChatModelPort, ContextProjectionStorePort, ModelAttemptContext, ModelDispatch,
};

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

type SummaryExecution<'a> = (
    u32,
    futures::future::BoxFuture<'a, Result<CompactionSummarizerResult>>,
);

#[async_trait]
pub trait LlmCompactionSummarizer: Send + Sync {
    /// Preflight the request before taking a half-open probe or recording an attempt.
    fn context_window_units(&self) -> Option<u32> {
        None
    }

    /// Preflight before breaker admission. Poll the returned future only when
    /// admitted, so the provider sees exactly the request measured here.
    #[doc(hidden)]
    fn prepare_summary(
        &self,
        request: CompactionSummarizerRequest,
    ) -> Result<SummaryExecution<'_>> {
        let (_, units) = summary_request(&request, self.context_window_units())?;
        Ok((units, self.summarize(request)))
    }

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
    retry: Option<RetryScope<'a>>,
}

impl<'a> ChatModelLlmCompactionSummarizer<'a> {
    pub fn new(chat_model: &'a dyn ChatModelPort) -> Self {
        Self {
            chat_model,
            token_owner: None,
            retry: None,
        }
    }
}

struct RetryScope<'a> {
    original: &'a ModelAttemptContext,
    task_id: &'a zen_agent_domain::TaskId,
    turn: &'a crate::session::cancellation::TurnExecutionContext,
    timeout: std::time::Duration,
    authorize: std::sync::Mutex<Option<zen_agent_ports::ModelDispatchAuthorization<'a>>>,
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

    pub(crate) fn bind_retry<'a>(
        &'a self,
        original: &'a ModelAttemptContext,
        task_id: &'a zen_agent_domain::TaskId,
        turn: &'a crate::session::cancellation::TurnExecutionContext,
        timeout_ms: u64,
        authorize: zen_agent_ports::ModelDispatchAuthorization<'a>,
    ) -> ChatModelLlmCompactionSummarizer<'a> {
        ChatModelLlmCompactionSummarizer {
            chat_model: self.chat_model.as_ref(),
            token_owner: self.token_owner,
            retry: Some(RetryScope {
                original,
                task_id,
                turn,
                timeout: std::time::Duration::from_millis(timeout_ms).min(original.request_timeout),
                authorize: std::sync::Mutex::new(Some(authorize)),
            }),
        }
    }
}

#[async_trait]
impl LlmCompactionSummarizer for OwnedChatModelLlmCompactionSummarizer {
    fn context_window_units(&self) -> Option<u32> {
        self.chat_model.primary_route().max_context_units
    }

    fn prepare_summary(
        &self,
        request: CompactionSummarizerRequest,
    ) -> Result<SummaryExecution<'_>> {
        let summarizer = ChatModelLlmCompactionSummarizer {
            chat_model: self.chat_model.as_ref(),
            token_owner: self.token_owner,
            retry: None,
        };
        let plan = summarizer.prepare(request)?;
        Ok((
            plan.estimated_input,
            Box::pin(async move { summarizer.summarize_prepared(plan).await }),
        ))
    }

    async fn summarize(
        &self,
        request: CompactionSummarizerRequest,
    ) -> Result<CompactionSummarizerResult> {
        self.prepare_summary(request)?.1.await
    }
}

// Transcript and tool policies cap the source payload. A reactive retry caps
// the entire auxiliary request, including the wrapper and protocol reserve.
fn summary_request(
    request: &CompactionSummarizerRequest,
    window: Option<u32>,
) -> Result<(zen_agent_domain::ChatCompletionRequest, u32)> {
    let source = request.source_summaries.join("\n");
    let estimator = CharFallbackContextUnitEstimator;
    anyhow::ensure!(
        estimator.estimate_text(&source) <= request.max_input_units,
        "compaction.source_rejected"
    );
    let source_range = if request.source_sequence_start == 0 {
        "unavailable".to_owned()
    } else {
        format!(
            "{}..{}",
            request.source_sequence_start, request.source_sequence_end
        )
    };
    let prompt = format!(
        "COMPACTION SUMMARIZER REQUEST\nlayer={}\nsource_range={}\nretention_policy={}\ndropped_policy={}\nmax_output_units={}\nmodel_label={}\nsource_summaries:\n{}",
        request.layer.as_str(),
        source_range,
        request.retention_policy,
        request.dropped_policy,
        request.max_output_units,
        request.model_label.as_deref().unwrap_or("unspecified"),
        source
    );
    // Retention rules, dropped-item rules and the model label are also dynamic.
    anyhow::ensure!(
        !crate::session::workflow::frontier::contains_secret_like(&prompt),
        "compaction.source_rejected"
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
    anyhow::ensure!(
        window.is_none_or(
            |max| u64::from(units) + u64::from(request.max_output_units) <= u64::from(max)
        ),
        "compaction.route_budget"
    );
    Ok((chat, units))
}

// A refused dispatch or a cancelled turn gives no evidence about provider
// health. Carry this through the summarizer port without inspecting user text.
#[derive(Debug)]
struct NoProviderOutcome;

impl std::fmt::Display for NoProviderOutcome {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("compaction.no_provider_outcome")
    }
}

#[async_trait]
impl LlmCompactionSummarizer for ChatModelLlmCompactionSummarizer<'_> {
    fn context_window_units(&self) -> Option<u32> {
        self.chat_model.primary_route().max_context_units
    }

    fn prepare_summary(
        &self,
        request: CompactionSummarizerRequest,
    ) -> Result<SummaryExecution<'_>> {
        let plan = self.prepare(request)?;
        Ok((
            plan.estimated_input,
            Box::pin(self.summarize_prepared(plan)),
        ))
    }

    async fn summarize(
        &self,
        request: CompactionSummarizerRequest,
    ) -> Result<CompactionSummarizerResult> {
        self.prepare_summary(request)?.1.await
    }
}

struct PreparedSummary {
    request: CompactionSummarizerRequest,
    chat: zen_agent_domain::ChatCompletionRequest,
    attempt: ModelAttemptContext,
    estimated_input: u32,
    bounded: bool,
}

impl ChatModelLlmCompactionSummarizer<'_> {
    fn prepare(&self, mut request: CompactionSummarizerRequest) -> Result<PreparedSummary> {
        request.validate()?;
        let route = self.chat_model.primary_route();
        let id = uuid::Uuid::new_v4().to_string();
        let mut attempt =
            ModelAttemptContext::for_route(&id, format!("compaction:{id}"), 1, 1, None, &route);
        attempt.token_owner = self.token_owner;
        attempt.approved_route_fingerprint = self.chat_model.delegated_route_fingerprint(None)?;
        let bounded = self.chat_model.supports_bounded_attempts();
        if bounded {
            let requested = request.max_output_units;
            request.max_output_units = self
                .chat_model
                .effective_output_limit(None, Some(requested))?
                .filter(|cap| (1..=requested).contains(cap))
                .ok_or_else(|| anyhow::anyhow!("compaction.invalid_output_limit"))?;
        }
        let (chat, estimated_input) = summary_request(&request, route.max_context_units)?;
        Ok(PreparedSummary {
            request,
            chat,
            attempt,
            estimated_input,
            bounded,
        })
    }

    async fn summarize_prepared(
        &self,
        plan: PreparedSummary,
    ) -> Result<CompactionSummarizerResult> {
        let authorized = AtomicBool::new(false);
        self.summarize_once(plan, &authorized)
            .await
            .map_err(|error| {
                // The service may still reject a changed target after authorization.
                if !authorized.load(Ordering::Relaxed)
                    || self
                        .retry
                        .as_ref()
                        .is_some_and(|scope| scope.turn.is_cancelled())
                    || error.to_string() == "subagent.model_route_unavailable"
                {
                    error.context(NoProviderOutcome)
                } else {
                    error
                }
            })
    }

    async fn summarize_once(
        &self,
        plan: PreparedSummary,
        authorized: &AtomicBool,
    ) -> Result<CompactionSummarizerResult> {
        let PreparedSummary {
            request,
            chat,
            mut attempt,
            estimated_input,
            bounded,
        } = plan;
        let route = &attempt.route;
        let mut dispatch = ModelDispatch {
            max_output_tokens: Some(request.max_output_units),
            frozen_output_limit: Some(Some(request.max_output_units)),
            authorize: None,
            on_dispatch: Some(Box::pin(async {
                authorized.store(true, Ordering::Relaxed);
                Ok(())
            })),
        };
        let response = if let Some(scope) = &self.retry {
            // Recheck after breaker admission. A route switch must not redirect
            // the removed history, even when both routes use the same model.
            anyhow::ensure!(
                scope.original.fallback_route_index.is_none()
                    && *route == scope.original.route
                    && attempt.approved_route_fingerprint
                        == scope.original.approved_route_fingerprint
                    && bounded
                    && self.chat_model.supports_bounded_attempts()
                    && self.chat_model.cancellation_safety()
                        == zen_agent_ports::ExecutionCancellationSafety::Cooperative,
                "compaction.route_unavailable"
            );
            attempt.token_task_id = Some(scope.task_id.clone());
            attempt.request_timeout = scope.timeout;
            let _phase = scope
                .turn
                .enter_phase(crate::session::cancellation::TurnPhase::Model)?;
            let authorize = scope
                .authorize
                .lock()
                .ok()
                .and_then(|mut guard| guard.take())
                .ok_or_else(|| anyhow::anyhow!("compaction.authorization_unavailable"))?;
            dispatch.authorize = Some(authorize);
            let dispatch = self
                .chat_model
                .complete_attempt_with_dispatch(chat, &attempt, dispatch);
            tokio::select! {
                biased;
                _ = scope.turn.cancelled() => anyhow::bail!("turn.cancelled"),
                response = tokio::time::timeout(scope.timeout, dispatch) => response??,
            }
        } else if bounded {
            self.chat_model
                .complete_attempt_with_dispatch(chat, &attempt, dispatch)
                .await?
        } else {
            // Older custom models only implement the original completion port.
            anyhow::ensure!(
                request.layer != CompressionLayer::ReactiveRetryCompaction,
                "compaction.bounded_provider_required"
            );
            authorized.store(true, Ordering::Relaxed);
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
            provider_label: Some(attempt.route.provider),
            model_label: Some(attempt.route.model),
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
            reject_output(
                &mut result,
                failure,
                deterministic_compaction_summary(&request)?.summary_text,
            );
        }
        Ok(result)
    }
}

// Rejecting generated text does not erase the provider usage or route binding.
fn reject_output(
    result: &mut CompactionSummarizerResult,
    failure: LlmCompactionValidationFailure,
    replacement: String,
) {
    result.mode = LlmCompactionMode::Fallback;
    result.attempt_state = LlmCompactionAttemptState::FellBack;
    result.summary_text = replacement;
    result.requested_tool_call = false;
    let failure = result.validation_failure.get_or_insert(failure);
    result.fallback_reason = Some(failure.as_str().to_owned());
    // The existing evidence format only represents non-expanding output.
    if result.output_units > result.input_units {
        result.output_units = 0;
    }
}

fn safe_attempt_label(label: Option<String>) -> Option<String> {
    label.filter(|text| {
        LlmCompactionAttemptRecord::accepts_label(text)
            && !crate::session::workflow::frontier::contains_secret_like(text)
    })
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
    let Ok((estimated_input, execution)) =
        summarizer.prepare_summary(input.summarizer_request.clone())
    else {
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
    // Only an actual half-open probe needs to reserve the breaker before I/O.
    // A closed breaker can wait until there is a provider outcome.
    if plan.disposition == LlmCompactionAttemptDisposition::ProbeHalfOpen {
        store
            .upsert_llm_compaction_breaker(plan.breaker.clone())
            .await?;
    }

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

    let mut result = match execution.await {
        Ok(result) => result,
        Err(error) if error.is::<NoProviderOutcome>() => {
            if plan.disposition == LlmCompactionAttemptDisposition::ProbeHalfOpen {
                if let Some(previous) = current {
                    if store
                        .get_llm_compaction_breaker(&input.session_id)
                        .await?
                        .as_ref()
                        == Some(&plan.breaker)
                    {
                        store.upsert_llm_compaction_breaker(previous).await?;
                    }
                }
            }
            return Ok(deterministic_output(input.deterministic_summary_text));
        }
        Err(_) => fallback_result(
            &input.summarizer_request,
            estimated_input,
            input.deterministic_summary_text.clone(),
        ),
    };
    let limit = input
        .summarizer_request
        .max_output_units
        .min(result.input_units);
    if let Err(failure) = result.validate(limit) {
        reject_output(&mut result, failure, input.deterministic_summary_text);
    }

    let breaker_reason = if result.fallback_reason.as_deref() == Some("provider_unavailable") {
        Some(LlmCompactionBreakerReason::ProviderUnavailable)
    } else {
        None
    };
    let attempt = LlmCompactionAttemptRecord::new(
        input.session_id,
        input.decision_layer,
        result.mode,
        safe_attempt_label(result.provider_label.or(input.provider_label)),
        safe_attempt_label(result.model_label.or(input.model_label)),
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
    deterministic_summary_text: String,
) -> CompactionSummarizerResult {
    CompactionSummarizerResult {
        mode: LlmCompactionMode::Fallback,
        attempt_state: LlmCompactionAttemptState::FellBack,
        summary_text: deterministic_summary_text,
        input_units,
        // Provider failure without usable output or usage.
        output_units: 0,
        provider_label: request.provider_label.clone(),
        model_label: request.model_label.clone(),
        fallback_reason: Some("provider_unavailable".to_owned()),
        validation_failure: None,
        retained_fact_count: request.source_summaries.len(),
        dropped_noise_count: 0,
        requested_tool_call: false,
    }
}
