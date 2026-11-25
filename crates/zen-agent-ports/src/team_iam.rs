use anyhow::Result;
use async_trait::async_trait;
use zen_agent_domain::{ProjectId, ProjectRole, TeamProject, TeamUser, UserId};

pub struct TeamProviderIdentity {
    pub provider: String,
    pub external_user_id: String,
}

/// Trusted management commands. HTTP must construct these from strict bodies.
#[derive(Debug, Clone)]
pub enum TeamGovernanceChange {
    CreateUser {
        user_id: UserId,
        display_name: String,
    },
    CreateProject {
        project_id: ProjectId,
        name: String,
    },
    UserEnabled {
        user_id: UserId,
        enabled: bool,
    },
    UserOrgRole {
        user_id: UserId,
        org_role: zen_agent_domain::OrgRole,
    },
    ProjectEnabled {
        project_id: ProjectId,
        enabled: bool,
    },
    ProjectMember {
        project_id: ProjectId,
        user_id: UserId,
        role: Option<ProjectRole>,
    },
}

#[derive(Debug, Clone)]
pub struct TeamStopRequest {
    pub owner_id: UserId,
    pub session_id: zen_agent_domain::SessionId,
}

/// Team user, external identity, project and membership storage. Records live in
/// `zen-agent-domain`; this port only defines behavior.
#[async_trait]
pub trait TeamIdentityStorePort: Send + Sync {
    async fn managed_users(
        &self,
        _actor: &zen_agent_domain::ActorContext,
        _after: Option<&str>,
        _limit: usize,
    ) -> Result<zen_agent_domain::TeamPage<zen_agent_domain::TeamUserSummary>> {
        anyhow::bail!("team.management.unavailable")
    }
    async fn managed_projects(
        &self,
        _actor: &zen_agent_domain::ActorContext,
        _after: Option<&str>,
        _limit: usize,
    ) -> Result<zen_agent_domain::TeamPage<zen_agent_domain::TeamProjectSummary>> {
        anyhow::bail!("team.management.unavailable")
    }
    async fn managed_project_members(
        &self,
        _actor: &zen_agent_domain::ActorContext,
        _project: &ProjectId,
        _after: Option<&str>,
        _limit: usize,
    ) -> Result<zen_agent_domain::TeamPage<zen_agent_domain::TeamMemberSummary>> {
        anyhow::bail!("team.management.unavailable")
    }
    /// Authority changes, approval invalidation, stop markers and audit commit together.
    async fn apply_team_governance(
        &self,
        _actor: &zen_agent_domain::ActorContext,
        _change: &TeamGovernanceChange,
    ) -> Result<()> {
        anyhow::bail!("team.governance.unavailable")
    }
    async fn pending_team_stops(&self, _limit: usize) -> Result<Vec<TeamStopRequest>> {
        anyhow::bail!("team.governance.unavailable")
    }
    async fn finish_team_stop(&self, _request: &TeamStopRequest, _stopped: bool) -> Result<()> {
        anyhow::bail!("team.governance.unavailable")
    }
    async fn user_quotas(
        &self,
        _actor: &zen_agent_domain::ActorContext,
        _user: &UserId,
        _platform_limit: u64,
    ) -> Result<zen_agent_domain::TeamUserQuotas> {
        anyhow::bail!("team.quota.unavailable")
    }
    async fn set_user_quotas(
        &self,
        _actor: &zen_agent_domain::ActorContext,
        _user: &UserId,
        _patch: &zen_agent_domain::TeamUserQuotaPatch,
        _platform_limit: u64,
    ) -> Result<zen_agent_domain::TeamUserQuotas> {
        anyhow::bail!("team.quota.unavailable")
    }
    async fn project_quotas(
        &self,
        _actor: &zen_agent_domain::ActorContext,
        _project: &ProjectId,
        _platform_limit: u64,
    ) -> Result<zen_agent_domain::TeamProjectQuotas> {
        anyhow::bail!("team.quota.unavailable")
    }
    async fn set_project_quotas(
        &self,
        _actor: &zen_agent_domain::ActorContext,
        _project: &ProjectId,
        _patch: &zen_agent_domain::TeamProjectQuotaPatch,
        _platform_limit: u64,
    ) -> Result<zen_agent_domain::TeamProjectQuotas> {
        anyhow::bail!("team.quota.unavailable")
    }
    async fn create_user(&self, user: &TeamUser) -> Result<TeamUser>;

    async fn get_user(&self, user_id: &UserId) -> Result<Option<TeamUser>>;

    async fn list_users(&self) -> Result<Vec<TeamUser>>;

    /// Current enabled maintainers of the enabled target project.
    async fn list_enabled_project_maintainers(
        &self,
        project_id: &ProjectId,
    ) -> Result<Vec<TeamUser>>;

    /// Provider destinations remain server-side; callers must not expose them in cards.
    async fn list_provider_identities(&self, user_id: &UserId)
        -> Result<Vec<TeamProviderIdentity>>;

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

#[derive(Debug, Clone)]
pub struct NewTeamPairingCode {
    pub pairing_id: String,
    pub code_hash: String,
    pub user_id: UserId,
    pub issued_by: Option<UserId>,
    pub allowed_device_kind: Option<String>,
    pub label: String,
    pub expires_at: i64,
    pub created_at: i64,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct TeamPairingCodeSummary {
    pub pairing_id: String,
    pub user_id: UserId,
    pub issued_by: Option<UserId>,
    pub allowed_device_kind: Option<String>,
    pub label: String,
    pub created_at: i64,
    pub expires_at: i64,
    pub redeemed_at: Option<i64>,
    pub revoked_at: Option<i64>,
}

#[derive(Debug, Clone)]
pub struct RedeemedTeamPairing {
    pub pairing_id: String,
    pub user_id: UserId,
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
    async fn insert_pairing_code(
        &self,
        _code: &NewTeamPairingCode,
        _max_active_per_user: usize,
        _now: i64,
    ) -> Result<()> {
        anyhow::bail!("team.pairing.unavailable")
    }
    async fn list_pairing_codes(
        &self,
        _user_id: &UserId,
        _limit: usize,
    ) -> Result<Vec<TeamPairingCodeSummary>> {
        anyhow::bail!("team.pairing.unavailable")
    }
    async fn revoke_pairing_code(
        &self,
        _pairing_id: &str,
        _actor_user_id: Option<UserId>,
        _now: i64,
    ) -> Result<bool> {
        anyhow::bail!("team.pairing.unavailable")
    }
    async fn redeem_pairing_code(
        &self,
        _code_hash: &str,
        _device_kind: &str,
        _label: &str,
        _token: &TeamApiToken,
        _now: i64,
    ) -> Result<Option<RedeemedTeamPairing>> {
        anyhow::bail!("team.pairing.unavailable")
    }
}

#[cfg(test)]
mod pairing_port_tests {
    use super::*;

    #[test]
    fn pairing_port_types_expose_expected_fields() {
        let record = NewTeamPairingCode {
            pairing_id: "pair-1".into(),
            code_hash: "a".repeat(64),
            user_id: UserId(uuid::Uuid::new_v4()),
            issued_by: None,
            allowed_device_kind: Some("mobile".into()),
            label: "Phone".into(),
            expires_at: 2000,
            created_at: 1400,
        };
        assert_eq!(record.allowed_device_kind.as_deref(), Some("mobile"));
    }
}
