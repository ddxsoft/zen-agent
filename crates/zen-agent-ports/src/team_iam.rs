use anyhow::Result;
use async_trait::async_trait;
use zen_agent_domain::{ProjectId, ProjectRole, TeamProject, TeamUser, UserId};

/// Team user, external identity, project and membership storage. Records live in
/// `zen-agent-domain`; this port only defines behavior.
#[async_trait]
pub trait TeamIdentityStorePort: Send + Sync {
    async fn create_user(&self, user: &TeamUser) -> Result<TeamUser>;

    async fn get_user(&self, user_id: &UserId) -> Result<Option<TeamUser>>;

    async fn list_users(&self) -> Result<Vec<TeamUser>>;

    /// Resolves the canonical user for a verified external identity.
    async fn find_user_by_identity(
        &self,
        provider: &str,
        external_user_id: &str,
    ) -> Result<Option<TeamUser>>;

    /// One external identity maps to one user; repeats fail instead of reassigning.
    async fn link_identity(
        &self,
        user_id: &UserId,
        provider: &str,
        external_user_id: &str,
    ) -> Result<()>;

    async fn set_user_enabled(&self, user_id: &UserId, enabled: bool) -> Result<()>;

    async fn create_project(&self, project: &TeamProject) -> Result<TeamProject>;

    async fn get_project(&self, project_id: &ProjectId) -> Result<Option<TeamProject>>;

    async fn set_project_member(
        &self,
        project_id: &ProjectId,
        user_id: &UserId,
        role: ProjectRole,
    ) -> Result<()>;

    /// Project role is always read for the target project; never cached in a token.
    async fn project_role(
        &self,
        project_id: &ProjectId,
        user_id: &UserId,
    ) -> Result<Option<ProjectRole>>;

    async fn remove_project_member(
        &self,
        project_id: &ProjectId,
        user_id: &UserId,
    ) -> Result<()>;
}
