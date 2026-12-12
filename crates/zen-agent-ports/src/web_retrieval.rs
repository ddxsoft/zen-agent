use anyhow::Result;
use async_trait::async_trait;
use zen_agent_domain::{WebExtractRequest, WebExtractResult, WebSearchRequest, WebSearchResult};

pub type WebDispatchAuthorization<'a> =
    std::pin::Pin<Box<dyn std::future::Future<Output = Result<()>> + Send + 'a>>;

#[async_trait]
pub trait WebRetrievalPort: Send + Sync {
    async fn search(&self, request: WebSearchRequest) -> Result<WebSearchResult>;
    async fn extract(&self, request: WebExtractRequest) -> Result<WebExtractResult>;

    /// Use only for trusted delegated calls. Implementations must authorize after
    /// preparing credentials and before sending the request.
    async fn search_authorized(
        &self,
        _request: WebSearchRequest,
        _authorize: WebDispatchAuthorization<'_>,
    ) -> Result<WebSearchResult> {
        Err(zen_agent_domain::RetrievalError::new("web.provider_qualification_required").into())
    }

    async fn extract_authorized(
        &self,
        _request: WebExtractRequest,
        _authorize: WebDispatchAuthorization<'_>,
    ) -> Result<WebExtractResult> {
        Err(zen_agent_domain::RetrievalError::new("web.provider_qualification_required").into())
    }
}
