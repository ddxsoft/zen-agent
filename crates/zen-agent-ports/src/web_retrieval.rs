use anyhow::Result;
use async_trait::async_trait;
use zen_agent_domain::{WebExtractRequest, WebExtractResult, WebSearchRequest, WebSearchResult};

#[async_trait]
pub trait WebRetrievalPort: Send + Sync {
    async fn search(&self, request: WebSearchRequest) -> Result<WebSearchResult>;
    async fn extract(&self, request: WebExtractRequest) -> Result<WebExtractResult>;
}
