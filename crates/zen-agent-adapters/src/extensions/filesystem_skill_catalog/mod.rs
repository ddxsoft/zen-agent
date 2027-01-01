use anyhow::{anyhow, Result};
use async_trait::async_trait;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::io::Read;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use zen_agent_domain::{
    ExecutableSourceKind, ExecutableSourceReasonCode, ExecutableSourceState, ExtensionAccessMode,
    GatewayDescriptor, LocalExecutableEntrypointRef, LocalExecutableSourceSnapshot,
    LocalExecutableToolManifestSnapshot, ManagedRuntimeKind, PluginDescriptor,
    RemoteCatalogEntryKind, RemoteRegistrySourceConfig, RemoteRegistryTransport,
    RuntimeResolutionState, SkillAuthoringDiagnosticIssue, SkillAuthoringDiagnosticReasonCode,
    SkillAuthoringDiagnosticSeverity, SkillAuthoringDiagnostics, SkillContextBlock,
    SkillDescriptor, SkillLinkedFileDescriptor, SkillLinkedFileKind, SkillLinkedFileScanState,
    SkillPackageConditionSummary, SkillPackageDescriptor, SkillPackageFileViewDescriptor,
    SkillPackageFormat, SkillPackageMetadata, SkillPackageReadiness, SkillPackageScanReport,
    SkillPackageScanVerdict, SkillPackageSource, SkillPackageSourceKind, ToolPermissionLevel,
    ToolSource,
};
use zen_agent_ports::{
    ExtensionCatalogPort, RuntimeResolveRequest, RuntimeResolverPort,
    SkillPackageCatalogSourceRevision, SkillPackageExportDescriptor, SkillPackageExportRequest,
};

use super::skill_catalog_io::{
    inspect_skill_file, is_symlink_or_reparse_point, open_regular_nofollow,
    read_budgeted_skill_file, SkillBudgetExceeded, SkillIoError, SkillScanBudget,
};
use crate::StaticExtensionCatalog;

const MAX_SKILL_FILE_BYTES: u64 = 65_536;
const INVALID_STABLE_NAME_REASON: &str = "skill.authoring.metadata.stable_name_invalid";

mod cache;
mod diagnostics;
mod executable_manifest;
mod export;
mod frontmatter;
mod remote_registry_fs;
mod scanner;

use cache::{fingerprint_skill_root, metadata_fingerprint_skill_root, CachedEvaluationSnapshot};
use executable_manifest::SkillExecutableDeclarationFile;
use frontmatter::SkillPackageFrontmatter;

#[derive(Clone)]
pub struct FilesystemSkillCatalog {
    profile_skills_dir: PathBuf,
    workspace_skills_dir: PathBuf,
    extra_dirs: Arc<std::sync::RwLock<Vec<PathBuf>>>,
    static_catalog: StaticExtensionCatalog,
    runtime_resolver: Option<Arc<dyn RuntimeResolverPort>>,
    runtime_config: Option<zen_agent_domain::ManagedRuntimeConfig>,
    snapshot_cache: Arc<std::sync::RwLock<Option<CachedEvaluationSnapshot>>>,
}

impl std::fmt::Debug for FilesystemSkillCatalog {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("FilesystemSkillCatalog")
            .field("profile_skills_dir", &self.profile_skills_dir)
            .field("workspace_skills_dir", &self.workspace_skills_dir)
            .field("extra_dirs_len", &self.extra_dirs().len())
            .field("static_catalog", &self.static_catalog)
            .field("runtime_resolver", &self.runtime_resolver.is_some())
            .field("runtime_config", &self.runtime_config)
            .finish()
    }
}

impl FilesystemSkillCatalog {
    pub fn new(profile_skills_dir: PathBuf, workspace_skills_dir: PathBuf) -> Self {
        Self {
            profile_skills_dir,
            workspace_skills_dir,
            extra_dirs: Arc::new(std::sync::RwLock::new(Vec::new())),
            static_catalog: StaticExtensionCatalog::for_p5_m1(),
            runtime_resolver: None,
            runtime_config: None,
            snapshot_cache: Arc::new(std::sync::RwLock::new(None)),
        }
    }

    pub fn set_extra_dirs(&self, dirs: Vec<PathBuf>) {
        if let Ok(mut guard) = self.extra_dirs.write() {
            *guard = dirs;
        }
        if let Ok(mut guard) = self.snapshot_cache.write() {
            *guard = None;
        }
    }

    pub fn extra_dirs(&self) -> Vec<PathBuf> {
        self.extra_dirs
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }

    pub fn with_static_catalog(mut self, static_catalog: StaticExtensionCatalog) -> Self {
        self.static_catalog = static_catalog;
        if let Ok(mut guard) = self.snapshot_cache.write() {
            *guard = None;
        }
        self
    }

    pub fn with_runtime_resolver(
        mut self,
        resolver: Arc<dyn RuntimeResolverPort>,
        config: zen_agent_domain::ManagedRuntimeConfig,
    ) -> Self {
        self.runtime_resolver = Some(resolver);
        self.runtime_config = Some(config);
        self
    }

    pub(crate) fn scan_directory_package_at(package_dir: &Path) -> Result<SkillPackageDescriptor> {
        let entry_name = package_dir
            .file_name()
            .and_then(|name| name.to_str())
            .ok_or_else(|| anyhow!("skill package directory name is not valid UTF-8"))?;
        let budget = &mut SkillScanBudget::default();
        Self::load_directory_package(
            package_dir,
            entry_name,
            SkillPackageSourceKind::Profile,
            "profile",
            budget,
        )
    }
}

#[async_trait]
impl ExtensionCatalogPort for FilesystemSkillCatalog {
    async fn load_skill_evaluation_snapshot(
        &self,
    ) -> Result<zen_agent_ports::SkillPackageEvaluationSnapshot> {
        let catalog = self.clone();
        let static_fingerprint = self
            .static_catalog
            .skill_package_catalog_source_revisions()
            .await?
            .into_iter()
            .map(|revision| revision.source_fingerprint)
            .collect::<Vec<_>>()
            .join("|");
        tokio::task::spawn_blocking(move || {
            let extra_dirs = catalog.extra_dirs();
            let mut extra_meta = Vec::with_capacity(extra_dirs.len());
            for dir in &extra_dirs {
                extra_meta.push((dir.clone(), metadata_fingerprint_skill_root(dir)?));
            }
            let meta_key = (
                metadata_fingerprint_skill_root(&catalog.workspace_skills_dir)?,
                metadata_fingerprint_skill_root(&catalog.profile_skills_dir)?,
                extra_meta,
            );
            if let Ok(guard) = catalog.snapshot_cache.read() {
                if let Some(cached) = guard.as_ref() {
                    if cached.metadata_key == meta_key {
                        return Ok(cached.snapshot.clone());
                    }
                }
            }

            let budget = &mut SkillScanBudget::default();
            let mut candidates = catalog.static_catalog.skill_packages();
            candidates.extend(Self::packages_from_dir(
                &catalog.profile_skills_dir,
                SkillPackageSourceKind::Profile,
                "profile",
                budget,
            )?);
            for (index, dir) in extra_dirs.iter().enumerate() {
                let label = format!("extra:{index}");
                candidates.extend(Self::packages_from_dir(
                    dir,
                    SkillPackageSourceKind::Profile,
                    &label,
                    budget,
                )?);
            }
            candidates.extend(Self::packages_from_dir(
                &catalog.workspace_skills_dir,
                SkillPackageSourceKind::Workspace,
                "workspace",
                budget,
            )?);
            let incomplete_source_kinds = Self::apply_source_coverage(&mut candidates);
            let mut winners = BTreeMap::new();
            for package in &candidates {
                winners.insert(package.metadata.name.clone(), package.clone());
            }
            let mut packages: Vec<_> = winners.into_values().collect();
            let mut diagnostics = Vec::new();
            for package in &mut packages {
                let diagnostic = match catalog.build_skill_authoring_diagnostics(package, budget) {
                    Ok(value) => value,
                    Err(error)
                        if error
                            .downcast_ref::<SkillBudgetExceeded>()
                            .is_some_and(|e| !e.request) =>
                    {
                        SkillAuthoringDiagnostics::new(
                            package.metadata.name.clone(),
                            package
                                .source
                                .relative_package_path
                                .clone()
                                .unwrap_or_default(),
                            vec![Self::skill_authoring_issue(
                                SkillAuthoringDiagnosticSeverity::Error,
                                SkillAuthoringDiagnosticReasonCode::PackageBudgetExceeded,
                                None,
                                "Skill package diagnostic reads exceeded the package budget.",
                                "Reduce the total file content in the package.",
                            )],
                        )
                    }
                    Err(error) => return Err(error),
                };
                if diagnostic.issues.iter().any(|issue| {
                    issue.reason_code == SkillAuthoringDiagnosticReasonCode::PackageBudgetExceeded
                }) {
                    package.is_attachable = false;
                    package.context_blocks.clear();
                    package.scan.verdict = SkillPackageScanVerdict::Block;
                    package
                        .scan
                        .reasons
                        .push("skill.io.package_budget_exceeded:read_bytes".to_owned());
                    for candidate in &mut candidates {
                        if candidate.metadata.name == package.metadata.name
                            && candidate.source == package.source
                        {
                            *candidate = package.clone();
                        }
                    }
                }
                diagnostics.push(diagnostic);
            }
            diagnostics.sort_by(|left, right| left.skill_name.cmp(&right.skill_name));
            diagnostics.dedup_by(|left, right| left.skill_name == right.skill_name);
            let fp_budget = &mut SkillScanBudget::default();
            let workspace_fingerprint =
                fingerprint_skill_root(&catalog.workspace_skills_dir, fp_budget)?;
            let profile_fingerprint =
                fingerprint_skill_root(&catalog.profile_skills_dir, fp_budget)?;
            let mut source_revisions = vec![
                SkillPackageCatalogSourceRevision {
                    source_kind: SkillPackageSourceKind::Workspace,
                    root_label: "workspace".to_owned(),
                    source_fingerprint: workspace_fingerprint,
                },
                SkillPackageCatalogSourceRevision {
                    source_kind: SkillPackageSourceKind::Profile,
                    root_label: "profile".to_owned(),
                    source_fingerprint: profile_fingerprint,
                },
                SkillPackageCatalogSourceRevision {
                    source_kind: SkillPackageSourceKind::Static,
                    root_label: "static".to_owned(),
                    source_fingerprint: static_fingerprint,
                },
            ];
            for (index, dir) in extra_dirs.iter().enumerate() {
                source_revisions.push(SkillPackageCatalogSourceRevision {
                    source_kind: SkillPackageSourceKind::Profile,
                    root_label: format!("extra:{index}"),
                    source_fingerprint: fingerprint_skill_root(dir, fp_budget)?,
                });
            }
            let mut source_identities = Vec::new();
            for (kind, root) in [
                (SkillPackageSourceKind::Static, None),
                (
                    SkillPackageSourceKind::Profile,
                    Some(&catalog.profile_skills_dir),
                ),
                (
                    SkillPackageSourceKind::Workspace,
                    Some(&catalog.workspace_skills_dir),
                ),
            ] {
                let root_identity = if let Some(root) = root {
                    let path = if root.exists() {
                        root.canonicalize()?
                    } else {
                        std::path::absolute(root)?
                    };
                    let mut hash = Sha256::new();
                    hash.update(b"zen.skill.source-root.v2");
                    hash.update(path.to_string_lossy().as_bytes());
                    format!("sha256:{:x}", hash.finalize())
                } else {
                    format!(
                        "sha256:{:x}",
                        Sha256::digest(b"zen.skill.static-source:Static")
                    )
                };
                source_identities.push((kind, root_identity));
            }
            let snapshot = zen_agent_ports::SkillPackageEvaluationSnapshot {
                packages,
                candidates,
                diagnostics,
                source_revisions,
                source_identities,
                incomplete_source_kinds,
            };
            if let Ok(mut guard) = catalog.snapshot_cache.write() {
                *guard = Some(CachedEvaluationSnapshot {
                    metadata_key: meta_key,
                    snapshot: snapshot.clone(),
                });
            }
            Ok(snapshot)
        })
        .await?
    }
    async fn skill_source_root_identity(&self, source: &SkillPackageSourceKind) -> Result<String> {
        let path = match source {
            SkillPackageSourceKind::Workspace => self.workspace_skills_dir.clone(),
            SkillPackageSourceKind::Profile => self.profile_skills_dir.clone(),
            SkillPackageSourceKind::Static => {
                return self.static_catalog.skill_source_root_identity(source).await
            }
        };
        tokio::task::spawn_blocking(move || {
            let resolved = if path.exists() {
                path.canonicalize()?
            } else {
                std::path::absolute(&path)?
            };
            let mut hash = Sha256::new();
            hash.update(b"zen.skill.source-root.v2");
            hash.update(resolved.to_string_lossy().as_bytes());
            Ok(format!("sha256:{:x}", hash.finalize()))
        })
        .await?
    }
    async fn list_gateways(&self) -> Result<Vec<GatewayDescriptor>> {
        self.static_catalog.list_gateways().await
    }

    async fn get_gateway(&self, gateway_name: &str) -> Result<Option<GatewayDescriptor>> {
        self.static_catalog.get_gateway(gateway_name).await
    }

    async fn list_plugins(&self) -> Result<Vec<PluginDescriptor>> {
        self.static_catalog.list_plugins().await
    }

    async fn list_local_executable_sources(&self) -> Result<Vec<LocalExecutableSourceSnapshot>> {
        let mut sources = self.static_catalog.list_local_executable_sources().await?;
        let catalog = self.clone();
        let packages = self.list_skill_packages().await?;
        let discovered = tokio::task::spawn_blocking(move || {
            let budget = &mut SkillScanBudget::default();
            let mut found = Vec::new();
            for package in packages {
                if let Some(source) = catalog.executable_source_for_package(&package, budget)? {
                    found.push(source);
                }
            }
            Ok::<_, anyhow::Error>(found)
        })
        .await??;
        for source in discovered {
            sources.push(self.resolve_runtime_for_source(source).await?);
        }
        Ok(sources)
    }

    async fn list_remote_registry_sources(&self) -> Result<Vec<RemoteRegistrySourceConfig>> {
        let mut sources = self.static_catalog.list_remote_registry_sources().await?;
        let catalog = self.clone();
        let fs_sources =
            tokio::task::spawn_blocking(move || catalog.filesystem_remote_registry_sources())
                .await??;
        sources.extend(fs_sources);
        Ok(sources)
    }

    async fn list_skills(&self) -> Result<Vec<SkillDescriptor>> {
        Ok(self
            .list_skill_packages()
            .await?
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
        Ok(self.load_skill_evaluation_snapshot().await?.packages)
    }

    async fn list_skill_package_projection_candidates(
        &self,
    ) -> Result<Vec<SkillPackageDescriptor>> {
        Ok(self.load_skill_evaluation_snapshot().await?.candidates)
    }

    async fn skill_package_catalog_source_revisions(
        &self,
    ) -> Result<Vec<SkillPackageCatalogSourceRevision>> {
        let workspace_dir = self.workspace_skills_dir.clone();
        let profile_dir = self.profile_skills_dir.clone();
        let extra_dirs = self.extra_dirs();
        let (workspace_fingerprint, profile_fingerprint, extra_fingerprints) =
            tokio::task::spawn_blocking(move || {
                let budget = &mut SkillScanBudget::default();
                let mut extras = Vec::with_capacity(extra_dirs.len());
                for (index, dir) in extra_dirs.iter().enumerate() {
                    extras.push((
                        format!("extra:{index}"),
                        fingerprint_skill_root(dir, budget)?,
                    ));
                }
                Ok::<_, anyhow::Error>((
                    fingerprint_skill_root(&workspace_dir, budget)?,
                    fingerprint_skill_root(&profile_dir, budget)?,
                    extras,
                ))
            })
            .await??;
        let static_fingerprint = self
            .static_catalog
            .skill_package_catalog_source_revisions()
            .await?
            .into_iter()
            .map(|revision| revision.source_fingerprint)
            .collect::<Vec<_>>()
            .join("|");

        let mut revisions = vec![
            SkillPackageCatalogSourceRevision {
                source_kind: SkillPackageSourceKind::Workspace,
                root_label: "workspace".to_owned(),
                source_fingerprint: workspace_fingerprint,
            },
            SkillPackageCatalogSourceRevision {
                source_kind: SkillPackageSourceKind::Profile,
                root_label: "profile".to_owned(),
                source_fingerprint: profile_fingerprint,
            },
            SkillPackageCatalogSourceRevision {
                source_kind: SkillPackageSourceKind::Static,
                root_label: "static".to_owned(),
                source_fingerprint: static_fingerprint,
            },
        ];
        for (root_label, source_fingerprint) in extra_fingerprints {
            revisions.push(SkillPackageCatalogSourceRevision {
                source_kind: SkillPackageSourceKind::Profile,
                root_label,
                source_fingerprint,
            });
        }
        Ok(revisions)
    }

    async fn get_skill_package(&self, skill_name: &str) -> Result<Option<SkillPackageDescriptor>> {
        Ok(self
            .list_skill_packages()
            .await?
            .into_iter()
            .find(|package| package.metadata.name == skill_name))
    }

    async fn list_skill_authoring_diagnostics(&self) -> Result<Vec<SkillAuthoringDiagnostics>> {
        Ok(self.load_skill_evaluation_snapshot().await?.diagnostics)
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
        let Some((skills_root_dir, safe_package_subpath)) =
            self.package_root_and_subpath_for_view(&package)?
        else {
            return Ok(None);
        };
        let safe_relative_path = Self::validate_view_relative_path(relative_path)?;
        let effective_max_bytes = max_bytes.min(MAX_SKILL_FILE_BYTES);
        let skill_name = skill_name.to_owned();
        let relative_path = relative_path.to_owned();
        tokio::task::spawn_blocking(move || {
            let skills_root_canonical = skills_root_dir.canonicalize()?;
            let mut package_probe = skills_root_dir.clone();
            for component in safe_package_subpath.components() {
                package_probe.push(component);
                let meta = std::fs::symlink_metadata(&package_probe)?;
                if is_symlink_or_reparse_point(&meta) {
                    return Err(anyhow!(
                        "skill.view.blocked: symlink or reparse point in package path"
                    ));
                }
            }
            let package_root = package_probe.canonicalize()?;
            if !package_root.starts_with(&skills_root_canonical) {
                return Err(anyhow!("skill.view.blocked: package escapes skills root"));
            }

            let mut file_probe = package_probe;
            for component in safe_relative_path.components() {
                file_probe.push(component);
                let meta = std::fs::symlink_metadata(&file_probe)?;
                if is_symlink_or_reparse_point(&meta) {
                    return Err(anyhow!(
                        "skill.view.blocked: symlink or reparse point in file path"
                    ));
                }
            }
            let requested_canonical = file_probe.canonicalize()?;
            if !requested_canonical.starts_with(&package_root) {
                return Err(anyhow!(
                    "skill.view.blocked: file path escapes package root"
                ));
            }
            if !requested_canonical.is_file() {
                return Err(anyhow!("skill.view.blocked: target is not a regular file"));
            }
            Self::read_bounded_file(
                &skill_name,
                &relative_path,
                &requested_canonical,
                effective_max_bytes,
            )
            .map(Some)
        })
        .await
        .map_err(|_| anyhow!("skill package file view worker failed"))?
    }

    async fn export_skill_package(
        &self,
        request: SkillPackageExportRequest,
    ) -> Result<SkillPackageExportDescriptor> {
        let workspace_skills_dir = self.workspace_skills_dir.clone();
        let snapshot_cache = self.snapshot_cache.clone();
        tokio::task::spawn_blocking(move || {
            use std::io::Write;

            let relative_dir = Self::validate_export_package_dir(&request.package_dir)?;
            std::fs::create_dir_all(&workspace_skills_dir)?;
            Self::ensure_existing_ancestors_stay_under_root(&workspace_skills_dir, &relative_dir)?;

            let target_dir = workspace_skills_dir.join(&relative_dir);
            let overwritten = match std::fs::symlink_metadata(&target_dir) {
                Ok(meta) => {
                    if meta.file_type().is_symlink() {
                        return Err(anyhow!(
                            "skill package export directory cannot be a symlink"
                        ));
                    }
                    if !request.overwrite {
                        return Err(anyhow!("skill package export target already exists"));
                    }
                    if !meta.is_dir() {
                        return Err(anyhow!("skill package export target is not a directory"));
                    }
                    true
                }
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => false,
                Err(error) => return Err(error.into()),
            };

            std::fs::create_dir_all(&target_dir)?;
            let root_canonical = workspace_skills_dir.canonicalize()?;
            let target_canonical = target_dir.canonicalize()?;
            if !target_canonical.starts_with(&root_canonical) {
                return Err(anyhow!(
                    "skill package export directory escapes skills root"
                ));
            }
            let skill_md_path = target_canonical.join("SKILL.md");
            match std::fs::symlink_metadata(&skill_md_path) {
                Ok(meta) => {
                    if meta.file_type().is_symlink() {
                        return Err(anyhow!(
                            "skill package export target SKILL.md cannot be a symlink"
                        ));
                    }
                    if !meta.is_file() {
                        return Err(anyhow!(
                            "skill package export target SKILL.md is not a regular file"
                        ));
                    }
                }
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => return Err(error.into()),
            }

            let temp_path =
                target_canonical.join(format!(".zen-agent-export-{}.tmp", uuid::Uuid::new_v4()));
            let write_result = (|| -> Result<()> {
                let mut file = std::fs::OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(&temp_path)?;
                file.write_all(request.skill_md.as_bytes())?;
                file.sync_all()?;
                drop(file);
                std::fs::rename(&temp_path, &skill_md_path)?;
                Ok(())
            })();
            if let Err(error) = write_result {
                let _ = std::fs::remove_file(&temp_path);
                return Err(error);
            }

            if let Ok(mut guard) = snapshot_cache.write() {
                *guard = None;
            }
            let package_dir = Self::slash_path(&relative_dir);
            Ok(SkillPackageExportDescriptor {
                skill_md_relative_path: format!("{package_dir}/SKILL.md"),
                package_dir,
                overwritten,
            })
        })
        .await
        .map_err(|_| anyhow!("skill package export worker failed"))?
    }
}

#[cfg(test)]
mod extra_dirs_tests {
    use super::*;

    #[tokio::test]
    async fn set_extra_dirs_hot_reloads_discovered_skills_and_clears_them() {
        let dir = tempfile::tempdir().unwrap();
        let profile_dir = dir.path().join("profile-skills");
        let workspace_dir = dir.path().join("workspace-skills");
        let extra_dir = dir.path().join("extra-skills");
        let pkg_dir = extra_dir.join("hot-extra");
        std::fs::create_dir_all(&profile_dir).unwrap();
        std::fs::create_dir_all(&workspace_dir).unwrap();
        std::fs::create_dir_all(&pkg_dir).unwrap();
        std::fs::write(
            pkg_dir.join("SKILL.md"),
            "---\nname: hot-extra\ndescription: Extra dir skill\n---\n\n# Hot Extra\n",
        )
        .unwrap();

        let catalog = FilesystemSkillCatalog::new(profile_dir, workspace_dir);
        assert!(catalog
            .get_skill_package("hot-extra")
            .await
            .unwrap()
            .is_none());

        catalog.set_extra_dirs(vec![extra_dir.clone()]);
        assert_eq!(catalog.extra_dirs(), vec![extra_dir]);
        let found = catalog
            .get_skill_package("hot-extra")
            .await
            .unwrap()
            .expect("extra skill should be discovered after set_extra_dirs");
        assert_eq!(found.metadata.name, "hot-extra");
        assert!(catalog
            .view_skill_package_file("hot-extra", "SKILL.md", 4096)
            .await
            .unwrap()
            .is_some());

        catalog.set_extra_dirs(Vec::new());
        assert!(catalog.extra_dirs().is_empty());
        assert!(catalog
            .get_skill_package("hot-extra")
            .await
            .unwrap()
            .is_none());
    }
}
