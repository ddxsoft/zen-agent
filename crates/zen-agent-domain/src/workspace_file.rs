use crate::{document_delivery::DocumentBlobKind, SessionId};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct WorkspaceFileLimits {
    pub file_bytes: u64,
    pub private_bytes: u64,
    pub project_bytes: u64,
}
impl Default for WorkspaceFileLimits {
    fn default() -> Self {
        Self {
            file_bytes: 100 * 1024 * 1024,
            private_bytes: 10 * 1024 * 1024 * 1024,
            project_bytes: 20 * 1024 * 1024 * 1024,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WorkspaceArtifact {
    pub artifact_id: String,
    pub session_id: SessionId,
    pub sha256: String,
    pub size: u64,
    #[serde(skip)]
    pub blob_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorkspaceSaveInput {
    pub artifact_id: Option<String>,
    pub source_path: Option<String>,
    pub logical_path: String,
    pub expected_version: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WorkspaceSaveOutcome {
    pub artifact: WorkspaceArtifact,
    pub file: Option<WorkspaceFileVersion>,
    pub conflict: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorkspacePublishInput {
    pub artifact_id: String,
    pub project_id: crate::ProjectId,
    pub document_path: String,
    pub expected_version: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProjectDocumentVersion {
    pub document_id: String,
    pub project_id: crate::ProjectId,
    pub document_path: String,
    pub version: u64,
    pub sha256: String,
    pub size: u64,
    #[serde(skip)]
    pub blob_id: String,
}

#[derive(Debug, Clone)]
pub struct LegacyWorkspaceFile {
    pub source_id: String,
    pub export_id: String,
    pub kind: DocumentBlobKind,
    pub page: u16,
}

/// Immutable public metadata; blob locations are never client paths.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceFileVersion {
    pub file_id: String,
    pub logical_path: String,
    pub version: u64,
    pub sha256: String,
    pub size: u64,
    #[serde(skip)]
    pub blob_id: String,
}
