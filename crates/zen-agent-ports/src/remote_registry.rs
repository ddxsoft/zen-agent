use anyhow::Result;
use async_trait::async_trait;
use zen_agent_domain::{RemoteRegistryRefreshEvidence, RemoteRegistrySourceConfig};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteRegistryRefreshRequest {
    pub source: RemoteRegistrySourceConfig,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RemoteRegistryRefreshStatus {
    Succeeded,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteRegistryRefreshOutcome {
    pub status: RemoteRegistryRefreshStatus,
    pub evidence: RemoteRegistryRefreshEvidence,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RemoteRegistryEvidenceQuery {
    pub registry_id: Option<String>,
    pub limit: usize,
}

#[async_trait]
pub trait RemoteRegistryCatalogPort: Send + Sync {
    async fn refresh_registry_catalog(
        &self,
        request: RemoteRegistryRefreshRequest,
    ) -> Result<RemoteRegistryRefreshOutcome>;
}

#[async_trait]
pub trait RemoteRegistryEvidenceStorePort: Send + Sync {
    async fn record_remote_registry_refresh_evidence(
        &self,
        evidence: RemoteRegistryRefreshEvidence,
    ) -> Result<RemoteRegistryRefreshEvidence>;

    async fn latest_remote_registry_refresh_evidence(
        &self,
        registry_id: &str,
    ) -> Result<Option<RemoteRegistryRefreshEvidence>>;

    async fn list_remote_registry_refresh_evidence(
        &self,
        query: RemoteRegistryEvidenceQuery,
    ) -> Result<Vec<RemoteRegistryRefreshEvidence>>;
}
