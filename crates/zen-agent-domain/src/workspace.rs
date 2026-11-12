use serde::{Deserialize, Serialize};

use crate::{ProjectId, UserId, WorkspaceId};

/// Durable workspace owned by exactly one user. `container_image` and
/// `archived` are reserved for M2/M4 and carry no M1 behavior.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Workspace {
    pub workspace_id: WorkspaceId,
    pub owner_id: UserId,
    pub project_id: Option<ProjectId>,
    pub name: String,
    pub container_image: String,
    pub is_default: bool,
    pub archived: bool,
}
