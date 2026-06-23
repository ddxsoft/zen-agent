use anyhow::Result;
use async_trait::async_trait;
use zen_agent_domain::{
    McpCatalogSnapshot, McpCatalogSnapshotQuery, McpServerCheckEvidence,
    McpServerEnabledOverride, WorkspaceId,
};

#[async_trait]
pub trait McpOperatorStorePort: Send + Sync {
    async fn get_mcp_server_enabled_override(
        &self,
        workspace_id: &WorkspaceId,
        server_id: &str,
    ) -> Result<Option<McpServerEnabledOverride>>;

    async fn set_mcp_server_enabled_override(
        &self,
        override_record: McpServerEnabledOverride,
    ) -> Result<()>;

    async fn record_mcp_server_check_evidence(
        &self,
        evidence: McpServerCheckEvidence,
    ) -> Result<()>;

    async fn latest_mcp_server_check_evidence(
        &self,
        workspace_id: &WorkspaceId,
        server_id: &str,
    ) -> Result<Option<McpServerCheckEvidence>>;

    async fn replace_catalog_snapshot(&self, snapshot: McpCatalogSnapshot) -> Result<()>;

    async fn current_catalog_snapshot(
        &self,
        query: McpCatalogSnapshotQuery,
    ) -> Result<Option<McpCatalogSnapshot>>;
}
