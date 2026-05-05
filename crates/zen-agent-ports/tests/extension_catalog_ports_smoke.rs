use anyhow::Result;
use async_trait::async_trait;
use zen_agent_domain::{
    GatewayDescriptor, PluginDescriptor, SkillContextBlock, SkillDescriptor,
};
use zen_agent_ports::ExtensionCatalogPort;

#[tokio::test]
async fn extension_catalog_lists_gateways_plugins_and_skills() -> Result<()> {
    let catalog = FakeExtensionCatalog;

    let gateways = catalog.list_gateways().await?;
    let plugins = catalog.list_plugins().await?;
    let skills = catalog.list_skills().await?;

    assert_eq!(gateways[0].name, "gateway.loopback");
    assert_eq!(plugins[0].name, "plugin.control-plane-observer");
    assert_eq!(skills[0].name, "skill.safe-execution");
    Ok(())
}

struct FakeExtensionCatalog;

#[async_trait]
impl ExtensionCatalogPort for FakeExtensionCatalog {
    async fn list_gateways(&self) -> Result<Vec<GatewayDescriptor>> {
        Ok(vec![GatewayDescriptor::session_prompt_ingress(
            "gateway.loopback",
            "Loopback gateway ingress through control-plane RPC.",
        )])
    }

    async fn get_gateway(&self, gateway_name: &str) -> Result<Option<GatewayDescriptor>> {
        Ok(self
            .list_gateways()
            .await?
            .into_iter()
            .find(|gateway| gateway.name == gateway_name))
    }

    async fn list_plugins(&self) -> Result<Vec<PluginDescriptor>> {
        Ok(vec![PluginDescriptor::control_plane_consumer(
            "plugin.control-plane-observer",
            vec!["GetSession".to_owned(), "WatchSessionEvents".to_owned()],
        )])
    }

    async fn list_skills(&self) -> Result<Vec<SkillDescriptor>> {
        Ok(vec![SkillDescriptor::static_context(
            "skill.safe-execution",
            "Keep tool usage aligned with personal runtime policy.",
            vec![SkillContextBlock::new(
                "policy",
                "Respect approval and budget boundaries.",
            )],
        )])
    }

    async fn get_skill(&self, skill_name: &str) -> Result<Option<SkillDescriptor>> {
        Ok(self
            .list_skills()
            .await?
            .into_iter()
            .find(|skill| skill.name == skill_name))
    }
}
