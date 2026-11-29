use anyhow::Result;
use async_trait::async_trait;
use zen_agent_domain::{
    GatewayDescriptor, LocalExecutableSourceSnapshot, PluginDescriptor, RemoteRegistrySourceConfig,
    SkillAuthoringDiagnostics, SkillDescriptor, SkillName, SkillPackageDescriptor,
    SkillPackageFileViewDescriptor, SkillPackageSourceKind, WorkspaceId,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillPackageCatalogSourceRevision {
    pub source_kind: SkillPackageSourceKind,
    pub root_label: String,
    pub source_fingerprint: String,
}

#[derive(Debug, Clone)]
pub struct SkillPackageEvaluationSnapshot {
    pub packages: Vec<SkillPackageDescriptor>,
    pub candidates: Vec<SkillPackageDescriptor>,
    pub diagnostics: Vec<SkillAuthoringDiagnostics>,
    pub source_revisions: Vec<SkillPackageCatalogSourceRevision>,
    pub source_identities: Vec<(SkillPackageSourceKind, String)>,
    pub incomplete_source_kinds: Vec<SkillPackageSourceKind>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillPackageExportRequest {
    pub package_dir: String,
    pub skill_md: String,
    pub overwrite: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillPackageExportDescriptor {
    pub package_dir: String,
    pub skill_md_relative_path: String,
    pub overwritten: bool,
}

/// Optional ranking for the candidate names in a workspace's visible skill catalog.
/// Scores represent similarity on a 0–1 scale.
#[async_trait]
pub trait SkillSemanticRetrieverPort: Send + Sync {
    async fn rank_skills(
        &self,
        workspace_id: &WorkspaceId,
        query: &str,
        candidates: &[SkillName],
    ) -> Result<Vec<(SkillName, f32)>>;
}

#[async_trait]
pub trait ExtensionCatalogPort: Send + Sync {
    async fn load_skill_evaluation_snapshot(&self) -> Result<SkillPackageEvaluationSnapshot> {
        let candidates = self.list_skill_package_projection_candidates().await?;
        let mut winners = std::collections::BTreeMap::new();
        for kind in [
            SkillPackageSourceKind::Static,
            SkillPackageSourceKind::Profile,
            SkillPackageSourceKind::Workspace,
        ] {
            for package in candidates
                .iter()
                .filter(|package| package.source.kind == kind)
            {
                winners.insert(package.metadata.name.clone(), package.clone());
            }
        }
        let packages: Vec<_> = winners.into_values().collect();
        let mut source_identities = Vec::new();
        for package in &packages {
            if !source_identities
                .iter()
                .any(|(kind, _)| kind == &package.source.kind)
            {
                source_identities.push((
                    package.source.kind.clone(),
                    self.skill_source_root_identity(&package.source.kind)
                        .await?,
                ));
            }
        }
        Ok(SkillPackageEvaluationSnapshot {
            packages,
            candidates,
            diagnostics: self.list_skill_authoring_diagnostics().await?,
            source_revisions: self.skill_package_catalog_source_revisions().await?,
            source_identities,
            incomplete_source_kinds: Vec::new(),
        })
    }
    /// Opaque stable identity of a configured source root, not its current contents.
    async fn skill_source_root_identity(&self, source: &SkillPackageSourceKind) -> Result<String> {
        // Existing in-memory adapters have no filesystem root. Explicit namespaces
        // remain stable; filesystem adapters override this method.
        use sha2::{Digest, Sha256};
        Ok(format!(
            "sha256:{:x}",
            Sha256::digest(format!("zen.skill.static-source:{source:?}").as_bytes())
        ))
    }
    async fn list_gateways(&self) -> Result<Vec<GatewayDescriptor>>;

    async fn get_gateway(&self, gateway_name: &str) -> Result<Option<GatewayDescriptor>>;

    async fn list_plugins(&self) -> Result<Vec<PluginDescriptor>>;

    async fn list_local_executable_sources(&self) -> Result<Vec<LocalExecutableSourceSnapshot>> {
        Ok(Vec::new())
    }

    async fn list_remote_registry_sources(&self) -> Result<Vec<RemoteRegistrySourceConfig>> {
        Ok(Vec::new())
    }

    async fn list_skills(&self) -> Result<Vec<SkillDescriptor>>;

    async fn get_skill(&self, skill_name: &str) -> Result<Option<SkillDescriptor>>;

    async fn list_skill_packages(&self) -> Result<Vec<SkillPackageDescriptor>>;

    async fn list_skill_package_projection_candidates(
        &self,
    ) -> Result<Vec<SkillPackageDescriptor>> {
        self.list_skill_packages().await
    }

    async fn skill_package_catalog_source_revisions(
        &self,
    ) -> Result<Vec<SkillPackageCatalogSourceRevision>> {
        Ok(Vec::new())
    }

    async fn get_skill_package(&self, skill_name: &str) -> Result<Option<SkillPackageDescriptor>>;

    async fn list_skill_authoring_diagnostics(&self) -> Result<Vec<SkillAuthoringDiagnostics>> {
        Ok(Vec::new())
    }

    async fn get_skill_authoring_diagnostics(
        &self,
        skill_name: &str,
    ) -> Result<Option<SkillAuthoringDiagnostics>> {
        Ok(self
            .list_skill_authoring_diagnostics()
            .await?
            .into_iter()
            .find(|diagnostics| diagnostics.skill_name == skill_name))
    }

    async fn view_skill_package_file(
        &self,
        skill_name: &str,
        relative_path: &str,
        max_bytes: u64,
    ) -> Result<Option<SkillPackageFileViewDescriptor>>;

    async fn export_skill_package(
        &self,
        request: SkillPackageExportRequest,
    ) -> Result<SkillPackageExportDescriptor>;
}
