use crate::{ProjectId, RepositoryBindingId, UserId, WorkspaceId};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RepositoryOrigin {
    pub origin: String,
    #[serde(default)]
    pub allow_private: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RepositoryBindingInput {
    pub remote_url: String,
    pub default_ref: String,
    pub credential_id: String,
    #[serde(default)]
    pub publish_enabled: bool,
    pub expected_version: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RepositoryBinding {
    pub binding_id: RepositoryBindingId,
    pub owner_id: UserId,
    pub workspace_id: WorkspaceId,
    pub project_id: Option<ProjectId>,
    pub remote_url: String,
    pub default_ref: String,
    pub credential_id: String,
    pub binding_version: u64,
    pub publish_enabled: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct RepositoryCredential {
    pub credential_id: String,
    pub owner_id: UserId,
    pub project_id: Option<ProjectId>,
    pub credential_version: u64,
    pub revoked: bool,
    #[serde(skip)]
    pub secret_ref: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionRepositorySnapshot {
    pub binding_id: RepositoryBindingId,
    pub binding_version: u64,
    pub credential_version: u64,
    pub base_sha: String,
    /// Branch name without refs/heads/, chosen by the service.
    pub head_branch: String,
}

pub struct RepositoryCloneOutput {
    pub snapshot: SessionRepositorySnapshot,
    pub size: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RepositoryPreparation {
    pub job_id: String,
    pub session_id: crate::SessionId,
    pub owner_id: UserId,
    pub binding: Option<RepositoryBinding>,
    pub credential_version: Option<u64>,
    pub state: String,
    pub size: u64,
}

pub fn valid_repository_ref(value: &str) -> bool {
    value.starts_with("refs/heads/")
        && value.len() <= 255
        && !value.ends_with(['.', '/'])
        && !value.contains(['~', '^', ':', '?', '*', '[', '\\'])
        && !value.contains("..")
        && !value.contains("@{")
        && !value.chars().any(|c| c.is_control() || c.is_whitespace())
        && value
            .split('/')
            .all(|s| !s.is_empty() && !s.starts_with('.') && !s.ends_with(".lock"))
}

pub fn valid_repository_sha(value: &str) -> bool {
    matches!(value.len(), 40 | 64)
        && value
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}
