use anyhow::Result;
use async_trait::async_trait;
use zen_agent_domain::SandboxProfile;

#[async_trait]
pub trait SandboxProfileCatalogPort: Send + Sync {
    async fn get_sandbox_profile(&self, name: &str) -> Result<SandboxProfile>;
}
