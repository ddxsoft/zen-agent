use anyhow::Result;
use time::OffsetDateTime;
use zen_agent_domain::*;

#[async_trait::async_trait]
pub trait KnowledgeFeedbackStorePort: Send + Sync {
    /// Restore a retained search owner for a trusted local user entry. Callers
    /// must also check the current session/workspace/authorization root.
    async fn retained_search_owner(
        &self,
        _session: &SessionId,
        _search: &str,
    ) -> Result<RetrievalOwner> {
        anyhow::bail!("knowledge.feedback_search_unavailable")
    }
    async fn record_use(&self, event: &KnowledgeUseEvent) -> Result<()>;
    async fn record_feedback(
        &self,
        scope: &RetrievalOwner,
        origin: KnowledgeFeedbackOrigin,
        input: &KnowledgeFeedbackInput,
    ) -> Result<KnowledgeFeedbackReceipt>;
    async fn usage(&self, query: &KnowledgeUsageQuery) -> Result<KnowledgeUsageReport>;
    async fn prune(&self, now: OffsetDateTime, limit: u16) -> Result<u32>;
    async fn set_retention_days(&self, days: u8) -> Result<()>;
    /// Separate counter, also usable when a diagnostic write times out/fails.
    async fn note_dropped(&self, workspace_id: &str) -> Result<()>;
}
