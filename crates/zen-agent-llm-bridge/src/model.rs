use std::sync::Arc;

use async_trait::async_trait;
use taiyi_llm_catalog::{CapabilityRequirement, CapabilityValidation, ModelCatalog};
use taiyi_llm_core::LlmDriver;
use taiyi_llm_reliable::{LlmRoute, ReliableLlmDriverBuilder};
use zen_agent_domain::{ChatCompletionRequest, ChatCompletionResult};
use zen_agent_ports::{ChatModelCapabilityMetadata, ChatModelPort};

use crate::config::ZenAgentRuntimeProjection;
use crate::error::llm_error_to_normalized;
use crate::factory::ZenAgentTaiyiDriverFactory;
use crate::project::{
    chat_request_to_llm_request, llm_response_to_chat_result, RequestProjectionContext,
};

#[derive(Clone)]
pub struct TaiyiChatModel {
    driver: Arc<dyn LlmDriver>,
    metadata: TaiyiChatModelMetadata,
}

impl std::fmt::Debug for TaiyiChatModel {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TaiyiChatModel")
            .field("metadata", &self.metadata)
            .finish_non_exhaustive()
    }
}

impl TaiyiChatModel {
    pub fn from_driver(driver: Arc<dyn LlmDriver>, metadata: TaiyiChatModelMetadata) -> Self {
        Self { driver, metadata }
    }

    pub fn from_runtime_projection(
        projection: ZenAgentRuntimeProjection,
        metadata: TaiyiChatModelMetadata,
    ) -> anyhow::Result<Self> {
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
        let mut route = route_config.to_route(default_model)?;
        route = route.with_credential_pool(provider.credential.to_credential_pool()?);

        let factory = ZenAgentTaiyiDriverFactory::new(projection.config.providers)
            .with_anthropic_versions(projection.provider_api_versions);
        let reliable = ReliableLlmDriverBuilder::new(factory)
            .routes(vec![LlmRoute {
                route_id: route.route_id,
                provider_id: route.provider_id,
                model: route.model,
                credential_pool: route.credential_pool,
            }])
            .build()?;

        Ok(Self::from_driver(Arc::new(reliable), metadata))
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
    async fn complete(
        &self,
        request: ChatCompletionRequest,
    ) -> anyhow::Result<ChatCompletionResult> {
        let request = chat_request_to_llm_request(
            request,
            RequestProjectionContext {
                request_id: None,
                provider_profile: self.metadata.provider_profile.clone(),
            },
        )?;
        let response = self
            .driver
            .complete(request)
            .await
            .map_err(|error| anyhow::Error::new(llm_error_to_normalized(error)))?;
        llm_response_to_chat_result(response)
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
