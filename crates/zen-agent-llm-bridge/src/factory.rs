use std::collections::BTreeMap;
use std::sync::Arc;

use async_trait::async_trait;
use taiyi_llm_adapters::{
    AnthropicDriver, AnthropicDriverConfig, HttpTransportPolicy, OpenAiCompatibleDriver,
    OpenAiCompatibleDriverConfig, StaticDriver,
};
use taiyi_llm_config::{LlmProviderConfig, LlmProviderKind};
use taiyi_llm_core::{LlmDriver, LlmError};
use taiyi_llm_reliable::{
    CredentialPool, CredentialStore, EnvCredentialStore, LlmDriverFactory, LlmRoute,
    ProviderCredential,
};

pub const DEFAULT_TIMEOUT_MS: u64 = 30_000;
const DEFAULT_RESPONSE_EXCERPT_CHARS: usize = 2_048;
// SSE framing, per-chunk usage and hidden reasoning count toward the transport
// budget too. Keep long, valid streams bounded without the SDK's 1 MiB cutoff.
const OPENAI_RESPONSE_BYTES: usize = 8 * 1024 * 1024;

#[derive(Debug, Clone)]
pub struct ZenAgentTaiyiDriverFactory {
    providers: BTreeMap<String, LlmProviderConfig>,
    credential_store: EnvCredentialStore,
    timeout_ms: u64,
    response_excerpt_chars: usize,
    static_text_fixtures: BTreeMap<String, String>,
    anthropic_versions: BTreeMap<String, String>,
}

impl ZenAgentTaiyiDriverFactory {
    pub fn new(providers: Vec<LlmProviderConfig>) -> Self {
        Self {
            providers: providers
                .into_iter()
                .map(|provider| (provider.id.clone(), provider))
                .collect(),
            credential_store: EnvCredentialStore::from_process_env(),
            timeout_ms: DEFAULT_TIMEOUT_MS,
            response_excerpt_chars: DEFAULT_RESPONSE_EXCERPT_CHARS,
            static_text_fixtures: BTreeMap::new(),
            anthropic_versions: BTreeMap::new(),
        }
    }

    pub fn with_credential_store(mut self, credential_store: EnvCredentialStore) -> Self {
        self.credential_store = credential_store;
        self
    }

    pub fn with_timeout_ms(mut self, timeout_ms: u64) -> Self {
        self.timeout_ms = timeout_ms;
        self
    }

    pub fn with_response_excerpt_chars(mut self, response_excerpt_chars: usize) -> Self {
        self.response_excerpt_chars = response_excerpt_chars;
        self
    }

    pub fn with_static_text_fixture(
        mut self,
        provider_id: impl Into<String>,
        text: impl Into<String>,
    ) -> Self {
        self.static_text_fixtures
            .insert(provider_id.into(), text.into());
        self
    }

    pub fn with_anthropic_versions(mut self, versions: BTreeMap<String, String>) -> Self {
        self.anthropic_versions = versions;
        self
    }
}

#[async_trait]
impl LlmDriverFactory for ZenAgentTaiyiDriverFactory {
    async fn build_driver(&self, route: &LlmRoute) -> Result<Arc<dyn LlmDriver>, LlmError> {
        let provider = self.providers.get(&route.provider_id).ok_or_else(|| {
            LlmError::unsupported(format!("unknown provider id {}", route.provider_id))
        })?;

        match provider.kind {
            LlmProviderKind::OpenAiCompatible => {
                Ok(Arc::new(OpenAiCompatibleDriver::new_with_transport_policy(
                    OpenAiCompatibleDriverConfig {
                        provider_id: provider.id.clone(),
                        base_url: provider
                            .endpoint
                            .clone()
                            .unwrap_or_else(|| "https://api.openai.com/v1".to_owned()),
                        model: route.model.clone(),
                        api_key: self.resolve_api_key(route, provider)?,
                        timeout_ms: self.timeout_ms,
                        response_excerpt_chars: self.response_excerpt_chars,
                    },
                    HttpTransportPolicy {
                        max_response_bytes: OPENAI_RESPONSE_BYTES,
                    },
                )))
            }
            LlmProviderKind::Anthropic => {
                Ok(Arc::new(AnthropicDriver::new(AnthropicDriverConfig {
                    provider_id: provider.id.clone(),
                    base_url: provider
                        .endpoint
                        .clone()
                        .unwrap_or_else(|| "https://api.anthropic.com".to_owned()),
                    model: route.model.clone(),
                    api_key: self.resolve_api_key(route, provider)?,
                    anthropic_version: self
                        .anthropic_versions
                        .get(&provider.id)
                        .cloned()
                        .unwrap_or_else(|| "2023-06-01".to_owned()),
                    timeout_ms: self.timeout_ms,
                    response_excerpt_chars: self.response_excerpt_chars,
                })))
            }
            LlmProviderKind::Static => {
                let text = self
                    .static_text_fixtures
                    .get(&provider.id)
                    .cloned()
                    .unwrap_or_else(|| "static response".to_owned());
                Ok(Arc::new(StaticDriver::from_text(text)))
            }
            LlmProviderKind::Ollama => Err(LlmError::unsupported(
                "provider kind ollama is not supported by zen-agent bridge",
            )),
        }
    }
}

impl ZenAgentTaiyiDriverFactory {
    #[allow(clippy::result_large_err)] // LlmError is fixed by the upstream driver contract.
    fn resolve_api_key(
        &self,
        route: &LlmRoute,
        provider: &LlmProviderConfig,
    ) -> Result<Option<String>, LlmError> {
        let pool = match &route.credential_pool {
            Some(pool) => pool,
            None => &provider
                .credential
                .to_credential_pool()
                .map_err(|error| LlmError::unsupported(error.to_string()))?,
        };
        credential_from_pool(pool, &self.credential_store).map(|credential| match credential {
            ProviderCredential::BearerToken { token } => Some(token),
            ProviderCredential::ApiKeyHeader { value, .. } => Some(value),
            ProviderCredential::None => None,
        })
    }
}

#[allow(clippy::result_large_err)] // CredentialStore exposes the upstream LlmError directly.
fn credential_from_pool(
    pool: &CredentialPool,
    store: &dyn CredentialStore,
) -> Result<ProviderCredential, LlmError> {
    let credential_ref = pool
        .next_ref()
        .ok_or_else(|| LlmError::unsupported("credential pool is empty"))?;
    store.resolve(&credential_ref)
}
