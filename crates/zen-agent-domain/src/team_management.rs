//! Safe management projections. They contain no external identities or secrets.
use crate::{OrgRole, ProjectId, ProjectRole, ToolRiskClass, UserId, Workspace, WorkspaceId};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Serialize)]
pub struct TeamPage<T> {
    pub items: Vec<T>,
    pub next_cursor: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct TeamUserSummary {
    pub user_id: UserId,
    pub display_name: String,
    pub org_role: OrgRole,
    pub enabled: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct TeamProjectSummary {
    pub project_id: ProjectId,
    pub name: String,
    pub enabled: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct TeamMemberSummary {
    pub user_id: UserId,
    pub display_name: String,
    pub role: ProjectRole,
    pub enabled: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct OwnedWorkspacePage {
    pub default_workspace_id: WorkspaceId,
    #[serde(flatten)]
    pub page: TeamPage<Workspace>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TeamPolicyOverride {
    pub risk_class: Option<ToolRiskClass>,
    pub decision: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct TeamPolicySummary {
    pub revision: String,
    pub risk: BTreeMap<String, String>,
    pub tools: BTreeMap<String, TeamPolicyOverride>,
}

#[derive(Debug, Clone, Serialize)]
pub struct WorkspaceFileVersionSummary {
    pub file_id: String,
    pub logical_path: String,
    pub version: u64,
    pub sha256: String,
    pub size: u64,
    /// Unix seconds. Pre-M4 versions have no recorded timestamp.
    pub created_at: Option<i64>,
}
/// A target user sees only this proposal metadata, never legacy content or paths.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct TeamDataClaimSummary {
    pub claim_id: String,
    pub source_sha256: String,
    pub item_count: u64,
    pub expires_at: i64,
    pub confirmed: bool,
}
