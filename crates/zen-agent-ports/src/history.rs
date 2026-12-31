use anyhow::Result;
use async_trait::async_trait;
use zen_agent_domain::{
    HistoryAccessScope, HistoryAnchor, HistoryProjectionProgress, HistoryReadPage, HistorySearch,
    HistorySearchPage, HistorySourceContent,
};

/// Derived evidence only; every body must be revalidated against runtime_events.
#[async_trait]
pub trait HistoryStorePort: Send + Sync {
    /// Ready only when a complete projection is active and FTS is available.
    async fn index_ready(&self) -> Result<bool> {
        Ok(false)
    }
    /// Compare the complete original event with its bounded read receipt in SQL.
    /// Only booleans are returned; do not materialize the same payload twice.
    async fn verify_read_sources(
        &self,
        _scope: &HistoryAccessScope,
        _sources: &[HistorySourceContent],
    ) -> Result<()> {
        anyhow::bail!("history.source_verification_unavailable")
    }
    /// Return-boundary authority check; unsupported stores must not serve a
    /// cached page through App composition.
    async fn verify_anchors(
        &self,
        _scope: &HistoryAccessScope,
        _anchors: &[HistoryAnchor],
    ) -> Result<()> {
        anyhow::bail!("history.source_verification_unavailable")
    }
    /// Revalidate one saved read page without reissuing handles. Stores that
    /// only support the stricter search budget may reject larger read pages.
    async fn verify_read_anchors(
        &self,
        scope: &HistoryAccessScope,
        anchors: &[HistoryAnchor],
    ) -> Result<()> {
        self.verify_anchors(scope, anchors).await
    }
    async fn request_reindex(&self, desired_nonce: u64) -> Result<()>;
    async fn project_page(&self, limit: u16) -> Result<HistoryProjectionProgress>;
    async fn search(
        &self,
        scope: &HistoryAccessScope,
        query: &HistorySearch,
    ) -> Result<HistorySearchPage>;
    async fn read_anchor(
        &self,
        scope: &HistoryAccessScope,
        anchor: &HistoryAnchor,
        before: u8,
        after: u8,
        cursor: Option<&str>,
    ) -> Result<HistoryReadPage>;
}
