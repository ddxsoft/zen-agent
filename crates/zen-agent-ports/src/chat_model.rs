use anyhow::Result;
use async_trait::async_trait;
use std::future::Future;
use std::time::Duration;
use zen_agent_domain::{
    ChatCompletionOutcome, ChatCompletionRequest, ChatCompletionResult, ChatModelStreamEvent,
    EffectiveToolNamePolicy, ModelAttemptIdentity, ModelReliabilityPolicy,
};

#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ModelRouteScope {
    pub session_id: Option<String>,
    pub project_id: Option<String>,
    pub profile_id: Option<String>,
}

tokio::task_local! {
    static MODEL_ROUTE_SCOPE: ModelRouteScope;
}

pub async fn with_model_route_scope<F>(scope: ModelRouteScope, fut: F) -> F::Output
where
    F: Future,
{
    MODEL_ROUTE_SCOPE.scope(scope, fut).await
}

pub fn current_model_route_scope() -> Option<ModelRouteScope> {
    MODEL_ROUTE_SCOPE.try_with(Clone::clone).ok()
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ModelRouteDescriptor {
    pub route_id: String,
    pub provider: String,
    pub model: String,
    pub supports_tools: bool,
    pub supports_streaming: bool,
    pub max_context_units: Option<u32>,
    pub request_timeout: Duration,
    pub stream_idle_timeout: Duration,
}

impl ModelRouteDescriptor {
    #[allow(clippy::too_many_arguments)]
    pub fn from_provider_status(
        route_id: impl Into<String>,
        provider: impl Into<String>,
        model: impl Into<String>,
        supports_tools: bool,
        supports_streaming: bool,
        max_context_units: Option<u32>,
        request_timeout: Duration,
        stream_idle_timeout: Duration,
    ) -> Self {
        Self {
            route_id: route_id.into(),
            provider: provider.into(),
            model: model.into(),
            supports_tools,
            supports_streaming,
            max_context_units,
            request_timeout,
            stream_idle_timeout,
        }
    }

    pub fn from_metadata(metadata: ChatModelCapabilityMetadata) -> Self {
        let supports_tools = metadata.tool_calls_state == "supported";
        let supports_streaming = metadata.streaming_state == "supported";
        Self::from_provider_status(
            "primary",
            metadata.provider,
            metadata.model,
            supports_tools,
            supports_streaming,
            metadata.max_context_units,
            Duration::from_secs(30),
            Duration::from_secs(30),
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelAttemptContext {
    /// Set only by the trusted execution boundary; never deserialized from HTTP.
    pub token_owner: Option<zen_agent_domain::UserId>,
    /// Server-resolved task for quota holds and provider admission.
    pub token_task_id: Option<zen_agent_domain::TaskId>,
    pub identity: ModelAttemptIdentity,
    /// Trusted endpoint binding for delegated calls. Never populated from tool arguments.
    pub approved_route_fingerprint: Option<String>,
    pub provider_generation: u32,
    pub fallback_route_index: Option<usize>,
    pub route: ModelRouteDescriptor,
    pub request_timeout: Duration,
    pub stream_idle_timeout: Duration,
}

impl ModelAttemptContext {
    pub fn for_route(
        turn_id: impl Into<String>,
        model_call_id: impl Into<String>,
        attempt_no: u32,
        provider_generation: u32,
        fallback_route_index: Option<usize>,
        route: &ModelRouteDescriptor,
    ) -> Self {
        Self {
            token_owner: None,
            token_task_id: None,
            approved_route_fingerprint: None,
            identity: ModelAttemptIdentity::new(
                turn_id,
                model_call_id,
                attempt_no,
                provider_generation,
            ),
            provider_generation,
            fallback_route_index,
            route: route.clone(),
            request_timeout: route.request_timeout,
            stream_idle_timeout: route.stream_idle_timeout,
        }
    }
}

pub type ChatModelStream =
    std::pin::Pin<Box<dyn tokio_stream::Stream<Item = Result<ChatModelStreamEvent>> + Send>>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NormalizedProviderUsage {
    pub input_tokens: Option<u32>,
    pub output_tokens: Option<u32>,
    pub total_tokens: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatCompletionWithUsage {
    pub completion: ChatCompletionResult,
    pub usage: Option<NormalizedProviderUsage>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExecutionCancellationSafety {
    Cooperative,
    BoundedOnly { max_wait: std::time::Duration },
    Unbounded,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatModelCapabilityMetadata {
    pub provider: String,
    pub model: String,
    pub streaming_state: String,
    pub streaming_unsupported_reason: Option<String>,
    pub tool_calls_state: String,
    pub tool_calls_unsupported_reason: Option<String>,
    pub max_context_units: Option<u32>,
}

pub type ModelDispatchAuthorization<'a> =
    std::pin::Pin<Box<dyn Future<Output = Result<()>> + Send + 'a>>;

/// Local policy can still refuse an attempt while `authorize` is running.
/// Only publish evidence after the final adapter has accepted the route.
#[derive(Default)]
pub struct ModelDispatch<'a> {
    /// An explicit single-send constraint, independent of the adapter's defaults.
    pub max_output_tokens: Option<u32>,
    /// None for unplanned callers. Some(None) freezes an unknown provider cap.
    pub frozen_output_limit: Option<Option<u32>>,
    pub authorize: Option<ModelDispatchAuthorization<'a>>,
    pub on_dispatch: Option<ModelDispatchAuthorization<'a>>,
}

impl ModelDispatch<'_> {
    pub async fn authorize(&mut self) -> Result<()> {
        if let Some(check) = self.authorize.take() {
            check.await?;
        }
        Ok(())
    }

    /// Check the selected adapter after authorization and before recording a send.
    /// A routed adapter passes None once it has resolved its concrete provider.
    pub async fn confirm_for<M: ChatModelPort + ?Sized>(
        &mut self,
        model: &M,
        fallback: Option<usize>,
    ) -> Result<()> {
        if let Some(expected) = self.frozen_output_limit {
            anyhow::ensure!(
                model.effective_output_limit(fallback, self.max_output_tokens)? == expected,
                "subagent.model_route_unavailable"
            );
        }
        self.confirm().await
    }

    pub async fn confirm(&mut self) -> Result<()> {
        if let Some(record) = self.on_dispatch.take() {
            record.await?;
        }
        Ok(())
    }
}

#[async_trait]
pub trait ChatModelPort: Send + Sync {
    async fn complete(&self, request: ChatCompletionRequest) -> Result<ChatCompletionResult>;

    /// Effective cap for this route, including any requested single-send limit.
    /// An unknown default is not a provider limit. Route lookup failures propagate.
    fn effective_output_limit(
        &self,
        _fallback: Option<usize>,
        requested: Option<u32>,
    ) -> Result<Option<u32>> {
        Ok(requested)
    }

    /// True only when bounded methods send exactly once, with the supplied cap.
    /// SDK retries and fallback must be disabled on this path.
    fn supports_bounded_attempts(&self) -> bool {
        false
    }

    async fn complete_bounded_attempt(
        &self,
        _request: ChatCompletionRequest,
        _attempt: &ModelAttemptContext,
        _max_output_tokens: u32,
    ) -> Result<ChatCompletionWithUsage> {
        anyhow::bail!("team.tokens.bounded_provider_required")
    }

    /// Await trusted dispatch authorization after any admission that can refuse an unsent attempt.
    async fn complete_authorized_bounded_attempt(
        &self,
        request: ChatCompletionRequest,
        attempt: &ModelAttemptContext,
        max_output_tokens: u32,
        authorize: ModelDispatchAuthorization<'_>,
    ) -> Result<ChatCompletionWithUsage> {
        authorize.await?;
        self.complete_bounded_attempt(request, attempt, max_output_tokens)
            .await
    }

    async fn stream_bounded_attempt(
        &self,
        request: ChatCompletionRequest,
        attempt: &ModelAttemptContext,
        max_output_tokens: u32,
    ) -> Result<ChatModelStream> {
        let result = self
            .complete_bounded_attempt(request, attempt, max_output_tokens)
            .await?;
        let mut events = vec![Ok(ChatModelStreamEvent::MessageStarted)];
        match result.completion.outcome {
            ChatCompletionOutcome::FinalAssistantMessage { assistant_message } => {
                events.push(Ok(ChatModelStreamEvent::AssistantTextDelta {
                    delta: assistant_message.content,
                }))
            }
            ChatCompletionOutcome::ToolCalls { tool_calls } => {
                events.push(Ok(ChatModelStreamEvent::ToolCallsReady { tool_calls }))
            }
        }
        if let Some(usage) = result.usage {
            events.push(Ok(ChatModelStreamEvent::Usage {
                input_tokens: usage.input_tokens,
                output_tokens: usage.output_tokens,
                total_tokens: usage.total_tokens,
            }));
        }
        events.push(Ok(ChatModelStreamEvent::MessageEnded {
            finish_reason: Some("bounded_complete_fallback".into()),
        }));
        Ok(Box::pin(tokio_stream::iter(events)))
    }

    async fn complete_attempt(
        &self,
        request: ChatCompletionRequest,
        _attempt: &ModelAttemptContext,
    ) -> Result<ChatCompletionResult> {
        self.complete(request).await
    }

    async fn complete_attempt_with_usage(
        &self,
        request: ChatCompletionRequest,
        attempt: &ModelAttemptContext,
    ) -> Result<ChatCompletionWithUsage> {
        Ok(ChatCompletionWithUsage {
            completion: self.complete_attempt(request, attempt).await?,
            usage: None,
        })
    }

    /// Wrappers with additional admission checks must forward the dispatch hook to
    /// the selected adapter. The default is for models with no further routing.
    async fn complete_attempt_with_dispatch(
        &self,
        request: ChatCompletionRequest,
        attempt: &ModelAttemptContext,
        mut dispatch: ModelDispatch<'_>,
    ) -> Result<ChatCompletionWithUsage> {
        if let Some(cap) = dispatch.max_output_tokens {
            return self
                .complete_authorized_bounded_attempt(
                    request,
                    attempt,
                    cap,
                    Box::pin(async move {
                        dispatch.authorize().await?;
                        dispatch
                            .confirm_for(self, attempt.fallback_route_index)
                            .await
                    }),
                )
                .await;
        }
        dispatch.authorize().await?;
        dispatch
            .confirm_for(self, attempt.fallback_route_index)
            .await?;
        self.complete_attempt_with_usage(request, attempt).await
    }

    async fn stream_attempt_with_dispatch(
        &self,
        request: ChatCompletionRequest,
        attempt: &ModelAttemptContext,
        mut dispatch: ModelDispatch<'_>,
    ) -> Result<ChatModelStream> {
        dispatch.authorize().await?;
        dispatch
            .confirm_for(self, attempt.fallback_route_index)
            .await?;
        match dispatch.max_output_tokens {
            Some(cap) => self.stream_bounded_attempt(request, attempt, cap).await,
            None => self.stream_attempt(request, attempt).await,
        }
    }

    async fn stream_attempt(
        &self,
        request: ChatCompletionRequest,
        _attempt: &ModelAttemptContext,
    ) -> Result<ChatModelStream> {
        self.stream(request).await
    }

    async fn stream(&self, request: ChatCompletionRequest) -> Result<ChatModelStream> {
        let completion = self.complete(request).await?;
        let mut events = vec![Ok(ChatModelStreamEvent::MessageStarted)];
        match completion.outcome {
            ChatCompletionOutcome::FinalAssistantMessage { assistant_message } => {
                events.push(Ok(ChatModelStreamEvent::AssistantTextDelta {
                    delta: assistant_message.content,
                }));
            }
            ChatCompletionOutcome::ToolCalls { tool_calls } => {
                events.push(Ok(ChatModelStreamEvent::ToolCallsReady { tool_calls }));
            }
        }
        events.push(Ok(ChatModelStreamEvent::MessageEnded {
            finish_reason: Some("complete_fallback".to_owned()),
        }));
        Ok(Box::pin(tokio_stream::iter(events)))
    }

    fn tool_name_policy(&self) -> EffectiveToolNamePolicy {
        EffectiveToolNamePolicy::Passthrough
    }

    fn provider_label(&self) -> String {
        "configured".to_owned()
    }

    fn model_label(&self) -> String {
        "configured".to_owned()
    }

    fn supports_tools(&self) -> bool {
        true
    }

    fn supports_streaming(&self) -> bool {
        false
    }

    fn max_context_units(&self) -> Option<u32> {
        None
    }

    fn cancellation_safety(&self) -> ExecutionCancellationSafety {
        ExecutionCancellationSafety::Unbounded
    }

    fn capability_metadata(&self) -> ChatModelCapabilityMetadata {
        ChatModelCapabilityMetadata {
            provider: self.provider_label(),
            model: self.model_label(),
            streaming_state: "unknown".to_owned(),
            streaming_unsupported_reason: None,
            tool_calls_state: if self.supports_tools() {
                "supported".to_owned()
            } else {
                "unsupported".to_owned()
            },
            tool_calls_unsupported_reason: None,
            max_context_units: self.max_context_units(),
        }
    }

    fn reliability_policy(&self) -> ModelReliabilityPolicy {
        ModelReliabilityPolicy::default()
    }

    async fn validate_resume_route(&self) -> Result<()> {
        Ok(())
    }

    /// Switchable providers bind research to the effective endpoint and credential reference.
    /// Never return raw URLs, environment contents or credentials.
    fn delegated_route_fingerprint(&self, fallback: Option<usize>) -> Result<Option<String>> {
        anyhow::ensure!(
            fallback.is_none() || self.research_route_fingerprint()?.is_none(),
            "subagent.model_route_unavailable"
        );
        self.research_route_fingerprint()
    }

    fn research_route_fingerprint(&self) -> Result<Option<String>> {
        Ok(None)
    }

    fn primary_route(&self) -> ModelRouteDescriptor {
        ModelRouteDescriptor::from_metadata(self.capability_metadata())
    }

    fn fallback_routes(&self) -> Vec<ModelRouteDescriptor> {
        Vec::new()
    }

    fn fallback_tool_name_policy(&self, _index: usize) -> EffectiveToolNamePolicy {
        self.tool_name_policy()
    }
}
