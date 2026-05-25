use anyhow::Result;
use async_trait::async_trait;
use zen_agent_domain::{ExecutableSourceLifecycleEvidence, WorkspaceId};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExecutableSourceLifecycleQuery {
    pub workspace_id: WorkspaceId,
    pub source_kind: Option<String>,
    pub source_id: Option<String>,
    pub limit: usize,
}

#[async_trait]
pub trait ExecutableSourceLifecycleStorePort: Send + Sync {
    async fn record_executable_source_lifecycle_evidence(
        &self,
        evidence: ExecutableSourceLifecycleEvidence,
    ) -> Result<()>;

    async fn latest_executable_source_lifecycle_evidence(
        &self,
        workspace_id: &WorkspaceId,
        source_kind: &str,
        source_id: &str,
    ) -> Result<Option<ExecutableSourceLifecycleEvidence>>;

    async fn list_executable_source_lifecycle_evidence(
        &self,
        query: ExecutableSourceLifecycleQuery,
    ) -> Result<Vec<ExecutableSourceLifecycleEvidence>>;
}
