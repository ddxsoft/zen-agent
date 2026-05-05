use anyhow::Result;
use async_trait::async_trait;
use zen_agent_domain::CompatibilityEntry;

#[async_trait]
pub trait CompatibilityCatalogPort: Send + Sync {
    async fn list_entries(&self) -> Result<Vec<CompatibilityEntry>>;
}
