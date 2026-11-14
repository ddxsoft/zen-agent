use anyhow::Result;
use async_trait::async_trait;
use zen_agent_domain::{UserId, Workspace, WorkspaceId};

/// Owned workspace storage. Every read is scoped by the owning user at the SQL
/// level in the adapter; there is no unscoped listing for normal callers.
#[async_trait]
pub trait WorkspaceStorePort: Send + Sync {
    async fn owned_workspace_page(&self, _actor: &zen_agent_domain::ActorContext, _after: Option<&str>, _limit: usize)
        -> Result<zen_agent_domain::OwnedWorkspacePage> {
        anyhow::bail!("team.management.unavailable")
    }
    async fn create_owned_workspace(&self, _actor: &zen_agent_domain::ActorContext, _name: &str, _project: Option<&zen_agent_domain::ProjectId>)
        -> Result<Workspace> {
        anyhow::bail!("team.management.unavailable")
    }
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
