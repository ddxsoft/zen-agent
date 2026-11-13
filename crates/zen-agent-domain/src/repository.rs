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

/// Immutable payload sealed by the existing M0 Once approval.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RepositoryPublishCandidate {
    pub candidate_id: String,
    pub owner_id: UserId,
    pub workspace_id: WorkspaceId,
    pub session_id: crate::SessionId,
    pub binding: RepositoryBinding,
    pub credential_version: u64,
    pub base_sha: String,
    pub head_sha: String,
    /// Full ref, selected by the service, never supplied by the Agent.
    pub branch: String,
    pub expected_remote_sha: Option<String>,
    pub bundle_hash: String,
    pub size: u64,
    pub summary: String,
    pub expires_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RepositoryCandidateRecord {
    pub candidate: RepositoryPublishCandidate,
    pub state: String,
    pub reserved_bytes: u64,
    pub approval_request_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RepositoryCandidateVerification {
    pub expected_remote_sha: Option<String>,
    pub summary: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RepositoryPublishOutcome {
    pub remote_url: String,
    pub branch: String,
    pub head_sha: String,
    pub publish_status: String,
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
