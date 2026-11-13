use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "source", rename_all = "snake_case", deny_unknown_fields)]
pub enum SessionInput {
    WorkspaceFile {
        file_id: String,
        version: u64,
        sha256: String,
        target_path: String,
    },
    Artifact {
        artifact_id: String,
        sha256: String,
        target_path: String,
    },
    ProjectDocument {
        project_id: crate::ProjectId,
        document_id: String,
        version: u64,
        sha256: String,
        target_path: String,
    },
}
impl SessionInput {
    pub fn target_path(&self) -> &str {
        match self {
            Self::WorkspaceFile { target_path, .. }
            | Self::Artifact { target_path, .. }
            | Self::ProjectDocument { target_path, .. } => target_path,
        }
    }
    pub fn sha256(&self) -> &str {
        match self {
            Self::WorkspaceFile { sha256, .. }
            | Self::Artifact { sha256, .. }
            | Self::ProjectDocument { sha256, .. } => sha256,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionInputSnapshot {
    pub input: SessionInput,
    pub size: u64,
    pub copied: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionWorkspaceState {
    pub state: String,
    pub inputs: Vec<SessionInputSnapshot>,
    pub slot_reserved: bool,
    pub last_activity: i64,
    pub needs_attention: bool,
}

#[derive(Debug, Clone)]
pub struct SessionWorkspaceMaintenance {
    pub owner_id: crate::UserId,
    pub session_id: crate::SessionId,
    pub last_activity: i64,
    pub busy: bool,
}
