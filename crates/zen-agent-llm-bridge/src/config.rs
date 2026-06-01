use anyhow::{anyhow, ensure};
use std::collections::BTreeMap;
use taiyi_llm_config::{
    LlmCapabilities, LlmFallbackPolicyConfig, LlmProfileConfig, LlmProfileRouteConfig,
    LlmProviderConfig, LlmProviderCredentialConfig, LlmProviderKind,
    LlmProviderRequestDefaults, LlmRuntimeConfig,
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

    let provider = LlmProviderConfig {
        id: status.provider_id.clone(),
        kind: api_format_to_provider_kind(status.api_format),
        endpoint: status.base_url.clone(),
        default_model: Some(status.active_model.clone()),
        credential: credential_config(status),
        capabilities: LlmCapabilities {
            text: true,
            tool_calling: status.supports_tools,
            json_object: false,
            streaming: status.supports_streaming,
            vision: false,
        },
        defaults: LlmProviderRequestDefaults::default(),
    };

    let profile = LlmProfileConfig {
        id: status.profile_id.clone(),
        routes: vec![LlmProfileRouteConfig {
            route_id: format!("{}:{}", status.profile_id, status.provider_id),
            provider_id: status.provider_id.clone(),
            model: Some(status.active_model.clone()),
        }],
        fallback_profile_ids: Vec::new(),
        fallback_policy: LlmFallbackPolicyConfig::default(),
        required_capabilities: provider.capabilities.clone(),
    };

    let mut provider_api_versions = BTreeMap::new();
    if let Some(api_version) = status.api_version.clone() {
        provider_api_versions.insert(status.provider_id.clone(), api_version);
    }

    Ok(ZenAgentRuntimeProjection {
        config: LlmRuntimeConfig {
            providers: vec![provider],
            profiles: vec![profile],
        },
        active_profile_id: status.profile_id.clone(),
        provider_api_versions,
    })
}

fn api_format_to_provider_kind(api_format: ProviderApiFormat) -> LlmProviderKind {
    match api_format {
        ProviderApiFormat::OpenAiCompatible => LlmProviderKind::OpenAiCompatible,
        ProviderApiFormat::AnthropicCompatible => LlmProviderKind::Anthropic,
        ProviderApiFormat::Stub => LlmProviderKind::Static,
    }
}

fn credential_config(status: &ZenAgentProviderStatusInput) -> LlmProviderCredentialConfig {
    if status.credential_env_names.is_empty() {
        LlmProviderCredentialConfig::None
    } else {
        LlmProviderCredentialConfig::Env {
            names: status.credential_env_names.clone(),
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
