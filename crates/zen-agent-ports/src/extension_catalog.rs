use anyhow::Result;
use async_trait::async_trait;
use zen_agent_domain::{
    GatewayDescriptor, LocalExecutableSourceSnapshot, PluginDescriptor, RemoteRegistrySourceConfig,
    SkillAuthoringDiagnostics, SkillDescriptor, SkillPackageDescriptor,
    SkillPackageFileViewDescriptor, SkillPackageSourceKind,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillPackageCatalogSourceRevision {
    pub source_kind: SkillPackageSourceKind,
    pub root_label: String,
    pub source_fingerprint: String,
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

#[async_trait]
pub trait ExtensionCatalogPort: Send + Sync {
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
