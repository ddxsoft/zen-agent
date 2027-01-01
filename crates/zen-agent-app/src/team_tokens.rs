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
    ModelDispatch, ModelDispatchAuthorization, NormalizedProviderUsage,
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
    let (batch, tokens) = match embedding.embed_with_usage(request, deadline, cancel).await {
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

    fn route_output_cap(&self, fallback: Option<usize>, requested: u32) -> Result<u32> {
        let cap = requested.min(self.max_output_tokens);
        ensure!(cap > 0, "team.tokens.invalid_output_cap");
        let effective = self
            .model
            .effective_output_limit(fallback, Some(cap))?
            .unwrap_or(cap)
            .min(cap);
        ensure!(effective > 0, "team.tokens.invalid_output_cap");
        Ok(effective)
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
            Some(task) => {
                self.ledger
                    .reserve_user_tokens_for_task(command, task)
                    .await?
            }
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
        dispatch: &mut ModelDispatch<'_>,
    ) -> Result<UnsentModelReservation> {
        let requested = dispatch.max_output_tokens.unwrap_or(self.max_output_tokens);
        ensure!(
            (1..=self.max_output_tokens).contains(&requested),
            "team.tokens.invalid_output_cap"
        );
        // The planner has already intersected the route and Team limits.
        // Direct calls reach the same decision here, before the quota hold.
        let cap = match dispatch.frozen_output_limit {
            Some(limit) => limit
                .filter(|cap| (1..=requested).contains(cap))
                .context("team.tokens.invalid_output_cap")?,
            None => self.route_output_cap(attempt.fallback_route_index, requested)?,
        };
        dispatch.max_output_tokens = Some(cap);
        dispatch.frozen_output_limit = Some(Some(cap));
        self.reserve(request, attempt, cap).await?;
        let mut unsent = UnsentModelReservation {
            ledger: self.ledger.clone(),
            attempt_id: Some(attempt.identity.attempt_id.clone()),
        };
        settle(self.ledger.as_ref(), &attempt.identity.attempt_id, None).await?;
        if let Err(error) = dispatch.authorize().await {
            unsent.release().await?;
            return Err(error);
        }
        Ok(unsent)
    }
}

struct UnsentModelReservation {
    ledger: Arc<dyn BudgetLedgerPort>,
    attempt_id: Option<String>,
}

impl UnsentModelReservation {
    // Keep the guard armed while the underlying adapter can still refuse
    // the route. Once admitted, an interrupted send has unknown usage.
    fn track<'a>(&'a mut self, mut dispatch: ModelDispatch<'a>) -> ModelDispatch<'a> {
        let record = dispatch.on_dispatch.take();
        dispatch.on_dispatch = Some(Box::pin(async move {
            if let Some(record) = record {
                record.await?;
            }
            self.attempt_id = None;
            Ok(())
        }));
        dispatch
    }

    async fn release(&mut self) -> Result<()> {
        if let Some(id) = &self.attempt_id {
            self.ledger
                .release_user_tokens(id, "provider_error_unbilled")
                .await?;
            self.attempt_id = None;
        }
        Ok(())
    }

    async fn on_failure(&mut self, id: &str, error: &anyhow::Error) -> Result<()> {
        if self.attempt_id.is_none()
            && (error.to_string() == "subagent.model_route_unavailable"
                || is_unbilled_provider_error(error))
        {
            self.attempt_id = Some(id.to_owned());
        }
        self.release().await
    }
}

impl Drop for UnsentModelReservation {
    fn drop(&mut self) {
        if let (Some(attempt), Ok(handle)) = (
            self.attempt_id.take(),
            tokio::runtime::Handle::try_current(),
        ) {
            let ledger = self.ledger.clone();
            handle.spawn(async move {
                if let Err(error) = ledger
                    .release_user_tokens(&attempt, "provider_error_unbilled")
                    .await
                {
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
    fn effective_output_limit(
        &self,
        fallback: Option<usize>,
        requested: Option<u32>,
    ) -> Result<Option<u32>> {
        self.route_output_cap(fallback, requested.unwrap_or(self.max_output_tokens))
            .map(Some)
    }

    fn supports_bounded_attempts(&self) -> bool {
        self.model.supports_bounded_attempts()
    }

    async fn complete_bounded_attempt(
        &self,
        request: ChatCompletionRequest,
        attempt: &ModelAttemptContext,
        max_output_tokens: u32,
    ) -> Result<ChatCompletionWithUsage> {
        let dispatch = ModelDispatch {
            max_output_tokens: Some(max_output_tokens),
            ..Default::default()
        };
        self.complete_attempt_with_dispatch(request, attempt, dispatch)
            .await
    }

    async fn complete_authorized_bounded_attempt(
        &self,
        request: ChatCompletionRequest,
        attempt: &ModelAttemptContext,
        max_output_tokens: u32,
        authorize: ModelDispatchAuthorization<'_>,
    ) -> Result<ChatCompletionWithUsage> {
        let dispatch = ModelDispatch {
            max_output_tokens: Some(max_output_tokens),
            authorize: Some(authorize),
            ..Default::default()
        };
        self.complete_attempt_with_dispatch(request, attempt, dispatch)
            .await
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
        self.complete_attempt_with_dispatch(request, attempt, ModelDispatch::default())
            .await
    }

    async fn complete_attempt_with_dispatch(
        &self,
        request: ChatCompletionRequest,
        attempt: &ModelAttemptContext,
        mut dispatch: ModelDispatch<'_>,
    ) -> Result<ChatCompletionWithUsage> {
        let mut guard = self.admit(&request, attempt, &mut dispatch).await?;
        let id = &attempt.identity.attempt_id;
        let result = self
            .model
            .complete_attempt_with_dispatch(request, attempt, guard.track(dispatch))
            .await;
        match result {
            Ok(result) => {
                settle(self.ledger.as_ref(), id, result.usage.as_ref()).await?;
                Ok(result)
            }
            Err(error) => {
                guard.on_failure(id, &error).await?;
                Err(error)
            }
        }
    }

    async fn stream_bounded_attempt(
        &self,
        request: ChatCompletionRequest,
        attempt: &ModelAttemptContext,
        max_output_tokens: u32,
    ) -> Result<ChatModelStream> {
        let dispatch = ModelDispatch {
            max_output_tokens: Some(max_output_tokens),
            ..Default::default()
        };
        self.stream_attempt_with_dispatch(request, attempt, dispatch)
            .await
    }

    async fn stream_attempt(
        &self,
        request: ChatCompletionRequest,
        attempt: &ModelAttemptContext,
    ) -> Result<ChatModelStream> {
        self.stream_attempt_with_dispatch(request, attempt, ModelDispatch::default())
            .await
    }

    async fn stream_attempt_with_dispatch(
        &self,
        request: ChatCompletionRequest,
        attempt: &ModelAttemptContext,
        mut dispatch: ModelDispatch<'_>,
    ) -> Result<ChatModelStream> {
        let mut guard = self.admit(&request, attempt, &mut dispatch).await?;
        let stream = match self
            .model
            .stream_attempt_with_dispatch(request, attempt, guard.track(dispatch))
            .await
        {
            Ok(stream) => stream,
            Err(error) => {
                guard
                    .on_failure(&attempt.identity.attempt_id, &error)
                    .await?;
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
