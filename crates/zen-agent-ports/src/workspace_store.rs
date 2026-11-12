use anyhow::Result;
use async_trait::async_trait;
use zen_agent_domain::{UserId, Workspace, WorkspaceId};

/// Owned workspace storage. Every read is scoped by the owning user at the SQL
/// level in the adapter; there is no unscoped listing for normal callers.
#[async_trait]
pub trait WorkspaceStorePort: Send + Sync {
    /// Atomically creates or returns the owner's unique default workspace.
    async fn ensure_default_workspace(&self, owner_id: &UserId) -> Result<Workspace>;

    async fn create_workspace(&self, workspace: &Workspace) -> Result<Workspace>;

    async fn get_workspace(
        &self,
        owner_id: &UserId,
        workspace_id: &WorkspaceId,
    ) -> Result<Option<Workspace>>;

    async fn default_workspace_for(&self, owner_id: &UserId) -> Result<Option<Workspace>>;

    async fn list_workspaces_for(&self, owner_id: &UserId) -> Result<Vec<Workspace>>;
}
