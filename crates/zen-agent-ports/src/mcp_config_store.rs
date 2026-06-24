use anyhow::Result;
use async_trait::async_trait;
use zen_agent_domain::{McpRegistryDraft, WorkspaceId};

/// The persisted revision of the reviewed MCP configuration for one workspace.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpWorkspaceConfigRevision {
    pub workspace_id: WorkspaceId,
    pub revision: String,
}

/// Typed compare-and-swap input reserved for M2 configuration-apply orchestration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpCompareAndSwapDraftRequest {
    pub workspace_id: WorkspaceId,
    pub expected_revision: Option<String>,
    pub draft: McpRegistryDraft,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum McpCompareAndSwapDraftOutcome {
    Applied(McpWorkspaceConfigRevision),
    RevisionConflict(McpWorkspaceConfigRevision),
}

#[async_trait]
pub trait McpConfigStorePort: Send + Sync {
    async fn current_revision(
        &self,
        workspace_id: &WorkspaceId,
    ) -> Result<Option<McpWorkspaceConfigRevision>>;

    async fn compare_and_swap_draft(
        &self,
        request: McpCompareAndSwapDraftRequest,
    ) -> Result<McpCompareAndSwapDraftOutcome>;
}
