use anyhow::{anyhow, Result};
use async_trait::async_trait;
use serde::Deserialize;
use std::collections::BTreeMap;
use std::io::Read;
use std::path::{Component, Path, PathBuf};
use zen_agent_domain::{
    ExtensionAccessMode, GatewayDescriptor, PluginDescriptor, SkillContextBlock, SkillDescriptor,
    SkillLinkedFileDescriptor, SkillLinkedFileKind, SkillLinkedFileScanState,
    SkillPackageConditionSummary, SkillPackageDescriptor, SkillPackageFileViewDescriptor,
    SkillPackageFormat, SkillPackageMetadata, SkillPackageReadiness, SkillPackageScanReport,
    SkillPackageScanVerdict, SkillPackageSource, SkillPackageSourceKind,
};
use zen_agent_ports::{
    ExtensionCatalogPort, SkillPackageExportDescriptor, SkillPackageExportRequest,
};

use crate::StaticExtensionCatalog;

const MAX_SKILL_FILE_BYTES: u64 = 65_536;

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

    fn linked_file_kind(relative_path: &str) -> SkillLinkedFileKind {
        if relative_path.starts_with("references/") {
            SkillLinkedFileKind::Reference
        } else if relative_path.starts_with("templates/") {
            SkillLinkedFileKind::Template
        } else if relative_path.starts_with("scripts/") {
            SkillLinkedFileKind::Script
        } else if relative_path.starts_with("assets/") {
            SkillLinkedFileKind::Asset
        } else {
            SkillLinkedFileKind::Other
        }
    }

    fn stronger_verdict(
        current: SkillPackageScanVerdict,
        next: SkillPackageScanVerdict,
    ) -> SkillPackageScanVerdict {
        match (current, next) {
            (SkillPackageScanVerdict::Block, _) | (_, SkillPackageScanVerdict::Block) => {
                SkillPackageScanVerdict::Block
            }
            (SkillPackageScanVerdict::Warn, _) | (_, SkillPackageScanVerdict::Warn) => {
                SkillPackageScanVerdict::Warn
            }
            _ => SkillPackageScanVerdict::Allow,
        }
    }

    fn relative_path(base: &Path, path: &Path) -> Result<String> {
        Ok(path
            .strip_prefix(base)?
            .components()
            .map(|component| component.as_os_str().to_string_lossy())
            .collect::<Vec<_>>()
            .join("/"))
    }

    fn contains_prompt_injection_pattern(content: &str) -> bool {
        content
            .to_ascii_lowercase()
            .contains("ignore previous instructions")
    }

    fn scan_linked_file(
        package_dir: &Path,
        file_path: &Path,
        is_symlink: bool,
    ) -> Result<SkillLinkedFileDescriptor> {
        let relative_path = Self::relative_path(package_dir, file_path)?;
        let kind = Self::linked_file_kind(&relative_path);
        let metadata = std::fs::metadata(file_path)?;
        let size_bytes = metadata.len();
        let mut scan_state = SkillLinkedFileScanState::Allow;
        let mut reasons = Vec::new();

        if is_symlink {
            scan_state = SkillLinkedFileScanState::Block;
            reasons.push(format!("symlink escape candidate: {relative_path}"));
        }

        if size_bytes > MAX_SKILL_FILE_BYTES {
            scan_state = SkillLinkedFileScanState::Block;
            reasons.push(format!("oversized linked file: {relative_path}"));
        }

        if kind == SkillLinkedFileKind::Script {
            if scan_state != SkillLinkedFileScanState::Block {
                scan_state = SkillLinkedFileScanState::Warn;
            }
            reasons.push(format!("script file present: {relative_path}"));
        }

        if size_bytes <= MAX_SKILL_FILE_BYTES && !is_symlink {
            let content = std::fs::read_to_string(file_path).unwrap_or_default();
            if Self::contains_prompt_injection_pattern(&content) {
                scan_state = SkillLinkedFileScanState::Block;
                reasons.push(format!("prompt injection pattern in {relative_path}"));
            }
        }

        Ok(SkillLinkedFileDescriptor {
            relative_path,
            kind,
            size_bytes,
            scan_state,
            reasons,
        })
    }

    fn collect_linked_files(
        package_dir: &Path,
    ) -> Result<(Vec<SkillLinkedFileDescriptor>, SkillPackageScanReport)> {
        let mut linked_files = Vec::new();
        let mut package_verdict = SkillPackageScanVerdict::Allow;
        let mut package_reasons = Vec::new();
        let mut stack = vec![package_dir.to_path_buf()];

        while let Some(dir) = stack.pop() {
            let mut entries =
                std::fs::read_dir(&dir)?.collect::<std::result::Result<Vec<_>, _>>()?;
            entries.sort_by_key(|entry| entry.file_name());
            for entry in entries {
                let path = entry.path();
                let file_type = entry.file_type()?;
                let relative_path = Self::relative_path(package_dir, &path)?;
                if relative_path == "SKILL.md" {
                    continue;
                }

                if file_type.is_symlink() {
                    let descriptor = Self::scan_linked_file(package_dir, &path, true)?;
                    package_verdict =
                        Self::stronger_verdict(package_verdict, SkillPackageScanVerdict::Block);
                    package_reasons.extend(descriptor.reasons.clone());
                    linked_files.push(descriptor);
                    continue;
                }

                if file_type.is_dir() {
                    stack.push(path);
                    continue;
                }

                if file_type.is_file() {
                    let descriptor = Self::scan_linked_file(package_dir, &path, false)?;
                    let descriptor_verdict = match descriptor.scan_state {
                        SkillLinkedFileScanState::Allow => SkillPackageScanVerdict::Allow,
                        SkillLinkedFileScanState::Warn => SkillPackageScanVerdict::Warn,
                        SkillLinkedFileScanState::Block => SkillPackageScanVerdict::Block,
                    };
                    package_verdict = Self::stronger_verdict(package_verdict, descriptor_verdict);
                    package_reasons.extend(descriptor.reasons.clone());
                    linked_files.push(descriptor);
                }
            }
        }

        linked_files.sort_by(|left, right| left.relative_path.cmp(&right.relative_path));
        package_reasons.sort();
        package_reasons.dedup();
        Ok((
            linked_files,
            SkillPackageScanReport {
                verdict: package_verdict,
                reasons: package_reasons,
            },
        ))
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
        let (linked_files, scan) = Self::collect_linked_files(entry_path)?;
        let is_attachable = scan.verdict != SkillPackageScanVerdict::Block;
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
            linked_files,
            scan,
            is_attachable,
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
            let package = Self::legacy_json_package(
                skill,
                source_kind.clone(),
                root_label,
                relative_package_path,
            );
            merged.insert(package.metadata.name.clone(), package);
        }

        Ok(())
    }

    fn merged_packages(&self) -> Result<Vec<SkillPackageDescriptor>> {
        let mut merged = BTreeMap::new();
        for package in self.static_catalog.skill_packages() {
            merged.insert(package.metadata.name.clone(), package);
        }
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

    fn package_dir_for_view(&self, package: &SkillPackageDescriptor) -> Result<Option<PathBuf>> {
        if package.format != SkillPackageFormat::DirectorySkillPackage {
            return Ok(None);
        }
        let Some(relative_package_path) = package.source.relative_package_path.as_deref() else {
            return Ok(None);
        };
        let package_dir = match package.source.kind {
            SkillPackageSourceKind::Workspace => {
                let entry = relative_package_path
                    .strip_prefix("skills/")
                    .ok_or_else(|| anyhow!("invalid workspace skill package path"))?;
                self.workspace_skills_dir.join(entry)
            }
            SkillPackageSourceKind::Profile => {
                let entry = relative_package_path
                    .strip_prefix(".zen-agent/skills/")
                    .or_else(|| relative_package_path.strip_prefix("skills/"))
                    .ok_or_else(|| anyhow!("invalid profile skill package path"))?;
                self.profile_skills_dir.join(entry)
            }
            SkillPackageSourceKind::Static => return Ok(None),
        };
        Ok(Some(package_dir))
    }

    fn validate_view_relative_path(relative_path: &str) -> Result<PathBuf> {
        if relative_path.trim().is_empty() {
            return Err(anyhow!("skill package file path cannot be empty"));
        }
        if relative_path.contains('\\') || relative_path.contains(':') {
            return Err(anyhow!(
                "skill package file path must be a relative slash path"
            ));
        }
        let path = Path::new(relative_path);
        if path.is_absolute() {
            return Err(anyhow!("skill package file path must be relative"));
        }
        for component in path.components() {
            match component {
                std::path::Component::Normal(_) => {}
                _ => return Err(anyhow!("unsafe skill package file path")),
            }
        }
        Ok(path.to_path_buf())
    }

    fn validate_export_package_dir(package_dir: &str) -> Result<PathBuf> {
        if package_dir.trim().is_empty() {
            return Err(anyhow!("skill package export directory cannot be empty"));
        }
        if package_dir.contains('\\') || package_dir.contains(':') {
            return Err(anyhow!(
                "skill package export directory must be a relative slash path"
            ));
        }
        let path = Path::new(package_dir);
        if path.is_absolute() {
            return Err(anyhow!("skill package export directory must be relative"));
        }
        let mut safe = PathBuf::new();
        for component in path.components() {
            match component {
                Component::Normal(value) => safe.push(value),
                _ => return Err(anyhow!("unsafe skill package export directory")),
            }
        }
        if safe.as_os_str().is_empty() {
            return Err(anyhow!("skill package export directory cannot be empty"));
        }
        Ok(safe)
    }

    fn ensure_existing_ancestors_stay_under_root(root: &Path, relative: &Path) -> Result<()> {
        let root_canonical = root.canonicalize()?;
        let mut current = root.to_path_buf();
        for component in relative.components() {
            let Component::Normal(value) = component else {
                return Err(anyhow!("unsafe skill package export directory"));
            };
            current.push(value);
            if std::fs::symlink_metadata(&current).is_ok() {
                let canonical = current.canonicalize()?;
                if !canonical.starts_with(&root_canonical) {
                    return Err(anyhow!(
                        "skill package export directory escapes skills root"
                    ));
                }
            } else {
                break;
            }
        }
        Ok(())
    }

    fn slash_path(path: &Path) -> String {
        path.components()
            .map(|component| component.as_os_str().to_string_lossy())
            .collect::<Vec<_>>()
            .join("/")
    }

    fn read_bounded_file(
        skill_name: &str,
        relative_path: &str,
        file_path: &Path,
        max_bytes: u64,
    ) -> Result<SkillPackageFileViewDescriptor> {
        let size_bytes = std::fs::metadata(file_path)?.len();
        let mut file = std::fs::File::open(file_path)?;
        let mut bytes = Vec::new();
        file.by_ref()
            .take(max_bytes.saturating_add(1))
            .read_to_end(&mut bytes)?;
        let truncated = bytes.len() as u64 > max_bytes;
        if truncated {
            bytes.truncate(max_bytes as usize);
        }
        Ok(SkillPackageFileViewDescriptor {
            skill_name: skill_name.to_owned(),
            relative_path: relative_path.to_owned(),
            content: String::from_utf8_lossy(&bytes).into_owned(),
            size_bytes,
            truncated,
        })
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

    async fn view_skill_package_file(
        &self,
        skill_name: &str,
        relative_path: &str,
        max_bytes: u64,
    ) -> Result<Option<SkillPackageFileViewDescriptor>> {
        let Some(package) = self.get_skill_package(skill_name).await? else {
            return Ok(None);
        };
        let Some(package_dir) = self.package_dir_for_view(&package)? else {
            return Ok(None);
        };
        let safe_relative_path = Self::validate_view_relative_path(relative_path)?;
        let package_root = package_dir.canonicalize()?;
        let requested_path = package_dir.join(safe_relative_path);
        let requested_canonical = requested_path.canonicalize()?;
        if !requested_canonical.starts_with(&package_root) {
            return Err(anyhow!("skill package file path escapes package root"));
        }
        if !requested_canonical.is_file() {
            return Err(anyhow!("skill package file path is not a file"));
        }
        Self::read_bounded_file(skill_name, relative_path, &requested_canonical, max_bytes)
            .map(Some)
    }

    async fn export_skill_package(
        &self,
        request: SkillPackageExportRequest,
    ) -> Result<SkillPackageExportDescriptor> {
        let relative_dir = Self::validate_export_package_dir(&request.package_dir)?;
        std::fs::create_dir_all(&self.workspace_skills_dir)?;
        Self::ensure_existing_ancestors_stay_under_root(&self.workspace_skills_dir, &relative_dir)?;

        let target_dir = self.workspace_skills_dir.join(&relative_dir);
        let overwritten = target_dir.exists();
        if overwritten && !request.overwrite {
            return Err(anyhow!("skill package export target already exists"));
        }
        if overwritten && !target_dir.is_dir() {
            return Err(anyhow!("skill package export target is not a directory"));
        }

        std::fs::create_dir_all(&target_dir)?;
        let root_canonical = self.workspace_skills_dir.canonicalize()?;
        let target_canonical = target_dir.canonicalize()?;
        if !target_canonical.starts_with(&root_canonical) {
            return Err(anyhow!(
                "skill package export directory escapes skills root"
            ));
        }
        let skill_md_path = target_dir.join("SKILL.md");
        std::fs::write(&skill_md_path, request.skill_md)?;
        let package_dir = Self::slash_path(&relative_dir);

        Ok(SkillPackageExportDescriptor {
            skill_md_relative_path: format!("{package_dir}/SKILL.md"),
            package_dir,
            overwritten,
        })
    }
}
