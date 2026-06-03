use anyhow::{anyhow, ensure};
use std::collections::BTreeMap;
use taiyi_llm_config::{
    LlmCapabilities, LlmFallbackPolicyConfig, LlmProfileConfig, LlmProfileRouteConfig,
    LlmProviderConfig, LlmProviderCredentialConfig, LlmProviderKind, LlmProviderRequestDefaults,
    LlmRuntimeConfig,
};
use zen_agent_domain::ProviderApiFormat;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ZenAgentProviderStatusInput {
    pub profile_id: String,
    pub provider_id: String,
    pub api_format: ProviderApiFormat,
    pub base_url: Option<String>,
    pub api_version: Option<String>,
    pub credential_ref: Option<String>,
    pub credential_env_names: Vec<String>,
    pub active_model: String,
    pub supports_tools: bool,
    pub supports_streaming: bool,
    pub max_context_units: Option<u32>,
    pub readiness_state: String,
    pub trust_state: String,
    pub fallback_routes: Vec<ZenAgentFallbackRouteInput>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ZenAgentFallbackRouteInput {
    pub profile_id: String,
    pub provider_id: String,
    pub api_format: ProviderApiFormat,
    pub base_url: Option<String>,
    pub api_version: Option<String>,
    pub credential_env_names: Vec<String>,
    pub model: String,
    pub supports_tools: bool,
    pub supports_streaming: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ZenAgentRuntimeProjection {
    pub config: LlmRuntimeConfig,
    pub active_profile_id: String,
    pub provider_api_versions: BTreeMap<String, String>,
}

pub fn provider_status_to_runtime_config(
    status: &ZenAgentProviderStatusInput,
) -> anyhow::Result<ZenAgentRuntimeProjection> {
    ensure!(
        status.readiness_state.eq_ignore_ascii_case("ready"),
        "provider profile {} is not ready: {}",
        status.profile_id,
        status.readiness_state
    );
    ensure!(
        !status.trust_state.eq_ignore_ascii_case("blocked"),
        "provider profile {} trust state is blocked",
        status.profile_id
    );
    ensure!(
        !status.active_model.trim().is_empty(),
        "active model must not be empty"
    );

    let mut providers = vec![provider_config_from_status(status)];
    let mut profiles = vec![profile_config_from_status(status)];
    let mut fallback_profile_ids = Vec::new();

    let mut provider_api_versions = BTreeMap::new();
    if let Some(api_version) = status.api_version.clone() {
        provider_api_versions.insert(status.provider_id.clone(), api_version);
    }

    for fallback in &status.fallback_routes {
        ensure!(
            !fallback.profile_id.trim().is_empty(),
            "fallback profile_id must not be empty"
        );
        ensure!(
            !fallback.provider_id.trim().is_empty(),
            "fallback provider_id must not be empty"
        );
        ensure!(
            !fallback.model.trim().is_empty(),
            "fallback model must not be empty"
        );

        providers.push(provider_config_from_fallback(fallback));
        profiles.push(profile_config_from_fallback(fallback));
        fallback_profile_ids.push(fallback.profile_id.clone());
        if let Some(api_version) = fallback.api_version.clone() {
            provider_api_versions.insert(fallback.provider_id.clone(), api_version);
        }
    }

    profiles[0].fallback_profile_ids = fallback_profile_ids;

    Ok(ZenAgentRuntimeProjection {
        config: LlmRuntimeConfig {
            providers,
            profiles,
        },
        active_profile_id: status.profile_id.clone(),
        provider_api_versions,
    })
}

fn provider_config_from_status(status: &ZenAgentProviderStatusInput) -> LlmProviderConfig {
    LlmProviderConfig {
        id: status.provider_id.clone(),
        kind: api_format_to_provider_kind(status.api_format),
        endpoint: status.base_url.clone(),
        default_model: Some(status.active_model.clone()),
        credential: credential_config(&status.credential_env_names),
        capabilities: LlmCapabilities {
            text: true,
            tool_calling: status.supports_tools,
            json_object: false,
            streaming: status.supports_streaming,
            vision: false,
        },
        defaults: LlmProviderRequestDefaults::default(),
    }
}

fn profile_config_from_status(status: &ZenAgentProviderStatusInput) -> LlmProfileConfig {
    LlmProfileConfig {
        id: status.profile_id.clone(),
        routes: vec![LlmProfileRouteConfig {
            route_id: format!("{}:{}", status.profile_id, status.provider_id),
            provider_id: status.provider_id.clone(),
            model: Some(status.active_model.clone()),
        }],
        fallback_profile_ids: Vec::new(),
        fallback_policy: LlmFallbackPolicyConfig::default(),
        required_capabilities: LlmCapabilities {
            text: true,
            tool_calling: status.supports_tools,
            json_object: false,
            streaming: status.supports_streaming,
            vision: false,
        },
    }
}

fn provider_config_from_fallback(route: &ZenAgentFallbackRouteInput) -> LlmProviderConfig {
    LlmProviderConfig {
        id: route.provider_id.clone(),
        kind: api_format_to_provider_kind(route.api_format),
        endpoint: route.base_url.clone(),
        default_model: Some(route.model.clone()),
        credential: credential_config(&route.credential_env_names),
        capabilities: LlmCapabilities {
            text: true,
            tool_calling: route.supports_tools,
            json_object: false,
            streaming: route.supports_streaming,
            vision: false,
        },
        defaults: LlmProviderRequestDefaults::default(),
    }
}

fn profile_config_from_fallback(route: &ZenAgentFallbackRouteInput) -> LlmProfileConfig {
    LlmProfileConfig {
        id: route.profile_id.clone(),
        routes: vec![LlmProfileRouteConfig {
            route_id: format!("{}:{}", route.profile_id, route.provider_id),
            provider_id: route.provider_id.clone(),
            model: Some(route.model.clone()),
        }],
        fallback_profile_ids: Vec::new(),
        fallback_policy: LlmFallbackPolicyConfig::default(),
        required_capabilities: LlmCapabilities {
            text: true,
            tool_calling: route.supports_tools,
            json_object: false,
            streaming: route.supports_streaming,
            vision: false,
        },
    }
}

fn api_format_to_provider_kind(api_format: ProviderApiFormat) -> LlmProviderKind {
    match api_format {
        ProviderApiFormat::OpenAiCompatible => LlmProviderKind::OpenAiCompatible,
        ProviderApiFormat::AnthropicCompatible => LlmProviderKind::Anthropic,
        ProviderApiFormat::Stub => LlmProviderKind::Static,
    }
}

fn credential_config(env_names: &[String]) -> LlmProviderCredentialConfig {
    if env_names.is_empty() {
        LlmProviderCredentialConfig::None
    } else {
        LlmProviderCredentialConfig::Env {
            names: env_names.to_vec(),
        }
    }
}

pub fn provider_kind_for_api_format(
    api_format: ProviderApiFormat,
) -> anyhow::Result<LlmProviderKind> {
    match api_format {
        ProviderApiFormat::OpenAiCompatible
        | ProviderApiFormat::AnthropicCompatible
        | ProviderApiFormat::Stub => Ok(api_format_to_provider_kind(api_format)),
    }
}

pub fn require_supported_provider_kind(kind: &LlmProviderKind) -> anyhow::Result<()> {
    match kind {
        LlmProviderKind::OpenAiCompatible
        | LlmProviderKind::Anthropic
        | LlmProviderKind::Static => Ok(()),
        LlmProviderKind::Ollama => Err(anyhow!(
            "provider kind ollama is not supported by zen-agent bridge"
        )),
    }
}
