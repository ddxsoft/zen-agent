//! Team model admission at the actual provider boundary.
use anyhow::{ensure, Context, Result};
use async_trait::async_trait;
use futures::StreamExt;
use std::sync::Arc;
use zen_agent_domain::{
    ChatCompletionRequest, ChatCompletionResult, ChatModelStreamEvent, ReserveUserTokensCommand,
    ReserveUserTokensOutcome, SettleUserTokensCommand,
};
use zen_agent_ports::{
    BudgetLedgerPort, ChatCompletionWithUsage, ChatModelPort, ChatModelStream, ModelAttemptContext,
    ModelDispatchAuthorization, NormalizedProviderUsage,
};

pub const DEFAULT_TEAM_MAX_OUTPUT_TOKENS: u32 = 4096;

/// Called only after the recall scope has been authorized. Maintenance indexing
/// continues through its explicit, separate rebuild path, never this user path.
pub async fn embed_user_request(
    ledger: &dyn BudgetLedgerPort,
    embedding: &dyn zen_agent_ports::EmbeddingPort,
    owner: zen_agent_domain::UserId,
    request: zen_agent_domain::EmbeddingRequest,
    deadline: std::time::Instant,
    cancel: tokio_util::sync::CancellationToken,
) -> Result<zen_agent_domain::EmbeddingBatch> {
    ensure!(!owner.0.is_nil(), "team.tokens.owner_required");
    let cap = embedding
        .metered_input_token_limit()
        .filter(|n| *n > 0)
        .context("team.tokens.embedding_meter_required")?;
    ensure!(
        !request.texts.is_empty()
            && request.texts.len() <= 8
            && request.texts.iter().map(String::len).sum::<usize>() <= 256 * 1024,
        "semantic.input_budget_exceeded"
    );
    ensure!(
        deadline > std::time::Instant::now() && !cancel.is_cancelled(),
        "semantic.cancelled"
    );
    let id = format!("embedding:{}", uuid::Uuid::new_v4());
    match ledger
        .reserve_user_tokens(ReserveUserTokensCommand {
            user_id: owner,
            attempt_id: id.clone(),
            invocation_id: id.clone(),
            estimate_tokens: u64::from(cap) * request.texts.len() as u64,
            max_output_tokens: 0,
            now: time::OffsetDateTime::now_utc(),
        })
        .await?
    {
        ReserveUserTokensOutcome::Reserved { .. } => {}
        ReserveUserTokensOutcome::QuotaExceeded => anyhow::bail!("team.tokens.quota_exceeded"),
        ReserveUserTokensOutcome::DuplicateAttempt => {
            anyhow::bail!("team.tokens.duplicate_attempt")
        }
    }
    settle(ledger, &id, None).await?;
    let (batch, tokens) = match embedding
        .embed_with_usage(request, deadline, cancel)
        .await
    {
        Ok(value) => value,
        Err(error) => {
            if is_unbilled_provider_error(&error) {
                let _ = ledger
                    .release_user_tokens(&id, "provider_error_unbilled")
                    .await;
            }
            return Err(error);
        }
    };
    ledger
        .settle_user_tokens(SettleUserTokensCommand {
            attempt_id: id,
            total_tokens: tokens,
            input_tokens: tokens,
            output_tokens: Some(0),
            now: time::OffsetDateTime::now_utc(),
        })
        .await?;
    Ok(batch)
}

pub struct TeamBudgetChatModel {
    model: Arc<dyn ChatModelPort>,
    ledger: Arc<dyn BudgetLedgerPort>,
    max_output_tokens: u32,
}
impl TeamBudgetChatModel {
    pub fn new(
        model: Arc<dyn ChatModelPort>,
        ledger: Arc<dyn BudgetLedgerPort>,
        max_output_tokens: u32,
    ) -> Self {
        Self {
            model,
            ledger,
            max_output_tokens,
        }
    }

    async fn reserve(
        &self,
        request: &ChatCompletionRequest,
        attempt: &ModelAttemptContext,
        max_output_tokens: u32,
    ) -> Result<()> {
        let owner = attempt
            .token_owner
            .filter(|u| !u.0.is_nil())
            .context("team.tokens.owner_required")?;
        ensure!(self.max_output_tokens > 0, "team.tokens.invalid_output_cap");
        ensure!(
            self.model.supports_bounded_attempts(),
            "team.tokens.bounded_provider_required"
        );
        // Conservative input estimate of the constructed messages/tool schemas
        // (~3 bytes per token for mixed CJK/ASCII plus per-message framing overhead);
        // never use this estimate as settled provider usage.
        let bytes = serde_json::to_vec(&(&request.messages, &request.tools))?.len();
        let content_tokens = u64::try_from(bytes)?.div_ceil(3).max(1);
        let estimate = content_tokens
            .checked_add(
                16_u64
                    .checked_mul(request.messages.len() as u64 + 1)
                    .context("team.tokens.estimate_overflow")?,
            )
            .context("team.tokens.estimate_overflow")?;
        let command = ReserveUserTokensCommand {
            user_id: owner,
            attempt_id: attempt.identity.attempt_id.clone(),
            invocation_id: attempt.identity.model_call_id.clone(),
            estimate_tokens: estimate,
            max_output_tokens: u64::from(max_output_tokens),
            now: time::OffsetDateTime::now_utc(),
        };
        let reservation = match &attempt.token_task_id {
            Some(task) => self.ledger.reserve_user_tokens_for_task(command, task).await?,
            None => self.ledger.reserve_user_tokens(command).await?,
        };
        match reservation {
            ReserveUserTokensOutcome::Reserved { .. } => {}
            ReserveUserTokensOutcome::QuotaExceeded => anyhow::bail!("team.tokens.quota_exceeded"),
            ReserveUserTokensOutcome::DuplicateAttempt => {
                anyhow::bail!("team.tokens.duplicate_attempt")
            }
        }
        Ok(())
    }

    async fn admit(
        &self,
        request: &ChatCompletionRequest,
        attempt: &ModelAttemptContext,
        max_output_tokens: u32,
        authorize: Option<ModelDispatchAuthorization<'_>>,
    ) -> Result<()> {
        self.reserve(request, attempt, max_output_tokens).await?;
        // Do not publish skill evidence before both the reservation and any
        // delegated research authorization have succeeded. The provider has
        // not been contacted if the dispatch hook fails or is cancelled.
        let mut unsent = UnsentModelReservation {
            ledger: self.ledger.clone(),
            attempt_id: Some(attempt.identity.attempt_id.clone()),
        };
        settle(self.ledger.as_ref(), &attempt.identity.attempt_id, None).await?;
        if let Some(authorize) = authorize {
            if let Err(error) = authorize.await {
                self.ledger
                    .release_user_tokens(&attempt.identity.attempt_id, "provider_error_unbilled")
                    .await?;
                unsent.attempt_id = None;
                return Err(error);
            }
        }
        // Cancellation after this point leaves the reservation for settlement.
        unsent.attempt_id = None;
        Ok(())
    }

    async fn complete_metered(
        &self,
        request: ChatCompletionRequest,
        attempt: &ModelAttemptContext,
        max_output_tokens: u32,
        authorize: Option<ModelDispatchAuthorization<'_>>,
    ) -> Result<ChatCompletionWithUsage> {
        self.admit(&request, attempt, max_output_tokens, authorize)
            .await?;
        let result = match self.model.complete_bounded_attempt(request, attempt, max_output_tokens).await {
            Ok(result) => result,
            Err(error) => {
                if error.to_string() == "subagent.model_route_unavailable" || is_unbilled_provider_error(&error) {
                    let _ = self.ledger.release_user_tokens(
                        &attempt.identity.attempt_id, "provider_error_unbilled",
                    ).await;
                }
                return Err(error);
            }
        };
        settle(self.ledger.as_ref(), &attempt.identity.attempt_id, result.usage.as_ref()).await?;
        Ok(result)
    }
}

struct UnsentModelReservation {
    ledger: Arc<dyn BudgetLedgerPort>,
    attempt_id: Option<String>,
}

impl Drop for UnsentModelReservation {
    fn drop(&mut self) {
        if let (Some(attempt), Ok(handle)) = (self.attempt_id.take(), tokio::runtime::Handle::try_current()) {
            let ledger = self.ledger.clone();
            handle.spawn(async move {
                if let Err(error) = ledger.release_user_tokens(&attempt, "provider_error_unbilled").await {
                    tracing::warn!(%error, "unsent model reservation release failed");
                }
            });
        }
    }
}

async fn settle(
    ledger: &dyn BudgetLedgerPort,
    attempt: &str,
    usage: Option<&NormalizedProviderUsage>,
) -> Result<()> {
    ledger
        .settle_user_tokens(SettleUserTokensCommand {
            attempt_id: attempt.into(),
            total_tokens: usage.and_then(|u| u.total_tokens).map(u64::from),
            input_tokens: usage.and_then(|u| u.input_tokens).map(u64::from),
            output_tokens: usage.and_then(|u| u.output_tokens).map(u64::from),
            now: time::OffsetDateTime::now_utc(),
        })
        .await?;
    Ok(())
}

struct MeteredStream {
    stream: ChatModelStream,
    ledger: Arc<dyn BudgetLedgerPort>,
    attempt_id: String,
    usage: Option<NormalizedProviderUsage>,
    ended: bool,
    received_any_output: bool,
}

#[async_trait]
impl ChatModelPort for TeamBudgetChatModel {
    fn supports_bounded_attempts(&self) -> bool {
        self.model.supports_bounded_attempts()
    }

    async fn complete_bounded_attempt(
        &self,
        request: ChatCompletionRequest,
        attempt: &ModelAttemptContext,
        max_output_tokens: u32,
    ) -> Result<ChatCompletionWithUsage> {
        ensure!((1..=self.max_output_tokens).contains(&max_output_tokens), "team.tokens.invalid_output_cap");
        self.complete_metered(request, attempt, max_output_tokens, None).await
    }

    async fn complete_authorized_bounded_attempt(
        &self,
        request: ChatCompletionRequest,
        attempt: &ModelAttemptContext,
        max_output_tokens: u32,
        authorize: ModelDispatchAuthorization<'_>,
    ) -> Result<ChatCompletionWithUsage> {
        ensure!((1..=self.max_output_tokens).contains(&max_output_tokens), "team.tokens.invalid_output_cap");
        self.complete_metered(request, attempt, max_output_tokens, Some(authorize)).await
    }

    async fn complete(&self, _request: ChatCompletionRequest) -> Result<ChatCompletionResult> {
        anyhow::bail!("team.tokens.owner_required")
    }
    async fn stream(&self, _request: ChatCompletionRequest) -> Result<ChatModelStream> {
        anyhow::bail!("team.tokens.owner_required")
    }
    async fn complete_attempt(
        &self,
        request: ChatCompletionRequest,
        attempt: &ModelAttemptContext,
    ) -> Result<ChatCompletionResult> {
        Ok(self
            .complete_attempt_with_usage(request, attempt)
            .await?
            .completion)
    }
    async fn complete_attempt_with_usage(
        &self,
        request: ChatCompletionRequest,
        attempt: &ModelAttemptContext,
    ) -> Result<ChatCompletionWithUsage> {
        self.complete_metered(request, attempt, self.max_output_tokens, None).await
    }
    async fn complete_authorized_attempt_with_usage(
        &self,
        request: ChatCompletionRequest,
        attempt: &ModelAttemptContext,
        authorize: ModelDispatchAuthorization<'_>,
    ) -> Result<ChatCompletionWithUsage> {
        self.complete_metered(request, attempt, self.max_output_tokens, Some(authorize))
            .await
    }

    async fn stream_attempt(
        &self,
        request: ChatCompletionRequest,
        attempt: &ModelAttemptContext,
    ) -> Result<ChatModelStream> {
        self.stream_authorized_attempt(request, attempt, Box::pin(async { Ok(()) }))
            .await
    }

    async fn stream_authorized_attempt(
        &self,
        request: ChatCompletionRequest,
        attempt: &ModelAttemptContext,
        authorize: ModelDispatchAuthorization<'_>,
    ) -> Result<ChatModelStream> {
        self.admit(&request, attempt, self.max_output_tokens, Some(authorize))
            .await?;
        let stream = match self
            .model
            .stream_bounded_attempt(request, attempt, self.max_output_tokens)
            .await
        {
            Ok(stream) => stream,
            Err(error) => {
                if error.to_string() == "subagent.model_route_unavailable"
                    || is_unbilled_provider_error(&error)
                {
                    let _ = self
                        .ledger
                        .release_user_tokens(
                            &attempt.identity.attempt_id,
                            "provider_error_unbilled",
                        )
                        .await;
                }
                return Err(error);
            }
        };
        let state = MeteredStream {
            stream,
            ledger: self.ledger.clone(),
            attempt_id: attempt.identity.attempt_id.clone(),
            usage: None,
            ended: false,
            received_any_output: false,
        };
        Ok(Box::pin(futures::stream::try_unfold(
            state,
            |mut state| async move {
                let Some(event) = state.stream.next().await else {
                    ensure!(state.ended, "team.tokens.stream_incomplete");
                    // OpenAI usage may arrive after the choice finish_reason.
                    // Drain to verified EOF before settling the final usage.
                    settle(
                        state.ledger.as_ref(),
                        &state.attempt_id,
                        state.usage.as_ref(),
                    )
                    .await?;
                    return Ok(None);
                };
                let event = match event {
                    Ok(event) => event,
                    Err(error) => {
                        if !state.received_any_output && is_unbilled_provider_error(&error) {
                            let _ = state
                                .ledger
                                .release_user_tokens(&state.attempt_id, "provider_error_unbilled")
                                .await;
                        }
                        return Err(error);
                    }
                };
                match &event {
                    ChatModelStreamEvent::AssistantTextDelta { .. }
                    | ChatModelStreamEvent::ThinkingDelta { .. }
                    | ChatModelStreamEvent::ToolCallStarted { .. }
                    | ChatModelStreamEvent::ToolCallArgumentsDelta { .. } => {
                        state.received_any_output = true;
                    }
                    ChatModelStreamEvent::Usage {
                        input_tokens,
                        output_tokens,
                        total_tokens,
                    } => {
                        if input_tokens.is_none()
                            && output_tokens.is_none()
                            && total_tokens.is_none()
                        {
                            // An explicitly unknown final usage cannot borrow a
                            // previous partial snapshot and appear fully billed.
                            state.usage = None;
                        } else {
                            let usage = state.usage.get_or_insert(NormalizedProviderUsage {
                                input_tokens: None,
                                output_tokens: None,
                                total_tokens: None,
                            });
                            if input_tokens.is_some() {
                                usage.input_tokens = *input_tokens;
                            }
                            if output_tokens.is_some() {
                                usage.output_tokens = *output_tokens;
                            }
                            // A later usage fragment invalidates any earlier total unless
                            // it supplies its own. This avoids settling stale chunk totals.
                            usage.total_tokens = *total_tokens;
                        }
                    }
                    ChatModelStreamEvent::MessageEnded { .. } => {
                        state.ended = true;
                    }
                    _ => {}
                }
                Ok::<_, anyhow::Error>(Some((event, state)))
            },
        )))
    }

    fn tool_name_policy(&self) -> zen_agent_domain::EffectiveToolNamePolicy {
        self.model.tool_name_policy()
    }
    fn provider_label(&self) -> String {
        self.model.provider_label()
    }
    fn model_label(&self) -> String {
        self.model.model_label()
    }
    fn supports_tools(&self) -> bool {
        self.model.supports_tools()
    }
    fn supports_streaming(&self) -> bool {
        self.model.supports_streaming()
    }
    fn max_context_units(&self) -> Option<u32> {
        self.model.max_context_units()
    }
    fn cancellation_safety(&self) -> zen_agent_ports::ExecutionCancellationSafety {
        self.model.cancellation_safety()
    }
    fn capability_metadata(&self) -> zen_agent_ports::ChatModelCapabilityMetadata {
        self.model.capability_metadata()
    }
    fn reliability_policy(&self) -> zen_agent_domain::ModelReliabilityPolicy {
        self.model.reliability_policy()
    }
    async fn validate_resume_route(&self) -> Result<()> {
        self.model.validate_resume_route().await
    }
    fn delegated_route_fingerprint(&self, fallback: Option<usize>) -> Result<Option<String>> {
        self.model.delegated_route_fingerprint(fallback)
    }

    fn research_route_fingerprint(&self) -> Result<Option<String>> {
        self.model.research_route_fingerprint()
    }
    fn primary_route(&self) -> zen_agent_ports::ModelRouteDescriptor {
        self.model.primary_route()
    }
    fn fallback_routes(&self) -> Vec<zen_agent_ports::ModelRouteDescriptor> {
        self.model.fallback_routes()
    }

    fn fallback_tool_name_policy(&self, index: usize) -> zen_agent_domain::EffectiveToolNamePolicy {
        self.model.fallback_tool_name_policy(index)
    }
}

/// Returns true only when the provider call failed before producing billed output
/// (structured HTTP 429 / 5xx status or pre-send connection/DNS failure), never on
/// bare numeric substrings or post-send read timeouts that may already be billed.
pub(crate) fn is_unbilled_provider_error(error: &anyhow::Error) -> bool {
    let message = error.to_string().to_ascii_lowercase();
    if message.contains("read timeout") || message.contains("stream idle timeout") {
        return false;
    }
    [
        "status 429",
        "http 429",
        "code 429",
        "429 too many requests",
        "rate_limit",
        "rate limit",
        "too many requests",
        "status 500",
        "http 500",
        "status 502",
        "http 502",
        "status 503",
        "http 503",
        "status 504",
        "http 504",
        "500 internal server error",
        "502 bad gateway",
        "503 service unavailable",
        "504 gateway timeout",
        "overloaded",
        "service unavailable",
        "connection refused",
        "connect failed",
        "connect error",
        "dns error",
        "failed to lookup address",
    ]
    .iter()
    .any(|needle| message.contains(needle))
}
