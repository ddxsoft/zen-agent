use anyhow::Result;
use async_trait::async_trait;
use zen_agent_domain::{ActorContext, TeamAuditEvent, TeamAuditPage, TeamAuditQuery};

#[async_trait]
pub trait TeamAuditPort: Send + Sync {
    /// Independent append after a rollback, or for read/external-operation outcomes.
    /// Same-database changes use the adapter's transaction-aware append helper.
    async fn append_detached(&self, event: &TeamAuditEvent) -> Result<()>;
    /// Rechecks current enablement and organization role in the query transaction.
    async fn query_events(
        &self,
        actor: &ActorContext,
        query: &TeamAuditQuery,
    ) -> Result<TeamAuditPage>;
}
