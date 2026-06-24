use anyhow::Result;
use async_trait::async_trait;
use zen_agent_domain::{
    RemoteRegistryInstallReviewRecord, RemoteRegistryRefreshEvidence, RemoteRegistrySourceConfig,
    RemoteRegistryStagedInstallProposal,
};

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

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RemoteRegistryReviewQuery {
    pub registry_id: Option<String>,
    pub entry_id: Option<String>,
    pub decision: Option<String>,
    pub limit: usize,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RemoteRegistryStagedProposalQuery {
    pub registry_id: Option<String>,
    pub entry_id: Option<String>,
    pub state: Option<String>,
    pub limit: usize,
}

#[async_trait]
pub trait RemoteRegistryCatalogPort: Send + Sync {
    // This port remains for skill/package registry refreshes; it is not an MCP candidate store.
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

#[async_trait]
pub trait RemoteRegistryReviewStorePort: Send + Sync {
    async fn record_remote_registry_install_review(
        &self,
        review: RemoteRegistryInstallReviewRecord,
    ) -> Result<RemoteRegistryInstallReviewRecord>;

    async fn get_remote_registry_install_review(
        &self,
        review_id: &str,
    ) -> Result<Option<RemoteRegistryInstallReviewRecord>>;

    async fn list_remote_registry_install_reviews(
        &self,
        query: RemoteRegistryReviewQuery,
    ) -> Result<Vec<RemoteRegistryInstallReviewRecord>>;

    async fn record_remote_registry_staged_proposal(
        &self,
        proposal: RemoteRegistryStagedInstallProposal,
    ) -> Result<RemoteRegistryStagedInstallProposal>;

    async fn list_remote_registry_staged_proposals(
        &self,
        query: RemoteRegistryStagedProposalQuery,
    ) -> Result<Vec<RemoteRegistryStagedInstallProposal>>;
}
