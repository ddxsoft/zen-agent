use anyhow::{anyhow, Result};
use async_trait::async_trait;
use serde::Deserialize;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use zen_agent_domain::{
    ExtensionAccessMode, GatewayDescriptor, PluginDescriptor, SkillContextBlock, SkillDescriptor,
    SkillPackageConditionSummary, SkillPackageDescriptor, SkillPackageFormat, SkillPackageMetadata,
    SkillPackageReadiness, SkillPackageScanReport, SkillPackageScanVerdict, SkillPackageSource,
    SkillPackageSourceKind,
};
use zen_agent_ports::ExtensionCatalogPort;

use crate::StaticExtensionCatalog;

#[derive(Debug, Clone)]
pub struct FilesystemSkillCatalog {
    profile_skills_dir: PathBuf,
    workspace_skills_dir: PathBuf,
    static_catalog: StaticExtensionCatalog,
}

#[derive(Debug, Deserialize)]
struct SkillPackageFrontmatter {
    name: Option<String>,
    description: Option<String>,
    version: Option<String>,
    category: Option<String>,
    #[serde(default)]
    tags: Vec<String>,
    #[serde(default)]
    platforms: Vec<String>,
    #[serde(default)]
    requires_toolsets: Vec<String>,
    #[serde(default)]
    fallback_for_toolsets: Vec<String>,
    #[serde(default)]
    requires_tools: Vec<String>,
    #[serde(default)]
    fallback_for_tools: Vec<String>,
    #[serde(default)]
    required_environment_variables: Vec<String>,
    #[serde(default, rename = "required_config")]
    required_config_keys: Vec<String>,
}

impl FilesystemSkillCatalog {
    pub fn new(profile_skills_dir: PathBuf, workspace_skills_dir: PathBuf) -> Self {
        Self {
            profile_skills_dir,
            workspace_skills_dir,
            static_catalog: StaticExtensionCatalog::for_p5_m1(),
        }
    }

    fn relative_package_path(root_label: &str, entry_name: &str) -> String {
        match root_label {
            "workspace" => format!("skills/{entry_name}"),
            "profile" => format!(".zen-agent/skills/{entry_name}"),
            _ => entry_name.to_owned(),
        }
    }

    fn invalid_package(
        source_kind: SkillPackageSourceKind,
        root_label: &str,
        relative_package_path: String,
        format: SkillPackageFormat,
        reasons: Vec<String>,
    ) -> SkillPackageDescriptor {
        SkillPackageDescriptor {
            metadata: SkillPackageMetadata {
                name: format!("invalid:{relative_package_path}"),
                description: "Invalid skill package metadata.".to_owned(),
                version: "0.0.0".to_owned(),
                category: "invalid".to_owned(),
                tags: vec![],
            },
            source: SkillPackageSource {
                kind: source_kind,
                root_label: root_label.to_owned(),
                relative_package_path: Some(relative_package_path),
            },
            format,
            conditions: SkillPackageConditionSummary::default(),
            readiness: SkillPackageReadiness::default(),
            context_blocks: vec![],
            linked_files: vec![],
            scan: SkillPackageScanReport {
                verdict: SkillPackageScanVerdict::Block,
                reasons,
            },
            is_attachable: false,
            may_be_runtime_owner: false,
        }
    }

    fn split_frontmatter(raw: &str) -> Result<(String, String)> {
        let normalized = raw.replace("\r\n", "\n");
        let mut lines = normalized.lines();
        if lines.next() != Some("---") {
            return Err(anyhow!("missing frontmatter opening delimiter"));
        }

        let mut frontmatter = Vec::new();
        let mut body = Vec::new();
        let mut found_close = false;
        for line in lines.by_ref() {
            if line == "---" {
                found_close = true;
                break;
            }
            frontmatter.push(line);
        }

        if !found_close {
            return Err(anyhow!("missing frontmatter closing delimiter"));
        }

        for line in lines {
            body.push(line);
        }

        Ok((frontmatter.join("\n"), body.join("\n")))
    }

    fn missing_required_fields(frontmatter: &SkillPackageFrontmatter) -> Vec<String> {
        let mut missing = Vec::new();
        for (field, value) in [
            ("name", frontmatter.name.as_deref()),
            ("description", frontmatter.description.as_deref()),
            ("version", frontmatter.version.as_deref()),
            ("category", frontmatter.category.as_deref()),
        ] {
            if value.map(str::trim).unwrap_or_default().is_empty() {
                missing.push(format!("missing required field: {field}"));
            }
        }
        missing
    }

    fn load_directory_package(
        entry_path: &Path,
        entry_name: &str,
        source_kind: SkillPackageSourceKind,
        root_label: &str,
    ) -> Result<SkillPackageDescriptor> {
        let relative_package_path = Self::relative_package_path(root_label, entry_name);
        let skill_md_path = entry_path.join("SKILL.md");
        let raw = std::fs::read_to_string(&skill_md_path)?;
        let (frontmatter_raw, body) = match Self::split_frontmatter(&raw) {
            Ok(parts) => parts,
            Err(error) => {
                return Ok(Self::invalid_package(
                    source_kind,
                    root_label,
                    relative_package_path,
                    SkillPackageFormat::DirectorySkillPackage,
                    vec![format!("malformed frontmatter: {error}")],
                ));
            }
        };
        let frontmatter: SkillPackageFrontmatter = match serde_yaml::from_str(&frontmatter_raw) {
            Ok(frontmatter) => frontmatter,
            Err(error) => {
                return Ok(Self::invalid_package(
                    source_kind,
                    root_label,
                    relative_package_path,
                    SkillPackageFormat::DirectorySkillPackage,
                    vec![format!("malformed frontmatter: {error}")],
                ));
            }
        };
        let missing = Self::missing_required_fields(&frontmatter);
        if !missing.is_empty() {
            return Ok(Self::invalid_package(
                source_kind,
                root_label,
                relative_package_path,
                SkillPackageFormat::DirectorySkillPackage,
                missing,
            ));
        }

        let name = frontmatter.name.expect("validated name");
        Ok(SkillPackageDescriptor {
            metadata: SkillPackageMetadata {
                name: name.clone(),
                description: frontmatter.description.expect("validated description"),
                version: frontmatter.version.expect("validated version"),
                category: frontmatter.category.expect("validated category"),
                tags: frontmatter.tags,
            },
            source: SkillPackageSource {
                kind: source_kind,
                root_label: root_label.to_owned(),
                relative_package_path: Some(relative_package_path),
            },
            format: SkillPackageFormat::DirectorySkillPackage,
            conditions: SkillPackageConditionSummary {
                platforms: frontmatter.platforms,
                requires_toolsets: frontmatter.requires_toolsets,
                fallback_for_toolsets: frontmatter.fallback_for_toolsets,
                requires_tools: frontmatter.requires_tools,
                fallback_for_tools: frontmatter.fallback_for_tools,
            },
            readiness: SkillPackageReadiness {
                required_environment_variables: frontmatter.required_environment_variables,
                required_config_keys: frontmatter.required_config_keys,
            },
            context_blocks: vec![SkillContextBlock::new(name, body)],
            linked_files: vec![],
            scan: SkillPackageScanReport {
                verdict: SkillPackageScanVerdict::Allow,
                reasons: vec![],
            },
            is_attachable: true,
            may_be_runtime_owner: false,
        })
    }

    fn legacy_json_package(
        skill: SkillDescriptor,
        source_kind: SkillPackageSourceKind,
        root_label: &str,
        relative_package_path: String,
    ) -> SkillPackageDescriptor {
        SkillPackageDescriptor {
            metadata: SkillPackageMetadata {
                name: skill.name,
                description: skill.description,
                version: "legacy-json".to_owned(),
                category: "legacy".to_owned(),
                tags: vec![],
            },
            source: SkillPackageSource {
                kind: source_kind,
                root_label: root_label.to_owned(),
                relative_package_path: Some(relative_package_path),
            },
            format: SkillPackageFormat::LegacyJsonDescriptor,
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

    fn package_to_skill(package: SkillPackageDescriptor) -> SkillDescriptor {
        SkillDescriptor::static_context(
            package.metadata.name,
            package.metadata.description,
            package.context_blocks,
        )
    }

    fn load_packages_from_dir(
        path: &Path,
        source_kind: SkillPackageSourceKind,
        root_label: &str,
        merged: &mut BTreeMap<String, SkillPackageDescriptor>,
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
            let entry_name = entry.file_name().to_string_lossy().to_string();
            if entry.file_type()?.is_dir() {
                if entry_path.join("SKILL.md").is_file() {
                    let package = Self::load_directory_package(
                        &entry_path,
                        &entry_name,
                        source_kind.clone(),
                        root_label,
                    )?;
                    merged.insert(package.metadata.name.clone(), package);
                }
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

            let relative_package_path = Self::relative_package_path(root_label, &entry_name);
            let package =
                Self::legacy_json_package(skill, source_kind.clone(), root_label, relative_package_path);
            merged.insert(package.metadata.name.clone(), package);
        }

        Ok(())
    }

    fn merged_packages(&self) -> Result<Vec<SkillPackageDescriptor>> {
        let mut merged = BTreeMap::new();
        Self::load_packages_from_dir(
            &self.profile_skills_dir,
            SkillPackageSourceKind::Profile,
            "profile",
            &mut merged,
        )?;
        Self::load_packages_from_dir(
            &self.workspace_skills_dir,
            SkillPackageSourceKind::Workspace,
            "workspace",
            &mut merged,
        )?;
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
        Ok(self
            .merged_packages()?
            .into_iter()
            .filter(|package| package.is_attachable)
            .map(Self::package_to_skill)
            .collect())
    }

    async fn get_skill(&self, skill_name: &str) -> Result<Option<SkillDescriptor>> {
        Ok(self
            .list_skills()
            .await?
            .into_iter()
            .find(|skill| skill.name == skill_name))
    }

    async fn list_skill_packages(&self) -> Result<Vec<SkillPackageDescriptor>> {
        self.merged_packages()
    }

    async fn get_skill_package(&self, skill_name: &str) -> Result<Option<SkillPackageDescriptor>> {
        Ok(self
            .merged_packages()?
            .into_iter()
            .find(|package| package.metadata.name == skill_name))
    }
}
