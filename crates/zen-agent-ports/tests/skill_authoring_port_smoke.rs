use anyhow::Result;
use async_trait::async_trait;
use zen_agent_domain::{
    GatewayDescriptor, PluginDescriptor, SkillDescriptor, SkillPackageDescriptor,
    SkillPackageFileViewDescriptor,
};
use zen_agent_ports::{
    ExtensionCatalogPort, SkillPackageExportDescriptor, SkillPackageExportRequest,
};

struct EmptyExtensionCatalog;

#[async_trait]
impl ExtensionCatalogPort for EmptyExtensionCatalog {
    async fn list_gateways(&self) -> Result<Vec<GatewayDescriptor>> {
        Ok(Vec::new())
    }

    async fn get_gateway(&self, _gateway_name: &str) -> Result<Option<GatewayDescriptor>> {
        Ok(None)
    }

    async fn list_plugins(&self) -> Result<Vec<PluginDescriptor>> {
        Ok(Vec::new())
    }

    async fn list_skills(&self) -> Result<Vec<SkillDescriptor>> {
        Ok(Vec::new())
    }

    async fn get_skill(&self, _skill_name: &str) -> Result<Option<SkillDescriptor>> {
        Ok(None)
    }

    async fn list_skill_packages(&self) -> Result<Vec<SkillPackageDescriptor>> {
        Ok(Vec::new())
    }

    async fn get_skill_package(&self, _skill_name: &str) -> Result<Option<SkillPackageDescriptor>> {
        Ok(None)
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
        request: SkillPackageExportRequest,
    ) -> Result<SkillPackageExportDescriptor> {
        Ok(SkillPackageExportDescriptor {
            package_dir: request.package_dir,
            skill_md_relative_path: "SKILL.md".to_owned(),
            overwritten: request.overwrite,
        })
    }
}

#[tokio::test]
async fn extension_catalog_authoring_diagnostics_default_to_empty() -> Result<()> {
    let catalog = EmptyExtensionCatalog;

    assert!(catalog.list_skill_authoring_diagnostics().await?.is_empty());
    assert!(catalog
        .get_skill_authoring_diagnostics("missing")
        .await?
        .is_none());

    Ok(())
}
