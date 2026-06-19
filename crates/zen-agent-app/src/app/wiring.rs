use anyhow::Result;
use std::path::PathBuf;
use zen_agent_ports::{ChatModelPort, ExtensionCatalogPort};

use crate::{
    app::runtime::ZenAgentApp, build_sqlite_backed_app_service,
    build_sqlite_backed_app_service_with_database_url,
    build_sqlite_backed_app_service_with_database_url_and_chat_model,
    build_sqlite_backed_app_service_with_database_url_workspace_root_and_chat_model,
    build_sqlite_backed_app_service_with_database_url_workspace_root_chat_model_and_extension_catalog,
    build_sqlite_backed_app_service_with_session_tool_budget,
    build_sqlite_backed_app_service_with_workspace_root, ConfiguredSqliteSessionRuntimeAppService,
    ConfiguredSqliteSessionRuntimeAppServiceWithCatalog, SqliteSessionRuntimeAppService,
};

pub type SqliteZenAgentApp = ZenAgentApp<SqliteSessionRuntimeAppService>;
pub type ConfiguredSqliteZenAgentApp<M> = ZenAgentApp<ConfiguredSqliteSessionRuntimeAppService<M>>;
pub type ConfiguredSqliteZenAgentAppWithCatalog<M, K> =
    ZenAgentApp<ConfiguredSqliteSessionRuntimeAppServiceWithCatalog<M, K>>;

pub async fn build_sqlite_zen_agent_app() -> Result<SqliteZenAgentApp> {
    Ok(ZenAgentApp::new(build_sqlite_backed_app_service().await?))
}

pub async fn build_sqlite_zen_agent_app_with_database_url(
    database_url: &str,
) -> Result<SqliteZenAgentApp> {
    Ok(ZenAgentApp::new(
        build_sqlite_backed_app_service_with_database_url(database_url).await?,
    ))
}

pub async fn build_sqlite_zen_agent_app_with_workspace_root(
    workspace_root: PathBuf,
) -> Result<SqliteZenAgentApp> {
    Ok(ZenAgentApp::new(
        build_sqlite_backed_app_service_with_workspace_root(workspace_root).await?,
    ))
}

pub async fn build_sqlite_zen_agent_app_with_database_url_and_chat_model<M>(
    database_url: &str,
    chat_model: M,
) -> Result<ConfiguredSqliteZenAgentApp<M>>
where
    M: ChatModelPort + Clone + 'static,
{
    Ok(ZenAgentApp::new(
        build_sqlite_backed_app_service_with_database_url_and_chat_model(database_url, chat_model)
            .await?,
    ))
}

pub async fn build_sqlite_zen_agent_app_with_database_url_workspace_root_and_chat_model<M>(
    database_url: &str,
    workspace_root: PathBuf,
    chat_model: M,
) -> Result<ConfiguredSqliteZenAgentApp<M>>
where
    M: ChatModelPort + Clone + 'static,
{
    Ok(ZenAgentApp::new(
        build_sqlite_backed_app_service_with_database_url_workspace_root_and_chat_model(
            database_url,
            workspace_root,
            chat_model,
        )
        .await?,
    ))
}

pub async fn build_sqlite_zen_agent_app_with_database_url_workspace_root_chat_model_and_extension_catalog<
    M,
    K,
>(
    database_url: &str,
    workspace_root: PathBuf,
    chat_model: M,
    extension_catalog: K,
) -> Result<ConfiguredSqliteZenAgentAppWithCatalog<M, K>>
where
    M: ChatModelPort + Clone + 'static,
    K: ExtensionCatalogPort + Clone + 'static,
{
    Ok(ZenAgentApp::new(
        build_sqlite_backed_app_service_with_database_url_workspace_root_chat_model_and_extension_catalog(
            database_url,
            workspace_root,
            chat_model,
            extension_catalog,
        )
        .await?,
    ))
}

pub async fn build_sqlite_zen_agent_app_with_session_tool_budget(
    max_tool_units: u32,
) -> Result<SqliteZenAgentApp> {
    Ok(ZenAgentApp::new(
        build_sqlite_backed_app_service_with_session_tool_budget(max_tool_units).await?,
    ))
}
