use anyhow::Result;
use async_trait::async_trait;
use zen_agent_domain::{
    GatewayDescriptor, PluginDescriptor, SkillContextBlock, SkillDescriptor,
    SkillPackageConditionSummary, SkillPackageDescriptor, SkillPackageFormat, SkillPackageMetadata,
    SkillPackageFileViewDescriptor, SkillPackageReadiness, SkillPackageScanReport,
    SkillPackageScanVerdict, SkillPackageSource, SkillPackageSourceKind,
};
use zen_agent_ports::{
    ExtensionCatalogPort, SkillPackageExportDescriptor, SkillPackageExportRequest,
};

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

    fn skill_package_from_static_skill(skill: SkillDescriptor) -> SkillPackageDescriptor {
        SkillPackageDescriptor {
            metadata: SkillPackageMetadata {
                name: skill.name,
                description: skill.description,
                version: "static".to_owned(),
                category: "compatibility".to_owned(),
                tags: vec![],
            },
            source: SkillPackageSource {
                kind: SkillPackageSourceKind::Static,
                root_label: "static".to_owned(),
                relative_package_path: None,
            },
            format: SkillPackageFormat::StaticCompatibility,
            conditions: SkillPackageConditionSummary::default(),
            readiness: SkillPackageReadiness::default(),
            context_blocks: skill.context_blocks,
            linked_files: vec![],
            scan: SkillPackageScanReport {
                verdict: SkillPackageScanVerdict::Allow,
                reasons: vec![],
            },
            is_attachable: true,
            may_be_runtime_owner: false,
        }
    }

    pub(crate) fn skill_packages(&self) -> Vec<SkillPackageDescriptor> {
        self.skills
            .clone()
            .into_iter()
            .map(Self::skill_package_from_static_skill)
            .collect()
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

    async fn list_skill_packages(&self) -> Result<Vec<SkillPackageDescriptor>> {
        Ok(self.skill_packages())
    }

    async fn get_skill_package(&self, skill_name: &str) -> Result<Option<SkillPackageDescriptor>> {
        Ok(self
            .list_skill_packages()
            .await?
            .into_iter()
            .find(|package| package.metadata.name == skill_name))
    }

    async fn view_skill_package_file(
        &self,
        _skill_name: &str,
        _relative_path: &str,
        _max_bytes: u64,
    ) -> Result<Option<SkillPackageFileViewDescriptor>> {
        Ok(None)
    }

    async fn export_skill_package(
        &self,
        _request: SkillPackageExportRequest,
    ) -> Result<SkillPackageExportDescriptor> {
        Err(anyhow::anyhow!(
            "static extension catalog does not support skill package export"
        ))
    }
}
