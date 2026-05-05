use anyhow::Result;
use async_trait::async_trait;
use zen_agent_domain::{GatewayDescriptor, PluginDescriptor, SkillDescriptor};

#[async_trait]
pub trait ExtensionCatalogPort: Send + Sync {
    async fn list_gateways(&self) -> Result<Vec<GatewayDescriptor>>;

    async fn get_gateway(&self, gateway_name: &str) -> Result<Option<GatewayDescriptor>>;

    async fn list_plugins(&self) -> Result<Vec<PluginDescriptor>>;

    async fn list_skills(&self) -> Result<Vec<SkillDescriptor>>;

    async fn get_skill(&self, skill_name: &str) -> Result<Option<SkillDescriptor>>;
}
