use std::sync::Arc;

use async_trait::async_trait;
use taiyi_llm_catalog::{CapabilityRequirement, CapabilityValidation, ModelCatalog};
use taiyi_llm_config::{LlmProfileRouteConfig, LlmProviderKind};
use taiyi_llm_core::LlmDriver;
use taiyi_llm_reliable::{
    CredentialStore, FallbackRevertPolicy, LlmFallbackPolicy, LlmRoute, ReliableLlmDriverBuilder,
};
use zen_agent_domain::{ChatCompletionRequest, ChatCompletionResult, ChatModelStreamEvent};
use zen_agent_ports::{
    ChatCompletionWithUsage, ChatModelCapabilityMetadata, ChatModelPort, ChatModelStream,
    ModelAttemptContext, NormalizedProviderUsage,
};

use crate::config::ZenAgentRuntimeProjection;
use crate::error::llm_error_to_normalized;
use crate::factory::ZenAgentTaiyiDriverFactory;
use crate::project::{
    chat_request_to_llm_request, llm_response_to_chat_result, RequestProjectionContext,
};
use crate::stream::{project_stream_event, ZenAgentStreamProjection};

/// Trusted operator limit for one provider request, with no SDK retry/fallback.
#[derive(Debug, Clone, Copy)]
pub struct SingleRequestLimits {
    max_output_tokens: u32,
}
impl SingleRequestLimits {
    pub fn new(max_output_tokens: u32) -> anyhow::Result<Self> {
        anyhow::ensure!(
            max_output_tokens > 0,
            "single-request output token cap must be positive"
        );
        Ok(Self { max_output_tokens })
    }
}

/// Also used to plan a configured fallback before its client is constructed.
/// Anthropic supplies a default only when no max_tokens value was requested.
pub fn request_output_limit(
    configured: Option<u32>,
    requested: Option<u32>,
    anthropic: bool,
) -> Option<u32> {
    configured
        .into_iter()
        .chain(requested)
        .min()
        .or_else(|| anthropic.then_some(1024))
}

// Keep the factory's resolved credential store and operator policy with the
// authorized adapter. A retry gets fresh drivers, including suppression state.
struct DriverConfig {
    factory: ZenAgentTaiyiDriverFactory,
    routes: Vec<LlmRoute>,
    policy: LlmFallbackPolicy,
    anthropic: bool,
}

#[derive(Clone)]
pub struct TaiyiChatModel {
    driver: Arc<dyn LlmDriver>,
    bounded_driver: Option<Arc<dyn LlmDriver>>,
    driver_config: Option<Arc<DriverConfig>>,
    metadata: TaiyiChatModelMetadata,
    request_timeout_ms: u64,
    max_output_tokens: Option<u32>,
}

impl std::fmt::Debug for TaiyiChatModel {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TaiyiChatModel")
            .field("metadata", &self.metadata)
            .field("request_timeout_ms", &self.request_timeout_ms)
            .finish_non_exhaustive()
    }
}

impl TaiyiChatModel {
    pub fn from_driver(driver: Arc<dyn LlmDriver>, metadata: TaiyiChatModelMetadata) -> Self {
        Self {
            driver,
            bounded_driver: None,
            driver_config: None,
            metadata,
            request_timeout_ms: crate::factory::DEFAULT_TIMEOUT_MS,
            max_output_tokens: None,
        }
    }

    pub fn request_timeout_ms(&self) -> u64 {
        self.request_timeout_ms
    }

    fn output_limit(&self, requested: Option<u32>) -> Option<u32> {
        request_output_limit(
            self.max_output_tokens,
            requested,
            self.driver_config
                .as_ref()
                .is_some_and(|config| config.anthropic),
        )
    }

    fn bounded(&self, requested: u32) -> anyhow::Result<Self> {
        anyhow::ensure!(requested > 0, "team.tokens.invalid_output_cap");
        let mut bounded = self.clone();
        bounded.driver = self
            .bounded_driver
            .clone()
            .ok_or_else(|| anyhow::anyhow!("team.tokens.bounded_provider_required"))?;
        bounded.max_output_tokens = self.output_limit(Some(requested));
        Ok(bounded)
    }

    pub fn from_runtime_projection(
        projection: ZenAgentRuntimeProjection,
        metadata: TaiyiChatModelMetadata,
    ) -> anyhow::Result<Self> {
        Self::from_runtime_projection_with_timeout(
            projection,
            metadata,
            crate::factory::DEFAULT_TIMEOUT_MS,
        )
    }

    pub fn from_runtime_projection_with_timeout(
        projection: ZenAgentRuntimeProjection,
        metadata: TaiyiChatModelMetadata,
        timeout_ms: u64,
    ) -> anyhow::Result<Self> {
        Self::from_runtime_projection_with_limits(projection, metadata, timeout_ms, None)
    }

    pub fn from_runtime_projection_with_limits(
        projection: ZenAgentRuntimeProjection,
        metadata: TaiyiChatModelMetadata,
        timeout_ms: u64,
        limits: Option<SingleRequestLimits>,
    ) -> anyhow::Result<Self> {
        Self::from_runtime_projection_with_limits_and_credentials(
            projection, metadata, timeout_ms, limits, None,
        )
    }

    pub fn from_runtime_projection_with_limits_and_credentials(
        projection: ZenAgentRuntimeProjection,
        metadata: TaiyiChatModelMetadata,
        timeout_ms: u64,
        limits: Option<SingleRequestLimits>,
        credential_store: Option<Arc<dyn CredentialStore>>,
    ) -> anyhow::Result<Self> {
        let profile = projection
            .config
            .profiles
            .iter()
            .find(|profile| profile.id == projection.active_profile_id)
            .ok_or_else(|| anyhow::anyhow!("active taiyi profile not found"))?;
        let mut route_configs = Vec::new();
        route_configs.extend(profile.routes.iter());
        for fallback_profile_id in &profile.fallback_profile_ids {
            let fallback_profile = projection
                .config
                .profiles
                .iter()
                .find(|profile| profile.id == *fallback_profile_id)
                .ok_or_else(|| anyhow::anyhow!("fallback taiyi profile not found"))?;
            route_configs.extend(fallback_profile.routes.iter());
        }
        let mut routes = route_configs
            .into_iter()
            .map(|route_config| {
                route_from_config(&projection, route_config, metadata.model.as_str())
            })
            .collect::<anyhow::Result<Vec<_>>>()?;
        if routes.is_empty() {
            return Err(anyhow::anyhow!("active taiyi profile has no routes"));
        }

        let mut policy = LlmFallbackPolicy::default();
        if limits.is_some() {
            routes.truncate(1);
            policy.max_attempts_per_route = 1;
        }
        let timeout_ms = timeout_ms.max(1);
        let anthropic = projection.config.providers.iter().any(|provider| {
            provider.id == routes[0].provider_id
                && matches!(provider.kind, LlmProviderKind::Anthropic)
        });
        let mut factory = ZenAgentTaiyiDriverFactory::new(projection.config.providers)
            .with_anthropic_versions(projection.provider_api_versions)
            .with_timeout_ms(timeout_ms);
        if let Some(store) = credential_store {
            factory = factory.with_shared_credential_store(store);
        }
        Self::build_drivers(
            Arc::new(DriverConfig {
                factory,
                routes,
                policy,
                anthropic,
            }),
            metadata,
            timeout_ms,
            limits.map(|value| value.max_output_tokens),
        )
    }

    /// Recreate the runtime drivers using this model's authorized configuration.
    pub fn rebuild_client(self) -> anyhow::Result<Self> {
        let config = self
            .driver_config
            .ok_or_else(|| anyhow::anyhow!("cannot rebuild an externally supplied taiyi driver"))?;
        Self::build_drivers(
            config,
            self.metadata,
            self.request_timeout_ms,
            self.max_output_tokens,
        )
    }

    fn build_drivers(
        config: Arc<DriverConfig>,
        metadata: TaiyiChatModelMetadata,
        request_timeout_ms: u64,
        max_output_tokens: Option<u32>,
    ) -> anyhow::Result<Self> {
        // Team attempts use one route and one SDK attempt. Outer runtime retry
        // and fallback remain responsible for generating a fresh budget attempt.
        let bounded = ReliableLlmDriverBuilder::new(config.factory.clone())
            .routes(vec![config.routes[0].clone()])
            .policy(LlmFallbackPolicy {
                max_attempts_per_route: 1,
                suppress_ttl_ms: 0,
                revert_policy: FallbackRevertPolicy::AfterTtlMs(0),
                ..Default::default()
            })
            .build()?;
        let reliable = ReliableLlmDriverBuilder::new(config.factory.clone())
            .routes(config.routes.clone())
            .policy(config.policy.clone())
            .build()?;

        Ok(Self {
            driver: Arc::new(reliable),
            bounded_driver: Some(Arc::new(bounded)),
            driver_config: Some(config),
            metadata,
            request_timeout_ms,
            max_output_tokens,
        })
    }

    pub fn from_runtime_projection_with_catalog_validation(
        projection: ZenAgentRuntimeProjection,
        metadata: TaiyiChatModelMetadata,
        catalog: &ModelCatalog,
    ) -> anyhow::Result<Self> {
        validate_runtime_projection_against_catalog(&projection, &metadata, catalog)?;
        Self::from_runtime_projection(projection, metadata)
    }
}

fn route_from_config(
    projection: &ZenAgentRuntimeProjection,
    route_config: &LlmProfileRouteConfig,
    metadata_model: &str,
) -> anyhow::Result<LlmRoute> {
    let provider = projection
        .config
        .providers
        .iter()
        .find(|provider| provider.id == route_config.provider_id)
        .ok_or_else(|| anyhow::anyhow!("taiyi route provider not found"))?;
    let default_model = provider.default_model.as_deref().unwrap_or(metadata_model);
    let route = route_config
        .to_route(default_model)?
        .with_credential_pool(provider.credential.to_credential_pool()?);
    Ok(LlmRoute {
        route_id: route.route_id,
        provider_id: route.provider_id,
        model: route.model,
        credential_pool: route.credential_pool,
    })
}

fn validate_runtime_projection_against_catalog(
    projection: &ZenAgentRuntimeProjection,
    metadata: &TaiyiChatModelMetadata,
    catalog: &ModelCatalog,
) -> anyhow::Result<()> {
    let profile = projection
        .config
        .profiles
        .iter()
        .find(|profile| profile.id == projection.active_profile_id)
        .ok_or_else(|| anyhow::anyhow!("active taiyi profile not found"))?;
    let route_config = profile
        .routes
        .first()
        .ok_or_else(|| anyhow::anyhow!("active taiyi profile has no routes"))?;
    let provider = projection
        .config
        .providers
        .iter()
        .find(|provider| provider.id == route_config.provider_id)
        .ok_or_else(|| anyhow::anyhow!("taiyi route provider not found"))?;
    let default_model = provider
        .default_model
        .as_deref()
        .unwrap_or(metadata.model.as_str());
    let route = route_config.to_route(default_model)?;
    let requirement = CapabilityRequirement {
        needs_tools: provider.capabilities.tool_calling,
        needs_streaming: provider.capabilities.streaming,
        needs_json_mode: provider.capabilities.json_object,
        estimated_context_tokens: metadata.max_context_units,
        required_input_modalities: Vec::new(),
        required_output_modalities: Vec::new(),
        needs_system_prompt: false,
        ..Default::default()
    };

    match catalog.validate_model_capabilities(&route.provider_id, &route.model, &requirement)? {
        CapabilityValidation::Supported => Ok(()),
        unsupported @ CapabilityValidation::Unsupported { .. } => Err(anyhow::anyhow!(
            "catalog capability validation failed: {unsupported:?}"
        )),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaiyiChatModelMetadata {
    pub provider: String,
    pub model: String,
    pub supports_tools: bool,
    pub tool_calls_unsupported_reason: Option<String>,
    pub supports_streaming: bool,
    pub streaming_unsupported_reason: Option<String>,
    pub max_context_units: Option<u32>,
    pub provider_profile: Option<String>,
}

impl TaiyiChatModelMetadata {
    pub fn new(provider: impl Into<String>, model: impl Into<String>) -> Self {
        Self {
            provider: provider.into(),
            model: model.into(),
            supports_tools: true,
            tool_calls_unsupported_reason: None,
            supports_streaming: false,
            streaming_unsupported_reason: Some("streaming_bridge_not_validated".to_owned()),
            max_context_units: None,
            provider_profile: None,
        }
    }

    pub fn with_tools(mut self, supports_tools: bool, reason: Option<String>) -> Self {
        self.supports_tools = supports_tools;
        self.tool_calls_unsupported_reason = reason;
        self
    }

    pub fn with_streaming(mut self, supports_streaming: bool, reason: Option<String>) -> Self {
        self.supports_streaming = supports_streaming;
        self.streaming_unsupported_reason = reason;
        self
    }

    pub fn with_max_context_units(mut self, max_context_units: Option<u32>) -> Self {
        self.max_context_units = max_context_units;
        self
    }

    pub fn with_provider_profile(mut self, provider_profile: Option<String>) -> Self {
        self.provider_profile = provider_profile;
        self
    }
}

#[async_trait]
impl ChatModelPort for TaiyiChatModel {
    fn effective_output_limit(
        &self,
        _fallback: Option<usize>,
        requested: Option<u32>,
    ) -> anyhow::Result<Option<u32>> {
        Ok(self.output_limit(requested))
    }

    fn supports_bounded_attempts(&self) -> bool {
        self.bounded_driver.is_some()
    }

    async fn complete_bounded_attempt(
        &self,
        request: ChatCompletionRequest,
        attempt: &ModelAttemptContext,
        max_output_tokens: u32,
    ) -> anyhow::Result<ChatCompletionWithUsage> {
        self.bounded(max_output_tokens)?
            .complete_attempt_with_usage(request, attempt)
            .await
    }

    async fn stream_bounded_attempt(
        &self,
        request: ChatCompletionRequest,
        _attempt: &ModelAttemptContext,
        max_output_tokens: u32,
    ) -> anyhow::Result<ChatModelStream> {
        self.bounded(max_output_tokens)?.stream(request).await
    }

    async fn complete(
        &self,
        request: ChatCompletionRequest,
    ) -> anyhow::Result<ChatCompletionResult> {
        let mut request = chat_request_to_llm_request(
            request,
            RequestProjectionContext {
                request_id: None,
                provider_profile: self.metadata.provider_profile.clone(),
            },
        )?;
        request.max_tokens = self.max_output_tokens;
        let response = self
            .driver
            .complete(request)
            .await
            .map_err(|error| anyhow::Error::new(llm_error_to_normalized(error)))?;
        llm_response_to_chat_result(response)
    }

    async fn complete_attempt_with_usage(
        &self,
        request: ChatCompletionRequest,
        _attempt: &ModelAttemptContext,
    ) -> anyhow::Result<ChatCompletionWithUsage> {
        let mut request = chat_request_to_llm_request(
            request,
            RequestProjectionContext {
                request_id: None,
                provider_profile: self.metadata.provider_profile.clone(),
            },
        )?;
        request.max_tokens = self.max_output_tokens;
        let response = self
            .driver
            .complete(request)
            .await
            .map_err(|error| anyhow::Error::new(llm_error_to_normalized(error)))?;
        let usage = response
            .usage
            .as_ref()
            .map(|usage| NormalizedProviderUsage {
                input_tokens: usage.input_tokens,
                output_tokens: usage.output_tokens,
                total_tokens: usage.total_tokens,
            });
        Ok(ChatCompletionWithUsage {
            completion: llm_response_to_chat_result(response)?,
            usage,
        })
    }

    async fn stream(&self, request: ChatCompletionRequest) -> anyhow::Result<ChatModelStream> {
        let mut request = chat_request_to_llm_request(
            request,
            RequestProjectionContext {
                request_id: None,
                provider_profile: self.metadata.provider_profile.clone(),
            },
        )?;
        request.max_tokens = self.max_output_tokens;
        let stream = self.driver.stream(request);
        Ok(Box::pin(tokio_stream::StreamExt::filter_map(
            stream,
            |event| match event {
                Ok(event) => project_stream_event(event)
                    .map(|projection| Ok(stream_projection_to_chat_event(projection))),
                Err(error) => Some(Err(anyhow::Error::new(llm_error_to_normalized(error)))),
            },
        )))
    }

    fn provider_label(&self) -> String {
        self.metadata.provider.clone()
    }

    fn model_label(&self) -> String {
        self.metadata.model.clone()
    }

    fn supports_tools(&self) -> bool {
        self.metadata.supports_tools
    }

    fn supports_streaming(&self) -> bool {
        self.metadata.supports_streaming
    }

    fn max_context_units(&self) -> Option<u32> {
        self.metadata.max_context_units
    }

    fn capability_metadata(&self) -> ChatModelCapabilityMetadata {
        ChatModelCapabilityMetadata {
            provider: self.provider_label(),
            model: self.model_label(),
            streaming_state: if self.supports_streaming() {
                "supported".to_owned()
            } else {
                "unsupported".to_owned()
            },
            streaming_unsupported_reason: self.metadata.streaming_unsupported_reason.clone(),
            tool_calls_state: if self.supports_tools() {
                "supported".to_owned()
            } else {
                "unsupported".to_owned()
            },
            tool_calls_unsupported_reason: self.metadata.tool_calls_unsupported_reason.clone(),
            max_context_units: self.max_context_units(),
        }
    }
}

fn stream_projection_to_chat_event(projection: ZenAgentStreamProjection) -> ChatModelStreamEvent {
    match projection {
        ZenAgentStreamProjection::MessageStarted => ChatModelStreamEvent::MessageStarted,
        ZenAgentStreamProjection::AssistantTextDelta { delta } => {
            ChatModelStreamEvent::AssistantTextDelta { delta }
        }
        ZenAgentStreamProjection::ThinkingDelta { delta } => {
            ChatModelStreamEvent::ThinkingDelta { delta }
        }
        ZenAgentStreamProjection::ToolCallStarted { id, name } => {
            ChatModelStreamEvent::ToolCallStarted { id, name }
        }
        ZenAgentStreamProjection::ToolCallArgumentsDelta { id, delta } => {
            ChatModelStreamEvent::ToolCallArgumentsDelta { id, delta }
        }
        ZenAgentStreamProjection::ToolCallEnded { id } => {
            ChatModelStreamEvent::ToolCallEnded { id }
        }
        ZenAgentStreamProjection::Usage {
            input_tokens,
            output_tokens,
            total_tokens,
        } => ChatModelStreamEvent::Usage {
            input_tokens,
            output_tokens,
            total_tokens,
        },
        ZenAgentStreamProjection::MessageEnded { finish_reason } => {
            ChatModelStreamEvent::MessageEnded { finish_reason }
        }
        ZenAgentStreamProjection::ProviderError { .. } => ChatModelStreamEvent::MessageEnded {
            finish_reason: Some("provider_error".to_owned()),
        },
    }
}
