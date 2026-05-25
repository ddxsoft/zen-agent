use async_trait::async_trait;
use zen_agent_domain::LocalEcosystemSnapshot;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EcosystemSnapshotQuery {
    pub include_tools: bool,
    pub include_sources: bool,
}

#[async_trait]
pub trait EcosystemCatalogPort: Send + Sync {
    async fn local_ecosystem_snapshot(
        &self,
        query: EcosystemSnapshotQuery,
    ) -> anyhow::Result<LocalEcosystemSnapshot>;
}
