use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use time::OffsetDateTime;
use uuid::Uuid;

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct SessionId(pub Uuid);

/// Persisted restriction, not evidence that a caller is local or authenticated.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionAuthorityRestriction {
    Unclassified,
    LocalCapable,
    Restricted(crate::ExecutionOrigin),
}

impl SessionAuthorityRestriction {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Unclassified => "unclassified",
            Self::LocalCapable => "local_capable",
            Self::Restricted(origin) => origin.as_str(),
        }
    }

    pub fn from_persistence(value: &str) -> anyhow::Result<Self> {
        Ok(match value {
            "unclassified" => Self::Unclassified,
            "local_capable" => Self::LocalCapable,
            "acp" => Self::Restricted(crate::ExecutionOrigin::Acp),
            "channel" => Self::Restricted(crate::ExecutionOrigin::Channel),
            "scheduler" => Self::Restricted(crate::ExecutionOrigin::Scheduler),
            "remote_http" => Self::Restricted(crate::ExecutionOrigin::RemoteHttp),
            "remote_sse" => Self::Restricted(crate::ExecutionOrigin::RemoteSse),
            "local_executable" => Self::Restricted(crate::ExecutionOrigin::LocalExecutable),
            "mcp_stdio" => Self::Restricted(crate::ExecutionOrigin::McpStdio),
            _ => anyhow::bail!("session.ingress_restriction.invalid"),
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SessionLifecycleState {
    Idle,
    Interrupted,
}

impl SessionLifecycleState {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Idle => "IDLE",
            Self::Interrupted => "INTERRUPTED",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionRecord {
    pub owner_id: crate::UserId,
    pub project_id: Option<crate::ProjectId>,
    pub repository_binding_id: Option<crate::RepositoryBindingId>,
    pub repository_binding_version: Option<u64>,
    pub base_sha: Option<String>,
    pub head_branch: Option<String>,
    pub session_id: SessionId,
    pub workspace_id: String,
    pub authorization_root: PathBuf,
    pub working_directory: PathBuf,
    pub lifecycle_state: SessionLifecycleState,
    pub created_at: OffsetDateTime,
    pub updated_at: OffsetDateTime,
}
