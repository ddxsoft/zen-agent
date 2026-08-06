use anyhow::Result;
use std::path::PathBuf;
use zen_agent_ports::{ChatModelPort, ExtensionCatalogPort};

use crate::{app::runtime::ZenAgentApp, app::runtime_builder::RuntimeBuilder};

pub type SqliteZenAgentApp = ZenAgentApp;
pub type ConfiguredSqliteZenAgentApp = ZenAgentApp;
pub type ConfiguredSqliteZenAgentAppWithCatalog = ZenAgentApp;

pub async fn build_sqlite_zen_agent_app() -> Result<SqliteZenAgentApp> {
    RuntimeBuilder::sqlite_defaults().build().await
}

pub async fn build_sqlite_zen_agent_app_with_database_url(
    database_url: &str,
) -> Result<SqliteZenAgentApp> {
    RuntimeBuilder::sqlite_defaults()
        .with_database_url(database_url)
        .build()
        .await
}

pub async fn build_sqlite_zen_agent_app_with_workspace_root(
    workspace_root: PathBuf,
) -> Result<SqliteZenAgentApp> {
    RuntimeBuilder::sqlite_defaults()
        .with_workspace_root(workspace_root)
        .build()
        .await
}

pub async fn build_sqlite_zen_agent_app_with_database_url_and_chat_model<M>(
    database_url: &str,
    chat_model: M,
) -> Result<ConfiguredSqliteZenAgentApp>
where
    M: ChatModelPort + Clone + 'static,
{
    RuntimeBuilder::sqlite_defaults()
        .with_database_url(database_url)
        .with_workspace_root(crate::unique_temp_workspace_root("zen-agent-app-workspace"))
        .build_with_chat_model(chat_model)
        .await
}

pub async fn build_sqlite_zen_agent_app_with_database_url_workspace_root_and_chat_model<M>(
    database_url: &str,
    workspace_root: PathBuf,
    chat_model: M,
) -> Result<ConfiguredSqliteZenAgentApp>
where
    M: ChatModelPort + Clone + 'static,
{
    RuntimeBuilder::sqlite_defaults()
        .with_database_url(database_url)
        .with_workspace_root(workspace_root)
        .build_with_chat_model(chat_model)
        .await
}

pub async fn build_sqlite_zen_agent_app_with_database_url_workspace_root_chat_model_and_extension_catalog<
    M,
    K,
>(
    database_url: &str,
    workspace_root: PathBuf,
    chat_model: M,
    extension_catalog: K,
) -> Result<ConfiguredSqliteZenAgentAppWithCatalog>
where
    M: ChatModelPort + Clone + 'static,
    K: ExtensionCatalogPort + Clone + 'static,
{
    RuntimeBuilder::sqlite_defaults()
        .with_database_url(database_url)
        .with_workspace_root(workspace_root)
        .build_with_chat_model_and_extension_catalog(chat_model, extension_catalog)
        .await
}

pub async fn build_sqlite_zen_agent_app_with_session_tool_budget(
    max_tool_units: u32,
) -> Result<SqliteZenAgentApp> {
    RuntimeBuilder::sqlite_defaults()
        .with_session_tool_budget(max_tool_units)
        .build()
        .await
}

#[allow(dead_code)] // alias for naming parity with RuntimeBuilder-oriented hosts
pub async fn build_runtime_builder_sqlite_app() -> Result<SqliteZenAgentApp> {
    build_sqlite_zen_agent_app().await
}
