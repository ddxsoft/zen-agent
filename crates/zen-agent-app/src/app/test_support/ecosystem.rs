use std::path::PathBuf;

use anyhow::Result;
use zen_agent_adapters::FilesystemSkillCatalog;
use zen_agent_ports::ChatModelPort;

use crate::ConfiguredSqliteSessionRuntimeAppServiceWithCatalog;

use super::RuntimeTestBuilder;

pub type SkillPackageCatalogService<M> =
    ConfiguredSqliteSessionRuntimeAppServiceWithCatalog<M, FilesystemSkillCatalog>;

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
    RuntimeTestBuilder::sqlite()
        .with_database_url(database_url)
        .with_workspace_root(workspace_root)
        .build_compat_with_chat_model_and_extension_catalog(chat_model, catalog)
        .await
}
