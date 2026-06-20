use std::path::PathBuf;

use anyhow::Result;
use zen_agent_ports::ChatModelPort;

use crate::{
    memory::workflow::retrieval::RecordingChatModel,
    AutonomyAuditWriteFailingTestAppService, ConfiguredSqliteSessionRuntimeAppService,
    ConfiguredSqliteSessionRuntimeAppServiceWithCatalog, MemoryAwareTestAppService,
    ProfileRecallFailingTestAppService, RuntimeBuilder, SqliteSessionRuntimeAppService,
    ZenAgentApp,
};
use zen_agent_ports::ExtensionCatalogPort;

use super::RuntimeTestContext;

/// Construction configuration for test-owned `RuntimeTestContext` fixtures.
#[derive(Default)]
pub struct RuntimeTestBuilder {
    pub(crate) database_url: Option<String>,
    pub(crate) workspace_root: Option<PathBuf>,
    pub(crate) session_tool_budget: Option<u32>,
}

impl RuntimeTestBuilder {
    pub fn sqlite() -> Self {
        Self::default()
    }

    pub fn with_database_url(mut self, database_url: impl Into<String>) -> Self {
        self.database_url = Some(database_url.into());
        self
    }

    pub fn with_workspace_root(mut self, workspace_root: PathBuf) -> Self {
        self.workspace_root = Some(workspace_root);
        self
    }

    pub fn with_session_tool_budget(mut self, max_tool_units: u32) -> Self {
        self.session_tool_budget = Some(max_tool_units);
        self
    }

    pub async fn build(self) -> Result<RuntimeTestContext> {
        let session_tool_budget = self.session_tool_budget;
        let (database_url, workspace_root) = self.fixture_locations();
        let mut builder = RuntimeBuilder::sqlite_defaults()
            .with_database_url(database_url.clone())
            .with_workspace_root(workspace_root.clone());
        if let Some(max_tool_units) = session_tool_budget {
            builder = builder.with_session_tool_budget(max_tool_units);
        }
        let app = builder.build().await?;
        Ok(RuntimeTestContext {
            app,
            database_url,
            workspace_root,
        })
    }

    pub async fn build_app(self) -> Result<ZenAgentApp> {
        Ok(self.build().await?.app)
    }

    pub async fn build_memory_aware(self) -> Result<RuntimeTestContext> {
        self.build_with_chat_model(RecordingChatModel::default()).await
    }

    pub async fn build_with_chat_model<M>(self, chat_model: M) -> Result<RuntimeTestContext>
    where
        M: ChatModelPort + Clone + 'static,
    {
        let session_tool_budget = self.session_tool_budget;
        let (database_url, workspace_root) = self.fixture_locations();
        let mut builder = RuntimeBuilder::sqlite_defaults()
            .with_database_url(database_url.clone())
            .with_workspace_root(workspace_root.clone());
        if let Some(max_tool_units) = session_tool_budget {
            builder = builder.with_session_tool_budget(max_tool_units);
        }
        let app = builder.build_with_chat_model(chat_model).await?;
        Ok(RuntimeTestContext {
            app,
            database_url,
            workspace_root,
        })
    }

    pub async fn build_context_with_chat_model_and_extension_catalog<M, K>(
        self,
        chat_model: M,
        extension_catalog: K,
    ) -> Result<RuntimeTestContext>
    where
        M: ChatModelPort + Clone + 'static,
        K: ExtensionCatalogPort + Clone + 'static,
    {
        let (database_url, workspace_root) = self.fixture_locations();
        let app = RuntimeBuilder::sqlite_defaults()
            .with_database_url(database_url.clone())
            .with_workspace_root(workspace_root.clone())
            .build_with_chat_model_and_extension_catalog(chat_model, extension_catalog)
            .await?;
        Ok(RuntimeTestContext {
            app,
            database_url,
            workspace_root,
        })
    }

    pub async fn build_compat(self) -> Result<SqliteSessionRuntimeAppService> {
        Ok(self.build().await?.app.runtime().clone())
    }

    pub async fn build_remote_registry_compat(
        self,
        index_url: impl Into<String>,
    ) -> Result<SqliteSessionRuntimeAppService> {
        let (database_url, _) = self.fixture_locations();
        crate::build_sqlite_backed_app_service_with_remote_registry_fixture_for_test(
            &database_url,
            index_url.into(),
        )
        .await
    }

    pub async fn build_remote_registry(self, index_url: impl Into<String>) -> Result<ZenAgentApp> {
        Ok(ZenAgentApp::from_session_runtime(
            self.build_remote_registry_compat(index_url).await?,
        ))
    }

    pub async fn build_mcp_sources_compat(
        self,
        mcp_sources: Vec<zen_agent_adapters::ToolRegistrySource>,
    ) -> Result<ConfiguredSqliteSessionRuntimeAppService<zen_agent_adapters::StubChatModel>> {
        let (_, workspace_root) = self.fixture_locations();
        crate::build_sqlite_backed_app_service_with_mcp_sources_for_test(workspace_root, mcp_sources)
            .await
    }

    pub async fn build_local_plugin_catalog_compat(
        self,
    ) -> Result<ConfiguredSqliteSessionRuntimeAppService<zen_agent_adapters::StubChatModel>> {
        crate::build_sqlite_backed_app_service_with_local_plugin_executable_catalog_for_test().await
    }

    pub async fn build_local_plugin_catalog(self) -> Result<ZenAgentApp> {
        Ok(ZenAgentApp::from_session_runtime(
            self.build_local_plugin_catalog_compat().await?,
        ))
    }

    pub async fn build_conflicted_plugin_catalog_compat(
        self,
    ) -> Result<ConfiguredSqliteSessionRuntimeAppService<zen_agent_adapters::StubChatModel>> {
        crate::build_sqlite_backed_app_service_with_conflicted_plugin_executable_catalog_for_test()
            .await
    }

    pub async fn build_runtime_ready_plugin_catalog_compat(
        self,
    ) -> Result<ConfiguredSqliteSessionRuntimeAppService<zen_agent_adapters::StubChatModel>> {
        crate::build_sqlite_backed_app_service_with_runtime_ready_plugin_executable_catalog_for_test()
            .await
    }

    pub async fn build_runtime_setup_needed_plugin_catalog_compat(
        self,
    ) -> Result<ConfiguredSqliteSessionRuntimeAppService<zen_agent_adapters::StubChatModel>> {
        crate::build_sqlite_backed_app_service_with_runtime_setup_needed_plugin_executable_catalog_for_test()
            .await
    }

    pub async fn build_skill_catalog_compat(
        self,
    ) -> Result<
        ConfiguredSqliteSessionRuntimeAppServiceWithCatalog<
            zen_agent_adapters::StubChatModel,
            zen_agent_adapters::FilesystemSkillCatalog,
        >,
    > {
        crate::build_sqlite_backed_app_service_with_skill_executable_catalog_for_test().await
    }

    pub async fn build_enabled_skill_catalog_compat(
        self,
    ) -> Result<
        ConfiguredSqliteSessionRuntimeAppServiceWithCatalog<
            zen_agent_adapters::StubChatModel,
            zen_agent_adapters::FilesystemSkillCatalog,
        >,
    > {
        crate::build_sqlite_backed_app_service_with_enabled_skill_executable_catalog_for_test().await
    }

    pub async fn build_enabled_skill_catalog(self) -> Result<ZenAgentApp> {
        Ok(ZenAgentApp::from_session_runtime(
            self.build_enabled_skill_catalog_compat().await?,
        ))
    }

    pub async fn build_runtime_setup_needed_skill_catalog_compat(
        self,
    ) -> Result<
        ConfiguredSqliteSessionRuntimeAppServiceWithCatalog<
            zen_agent_adapters::StubChatModel,
            zen_agent_adapters::FilesystemSkillCatalog,
        >,
    > {
        crate::build_sqlite_backed_app_service_with_runtime_setup_needed_skill_executable_catalog_for_test()
            .await
    }

    pub async fn build_fake_mcp_runtime_compat(
        self,
    ) -> Result<ConfiguredSqliteSessionRuntimeAppService<zen_agent_adapters::StubChatModel>> {
        let (_, workspace_root) = self.fixture_locations();
        crate::build_sqlite_backed_app_service_with_fake_mcp_runtime_for_test(workspace_root).await
    }

    pub async fn build_fake_mcp_runtime(self) -> Result<ZenAgentApp> {
        Ok(ZenAgentApp::from_session_runtime(
            self.build_fake_mcp_runtime_compat().await?,
        ))
    }

    pub async fn build_fake_http_mcp_runtime_compat(
        self,
    ) -> Result<ConfiguredSqliteSessionRuntimeAppService<zen_agent_adapters::StubChatModel>> {
        let (_, workspace_root) = self.fixture_locations();
        crate::build_sqlite_backed_app_service_with_fake_http_mcp_runtime_for_test(workspace_root)
            .await
    }

    pub async fn build_fake_http_mcp_runtime(self) -> Result<ZenAgentApp> {
        Ok(ZenAgentApp::from_session_runtime(
            self.build_fake_http_mcp_runtime_compat().await?,
        ))
    }

    pub async fn build_mcp_operator_compat(
        self,
    ) -> Result<ConfiguredSqliteSessionRuntimeAppService<zen_agent_adapters::StubChatModel>> {
        let (_, workspace_root) = self.fixture_locations();
        crate::build_sqlite_backed_app_service_with_mcp_operator_for_test(workspace_root).await
    }

    pub async fn build_mcp_operator(self) -> Result<ZenAgentApp> {
        Ok(ZenAgentApp::from_session_runtime(
            self.build_mcp_operator_compat().await?,
        ))
    }

    pub async fn build_http_mcp_operator_compat(
        self,
        mcp_client: std::sync::Arc<dyn zen_agent_ports::McpClientPort>,
        trust_policy: Option<zen_agent_domain::ExternalSourceTrustPolicy>,
    ) -> Result<ConfiguredSqliteSessionRuntimeAppService<zen_agent_adapters::StubChatModel>> {
        let (_, workspace_root) = self.fixture_locations();
        super::mcp::build_http_mcp_operator_service_for_test(
            workspace_root,
            mcp_client,
            trust_policy,
        )
        .await
    }

    pub async fn build_runtime_mcp_operator_compat(
        self,
        mcp_client: std::sync::Arc<dyn zen_agent_ports::McpClientPort>,
    ) -> Result<ConfiguredSqliteSessionRuntimeAppService<zen_agent_adapters::StubChatModel>> {
        let (_, workspace_root) = self.fixture_locations();
        super::mcp::build_runtime_mcp_operator_service_for_test(workspace_root, mcp_client).await
    }

    pub async fn build_memory_aware_compat(self) -> Result<MemoryAwareTestAppService> {
        let (database_url, _) = self.fixture_locations();
        crate::build_memory_aware_test_service_with_database_url(&database_url).await
    }

    pub async fn build_profile_recall_failing_compat(
        self,
    ) -> Result<ProfileRecallFailingTestAppService> {
        let (database_url, _) = self.fixture_locations();
        crate::build_profile_recall_failing_test_service_with_database_url(&database_url).await
    }

    pub async fn build_autonomy_audit_write_failing_compat(
        self,
    ) -> Result<AutonomyAuditWriteFailingTestAppService> {
        let (database_url, _) = self.fixture_locations();
        crate::build_autonomy_audit_write_failing_test_service_with_database_url(&database_url)
            .await
    }

    pub async fn build_compat_with_chat_model<M>(
        self,
        chat_model: M,
    ) -> Result<ConfiguredSqliteSessionRuntimeAppService<M>>
    where
        M: ChatModelPort + Clone + 'static,
    {
        let context = self.build_with_chat_model(chat_model).await?;
        Ok(context
            .app
            .session_runtime_compat::<ConfiguredSqliteSessionRuntimeAppService<M>>()
            .clone())
    }

    pub async fn build_compat_with_chat_model_and_extension_catalog<M, K>(
        self,
        chat_model: M,
        extension_catalog: K,
    ) -> Result<ConfiguredSqliteSessionRuntimeAppServiceWithCatalog<M, K>>
    where
        M: ChatModelPort + Clone + 'static,
        K: ExtensionCatalogPort + Clone + 'static,
    {
        let (database_url, workspace_root) = self.fixture_locations();
        let app = RuntimeBuilder::sqlite_defaults()
            .with_database_url(database_url)
            .with_workspace_root(workspace_root)
            .build_with_chat_model_and_extension_catalog(chat_model, extension_catalog)
            .await?;
        Ok(app
            .session_runtime_compat::<ConfiguredSqliteSessionRuntimeAppServiceWithCatalog<M, K>>()
            .clone())
    }

    fn fixture_locations(self) -> (String, PathBuf) {
        let database_url = self.database_url.unwrap_or_else(|| {
            let path = std::env::temp_dir().join(format!(
                "zen-agent-test-runtime-{}.sqlite3",
                uuid::Uuid::new_v4()
            ));
            format!("sqlite://{}", path.to_string_lossy().replace('\\', "/"))
        });
        let workspace_root = self.workspace_root.unwrap_or_else(|| {
            std::env::temp_dir().join(format!("zen-agent-test-workspace-{}", uuid::Uuid::new_v4()))
        });
        (database_url, workspace_root)
    }
}
