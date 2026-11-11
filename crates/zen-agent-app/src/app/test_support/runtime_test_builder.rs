use std::{collections::BTreeMap, ops::Deref, path::PathBuf, sync::Arc};

use anyhow::Result;
use async_trait::async_trait;
use zen_agent_domain::{
    ApprovalTtlPolicy, CalibrationRolloutPolicy, ChatCompletionRequest, ContextBudgetPolicy,
    ContextReductionPolicy, ExternalSourceTrustPolicy, FrontierRuntimeMode, LlmCompactionPolicy,
    ManagedRuntimeConfig, ManagedRuntimeKind, ManagedRuntimeReasonCode, MemoryDepositionPolicy,
    ModelMessage, RuntimeResolutionEvidence, RuntimeResolutionSource, RuntimeResolutionState,
    RuntimeSideEffectMode, SemanticFoldRuntimeConfig,
};
use zen_agent_ports::{
    ChannelTransportRegistryPort, ChatModelPort, CredentialPoolPort, SemanticRendererPort,
    WorkspaceFrontierRuntimePolicyStorePort,
};

use crate::{
    app::{
        composition::RuntimeOptions, policy_tool_approval_handoff::PolicyToolApprovalHandoff,
        runtime_builder::build_runtime_architecture,
        runtime_builder::build_sqlite_runtime_architecture_with_tooling,
    },
    memory::workflow::retrieval::RecordingChatModel,
    RuntimeBuilder, RuntimeKnowledgeDeps, ZenAgentApp,
};
use zen_agent_ports::{
    ExtensionCatalogPort, ExternalSourceTrustPolicyStorePort, McpClientPort, McpToolGrantStorePort,
    MemoryVectorIndexPort, RuntimeResolveRequest, RuntimeResolverPort, SkillPackageStateStorePort,
};

use super::mcp::stdio_mcp_trust_policy_for_test;
use super::RuntimeTestContext;

/// Construction configuration for test-owned `RuntimeTestContext` fixtures.
#[derive(Default)]
pub struct RuntimeTestBuilder {
    pub(crate) result_admission: Option<crate::mobile_access::dispatch::ResultAdmissionConfig>,
    pub(crate) database_url: Option<String>,
    pub(crate) workspace_root: Option<PathBuf>,
    pub(crate) session_tool_budget: Option<u32>,
    pub(crate) memory_deposition_policy: Option<MemoryDepositionPolicy>,
    pub(crate) context_budget_policy: Option<ContextBudgetPolicy>,
    pub(crate) context_reduction_policy: Option<ContextReductionPolicy>,
    pub(crate) frontier_release_default: Option<FrontierRuntimeMode>,
    pub(crate) frontier_kill_switch: Option<bool>,
    pub(crate) calibration_rollout_policy: Option<CalibrationRolloutPolicy>,
    pub(crate) semantic_fold_runtime_config: Option<SemanticFoldRuntimeConfig>,
    pub(crate) semantic_renderer: Option<Arc<dyn SemanticRendererPort>>,
    pub(crate) frontier_runtime_policy_store:
        Option<Arc<dyn WorkspaceFrontierRuntimePolicyStorePort>>,
    pub(crate) channel_transport_registry: Option<Arc<dyn ChannelTransportRegistryPort>>,
    pub(crate) credential_pool: Option<Arc<dyn CredentialPoolPort>>,
    pub(crate) faulty_memory_quality_rollup: bool,
    pub(crate) explicit_production_reduction_orchestrator_for_test: bool,
    pub(crate) knowledge: Option<RuntimeKnowledgeDeps>,
    pub(crate) skill_discovery_tools_enabled: Option<bool>,
    pub(crate) skill_proposal_creation_enabled: Option<bool>,
    pub(crate) session_skill_prompt_inheritance_enabled: Option<bool>,
}

pub struct MemoryAwareZenAgentApp {
    app: ZenAgentApp,
    chat_model: RecordingChatModel,
}

impl Deref for MemoryAwareZenAgentApp {
    type Target = ZenAgentApp;

    fn deref(&self) -> &Self::Target {
        &self.app
    }
}

impl MemoryAwareZenAgentApp {
    pub fn into_app(self) -> ZenAgentApp {
        self.app
    }

    pub fn with_llm_compaction_policy_for_test(mut self, policy: LlmCompactionPolicy) -> Self {
        self.app = self.app.with_llm_compaction_policy_for_test(policy);
        self
    }

    pub async fn submit_prompt_and_capture_messages(
        &self,
        session_id: String,
        prompt_text: String,
    ) -> Result<Vec<ModelMessage>> {
        let expected_prompt = prompt_text.clone();
        self.app
            .architecture()
            .submit_prompt_and_capture_messages(
                self.app.session().submit_prompt(session_id, prompt_text),
                &self.chat_model,
                Some(expected_prompt.as_str()),
            )
            .await
    }

    pub fn captured_messages_for_test(&self) -> Vec<ModelMessage> {
        self.app
            .architecture()
            .captured_messages_for_test(&self.chat_model)
    }

    pub fn captured_requests_for_test(&self) -> Vec<ChatCompletionRequest> {
        self.app
            .architecture()
            .captured_requests_for_test(&self.chat_model)
    }

    pub async fn build_prompt_context_snapshot_for_test(
        &self,
        session_id: String,
        prompt_text: &str,
    ) -> Result<crate::session::context_service::PromptContextSnapshot> {
        self.app
            .architecture()
            .build_prompt_context_snapshot_for_test(session_id, prompt_text)
            .await
    }
}

impl RuntimeTestBuilder {
    async fn in_memory_policy_handoff() -> Result<(
        Arc<PolicyToolApprovalHandoff>,
        Arc<crate::app::scoped_approval_handoff::ScopedApprovalHandoff>,
    )> {
        let ttl = ApprovalTtlPolicy::new(600, 28_800, 86_400)?;
        let authority = Arc::new(
            zen_agent_adapters::SqliteApprovalAuthorityStore::connect_in_memory_for_test(
                ttl.clone(),
            )
            .await?,
        );
        Ok((
            Arc::new(PolicyToolApprovalHandoff::new(
                authority.clone(),
                ttl.clone(),
            )),
            Arc::new(
                crate::app::scoped_approval_handoff::ScopedApprovalHandoff::new(authority, ttl),
            ),
        ))
    }
    pub fn with_result_admission(
        mut self,
        bindings: Arc<dyn zen_agent_ports::mobile_access::BindingRegistryPort>,
        admission: Arc<dyn zen_agent_ports::mobile_access::ResultAdmissionPort>,
    ) -> Self {
        self.result_admission = Some(crate::mobile_access::dispatch::ResultAdmissionConfig {
            execution_gate: Arc::new(
                zen_agent_adapters::mobile_access::execution::ToolExecutionGate::default(),
            ),
            bindings,
            admission,
        });
        self
    }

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

    pub fn with_memory_deposition_policy(mut self, policy: MemoryDepositionPolicy) -> Self {
        self.memory_deposition_policy = Some(policy);
        self
    }

    pub fn with_context_budget_policy(mut self, policy: ContextBudgetPolicy) -> Self {
        self.context_budget_policy = Some(policy);
        self
    }

    pub fn with_context_reduction_policy(mut self, policy: ContextReductionPolicy) -> Self {
        self.context_reduction_policy = Some(policy);
        self
    }

    pub fn with_frontier_release_default(mut self, mode: FrontierRuntimeMode) -> Self {
        self.frontier_release_default = Some(mode);
        self
    }

    pub fn with_frontier_kill_switch(mut self, enabled: bool) -> Self {
        self.frontier_kill_switch = Some(enabled);
        self
    }

    pub fn with_calibration_rollout_policy(mut self, policy: CalibrationRolloutPolicy) -> Self {
        self.calibration_rollout_policy = Some(policy);
        self
    }

    pub fn with_semantic_fold_runtime_config(mut self, config: SemanticFoldRuntimeConfig) -> Self {
        self.semantic_fold_runtime_config = Some(config);
        self
    }

    pub fn with_semantic_renderer(mut self, renderer: Arc<dyn SemanticRendererPort>) -> Self {
        self.semantic_renderer = Some(renderer);
        self
    }

    pub fn with_frontier_runtime_policy_store(
        mut self,
        store: Arc<dyn WorkspaceFrontierRuntimePolicyStorePort>,
    ) -> Self {
        self.frontier_runtime_policy_store = Some(store);
        self
    }

    pub fn with_credential_pool(mut self, credential_pool: Arc<dyn CredentialPoolPort>) -> Self {
        self.credential_pool = Some(credential_pool);
        self
    }

    pub fn with_channel_transport_registry(
        mut self,
        registry: Arc<dyn ChannelTransportRegistryPort>,
    ) -> Self {
        self.channel_transport_registry = Some(registry);
        self
    }

    pub fn with_explicit_production_reduction_orchestrator_for_test(mut self) -> Self {
        self.explicit_production_reduction_orchestrator_for_test = true;
        self
    }

    pub fn with_faulty_memory_quality_rollup(mut self) -> Self {
        self.faulty_memory_quality_rollup = true;
        self
    }

    pub fn with_knowledge_deps(mut self, deps: RuntimeKnowledgeDeps) -> Self {
        self.knowledge = Some(deps);
        self
    }

    pub fn with_session_skill_rollback_flags(
        mut self,
        discovery: bool,
        proposals: bool,
        inheritance: bool,
    ) -> Self {
        self.skill_discovery_tools_enabled = Some(discovery);
        self.skill_proposal_creation_enabled = Some(proposals);
        self.session_skill_prompt_inheritance_enabled = Some(inheritance);
        self
    }

    pub async fn build(self) -> Result<RuntimeTestContext> {
        let session_tool_budget = self.session_tool_budget;
        let memory_deposition_policy = self.memory_deposition_policy.clone();
        let context_budget_policy = self.context_budget_policy.clone();
        let context_reduction_policy = self.context_reduction_policy.clone();
        let frontier_release_default = self.frontier_release_default;
        let frontier_kill_switch = self.frontier_kill_switch;
        let calibration_rollout_policy = self.calibration_rollout_policy.clone();
        let semantic_fold_runtime_config = self.semantic_fold_runtime_config.clone();
        let semantic_renderer = self.semantic_renderer.clone();
        let frontier_runtime_policy_store = self.frontier_runtime_policy_store.clone();
        let channel_transport_registry = self.channel_transport_registry.clone();
        let credential_pool = self.credential_pool.clone();
        let knowledge = self.knowledge.clone();
        let rollback_flags = (
            self.skill_discovery_tools_enabled,
            self.skill_proposal_creation_enabled,
            self.session_skill_prompt_inheritance_enabled,
        );
        if self.explicit_production_reduction_orchestrator_for_test {
            crate::session::reduction::assert_production_orchestrator_constructible_for_test();
        }
        let (database_url, workspace_root) = self.fixture_locations();
        let mut builder = RuntimeBuilder::sqlite_defaults()
            .with_database_url(database_url.clone())
            .with_workspace_root(workspace_root.clone());
        if let (Some(discovery), Some(proposals), Some(inheritance)) = rollback_flags {
            builder = builder
                .with_skill_discovery_tools_enabled(discovery)
                .with_skill_proposal_creation_enabled(proposals)
                .with_session_skill_prompt_inheritance_enabled(inheritance);
        }
        if let Some(max_tool_units) = session_tool_budget {
            builder = builder.with_session_tool_budget(max_tool_units);
        }
        if let Some(policy) = memory_deposition_policy {
            builder = builder.with_memory_deposition_policy(policy);
        }
        if let Some(policy) = context_budget_policy {
            builder = builder.with_context_budget_policy(policy);
        }
        if let Some(policy) = context_reduction_policy {
            builder = builder.with_context_reduction_policy(policy);
        }
        if let Some(mode) = frontier_release_default {
            builder = builder.with_frontier_release_default(mode);
        }
        if let Some(enabled) = frontier_kill_switch {
            builder = builder.with_frontier_kill_switch(enabled);
        }
        if let Some(policy) = calibration_rollout_policy {
            builder = builder.with_calibration_rollout_policy(policy);
        }
        if let Some(config) = semantic_fold_runtime_config {
            builder = builder.with_semantic_fold_runtime_config(config);
        }
        if let Some(renderer) = semantic_renderer {
            builder = builder.with_semantic_renderer(renderer);
        }
        if let Some(store) = frontier_runtime_policy_store {
            builder = builder.with_frontier_runtime_policy_store(store);
        }
        if let Some(pool) = credential_pool {
            builder = builder.with_credential_pool(pool);
        }
        if let Some(registry) = channel_transport_registry {
            builder = builder.with_channel_transport_registry(registry);
        }
        if let Some(deps) = knowledge {
            builder = builder.with_knowledge_deps(deps);
        }
        let builder = builder.with_in_memory_approved_handoffs_for_test().await?;
        let app = builder.build().await?;
        Ok(RuntimeTestContext {
            app,
            database_url,
            workspace_root,
        })
    }

    pub async fn build_app(self) -> Result<ZenAgentApp> {
        if self.faulty_memory_quality_rollup {
            return self.build_memory_quality_rollup_failing().await;
        }
        Ok(self.build().await?.app)
    }

    pub async fn build_memory_aware(self) -> Result<MemoryAwareZenAgentApp> {
        let chat_model = RecordingChatModel::default();
        let app = self.build_with_chat_model(chat_model.clone()).await?.app;
        Ok(MemoryAwareZenAgentApp { app, chat_model })
    }

    pub async fn build_memory_aware_with_max_context_units(
        self,
        max_context_units: Option<u32>,
    ) -> Result<MemoryAwareZenAgentApp> {
        let chat_model = RecordingChatModel::with_max_context_units(max_context_units);
        let app = self.build_with_chat_model(chat_model.clone()).await?.app;
        Ok(MemoryAwareZenAgentApp { app, chat_model })
    }

    pub async fn build_with_chat_model<M>(self, chat_model: M) -> Result<RuntimeTestContext>
    where
        M: ChatModelPort + Clone + 'static,
    {
        let session_tool_budget = self.session_tool_budget;
        let memory_deposition_policy = self.memory_deposition_policy.clone();
        let context_budget_policy = self.context_budget_policy.clone();
        let context_reduction_policy = self.context_reduction_policy.clone();
        let frontier_release_default = self.frontier_release_default;
        let frontier_kill_switch = self.frontier_kill_switch;
        let calibration_rollout_policy = self.calibration_rollout_policy.clone();
        let semantic_fold_runtime_config = self.semantic_fold_runtime_config.clone();
        let semantic_renderer = self.semantic_renderer.clone();
        let frontier_runtime_policy_store = self.frontier_runtime_policy_store.clone();
        let channel_transport_registry = self.channel_transport_registry.clone();
        let credential_pool = self.credential_pool.clone();
        let knowledge = self.knowledge.clone();
        let rollback_flags = (
            self.skill_discovery_tools_enabled,
            self.skill_proposal_creation_enabled,
            self.session_skill_prompt_inheritance_enabled,
        );
        if self.explicit_production_reduction_orchestrator_for_test {
            crate::session::reduction::assert_production_orchestrator_constructible_for_test();
        }
        let (database_url, workspace_root) = self.fixture_locations();
        let mut builder = RuntimeBuilder::sqlite_defaults()
            .with_database_url(database_url.clone())
            .with_workspace_root(workspace_root.clone());
        if let (Some(discovery), Some(proposals), Some(inheritance)) = rollback_flags {
            builder = builder
                .with_skill_discovery_tools_enabled(discovery)
                .with_skill_proposal_creation_enabled(proposals)
                .with_session_skill_prompt_inheritance_enabled(inheritance);
        }
        if let Some(max_tool_units) = session_tool_budget {
            builder = builder.with_session_tool_budget(max_tool_units);
        }
        if let Some(policy) = memory_deposition_policy {
            builder = builder.with_memory_deposition_policy(policy);
        }
        if let Some(policy) = context_budget_policy {
            builder = builder.with_context_budget_policy(policy);
        }
        if let Some(policy) = context_reduction_policy {
            builder = builder.with_context_reduction_policy(policy);
        }
        if let Some(mode) = frontier_release_default {
            builder = builder.with_frontier_release_default(mode);
        }
        if let Some(enabled) = frontier_kill_switch {
            builder = builder.with_frontier_kill_switch(enabled);
        }
        if let Some(policy) = calibration_rollout_policy {
            builder = builder.with_calibration_rollout_policy(policy);
        }
        if let Some(config) = semantic_fold_runtime_config {
            builder = builder.with_semantic_fold_runtime_config(config);
        }
        if let Some(renderer) = semantic_renderer {
            builder = builder.with_semantic_renderer(renderer);
        }
        if let Some(store) = frontier_runtime_policy_store {
            builder = builder.with_frontier_runtime_policy_store(store);
        }
        if let Some(pool) = credential_pool {
            builder = builder.with_credential_pool(pool);
        }
        if let Some(registry) = channel_transport_registry {
            builder = builder.with_channel_transport_registry(registry);
        }
        if let Some(deps) = knowledge {
            builder = builder.with_knowledge_deps(deps);
        }
        let builder = builder.with_in_memory_approved_handoffs_for_test().await?;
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

    pub async fn build_remote_registry(self, index_url: impl Into<String>) -> Result<ZenAgentApp> {
        let (database_url, workspace_root) = self.fixture_locations();
        let store = zen_agent_adapters::SqliteRuntimeStateStore::connect(&database_url).await?;
        RuntimeBuilder::sqlite_defaults()
            .with_database_url(database_url)
            .with_workspace_root(workspace_root)
            .with_external_source_trust_policy_store(std::sync::Arc::new(store.clone()))
            .with_remote_registry_catalog(std::sync::Arc::new(
                zen_agent_adapters::FileRemoteRegistryCatalog,
            ))
            .with_remote_registry_evidence_store(std::sync::Arc::new(store.clone()))
            .with_remote_registry_review_store(std::sync::Arc::new(store))
            .build_with_chat_model_and_extension_catalog(
                zen_agent_adapters::StubChatModel,
                zen_agent_adapters::StaticExtensionCatalog::for_v0_7_2_m2_remote_registry_fixture(
                    index_url.into(),
                )?,
            )
            .await
    }

    pub async fn build_mcp_sources(
        self,
        mcp_sources: Vec<zen_agent_adapters::ToolRegistrySource>,
    ) -> Result<ZenAgentApp> {
        let (_, workspace_root) = self.fixture_locations();
        std::fs::create_dir_all(&workspace_root)?;
        let database_url = fixture_database_url("zen-agent-mcp-registry");
        let store = zen_agent_adapters::SqliteRuntimeStateStore::connect(&database_url).await?;
        Self::build_with_tooling(
            store.clone(),
            workspace_root,
            zen_agent_adapters::StaticToolRegistry::for_v0_6_2_m2_with_mcp_sources(mcp_sources),
            zen_agent_adapters::NativeAndLegacyToolExecutor::for_p4_m3(),
            zen_agent_adapters::StaticExtensionCatalog::for_p5_m1(),
            RuntimeOptions {
                external_source_trust_policy_store: Some(Arc::new(store)),
                ..RuntimeOptions::default()
            },
        )
        .await
    }

    pub async fn build_local_plugin_catalog(self) -> Result<ZenAgentApp> {
        self.build_with_plugin_executable_catalog(
            zen_agent_adapters::StaticExtensionCatalog::for_v0_6_6_m2_local_plugin_executable(),
            "zen-agent-plugin-registry",
        )
        .await
    }

    pub async fn build_conflicted_plugin_catalog(self) -> Result<ZenAgentApp> {
        self.build_with_plugin_executable_catalog(
            zen_agent_adapters::StaticExtensionCatalog::for_v0_6_6_m2_conflicted_local_plugin_executable(),
            "zen-agent-plugin-conflict-registry",
        )
        .await
    }

    pub async fn build_runtime_ready_plugin_catalog(self) -> Result<ZenAgentApp> {
        self.build_with_plugin_executable_catalog(
            zen_agent_adapters::StaticExtensionCatalog::for_v0_7_9_m1_runtime_ready_plugin_executable(),
            "zen-agent-plugin-runtime-ready-registry",
        )
        .await
    }

    pub async fn build_runtime_setup_needed_plugin_catalog(self) -> Result<ZenAgentApp> {
        self.build_with_plugin_executable_catalog(
            zen_agent_adapters::StaticExtensionCatalog::for_v0_7_9_m1_runtime_setup_needed_plugin_executable(),
            "zen-agent-plugin-runtime-setup-needed-registry",
        )
        .await
    }

    pub async fn build_skill_catalog(self) -> Result<ZenAgentApp> {
        self.build_skill_executable_catalog(false).await
    }

    pub async fn build_enabled_skill_catalog(self) -> Result<ZenAgentApp> {
        self.build_skill_executable_catalog(true).await
    }

    pub async fn build_runtime_setup_needed_skill_catalog(self) -> Result<ZenAgentApp> {
        let workspace_root = unique_temp_workspace_root("zen-agent-runtime-skill-executable");
        let workspace_skills_dir = workspace_root.join("skills");
        let profile_skills_dir = workspace_root.join(".zen-agent").join("skills");
        let package_dir = workspace_skills_dir.join("runtime-missing");
        std::fs::create_dir_all(package_dir.join("bin"))?;
        std::fs::write(
            package_dir.join("SKILL.md"),
            r#"---
name: skill.runtime-missing
description: Runtime missing local executable skill fixture.
version: 1.0.0
category: automation
---

Use this fixture only for runtime setup-needed smoke tests.
"#,
        )?;
        std::fs::write(package_dir.join("bin").join("echo.js"), "console.log('ok')")?;
        std::fs::write(
            package_dir.join("EXECUTABLES.json"),
            serde_json::json!({
                "tools": [{
                    "stable_id": "node-echo",
                    "display_name": "Node Echo",
                    "normalized_tool_name": "skill.runtime-missing.node_echo",
                    "runtime_kind": "node",
                    "script_entrypoint": "bin/echo.js",
                    "args": ["--json"],
                    "input_schema_version": "local_executable.input.v1",
                    "output_contract_version": "local_executable.output.v1",
                    "permission_level": "execute",
                    "toolset": "skill.local",
                    "required_sandbox_capabilities": ["local_process"],
                    "requires_approval_hint": true,
                    "max_result_bytes": 8192,
                    "timeout_ms": 3000,
                    "default_compaction_rule": "local_executable_summary",
                    "concurrency_safe": true,
                    "trust_policy_ref": "trust.skill.runtime-missing",
                    "redaction_marker": "[REDACTED:skill.runtime-missing]"
                }]
            })
            .to_string(),
        )?;

        let extension_catalog = zen_agent_adapters::FilesystemSkillCatalog::new(
            profile_skills_dir,
            workspace_skills_dir,
        )
        .with_runtime_resolver(
            Arc::new(StaticRuntimeResolverForTest {
                evidence: RuntimeResolutionEvidence {
                    runtime_kind: ManagedRuntimeKind::Node,
                    required_version: "22.x".to_owned(),
                    resolved_version: None,
                    source: RuntimeResolutionSource::Unresolved,
                    state: RuntimeResolutionState::SetupNeeded,
                    path_label: None,
                    cache_key: None,
                    checksum_state: None,
                    download_source_label: None,
                    reason_code: ManagedRuntimeReasonCode::SetupNeeded,
                    operator_hint: Some("Run explicit managed runtime bootstrap.".to_owned()),
                    side_effects: RuntimeSideEffectMode::None,
                },
            }),
            ManagedRuntimeConfig::default(),
        );
        let database_url = fixture_database_url("zen-agent-runtime-skill-executable");
        let store = zen_agent_adapters::SqliteRuntimeStateStore::connect(&database_url).await?;
        store
            .upsert_skill_package_state(zen_agent_domain::SkillPackageStateRecord {
                workspace_id: crate::build_bootstrap_workspace(),
                skill_name: "skill.runtime-missing".to_owned(),
                runtime_state: zen_agent_domain::SkillPackageRuntimeState::Enabled,
                disabled_reason: None,
                updated_at: time::OffsetDateTime::now_utc(),
            })
            .await?;
        let states = crate::extensions::workflow::state_records_by_skill_name(
            store
                .list_skill_package_states(&crate::build_bootstrap_workspace())
                .await?,
        );
        let executable_sources =
            crate::extensions::workflow::overlay_skill_package_state_on_executable_sources(
                extension_catalog.list_local_executable_sources().await?,
                &states,
            );
        let registry_sources = executable_sources
            .iter()
            .filter_map(zen_agent_adapters::local_plugin_executable_registry_source_from_snapshot)
            .chain(executable_sources.iter().filter_map(
                zen_agent_adapters::local_skill_executable_registry_source_from_snapshot,
            ))
            .collect::<Vec<_>>();
        let local_skill_executor =
            zen_agent_adapters::LocalSkillExecutableToolExecutor::new(executable_sources);

        Self::build_with_tooling(
            store.clone(),
            package_dir,
            zen_agent_adapters::StaticToolRegistry::for_v0_6_6_m3_with_executable_sources(
                registry_sources,
            ),
            zen_agent_adapters::NativeAndLegacyToolExecutor::for_p4_m3_with_local_skill_executor(
                local_skill_executor,
            ),
            extension_catalog,
            RuntimeOptions {
                external_source_trust_policy_store: Some(Arc::new(store.clone())),
                executable_source_lifecycle_store: Some(Arc::new(store)),
                ..RuntimeOptions::default()
            },
        )
        .await
    }

    pub async fn build_fake_mcp_runtime(self) -> Result<ZenAgentApp> {
        let (_, workspace_root) = self.fixture_locations();
        std::fs::create_dir_all(&workspace_root)?;
        let database_url = fixture_database_url("zen-agent-mcp-runtime");
        let store = zen_agent_adapters::SqliteRuntimeStateStore::connect(&database_url).await?;
        let tool = zen_agent_ports::McpToolDescriptor {
            name: "search_docs".to_owned(),
            description: "Search docs".to_owned(),
            input_schema_json: serde_json::json!({
                "type": "object",
                "required": ["query"],
                "properties": { "query": { "type": "string" } }
            })
            .to_string(),
            read_only: true,
        };
        let resource = zen_agent_ports::McpResourceDescriptor {
            uri: "file:///README.md".to_owned(),
            name: "Readme".to_owned(),
            content_type: Some("text/markdown".to_owned()),
        };
        let catalog =
            zen_agent_adapters::normalize_mcp_catalog(zen_agent_adapters::McpCatalogInput {
                server_id: "docs".to_owned(),
                display_name: "Docs".to_owned(),
                transport: "stdio".to_owned(),
                enabled: true,
                connection_state: "ready".to_owned(),
                trust_state: None,
                credential_refs: Vec::new(),
                tools: vec![tool.clone()],
                resources: vec![resource.clone()],
            })?;
        let mcp_client: Arc<dyn McpClientPort> = Arc::new(
            zen_agent_adapters::McpStdioClient::fake_for_test_with_runtime(
                "docs",
                vec![tool],
                vec![resource],
                vec![zen_agent_adapters::FakeMcpResourceContent {
                    uri: "file:///README.md".to_owned(),
                    content_json: serde_json::json!({
                        "contents": [{ "uri": "file:///README.md", "text": "hello from docs" }]
                    })
                    .to_string(),
                }],
                vec![zen_agent_adapters::FakeMcpToolOutput {
                    raw_tool_name: "search_docs".to_owned(),
                    output_json: serde_json::json!({
                        "matches": [{ "title": "Readme", "snippet": "hello from docs" }]
                    })
                    .to_string(),
                }],
            ),
        );
        mcp_client
            .initialize(zen_agent_ports::McpInitializeRequest {
                server_id: "docs".to_owned(),
            })
            .await?;
        Self::build_with_tooling(
            store,
            workspace_root,
            zen_agent_adapters::StaticToolRegistry::for_v0_6_2_m2_with_mcp_sources(vec![
                catalog.source,
            ]),
            zen_agent_adapters::NativeAndLegacyToolExecutor::for_p4_m3_with_mcp_client(
                mcp_client.clone(),
            ),
            zen_agent_adapters::StaticExtensionCatalog::for_p5_m1(),
            RuntimeOptions {
                mcp_client: Some(mcp_client),
                ..RuntimeOptions::default()
            },
        )
        .await
    }

    pub async fn build_fake_http_mcp_runtime(self) -> Result<ZenAgentApp> {
        let (_, workspace_root) = self.fixture_locations();
        std::fs::create_dir_all(&workspace_root)?;
        let database_url = fixture_database_url("zen-agent-mcp-http-runtime");
        let store = zen_agent_adapters::SqliteRuntimeStateStore::connect(&database_url).await?;
        let tool = zen_agent_ports::McpToolDescriptor {
            name: "search_docs".to_owned(),
            description: "Search docs".to_owned(),
            input_schema_json: serde_json::json!({
                "type": "object",
                "required": ["query"],
                "properties": { "query": { "type": "string" } }
            })
            .to_string(),
            read_only: true,
        };
        let catalog =
            zen_agent_adapters::normalize_mcp_catalog(zen_agent_adapters::McpCatalogInput {
                server_id: "docs_http".to_owned(),
                display_name: "Docs HTTP".to_owned(),
                transport: "http".to_owned(),
                enabled: true,
                connection_state: "ready".to_owned(),
                trust_state: Some("trusted".to_owned()),
                credential_refs: vec!["env:DOCS_TOKEN".to_owned()],
                tools: vec![tool.clone()],
                resources: Vec::new(),
            })?;
        let mcp_client: Arc<dyn McpClientPort> = Arc::new(
            zen_agent_adapters::McpStdioClient::fake_for_test_with_runtime(
                "docs_http",
                vec![tool],
                Vec::new(),
                Vec::new(),
                vec![zen_agent_adapters::FakeMcpToolOutput {
                    raw_tool_name: "search_docs".to_owned(),
                    output_json: serde_json::json!({
                        "matches": [{ "title": "HTTP docs", "snippet": "hello from http docs" }]
                    })
                    .to_string(),
                }],
            ),
        );
        mcp_client
            .initialize(zen_agent_ports::McpInitializeRequest {
                server_id: "docs_http".to_owned(),
            })
            .await?;
        Self::build_with_tooling(
            store,
            workspace_root,
            zen_agent_adapters::StaticToolRegistry::for_v0_6_2_m2_with_mcp_sources(vec![
                catalog.source,
            ]),
            zen_agent_adapters::NativeAndLegacyToolExecutor::for_p4_m3_with_mcp_client_and_transport_map(
                mcp_client.clone(),
                BTreeMap::from([("docs_http".to_owned(), "http".to_owned())]),
            ),
            zen_agent_adapters::StaticExtensionCatalog::for_p5_m1(),
            RuntimeOptions {
                mcp_client: Some(mcp_client),
                ..RuntimeOptions::default()
            },
        )
        .await
    }

    pub async fn build_mcp_operator(self) -> Result<ZenAgentApp> {
        let (database_url, workspace_root) = self.fixture_locations();
        let store = zen_agent_adapters::SqliteRuntimeStateStore::connect_v0200_fenced(
            std::path::Path::new(
                database_url
                    .strip_prefix("sqlite://")
                    .expect("fixture sqlite path"),
            ),
            zen_agent_domain::ApprovalTtlPolicy::new(600, 28_800, 86_400)?,
        )
        .await?;
        store
            .upsert_trust_policy(stdio_mcp_trust_policy_for_test(
                "00000000-0000-0000-0000-000000000730",
                "mcp.docs",
            )?)
            .await?;
        let mcp_client = fake_docs_mcp_client().await?;
        RuntimeBuilder::sqlite_defaults()
            .with_database_url(database_url)
            .with_sqlite_runtime_state_store(store.clone())
            .with_workspace_root(workspace_root)
            .with_mcp_client(mcp_client)
            .with_external_source_trust_policy_store(std::sync::Arc::new(store.clone()))
            .with_mcp_operator_store(std::sync::Arc::new(store))
            .with_mcp_operator_config_catalog(mcp_operator_fixture_catalog())
            .build()
            .await
    }

    pub async fn build_mcp_operator_with_config(
        self,
        mcp_client: Arc<dyn McpClientPort>,
        catalog: crate::McpOperatorConfigCatalogInput,
        trust_policies: Vec<ExternalSourceTrustPolicy>,
    ) -> Result<ZenAgentApp> {
        self.build_mcp_operator_with_config_and_store(mcp_client, catalog, trust_policies)
            .await
            .map(|(app, _)| app)
    }

    pub async fn build_mcp_operator_with_config_and_grants(
        self,
        mcp_client: Arc<dyn McpClientPort>,
        catalog: crate::McpOperatorConfigCatalogInput,
        trust_policies: Vec<ExternalSourceTrustPolicy>,
        grants: Vec<zen_agent_domain::McpToolGrant>,
    ) -> Result<ZenAgentApp> {
        let (app, store) = self
            .build_mcp_operator_with_config_and_store(mcp_client, catalog, trust_policies)
            .await?;
        for grant in grants {
            store.upsert_mcp_tool_grant(grant).await?;
        }
        Ok(app)
    }

    pub async fn build_mcp_operator_with_config_and_store(
        self,
        mcp_client: Arc<dyn McpClientPort>,
        catalog: crate::McpOperatorConfigCatalogInput,
        trust_policies: Vec<ExternalSourceTrustPolicy>,
    ) -> Result<(ZenAgentApp, zen_agent_adapters::SqliteRuntimeStateStore)> {
        let (database_url, workspace_root) = self.fixture_locations();
        let store = zen_agent_adapters::SqliteRuntimeStateStore::connect_v0200_fenced(
            std::path::Path::new(
                database_url
                    .strip_prefix("sqlite://")
                    .expect("fixture sqlite path"),
            ),
            zen_agent_domain::ApprovalTtlPolicy::new(600, 28_800, 86_400)?,
        )
        .await?;
        for policy in trust_policies {
            store.upsert_trust_policy(policy).await?;
        }
        let app = RuntimeBuilder::sqlite_defaults()
            .with_database_url(database_url)
            .with_sqlite_runtime_state_store(store.clone())
            .with_workspace_root(workspace_root)
            .with_mcp_client(mcp_client)
            .with_external_source_trust_policy_store(Arc::new(store.clone()))
            .with_mcp_operator_store(Arc::new(store.clone()))
            .with_mcp_operator_config_catalog(catalog)
            .build()
            .await?;
        Ok((app, store))
    }

    pub async fn build_http_mcp_operator(
        self,
        mcp_client: std::sync::Arc<dyn zen_agent_ports::McpClientPort>,
        trust_policy: Option<zen_agent_domain::ExternalSourceTrustPolicy>,
    ) -> Result<ZenAgentApp> {
        let (_, workspace_root) = self.fixture_locations();
        super::build_http_mcp_operator_service_for_test(workspace_root, mcp_client, trust_policy)
            .await
    }

    pub async fn build_sse_mcp_operator(
        self,
        mcp_client: std::sync::Arc<dyn zen_agent_ports::McpClientPort>,
        trust_policy: Option<zen_agent_domain::ExternalSourceTrustPolicy>,
    ) -> Result<ZenAgentApp> {
        let (_, workspace_root) = self.fixture_locations();
        super::build_sse_mcp_operator_service_for_test(workspace_root, mcp_client, trust_policy)
            .await
    }

    pub async fn build_runtime_mcp_operator(
        self,
        mcp_client: std::sync::Arc<dyn zen_agent_ports::McpClientPort>,
    ) -> Result<ZenAgentApp> {
        let (_, workspace_root) = self.fixture_locations();
        super::build_runtime_mcp_operator_service_for_test(workspace_root, mcp_client).await
    }

    pub async fn build_profile_recall_failing(self) -> Result<ZenAgentApp> {
        let (database_url, workspace_root) = self.fixture_locations();
        std::fs::create_dir_all(&workspace_root)?;
        let store = zen_agent_adapters::SqliteRuntimeStateStore::connect(&database_url).await?;
        let profile_store = super::FaultInjectingProfileFactStore::recall_failing(store.clone());
        let runtime_options = RuntimeOptions {
            session_skill_deps: Some(crate::RuntimeSessionSkillDeps {
                proposal_store: Arc::new(store.clone()),
                state_store: Arc::new(store.clone()),
                confirmation_store: Arc::new(store.clone()),
                operations_store: Arc::new(store.clone()),
            }),
            external_source_trust_policy_store: Some(Arc::new(store.clone())),
            executable_source_lifecycle_store: Some(Arc::new(store.clone())),
            mcp_operator_store: Some(Arc::new(store.clone())),
            ..RuntimeOptions::default()
        };
        let architecture = build_runtime_architecture(
            &store,
            &store,
            &store,
            &store,
            &store,
            &zen_agent_adapters::SqliteLegacyApprovalHistory::from_store(&store),
            &store,
            &store,
            &store,
            &store,
            &store,
            &zen_agent_adapters::StaticToolRegistry::for_v0_6_7_m3_with_patch_and_readonly_git(),
            &zen_agent_adapters::NativeAndLegacyToolExecutor::for_p4_m3(),
            &zen_agent_adapters::BuiltinPromptInjectionGuard,
            &zen_agent_adapters::BuiltinToolOutputCompactor,
            &zen_agent_adapters::StubChatModel,
            &zen_agent_adapters::StaticPersonalPolicyEvaluator::for_p4_m4(),
            &store,
            &zen_agent_adapters::StaticSandboxProfileCatalog::for_p4_m4(),
            &zen_agent_adapters::StaticExtensionCatalog::for_p5_m1(),
            &store,
            &profile_store,
            &store,
            &store,
            Arc::new(store.clone()),
            &store,
            &store,
            &store,
            workspace_root,
            zen_agent_domain::PersonalBudgetLimit::session_tool_units(16),
            crate::session::workflow::skill_attachment::SkillAttachmentPolicySource::default(),
            runtime_options,
            Some(Arc::new(store.clone()) as Arc<dyn MemoryVectorIndexPort>),
        );
        Ok(ZenAgentApp::from_architecture(architecture))
    }

    pub async fn build_memory_recall_failing(self) -> Result<MemoryAwareZenAgentApp> {
        let context_budget_policy = self.context_budget_policy.clone();
        let context_reduction_policy = self.context_reduction_policy.clone();
        let (database_url, workspace_root) = self.fixture_locations();
        std::fs::create_dir_all(&workspace_root)?;
        let store = zen_agent_adapters::SqliteRuntimeStateStore::connect(&database_url).await?;
        let memory_store = super::FaultInjectingMemoryStore::recall_failing(store.clone());
        let chat_model = RecordingChatModel::default();
        let runtime_options = RuntimeOptions {
            session_skill_deps: Some(crate::RuntimeSessionSkillDeps {
                proposal_store: Arc::new(store.clone()),
                state_store: Arc::new(store.clone()),
                confirmation_store: Arc::new(store.clone()),
                operations_store: Arc::new(store.clone()),
            }),
            external_source_trust_policy_store: Some(Arc::new(store.clone())),
            executable_source_lifecycle_store: Some(Arc::new(store.clone())),
            mcp_operator_store: Some(Arc::new(store.clone())),
            context_budget_policy: context_budget_policy.unwrap_or_default(),
            context_reduction_policy: context_reduction_policy.unwrap_or_default(),
            ..RuntimeOptions::default()
        };
        let architecture = build_runtime_architecture(
            &store,
            &store,
            &store,
            &store,
            &store,
            &zen_agent_adapters::SqliteLegacyApprovalHistory::from_store(&store),
            &store,
            &memory_store,
            &store,
            &store,
            &store,
            &zen_agent_adapters::StaticToolRegistry::for_v0_6_7_m3_with_patch_and_readonly_git(),
            &zen_agent_adapters::NativeAndLegacyToolExecutor::for_p4_m3(),
            &zen_agent_adapters::BuiltinPromptInjectionGuard,
            &zen_agent_adapters::BuiltinToolOutputCompactor,
            &chat_model,
            &zen_agent_adapters::StaticPersonalPolicyEvaluator::for_p4_m4(),
            &store,
            &zen_agent_adapters::StaticSandboxProfileCatalog::for_p4_m4(),
            &zen_agent_adapters::StaticExtensionCatalog::for_p5_m1(),
            &store,
            &store,
            &store,
            &store,
            Arc::new(store.clone()),
            &store,
            &store,
            &store,
            workspace_root,
            zen_agent_domain::PersonalBudgetLimit::session_tool_units(16),
            crate::session::workflow::skill_attachment::SkillAttachmentPolicySource::default(),
            runtime_options,
            None,
        );
        Ok(MemoryAwareZenAgentApp {
            app: ZenAgentApp::from_architecture(architecture),
            chat_model,
        })
    }

    pub async fn build_memory_deposition_slow(
        self,
        delay_ms: u64,
    ) -> Result<MemoryAwareZenAgentApp> {
        let memory_deposition_policy = self.memory_deposition_policy.clone();
        let (database_url, workspace_root) = self.fixture_locations();
        std::fs::create_dir_all(&workspace_root)?;
        let store = zen_agent_adapters::SqliteRuntimeStateStore::connect(&database_url).await?;
        let memory_store =
            super::FaultInjectingMemoryStore::deposition_slow(store.clone(), delay_ms);
        let chat_model = RecordingChatModel::default();
        let runtime_options = RuntimeOptions {
            session_skill_deps: Some(crate::RuntimeSessionSkillDeps {
                proposal_store: Arc::new(store.clone()),
                state_store: Arc::new(store.clone()),
                confirmation_store: Arc::new(store.clone()),
                operations_store: Arc::new(store.clone()),
            }),
            memory_deposition_policy: memory_deposition_policy.unwrap_or_default(),
            external_source_trust_policy_store: Some(Arc::new(store.clone())),
            executable_source_lifecycle_store: Some(Arc::new(store.clone())),
            mcp_operator_store: Some(Arc::new(store.clone())),
            ..RuntimeOptions::default()
        };
        let architecture = build_runtime_architecture(
            &store,
            &store,
            &store,
            &store,
            &store,
            &zen_agent_adapters::SqliteLegacyApprovalHistory::from_store(&store),
            &store,
            &memory_store,
            &store,
            &store,
            &store,
            &zen_agent_adapters::StaticToolRegistry::for_v0_6_7_m3_with_patch_and_readonly_git(),
            &zen_agent_adapters::NativeAndLegacyToolExecutor::for_p4_m3(),
            &zen_agent_adapters::BuiltinPromptInjectionGuard,
            &zen_agent_adapters::BuiltinToolOutputCompactor,
            &chat_model,
            &zen_agent_adapters::StaticPersonalPolicyEvaluator::for_p4_m4(),
            &store,
            &zen_agent_adapters::StaticSandboxProfileCatalog::for_p4_m4(),
            &zen_agent_adapters::StaticExtensionCatalog::for_p5_m1(),
            &store,
            &store,
            &store,
            &store,
            Arc::new(store.clone()),
            &store,
            &store,
            &store,
            workspace_root,
            zen_agent_domain::PersonalBudgetLimit::session_tool_units(16),
            crate::session::workflow::skill_attachment::SkillAttachmentPolicySource::default(),
            runtime_options,
            None,
        );
        Ok(MemoryAwareZenAgentApp {
            app: ZenAgentApp::from_architecture(architecture),
            chat_model,
        })
    }

    pub async fn build_memory_write_failing(self) -> Result<ZenAgentApp> {
        let (database_url, workspace_root) = self.fixture_locations();
        std::fs::create_dir_all(&workspace_root)?;
        let store = zen_agent_adapters::SqliteRuntimeStateStore::connect(&database_url).await?;
        let memory_store = super::FaultInjectingMemoryStore::write_failing(store.clone());
        let runtime_options = RuntimeOptions {
            session_skill_deps: Some(crate::RuntimeSessionSkillDeps {
                proposal_store: Arc::new(store.clone()),
                state_store: Arc::new(store.clone()),
                confirmation_store: Arc::new(store.clone()),
                operations_store: Arc::new(store.clone()),
            }),
            external_source_trust_policy_store: Some(Arc::new(store.clone())),
            executable_source_lifecycle_store: Some(Arc::new(store.clone())),
            mcp_operator_store: Some(Arc::new(store.clone())),
            ..RuntimeOptions::default()
        };
        let architecture = build_runtime_architecture(
            &store,
            &store,
            &store,
            &store,
            &store,
            &zen_agent_adapters::SqliteLegacyApprovalHistory::from_store(&store),
            &store,
            &memory_store,
            &store,
            &store,
            &store,
            &zen_agent_adapters::StaticToolRegistry::for_v0_6_7_m3_with_patch_and_readonly_git(),
            &zen_agent_adapters::NativeAndLegacyToolExecutor::for_p4_m3(),
            &zen_agent_adapters::BuiltinPromptInjectionGuard,
            &zen_agent_adapters::BuiltinToolOutputCompactor,
            &zen_agent_adapters::StubChatModel,
            &zen_agent_adapters::StaticPersonalPolicyEvaluator::for_p4_m4(),
            &store,
            &zen_agent_adapters::StaticSandboxProfileCatalog::for_p4_m4(),
            &zen_agent_adapters::StaticExtensionCatalog::for_p5_m1(),
            &store,
            &store,
            &store,
            &store,
            Arc::new(store.clone()),
            &store,
            &store,
            &store,
            workspace_root,
            zen_agent_domain::PersonalBudgetLimit::session_tool_units(16),
            crate::session::workflow::skill_attachment::SkillAttachmentPolicySource::default(),
            runtime_options,
            None,
        );
        Ok(ZenAgentApp::from_architecture(architecture))
    }

    pub async fn build_memory_quality_rollup_failing(self) -> Result<ZenAgentApp> {
        let (database_url, workspace_root) = self.fixture_locations();
        std::fs::create_dir_all(&workspace_root)?;
        let store = zen_agent_adapters::SqliteRuntimeStateStore::connect(&database_url).await?;
        let memory_store = super::FaultInjectingMemoryStore::quality_rollup_failing(store.clone());
        let runtime_options = RuntimeOptions {
            session_skill_deps: Some(crate::RuntimeSessionSkillDeps {
                proposal_store: Arc::new(store.clone()),
                state_store: Arc::new(store.clone()),
                confirmation_store: Arc::new(store.clone()),
                operations_store: Arc::new(store.clone()),
            }),
            external_source_trust_policy_store: Some(Arc::new(store.clone())),
            executable_source_lifecycle_store: Some(Arc::new(store.clone())),
            mcp_operator_store: Some(Arc::new(store.clone())),
            ..RuntimeOptions::default()
        };
        let architecture = build_runtime_architecture(
            &store,
            &store,
            &store,
            &store,
            &store,
            &zen_agent_adapters::SqliteLegacyApprovalHistory::from_store(&store),
            &store,
            &memory_store,
            &store,
            &store,
            &store,
            &zen_agent_adapters::StaticToolRegistry::for_v0_6_7_m3_with_patch_and_readonly_git(),
            &zen_agent_adapters::NativeAndLegacyToolExecutor::for_p4_m3(),
            &zen_agent_adapters::BuiltinPromptInjectionGuard,
            &zen_agent_adapters::BuiltinToolOutputCompactor,
            &zen_agent_adapters::StubChatModel,
            &zen_agent_adapters::StaticPersonalPolicyEvaluator::for_p4_m4(),
            &store,
            &zen_agent_adapters::StaticSandboxProfileCatalog::for_p4_m4(),
            &zen_agent_adapters::StaticExtensionCatalog::for_p5_m1(),
            &store,
            &store,
            &store,
            &store,
            Arc::new(store.clone()),
            &store,
            &store,
            &store,
            workspace_root,
            zen_agent_domain::PersonalBudgetLimit::session_tool_units(16),
            crate::session::workflow::skill_attachment::SkillAttachmentPolicySource::default(),
            runtime_options,
            None,
        );
        Ok(ZenAgentApp::from_architecture(architecture))
    }

    pub async fn build_autonomy_audit_write_failing(self) -> Result<ZenAgentApp> {
        let (database_url, workspace_root) = self.fixture_locations();
        std::fs::create_dir_all(&workspace_root)?;
        let store = zen_agent_adapters::SqliteRuntimeStateStore::connect(&database_url).await?;
        let autonomy_store = super::FaultInjectingAutonomyStore::audit_write_failing(store.clone());
        let runtime_options = RuntimeOptions {
            session_skill_deps: Some(crate::RuntimeSessionSkillDeps {
                proposal_store: Arc::new(store.clone()),
                state_store: Arc::new(store.clone()),
                confirmation_store: Arc::new(store.clone()),
                operations_store: Arc::new(store.clone()),
            }),
            external_source_trust_policy_store: Some(Arc::new(store.clone())),
            executable_source_lifecycle_store: Some(Arc::new(store.clone())),
            mcp_operator_store: Some(Arc::new(store.clone())),
            ..RuntimeOptions::default()
        };
        let architecture = build_runtime_architecture(
            &store,
            &store,
            &store,
            &store,
            &store,
            &zen_agent_adapters::SqliteLegacyApprovalHistory::from_store(&store),
            &store,
            &store,
            &store,
            &store,
            &store,
            &zen_agent_adapters::StaticToolRegistry::for_v0_6_7_m3_with_patch_and_readonly_git(),
            &zen_agent_adapters::NativeAndLegacyToolExecutor::for_p4_m3(),
            &zen_agent_adapters::BuiltinPromptInjectionGuard,
            &zen_agent_adapters::BuiltinToolOutputCompactor,
            &zen_agent_adapters::StubChatModel,
            &zen_agent_adapters::StaticPersonalPolicyEvaluator::for_p4_m4(),
            &store,
            &zen_agent_adapters::StaticSandboxProfileCatalog::for_p4_m4(),
            &zen_agent_adapters::StaticExtensionCatalog::for_p5_m1(),
            &store,
            &store,
            &store,
            &store,
            Arc::new(store.clone()),
            &store,
            &autonomy_store,
            &autonomy_store,
            workspace_root,
            zen_agent_domain::PersonalBudgetLimit::session_tool_units(16),
            crate::session::workflow::skill_attachment::SkillAttachmentPolicySource::default(),
            runtime_options,
            Some(Arc::new(store.clone()) as Arc<dyn MemoryVectorIndexPort>),
        );
        Ok(ZenAgentApp::from_architecture(architecture))
    }

    pub async fn build_app_with_chat_model<M>(self, chat_model: M) -> Result<ZenAgentApp>
    where
        M: ChatModelPort + Clone + 'static,
    {
        Ok(self.build_with_chat_model(chat_model).await?.app)
    }

    pub async fn build_app_with_tooling_for_test<R, X, M>(
        self,
        tool_registry: R,
        tool_executor: X,
        chat_model: M,
    ) -> Result<ZenAgentApp>
    where
        R: zen_agent_ports::ToolRegistryPort + Clone + 'static,
        X: zen_agent_ports::ToolExecutorPort + Clone + 'static,
        M: ChatModelPort + Clone + 'static,
    {
        let result_admission = self.result_admission.clone();
        let (database_url, workspace_root) = self.fixture_locations();
        let store = zen_agent_adapters::SqliteRuntimeStateStore::connect(&database_url).await?;
        let architecture = build_sqlite_runtime_architecture_with_tooling(
            store,
            workspace_root,
            tool_registry,
            tool_executor,
            chat_model,
            zen_agent_adapters::StaticExtensionCatalog::for_p5_m1(),
            zen_agent_domain::PersonalBudgetLimit::session_tool_units(16),
            RuntimeOptions {
                result_admission,
                ..RuntimeOptions::default()
            },
        )
        .await?;
        Ok(ZenAgentApp::from_architecture(architecture))
    }

    pub async fn build_app_with_chat_model_and_extension_catalog<M, K>(
        self,
        chat_model: M,
        extension_catalog: K,
    ) -> Result<ZenAgentApp>
    where
        M: ChatModelPort + Clone + 'static,
        K: ExtensionCatalogPort + Clone + 'static,
    {
        Ok(self
            .build_context_with_chat_model_and_extension_catalog(chat_model, extension_catalog)
            .await?
            .app)
    }

    #[allow(dead_code)] // catalog-only fixture path; prefer build_with_chat_model_and_extension_catalog
    async fn build_with_catalog<K>(self, extension_catalog: K) -> Result<ZenAgentApp>
    where
        K: ExtensionCatalogPort + Clone + 'static,
    {
        let (database_url, workspace_root) = self.fixture_locations();
        RuntimeBuilder::sqlite_defaults()
            .with_database_url(database_url)
            .with_workspace_root(workspace_root)
            .build_with_chat_model_and_extension_catalog(
                zen_agent_adapters::StubChatModel,
                extension_catalog,
            )
            .await
    }

    async fn build_with_plugin_executable_catalog(
        self,
        mut extension_catalog: zen_agent_adapters::StaticExtensionCatalog,
        db_prefix: &str,
    ) -> Result<ZenAgentApp> {
        let workspace_root = unique_temp_workspace_root(db_prefix);
        std::fs::create_dir_all(&workspace_root)?;
        let runtime_path = prepare_plugin_runtime_fixture_files(&workspace_root)?;
        let mut executable_sources = extension_catalog.list_local_executable_sources().await?;
        for source in &mut executable_sources {
            for tool in &mut source.tools {
                if tool.entrypoint.runtime_kind.is_some()
                    && tool
                        .runtime_resolution
                        .as_ref()
                        .is_some_and(|evidence| evidence.state == RuntimeResolutionState::Ready)
                {
                    tool.entrypoint.resolved_runtime_executable_path =
                        Some(runtime_path.to_string_lossy().to_string());
                }
            }
        }
        extension_catalog =
            extension_catalog.with_local_executable_sources(executable_sources.clone());
        let database_url = fixture_database_url(db_prefix);
        let store = zen_agent_adapters::SqliteRuntimeStateStore::connect(&database_url).await?;
        let plugin_sources = executable_sources
            .iter()
            .filter_map(zen_agent_adapters::local_plugin_executable_registry_source_from_snapshot)
            .collect::<Vec<_>>();
        let local_plugin_executor =
            zen_agent_adapters::LocalPluginExecutableToolExecutor::new(executable_sources);

        Self::build_with_tooling(
            store.clone(),
            workspace_root,
            zen_agent_adapters::StaticToolRegistry::for_v0_6_6_m2_with_plugin_sources(
                plugin_sources,
            ),
            zen_agent_adapters::NativeAndLegacyToolExecutor::for_p4_m3_with_local_plugin_executor(
                local_plugin_executor,
            ),
            extension_catalog,
            RuntimeOptions {
                external_source_trust_policy_store: Some(Arc::new(store.clone())),
                executable_source_lifecycle_store: Some(Arc::new(store)),
                ..RuntimeOptions::default()
            },
        )
        .await
    }

    async fn build_skill_executable_catalog(self, explicitly_enabled: bool) -> Result<ZenAgentApp> {
        let workspace_root = std::env::temp_dir().join(format!(
            "zen-agent-skill-executable-{}",
            uuid::Uuid::new_v4()
        ));
        let workspace_skills_dir = workspace_root.join("skills");
        let profile_skills_dir = workspace_root.join(".zen-agent").join("skills");
        let package_dir = workspace_skills_dir.join("safe-execution");
        let scripts_dir = package_dir.join("scripts");
        std::fs::create_dir_all(&scripts_dir)?;
        std::fs::write(
            package_dir.join("SKILL.md"),
            r#"---
name: skill.safe-execution
description: Safe local executable skill fixture.
version: 1.0.0
category: automation
---

Use this fixture only for bounded local executable smoke tests.
"#,
        )?;
        let command_name = if cfg!(windows) { "echo.cmd" } else { "echo.sh" };
        let command_body = if cfg!(windows) {
            "@echo off\r\necho skill executable ok\r\n"
        } else {
            "#!/bin/sh\necho skill executable ok\n"
        };
        let command_path = scripts_dir.join(command_name);
        std::fs::write(&command_path, command_body)?;
        std::fs::write(
            package_dir.join("EXECUTABLES.json"),
            serde_json::json!({
                "tools": [{
                    "stable_id": "echo",
                    "display_name": "Safe Skill Echo",
                    "normalized_tool_name": "skill.safe-execution.echo",
                    "command": format!("scripts/{command_name}"),
                    "args": [],
                    "working_dir_ref": "package_root",
                    "input_schema_version": "local_executable.input.v1",
                    "output_contract_version": "local_executable.output.v1",
                    "permission_level": "execute",
                    "toolset": "skill.local",
                    "required_sandbox_capabilities": ["local_process"],
                    "requires_approval_hint": true,
                    "max_result_bytes": 8192,
                    "timeout_ms": 3000,
                    "default_compaction_rule": "local_executable_summary",
                    "concurrency_safe": true,
                    "required_env_names": ["SKILL_ECHO_TOKEN"],
                    "required_config_keys": ["skill.echo.mode"],
                    "trust_policy_ref": "trust.skill.safe-execution",
                    "redaction_marker": "[REDACTED:skill.safe-execution]"
                }]
            })
            .to_string(),
        )?;

        let extension_catalog = zen_agent_adapters::FilesystemSkillCatalog::new(
            profile_skills_dir,
            workspace_skills_dir,
        );
        let database_url = fixture_database_url("zen-agent-skill-executable");
        let store = zen_agent_adapters::SqliteRuntimeStateStore::connect(&database_url).await?;
        if explicitly_enabled {
            store
                .upsert_skill_package_state(zen_agent_domain::SkillPackageStateRecord {
                    workspace_id: crate::build_bootstrap_workspace(),
                    skill_name: "skill.safe-execution".to_owned(),
                    runtime_state: zen_agent_domain::SkillPackageRuntimeState::Enabled,
                    disabled_reason: None,
                    updated_at: time::OffsetDateTime::now_utc(),
                })
                .await?;
        }
        let states = crate::extensions::workflow::state_records_by_skill_name(
            store
                .list_skill_package_states(&crate::build_bootstrap_workspace())
                .await?,
        );
        let executable_sources =
            crate::extensions::workflow::overlay_skill_package_state_on_executable_sources(
                extension_catalog.list_local_executable_sources().await?,
                &states,
            );
        let registry_sources = executable_sources
            .iter()
            .filter_map(zen_agent_adapters::local_plugin_executable_registry_source_from_snapshot)
            .chain(executable_sources.iter().filter_map(
                zen_agent_adapters::local_skill_executable_registry_source_from_snapshot,
            ))
            .collect::<Vec<_>>();
        let local_skill_executor =
            zen_agent_adapters::LocalSkillExecutableToolExecutor::new(executable_sources);

        Self::build_with_tooling(
            store.clone(),
            package_dir,
            zen_agent_adapters::StaticToolRegistry::for_v0_6_6_m3_with_executable_sources(
                registry_sources,
            ),
            zen_agent_adapters::NativeAndLegacyToolExecutor::for_p4_m3_with_local_skill_executor(
                local_skill_executor,
            ),
            extension_catalog,
            RuntimeOptions {
                external_source_trust_policy_store: Some(Arc::new(store.clone())),
                executable_source_lifecycle_store: Some(Arc::new(store)),
                ..RuntimeOptions::default()
            },
        )
        .await
    }

    async fn build_with_tooling<R, X, K>(
        store: zen_agent_adapters::SqliteRuntimeStateStore,
        workspace_root: PathBuf,
        tool_registry: R,
        tool_executor: X,
        extension_catalog: K,
        runtime_options: RuntimeOptions,
    ) -> Result<ZenAgentApp>
    where
        R: zen_agent_ports::ToolRegistryPort + Clone + 'static,
        X: zen_agent_ports::ToolExecutorPort + Clone + 'static,
        K: ExtensionCatalogPort + Clone + 'static,
    {
        let architecture = build_sqlite_runtime_architecture_with_tooling(
            store,
            workspace_root,
            tool_registry,
            tool_executor,
            zen_agent_adapters::StubChatModel,
            extension_catalog,
            zen_agent_domain::PersonalBudgetLimit::session_tool_units(16),
            runtime_options,
        )
        .await?;
        Ok(ZenAgentApp::from_architecture(architecture))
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

fn fixture_database_url(prefix: &str) -> String {
    let path = std::env::temp_dir().join(format!("{prefix}-{}.sqlite3", uuid::Uuid::new_v4()));
    format!("sqlite://{}", path.to_string_lossy().replace('\\', "/"))
}

fn unique_temp_workspace_root(prefix: &str) -> PathBuf {
    std::env::temp_dir().join(format!("{prefix}-{}", uuid::Uuid::new_v4()))
}

fn prepare_plugin_runtime_fixture_files(workspace_root: &std::path::Path) -> Result<PathBuf> {
    let script_path = workspace_root.join("bin").join("echo.js");
    std::fs::create_dir_all(
        script_path
            .parent()
            .expect("plugin script parent directory"),
    )?;
    std::fs::write(&script_path, "console.log('plugin script fixture');")?;
    let runtime_path = workspace_root.join(if cfg!(windows) {
        "plugin-runtime.cmd"
    } else {
        "plugin-runtime.sh"
    });
    write_runtime_command_for_test(&runtime_path, "echo plugin runtime app ok")?;
    Ok(runtime_path)
}

#[cfg(windows)]
fn write_runtime_command_for_test(path: &std::path::Path, body: &str) -> Result<()> {
    std::fs::write(path, format!("@echo off\r\n{body}\r\n"))?;
    Ok(())
}

#[cfg(not(windows))]
fn write_runtime_command_for_test(path: &std::path::Path, body: &str) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::write(path, format!("#!/bin/sh\n{body}\n"))?;
    let mut permissions = std::fs::metadata(path)?.permissions();
    permissions.set_mode(0o755);
    std::fs::set_permissions(path, permissions)?;
    Ok(())
}

#[derive(Debug, Clone)]
struct StaticRuntimeResolverForTest {
    evidence: RuntimeResolutionEvidence,
}

#[async_trait]
impl RuntimeResolverPort for StaticRuntimeResolverForTest {
    async fn resolve_runtime(
        &self,
        request: RuntimeResolveRequest,
    ) -> Result<RuntimeResolutionEvidence> {
        debug_assert_eq!(request.kind, ManagedRuntimeKind::Node);
        Ok(self.evidence.clone())
    }
}

async fn fake_docs_mcp_client() -> Result<Arc<dyn McpClientPort>> {
    let tool = zen_agent_ports::McpToolDescriptor {
        name: "search_docs".to_owned(),
        description: "Search docs".to_owned(),
        input_schema_json: serde_json::json!({
            "type": "object",
            "required": ["query"],
            "properties": { "query": { "type": "string" } }
        })
        .to_string(),
        read_only: true,
    };
    let resource = zen_agent_ports::McpResourceDescriptor {
        uri: "file:///README.md".to_owned(),
        name: "Readme".to_owned(),
        content_type: Some("text/markdown".to_owned()),
    };
    let client: Arc<dyn McpClientPort> = Arc::new(
        zen_agent_adapters::McpStdioClient::fake_for_test_with_runtime(
            "docs",
            vec![tool],
            vec![resource],
            vec![],
            vec![zen_agent_adapters::FakeMcpToolOutput {
                raw_tool_name: "search_docs".to_owned(),
                output_json: serde_json::json!({
                    "matches": [{ "title": "Docs", "snippet": "MCP fake output" }]
                })
                .to_string(),
            }],
        ),
    );
    Ok(client)
}

fn mcp_operator_fixture_catalog() -> crate::McpOperatorConfigCatalogInput {
    crate::McpOperatorConfigCatalogInput {
        configs: vec![crate::McpOperatorConfigInput {
            server_id: "docs".to_owned(),
            display_name: "Docs".to_owned(),
            enabled: true,
            transport: "stdio".to_owned(),
            command: Some("fake-docs".to_owned()),
            runtime_kind: None,
            script_entrypoint: None,
            runtime_resolution: None,
            endpoint_url: None,
            args: vec!["--stdio".to_owned()],
            working_dir: None,
            env_keys: vec!["DOCS_TOKEN".to_owned()],
            credential_ref: None,
            header_ref_names: vec![],
            credential_env_keys: vec![],
            timeout_secs: 10,
            connect_timeout_secs: 10,
            request_timeout_secs: 10,
            tool_execution_timeout_secs: 30,
            max_response_bytes: 65536,
            allow_localhost: false,
            startup_policy: "manual".to_owned(),
            allowed_tool_name_prefixes: vec!["mcp.docs.".to_owned()],
            allowed_tool_names: vec!["search_docs".to_owned()],
            allowed_resource_uri_prefixes: vec!["mcp://docs/".to_owned()],
            read_only: true,
            operator_attest_read_only: false,
            trust_state: Some("trusted".to_owned()),
            oauth_registration: None,
        }],
        errors: vec![crate::McpOperatorConfigErrorInput {
            file_name: "broken.json".to_owned(),
            reason_code: "mcp.operator.config.invalid".to_owned(),
            message: "invalid MCP config fixture".to_owned(),
        }],
    }
}

pub fn combined_system_message_content(messages: &[ModelMessage]) -> String {
    use zen_agent_domain::ModelMessageRole;
    messages
        .iter()
        .filter(|message| message.role == ModelMessageRole::System)
        .map(|message| message.content.as_str())
        .collect::<Vec<_>>()
        .join("\n\n")
}

pub async fn submit_prompt_and_wait_for_terminal(
    service: &ZenAgentApp,
    session_id: impl Into<String>,
    prompt_text: impl Into<String>,
) -> Result<crate::session::api::SubmitPromptResult> {
    use std::time::Duration;
    use tokio::time::{sleep, timeout};
    use zen_agent_domain::AssistantTurnCompletedPayload;

    let session_id = session_id.into();
    let ack = service
        .session()
        .submit_prompt(session_id.clone(), prompt_text.into())
        .await?;
    timeout(Duration::from_secs(10), async {
        loop {
            let events = service
                .session()
                .list_runtime_events_after(session_id.clone(), 0)
                .await?;
            if events.iter().any(|event| {
                event.event_kind == "AssistantTurnCompleted"
                    && serde_json::from_str::<AssistantTurnCompletedPayload>(&event.payload_json)
                        .map(|payload| payload.turn_id == ack.turn_id)
                        .unwrap_or(false)
            }) {
                break;
            }
            sleep(Duration::from_millis(20)).await;
        }
        Ok::<(), anyhow::Error>(())
    })
    .await
    .map_err(|_| anyhow::anyhow!("timeout waiting for AssistantTurnCompleted"))??;
    Ok(ack)
}
