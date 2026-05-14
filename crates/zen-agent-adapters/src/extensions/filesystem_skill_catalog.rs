use anyhow::{anyhow, Result};
use async_trait::async_trait;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use zen_agent_domain::{ExtensionAccessMode, GatewayDescriptor, PluginDescriptor, SkillDescriptor};
use zen_agent_ports::ExtensionCatalogPort;

use crate::StaticExtensionCatalog;

#[derive(Debug, Clone)]
pub struct FilesystemSkillCatalog {
    profile_skills_dir: PathBuf,
    workspace_skills_dir: PathBuf,
    static_catalog: StaticExtensionCatalog,
}

impl FilesystemSkillCatalog {
    pub fn new(profile_skills_dir: PathBuf, workspace_skills_dir: PathBuf) -> Self {
        Self {
            profile_skills_dir,
            workspace_skills_dir,
            static_catalog: StaticExtensionCatalog::for_p5_m1(),
        }
    }

    fn load_skills_from_dir(
        path: &Path,
        merged: &mut BTreeMap<String, SkillDescriptor>,
    ) -> Result<()> {
        if !path.exists() {
            return Ok(());
        }
        if !path.is_dir() {
            return Err(anyhow!(
                "skills path is not a directory: {}",
                path.display()
            ));
        }

        let mut entries = std::fs::read_dir(path)?.collect::<std::result::Result<Vec<_>, _>>()?;
        entries.sort_by_key(|entry| entry.file_name());

        for entry in entries {
            let entry_path = entry.path();
            if entry.file_type()?.is_dir() {
                continue;
            }
            if entry_path.extension().and_then(|value| value.to_str()) != Some("json") {
                continue;
            }

            let raw = std::fs::read_to_string(&entry_path)?;
            let skill: SkillDescriptor = serde_json::from_str(&raw)?;
            if skill.access_mode != ExtensionAccessMode::PromptContext {
                return Err(anyhow!(
                    "skill descriptor must use PromptContext access: {}",
                    entry_path.display()
                ));
            }
            if skill.may_be_runtime_owner {
                return Err(anyhow!(
                    "skill descriptor may_be_runtime_owner must be false: {}",
                    entry_path.display()
                ));
            }

            merged.insert(skill.name.clone(), skill);
        }

        Ok(())
    }

    fn merged_skills(&self) -> Result<Vec<SkillDescriptor>> {
        let mut merged = BTreeMap::new();
        Self::load_skills_from_dir(&self.profile_skills_dir, &mut merged)?;
        Self::load_skills_from_dir(&self.workspace_skills_dir, &mut merged)?;
        Ok(merged.into_values().collect())
    }
}

#[async_trait]
impl ExtensionCatalogPort for FilesystemSkillCatalog {
    async fn list_gateways(&self) -> Result<Vec<GatewayDescriptor>> {
        self.static_catalog.list_gateways().await
    }

    async fn get_gateway(&self, gateway_name: &str) -> Result<Option<GatewayDescriptor>> {
        self.static_catalog.get_gateway(gateway_name).await
    }

    async fn list_plugins(&self) -> Result<Vec<PluginDescriptor>> {
        self.static_catalog.list_plugins().await
    }

    async fn list_skills(&self) -> Result<Vec<SkillDescriptor>> {
        self.merged_skills()
    }

    async fn get_skill(&self, skill_name: &str) -> Result<Option<SkillDescriptor>> {
        Ok(self
            .merged_skills()?
            .into_iter()
            .find(|skill| skill.name == skill_name))
    }
}
