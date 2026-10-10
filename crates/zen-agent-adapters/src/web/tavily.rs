use super::{transport::Transport, ValidatedWebConfig};
use anyhow::Result;
use async_trait::async_trait;
use std::sync::Arc;
use zen_agent_domain::*;
use zen_agent_ports::{CredentialPoolPort, WebRetrievalPort};

pub struct TavilyWebRetrieval {
    pub(super) transport: Transport,
}
impl TavilyWebRetrieval {
    pub fn new(
        config: ValidatedWebConfig,
        credentials: Arc<dyn CredentialPoolPort>,
    ) -> Result<Self> {
        Ok(Self {
            transport: Transport::new(config, credentials, "https://api.tavily.com")?,
        })
    }
    #[cfg(feature = "web-test-fixture")]
    pub fn new_for_fixture(
        config: ValidatedWebConfig,
        credentials: Arc<dyn CredentialPoolPort>,
        endpoint: &str,
    ) -> Result<Self> {
        Ok(Self {
            transport: Transport::for_fixture(config, credentials, endpoint)?,
        })
    }
}
#[async_trait]
impl WebRetrievalPort for TavilyWebRetrieval {
    async fn search(&self, request: WebSearchRequest) -> Result<WebSearchResult> {
        let response = self
            .transport
            .post_bounded(
                "/search",
                serde_json::to_value(&request.input)?,
                request.deadline,
            )
            .await?;
        if !response
            .get("results")
            .and_then(serde_json::Value::as_array)
            .is_some_and(Vec::is_empty)
        {
            return Err(super::transport::failure("web.provider_response_invalid").into());
        }
        Ok(WebSearchResult {
            items: vec![],
            filtered_count: 0,
            truncated: false,
            usage: ProviderUsage::default(),
        })
    }
    async fn extract(&self, _: WebExtractRequest) -> Result<WebExtractResult> {
        Err(RetrievalError::new("retrieval.runtime_required").into())
    }
}
