use anyhow::Result;
use async_trait::async_trait;
use zen_agent_domain::{
    LegacyWorkspaceFile, UserId, WorkspaceArtifact, WorkspaceFileLimits, WorkspaceFileVersion,
    WorkspaceId,
};

#[async_trait]
pub trait WorkspaceFileStorePort: Send + Sync {
    async fn workspace_file_versions(
        &self,
        _owner: &UserId,
        _workspace: &WorkspaceId,
        _file: &str,
        _cursor: Option<u64>,
        _limit: usize,
    ) -> Result<zen_agent_domain::TeamPage<zen_agent_domain::WorkspaceFileVersionSummary>> {
        anyhow::bail!("workspace.unavailable")
    }
    async fn commit_workspace_artifact(
        &self,
        owner: &UserId,
        workspace: &WorkspaceId,
        reservation: &str,
        artifact: &WorkspaceArtifact,
    ) -> Result<WorkspaceArtifact>;
    async fn publish_project_document(
        &self,
        owner: &UserId,
        session: &zen_agent_domain::SessionId,
        artifact: &WorkspaceArtifact,
        project: &zen_agent_domain::ProjectId,
        path: &str,
        expected: Option<u64>,
        limits: WorkspaceFileLimits,
    ) -> Result<zen_agent_domain::ProjectDocumentVersion>;
    async fn get_project_document(
        &self,
        reader: &UserId,
        project: &zen_agent_domain::ProjectId,
        document: &str,
        version: u64,
    ) -> Result<Option<zen_agent_domain::ProjectDocumentVersion>>;
    async fn get_workspace_artifact(
        &self,
        owner: &UserId,
        artifact_id: &str,
    ) -> Result<Option<WorkspaceArtifact>>;
    async fn list_session_artifacts_for_owner(
        &self,
        _owner: &UserId,
        _session: &zen_agent_domain::SessionId,
    ) -> Result<Vec<WorkspaceArtifact>> {
        anyhow::bail!("workspace.unavailable")
    }
    async fn delete_workspace_file(
        &self,
        owner: &UserId,
        workspace: &WorkspaceId,
        file: &str,
    ) -> Result<()>;
    async fn reserve_file_bytes(
        &self,
        owner: &UserId,
        workspace: &WorkspaceId,
        size: u64,
        limits: WorkspaceFileLimits,
    ) -> Result<String>;
    async fn release_file_reservation(&self, owner: &UserId, reservation: &str) -> Result<()>;
    async fn commit_file_version(
        &self,
        owner: &UserId,
        workspace: &WorkspaceId,
        reservation: &str,
        file: &WorkspaceFileVersion,
        expected_version: Option<u64>,
    ) -> Result<WorkspaceFileVersion>;
    async fn list_workspace_files(
        &self,
        owner: &UserId,
        workspace: &WorkspaceId,
    ) -> Result<Vec<WorkspaceFileVersion>>;
    async fn get_file_version(
        &self,
        owner: &UserId,
        workspace: &WorkspaceId,
        file: &str,
        version: u64,
    ) -> Result<Option<WorkspaceFileVersion>>;
    async fn get_legacy_artifact(
        &self,
        owner: &UserId,
        legacy: &LegacyWorkspaceFile,
    ) -> Result<Option<WorkspaceArtifact>>;
    async fn commit_legacy_artifact(
        &self,
        owner: &UserId,
        workspace: &WorkspaceId,
        reservation: &str,
        artifact: &WorkspaceArtifact,
        legacy: &LegacyWorkspaceFile,
    ) -> Result<WorkspaceArtifact>;
    /// Startup only, before requests are admitted. Clears interrupted reservations,
    /// collects expired unreferenced versions, and returns every still-live blob ID.
    async fn recover_workspace_file_storage(&self) -> Result<Vec<String>>;
}
