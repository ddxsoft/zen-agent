use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::ExecutionOrigin;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct UserId(pub Uuid);

/// A scoped external identity key, not proof of authentication. Trusted ingress
/// must verify its source before resolving it against the team identity store.
/// No Deserialize: requests cannot submit a pre-verified identity record.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ExternalIdentity {
    provider: String,
    external_user_id: String,
}

impl ExternalIdentity {
    /// Open IDs are app-scoped; preserve the configured application and tenant
    /// exactly. JSON tuple encoding avoids ambiguous component separators.
    pub fn feishu(app_id: &str, tenant_key: &str, open_id: &str) -> anyhow::Result<Self> {
        anyhow::ensure!(
            [app_id, tenant_key, open_id]
                .iter()
                .all(|value| !value.trim().is_empty() && value.len() <= 512),
            "team.identity.invalid_external_identity"
        );
        Ok(Self {
            provider: "feishu".to_owned(),
            external_user_id: serde_json::to_string(&(app_id, tenant_key, open_id))?,
        })
    }

    pub fn provider(&self) -> &str {
        &self.provider
    }

    pub fn external_user_id(&self) -> &str {
        &self.external_user_id
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ProjectId(pub Uuid);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct RepositoryBindingId(pub Uuid);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OrgRole {
    Admin,
    Member,
}

impl OrgRole {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Admin => "admin",
            Self::Member => "member",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "admin" => Some(Self::Admin),
            "member" => Some(Self::Member),
            _ => None,
        }
    }

    pub fn from_persistence(value: &str) -> anyhow::Result<Self> {
        Self::parse(value).ok_or_else(|| anyhow::anyhow!("team.user.unknown_org_role"))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProjectRole {
    Maintainer,
    Developer,
}

impl ProjectRole {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Maintainer => "maintainer",
            Self::Developer => "developer",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "maintainer" => Some(Self::Maintainer),
            "developer" => Some(Self::Developer),
            _ => None,
        }
    }

    pub fn from_persistence(value: &str) -> anyhow::Result<Self> {
        Self::parse(value).ok_or_else(|| anyhow::anyhow!("team.project.unknown_role"))
    }
}

/// Team member record. Store it only through the identity store: the fields are
/// data, not credentials, and a record is trusted only when the store returned it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TeamUser {
    pub user_id: UserId,
    pub display_name: String,
    pub org_role: OrgRole,
    pub enabled: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TeamProject {
    pub project_id: ProjectId,
    pub name: String,
    pub enabled: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectMember {
    pub project_id: ProjectId,
    pub user_id: UserId,
    pub role: ProjectRole,
}

/// Trusted request identity. Fields stay private so network/model input cannot
/// build it; the only path is `from_verified` with a store-loaded member record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActorContext {
    user_id: UserId,
    display_name: String,
    org_role: OrgRole,
    origin: ExecutionOrigin,
    on_behalf_of: Option<UserId>,
}

impl ActorContext {
    /// Preconditions: `user` came from the identity store and was checked for
    /// enablement by the authenticated entry. M1 has no delegation entry, so
    /// `on_behalf_of` is always None here.
    pub fn from_verified(user: &TeamUser, origin: ExecutionOrigin) -> Self {
        Self {
            user_id: user.user_id,
            display_name: user.display_name.clone(),
            org_role: user.org_role,
            origin,
            on_behalf_of: None,
        }
    }

    pub fn user_id(&self) -> UserId {
        self.user_id
    }

    pub fn display_name(&self) -> &str {
        &self.display_name
    }

    pub fn org_role(&self) -> OrgRole {
        self.org_role
    }

    pub fn origin(&self) -> ExecutionOrigin {
        self.origin
    }

    pub fn on_behalf_of(&self) -> Option<UserId> {
        self.on_behalf_of
    }

    pub fn is_admin(&self) -> bool {
        self.org_role == OrgRole::Admin
    }
}

impl UserId {
    /// Reserved identity for existing trusted local single-user entry points.
    /// Never use this to backfill unowned legacy rows or authenticate a remote request.
    pub const fn local_single_user() -> Self {
        Self(Uuid::nil())
    }
}
