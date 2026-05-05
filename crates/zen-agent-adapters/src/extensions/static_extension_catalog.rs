use anyhow::Result;
use async_trait::async_trait;
use zen_agent_domain::{
    GatewayDescriptor, PluginDescriptor, SkillContextBlock, SkillDescriptor,
};
use zen_agent_ports::ExtensionCatalogPort;

#[derive(Debug, Clone)]
pub struct StaticExtensionCatalog {
    gateways: Vec<GatewayDescriptor>,
    plugins: Vec<PluginDescriptor>,
    skills: Vec<SkillDescriptor>,
}

impl StaticExtensionCatalog {
    pub fn for_p5_m1() -> Self {
        Self {
            gateways: vec![GatewayDescriptor::session_prompt_ingress(
                "gateway.loopback",
                "Loopback external ingress through control-plane RPC.",
            )],
            plugins: vec![PluginDescriptor::control_plane_consumer(
                "plugin.control-plane-observer",
                vec![
                    "GetSession".to_owned(),
                    "GetSessionTranscript".to_owned(),
                    "WatchSessionEvents".to_owned(),
                    "ListTasks".to_owned(),
                    "GetTask".to_owned(),
                ],
            )],
            skills: vec![
                SkillDescriptor::static_context(
                    "skill.safe-execution",
                    "Keep work aligned with policy, approval, and sandbox boundaries.",
                    vec![SkillContextBlock::new(
                        "skill.safe-execution",
                        "Prefer approved, budget-safe actions and surface blockers explicitly.",
                    )],
                ),
                SkillDescriptor::static_context(
                    "skill.workspace-research",
                    "Bias the assistant toward careful workspace-grounded reasoning.",
                    vec![SkillContextBlock::new(
                        "skill.workspace-research",
                        "Use existing workspace state and transcript evidence before guessing.",
                    )],
                ),
            ],
        }
    }
}

impl Default for StaticExtensionCatalog {
    fn default() -> Self {
        Self::for_p5_m1()
    }
}

#[async_trait]
impl ExtensionCatalogPort for StaticExtensionCatalog {
    async fn list_gateways(&self) -> Result<Vec<GatewayDescriptor>> {
        Ok(self.gateways.clone())
    }

    async fn get_gateway(&self, gateway_name: &str) -> Result<Option<GatewayDescriptor>> {
        Ok(self
            .gateways
            .iter()
            .find(|gateway| gateway.name == gateway_name)
            .cloned())
    }

    async fn list_plugins(&self) -> Result<Vec<PluginDescriptor>> {
        Ok(self.plugins.clone())
    }

    async fn list_skills(&self) -> Result<Vec<SkillDescriptor>> {
        Ok(self.skills.clone())
    }

    async fn get_skill(&self, skill_name: &str) -> Result<Option<SkillDescriptor>> {
        Ok(self
            .skills
            .iter()
            .find(|skill| skill.name == skill_name)
            .cloned())
    }
}
