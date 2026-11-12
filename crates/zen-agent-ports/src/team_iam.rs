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

    async fn remove_project_member(&self, project_id: &ProjectId, user_id: &UserId) -> Result<()>;
}

/// Feishu credentials stay within the adapter; callers receive only a scoped identity.
#[async_trait]
pub trait IdentityProviderPort: Send + Sync {
    fn authorization_url(&self, state: &str) -> Result<String>;
    async fn exchange_code(&self, code: &str) -> Result<zen_agent_domain::ExternalIdentity>;
}

pub struct TeamLoginRequest {
    pub device_hash: String,
    pub user_code_hash: String,
    pub expires_at: i64,
    pub device_kind: String,
    pub label: String,
}
pub struct TeamApiToken {
    pub token_hash: String,
    pub expires_at: i64,
}
/// Device details shown to the human before they authorize a login request.
pub struct LoginRequestSummary {
    pub device_kind: String,
    pub label: String,
}
pub enum StoredLoginPoll {
    Pending,
    SlowDown,
    Issued(UserId),
}

/// Atomic login transitions and token persistence, sharing the canonical team database.
#[async_trait]
pub trait TeamLoginStorePort: Send + Sync {
    /// Single control-plane startup discards unfinished logins; tokens remain valid.
    async fn invalidate_login_requests(&self) -> Result<()>;
    async fn insert_login(&self, request: &TeamLoginRequest, now: i64) -> Result<bool>;
    /// Unbound, unexpired request details for informed consent; never returns secrets.
    async fn login_request_summary(
        &self,
        user_code_hash: &str,
        now: i64,
    ) -> Result<Option<LoginRequestSummary>>;
    async fn bind_login(
        &self,
        user_code_hash: &str,
        state_hash: &str,
        browser_hash: &str,
        now: i64,
    ) -> Result<()>;
    async fn consume_oauth_state(
        &self,
        state_hash: &str,
        browser_hash: &str,
        now: i64,
    ) -> Result<String>;
    async fn confirm_login(&self, device_hash: &str, user_id: UserId, now: i64) -> Result<()>;
    async fn poll_login(
        &self,
        device_hash: &str,
        token: &TeamApiToken,
        now: i64,
    ) -> Result<StoredLoginPoll>;
    async fn token_user(&self, token_hash: &str, now: i64) -> Result<Option<UserId>>;
    async fn revoke_token(&self, token_hash: &str, now: i64) -> Result<()>;
}
