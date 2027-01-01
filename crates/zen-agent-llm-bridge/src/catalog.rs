use taiyi_llm_catalog::{
    select_catalog_routes, CapabilityRequirement, CapabilityValidation, CatalogCostEstimationError,
    CatalogError, CostEstimate, ModelCatalog, ProviderKind, RouteSelection, RouteSelectionError,
    RouteSelectionRequest,
};
use taiyi_llm_core::LlmUsage;
use taiyi_llm_reliable::LlmRoute;
use zen_agent_domain::ProviderApiFormat;

use crate::config::{ZenAgentProviderStatusInput, ZenAgentRuntimeProjection};

pub fn catalog_provider_kind_for_api_format(api_format: ProviderApiFormat) -> ProviderKind {
    match api_format {
        ProviderApiFormat::OpenAiCompatible => ProviderKind::OpenAiCompatible,
        ProviderApiFormat::AnthropicCompatible => ProviderKind::Anthropic,
        ProviderApiFormat::Stub => ProviderKind::Static,
    }
}

pub fn capability_requirement_from_provider_status(
    status: &ZenAgentProviderStatusInput,
) -> CapabilityRequirement {
    CapabilityRequirement {
        needs_tools: status.supports_tools,
        needs_streaming: status.supports_streaming,
        needs_json_mode: false,
        estimated_context_tokens: status.max_context_units,
        required_input_modalities: Vec::new(),
        required_output_modalities: Vec::new(),
        needs_system_prompt: false,
        ..Default::default()
    }
}

pub fn catalog_route_candidates_from_runtime_projection(
    projection: &ZenAgentRuntimeProjection,
) -> anyhow::Result<Vec<LlmRoute>> {
    let mut routes = Vec::new();

    for profile in &projection.config.profiles {
        for route in &profile.routes {
            let provider = projection
                .config
                .providers
                .iter()
                .find(|provider| provider.id == route.provider_id)
                .ok_or_else(|| anyhow::anyhow!("taiyi catalog route provider not found"))?;
            let default_model = provider
                .default_model
                .as_deref()
                .ok_or_else(|| anyhow::anyhow!("taiyi catalog route default model not found"))?;
            routes.push(route.to_route(default_model)?);
        }
    }

    Ok(routes)
}

pub fn validate_status_against_catalog(
    status: &ZenAgentProviderStatusInput,
    catalog: &ModelCatalog,
) -> Result<CapabilityValidation, CatalogError> {
    catalog.validate_model_capabilities(
        &status.provider_id,
        &status.active_model,
        &capability_requirement_from_provider_status(status),
    )
}

pub fn estimate_status_usage_cost(
    catalog: &ModelCatalog,
    provider_id: &str,
    model_id: &str,
    usage: &LlmUsage,
) -> Result<CostEstimate, CatalogCostEstimationError> {
    catalog.estimate_model_cost(provider_id, model_id, Some(usage))
}

pub fn stream_usage_to_llm_usage(
    input_tokens: Option<u32>,
    output_tokens: Option<u32>,
    total_tokens: Option<u32>,
) -> LlmUsage {
    LlmUsage {
        input_tokens,
        output_tokens,
        total_tokens,
        ..Default::default()
    }
}

pub fn estimate_stream_usage_cost(
    catalog: &ModelCatalog,
    provider_id: &str,
    model_id: &str,
    input_tokens: Option<u32>,
    output_tokens: Option<u32>,
    total_tokens: Option<u32>,
) -> Result<CostEstimate, CatalogCostEstimationError> {
    let usage = stream_usage_to_llm_usage(input_tokens, output_tokens, total_tokens);
    estimate_status_usage_cost(catalog, provider_id, model_id, &usage)
}

pub fn select_catalog_routes_for_host(
    catalog: &ModelCatalog,
    request: RouteSelectionRequest,
) -> Result<RouteSelection, RouteSelectionError> {
    select_catalog_routes(catalog, request)
}
