use std::marker::PhantomData;
use std::path::PathBuf;

use anyhow::Result;
use zen_agent_adapters::FilesystemSkillCatalog;
use zen_agent_ports::ChatModelPort;

use super::RuntimeTestBuilder;

pub struct SkillPackageCatalogService<M> {
    app: crate::ZenAgentApp,
    _chat_model: PhantomData<fn(M)>,
}

impl<M> SkillPackageCatalogService<M> {
    fn new(app: crate::ZenAgentApp) -> Self {
        Self {
            app,
            _chat_model: PhantomData,
        }
    }
}

impl<M> std::ops::Deref for SkillPackageCatalogService<M> {
    type Target = crate::ZenAgentApp;

    fn deref(&self) -> &Self::Target {
        &self.app
    }
}

pub async fn build_skill_package_catalog_service_for_test<M>(
    database_url: &str,
    workspace_root: PathBuf,
    profile_skills_dir: PathBuf,
    workspace_skills_dir: PathBuf,
    chat_model: M,
) -> Result<SkillPackageCatalogService<M>>
where
    M: ChatModelPort + Clone + 'static,
{
    let catalog = FilesystemSkillCatalog::new(profile_skills_dir, workspace_skills_dir);
    let app = RuntimeTestBuilder::sqlite()
        .with_database_url(database_url)
        .with_workspace_root(workspace_root)
        .build_app_with_chat_model_and_extension_catalog(chat_model, catalog)
        .await?;
    Ok(SkillPackageCatalogService::new(app))
}
