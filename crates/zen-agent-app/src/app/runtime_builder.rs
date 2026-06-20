use std::{marker::PhantomData, path::PathBuf, sync::Arc};

use zen_agent_adapters::{
    BuiltinPromptInjectionGuard, BuiltinToolOutputCompactor, NativeAndLegacyToolExecutor,
    SqliteRuntimeStateStore, StaticExtensionCatalog, StaticPersonalPolicyEvaluator,
    StaticSandboxProfileCatalog, StaticToolRegistry, StubChatModel,
};
use zen_agent_domain::PersonalBudgetLimit;
use zen_agent_ports::{
    ApprovalRequestStorePort, AutonomyStorePort, BackgroundJobStorePort, BudgetLedgerPort,
    ChannelStorePort, ChatModelPort, ContextProjectionStorePort, CredentialPoolPort,
    ExecutableSourceLifecycleStorePort, ExperienceRecordStorePort, ExtensionCatalogPort,
    ExternalSourceTrustPolicyStorePort, GatewayBindingStorePort, HookLifecycleObserverPort,
    HookRegistryPort, LearningIntentStorePort, McpClientPort, McpOperatorStorePort,
    MemoryEvidenceStorePort, MemoryStorePort, PolicyEvaluatorPort, ProfileFactStorePort,
    RemoteRegistryCatalogPort, RemoteRegistryEvidenceStorePort, RemoteRegistryReviewStorePort,
    RuntimeEventStorePort, SandboxProfileCatalogPort, SessionStorePort, SkillCandidateStorePort,
    SkillPackageStateStorePort, SkillRegistryStorePort, StewardshipStorePort, TaskEventStorePort,
    TaskDelegationPlanStorePort, TaskGraphStorePort, TaskStorePort, ToolCallStorePort,
    ToolExecutorPort, ToolRegistryPort,
};

use crate::{
    app::composition::{RuntimeArchitecture, RuntimeDependencyHandles, RuntimeOptions},
    app::runtime::ZenAgentApp,
    session::workflow::skill_attachment::SkillAttachmentPolicySource,
    McpOperatorConfigCatalogInput,
};

/// Production runtime construction config. M1 keeps store-level inputs on the builder path
/// via `build_runtime_architecture`; later milestones can fold `.with_*()` state here.
#[derive(Clone, Default)]
pub struct RuntimeDependencyConfig {
    database_url: Option<String>,
    workspace_root: Option<PathBuf>,
    session_tool_budget: Option<u32>,
    credential_pool: Option<Arc<dyn CredentialPoolPort>>,
    mcp_client: Option<Arc<dyn McpClientPort>>,
    mcp_operator_store: Option<Arc<dyn McpOperatorStorePort>>,
    mcp_operator_config_catalog: Option<McpOperatorConfigCatalogInput>,
    executable_source_lifecycle_store: Option<Arc<dyn ExecutableSourceLifecycleStorePort>>,
    external_source_trust_policy_store: Option<Arc<dyn ExternalSourceTrustPolicyStorePort>>,
    hook_registry: Option<Arc<dyn HookRegistryPort>>,
    hook_lifecycle_observer: Option<Arc<dyn HookLifecycleObserverPort>>,
    remote_registry_catalog: Option<Arc<dyn RemoteRegistryCatalogPort>>,
    remote_registry_evidence_store: Option<Arc<dyn RemoteRegistryEvidenceStorePort>>,
    remote_registry_review_store: Option<Arc<dyn RemoteRegistryReviewStorePort>>,
}

#[derive(Clone, Default)]
pub struct RuntimeBuilder {
    config: RuntimeDependencyConfig,
}

impl RuntimeBuilder {
    pub fn from_config(config: RuntimeDependencyConfig) -> Self {
        Self { config }
    }

    pub fn sqlite_defaults() -> Self {
        Self::default()
    }

    pub fn with_database_url(mut self, database_url: impl Into<String>) -> Self {
        self.config.database_url = Some(database_url.into());
        self
    }

    pub fn with_workspace_root(mut self, workspace_root: PathBuf) -> Self {
        self.config.workspace_root = Some(workspace_root);
        self
    }

    pub fn with_session_tool_budget(mut self, max_tool_units: u32) -> Self {
        self.config.session_tool_budget = Some(max_tool_units);
        self
    }

    pub fn with_credential_pool(mut self, credential_pool: Arc<dyn CredentialPoolPort>) -> Self {
        self.config.credential_pool = Some(credential_pool);
        self
    }

    pub fn with_mcp_client(mut self, mcp_client: Arc<dyn McpClientPort>) -> Self {
        self.config.mcp_client = Some(mcp_client);
        self
    }

    pub fn with_mcp_operator_store(mut self, store: Arc<dyn McpOperatorStorePort>) -> Self {
        self.config.mcp_operator_store = Some(store);
        self
    }

    pub fn with_mcp_operator_config_catalog(
        mut self,
        catalog: McpOperatorConfigCatalogInput,
    ) -> Self {
        self.config.mcp_operator_config_catalog = Some(catalog);
        self
    }

    pub fn with_executable_source_lifecycle_store(
        mut self,
        store: Arc<dyn ExecutableSourceLifecycleStorePort>,
    ) -> Self {
        self.config.executable_source_lifecycle_store = Some(store);
        self
    }

    pub fn with_external_source_trust_policy_store(
        mut self,
        store: Arc<dyn ExternalSourceTrustPolicyStorePort>,
    ) -> Self {
        self.config.external_source_trust_policy_store = Some(store);
        self
    }

    pub fn with_hook_registry(mut self, hook_registry: Arc<dyn HookRegistryPort>) -> Self {
        self.config.hook_registry = Some(hook_registry);
        self
    }

    pub fn with_hook_lifecycle_observer(
        mut self,
        observer: Arc<dyn HookLifecycleObserverPort>,
    ) -> Self {
        self.config.hook_lifecycle_observer = Some(observer);
        self
    }

    pub fn with_remote_registry_catalog(
        mut self,
        catalog: Arc<dyn RemoteRegistryCatalogPort>,
    ) -> Self {
        self.config.remote_registry_catalog = Some(catalog);
        self
    }

    pub fn with_remote_registry_evidence_store(
        mut self,
        store: Arc<dyn RemoteRegistryEvidenceStorePort>,
    ) -> Self {
        self.config.remote_registry_evidence_store = Some(store);
        self
    }

    pub fn with_remote_registry_review_store(
        mut self,
        store: Arc<dyn RemoteRegistryReviewStorePort>,
    ) -> Self {
        self.config.remote_registry_review_store = Some(store);
        self
    }

    pub async fn build(self) -> anyhow::Result<ZenAgentApp> {
        let config = self.config.clone();
        let app_service = match (
            config.database_url,
            config.workspace_root,
            config.session_tool_budget,
        ) {
            (Some(database_url), Some(workspace_root), None) => {
                crate::build_sqlite_runtime_compat_with_database_url_workspace_root_chat_model_and_extension_catalog(
                    &database_url,
                    workspace_root,
                    zen_agent_adapters::StubChatModel,
                    StaticExtensionCatalog::for_p5_m1(),
                )
                .await?
            }
            (Some(database_url), None, None) => {
                let workspace_root = unique_workspace_root();
                crate::build_sqlite_runtime_compat_with_database_url_workspace_root_chat_model_and_extension_catalog(
                    &database_url,
                    workspace_root,
                    zen_agent_adapters::StubChatModel,
                    StaticExtensionCatalog::for_p5_m1(),
                )
                .await?
            }
            (None, Some(workspace_root), None) => {
                let database_url = unique_database_url();
                crate::build_sqlite_runtime_compat_with_database_url_workspace_root_chat_model_and_extension_catalog(
                    &database_url,
                    workspace_root,
                    zen_agent_adapters::StubChatModel,
                    StaticExtensionCatalog::for_p5_m1(),
                )
                .await?
            }
            (None, None, Some(max_tool_units)) => {
                crate::build_sqlite_backed_app_service_with_session_tool_budget(max_tool_units)
                    .await?
            }
            (None, None, None) => {
                let database_url = unique_database_url();
                crate::build_sqlite_runtime_compat_with_database_url_workspace_root_chat_model_and_extension_catalog(
                    &database_url,
                    unique_workspace_root(),
                    zen_agent_adapters::StubChatModel,
                    StaticExtensionCatalog::for_p5_m1(),
                )
                .await?
            }
            (database_url, workspace_root, Some(max_tool_units)) => {
                build_budgeted_sqlite_runtime(
                    database_url.unwrap_or_else(unique_database_url),
                    workspace_root.unwrap_or_else(unique_workspace_root),
                    max_tool_units,
                )
                .await?
            }
        };
        Ok(ZenAgentApp::from_session_runtime(
            self.apply_runtime_options(app_service),
        ))
    }

    pub async fn build_with_chat_model<M>(self, chat_model: M) -> anyhow::Result<ZenAgentApp>
    where
        M: ChatModelPort + Clone + 'static,
    {
        let database_url = self.config.database_url.ok_or_else(|| {
            anyhow::anyhow!("RuntimeBuilder requires database_url for configured chat model")
        })?;
        let workspace_root = self.config.workspace_root.ok_or_else(|| {
            anyhow::anyhow!("RuntimeBuilder requires workspace_root for configured chat model")
        })?;
        let app_service = crate::build_sqlite_runtime_compat_with_database_url_workspace_root_chat_model_and_extension_catalog(
            &database_url,
            workspace_root,
            chat_model,
            StaticExtensionCatalog::for_p5_m1(),
        )
        .await?;
        Ok(ZenAgentApp::from_session_runtime(app_service))
    }

    pub async fn build_with_chat_model_and_extension_catalog<M, K>(
        self,
        chat_model: M,
        extension_catalog: K,
    ) -> anyhow::Result<ZenAgentApp>
    where
        M: ChatModelPort + Clone + 'static,
        K: ExtensionCatalogPort + Clone + 'static,
    {
        let database_url = self.config.database_url.clone().ok_or_else(|| {
            anyhow::anyhow!("RuntimeBuilder requires database_url for configured catalog")
        })?;
        let workspace_root = self.config.workspace_root.clone().ok_or_else(|| {
            anyhow::anyhow!("RuntimeBuilder requires workspace_root for configured catalog")
        })?;
        let app_service = crate::build_sqlite_runtime_compat_with_database_url_workspace_root_chat_model_and_extension_catalog(
            &database_url,
            workspace_root,
            chat_model,
            extension_catalog,
        )
        .await?;
        Ok(ZenAgentApp::from_session_runtime(
            self.apply_runtime_options(app_service),
        ))
    }

    fn apply_runtime_options<
        S,
        E,
        T,
        TE,
        TC,
        AR,
        BJ,
        N,
        P,
        R,
        X,
        M,
        Y,
        Z,
        Q,
        K,
        H,
        I,
        J,
        L,
        G,
        U,
    >(
        self,
        app_service: crate::SessionRuntimeAppService<
            S,
            E,
            T,
            TE,
            TC,
            AR,
            BJ,
            N,
            P,
            R,
            X,
            M,
            Y,
            Z,
            Q,
            K,
            H,
            I,
            J,
            L,
            G,
            U,
        >,
    ) -> crate::SessionRuntimeAppService<
        S,
        E,
        T,
        TE,
        TC,
        AR,
        BJ,
        N,
        P,
        R,
        X,
        M,
        Y,
        Z,
        Q,
        K,
        H,
        I,
        J,
        L,
        G,
        U,
    > {
        let mut app_service = app_service;
        if let Some(value) = self.config.credential_pool {
            app_service = app_service.with_credential_pool(value);
        }
        if let Some(value) = self.config.mcp_client {
            app_service = app_service.with_mcp_client(value);
        }
        if let Some(value) = self.config.mcp_operator_store {
            app_service = app_service.with_mcp_operator_store(value);
        }
        if let Some(value) = self.config.mcp_operator_config_catalog {
            app_service = app_service.with_mcp_operator_config_catalog(value);
        }
        if let Some(value) = self.config.executable_source_lifecycle_store {
            app_service = app_service.with_executable_source_lifecycle_store(value);
        }
        if let Some(value) = self.config.external_source_trust_policy_store {
            app_service = app_service.with_external_source_trust_policy_store(value);
        }
        if let Some(value) = self.config.hook_registry {
            app_service = app_service.with_hook_registry(value);
        }
        if let Some(value) = self.config.hook_lifecycle_observer {
            app_service = app_service.with_hook_lifecycle_observer(value);
        }
        if let Some(value) = self.config.remote_registry_catalog {
            app_service = app_service.with_remote_registry_catalog(value);
        }
        if let Some(value) = self.config.remote_registry_evidence_store {
            app_service = app_service.with_remote_registry_evidence_store(value);
        }
        if let Some(value) = self.config.remote_registry_review_store {
            app_service = app_service.with_remote_registry_review_store(value);
        }
        app_service
    }
}

async fn build_budgeted_sqlite_runtime(
    database_url: String,
    workspace_root: PathBuf,
    max_tool_units: u32,
) -> anyhow::Result<crate::SqliteSessionRuntimeAppService> {
    std::fs::create_dir_all(&workspace_root)?;
    let store = SqliteRuntimeStateStore::connect(&database_url).await?;
    Ok(crate::SessionRuntimeAppService::new(
        store.clone(), store.clone(), store.clone(), store.clone(), store.clone(),
        store.clone(), store.clone(), store.clone(), store.clone(),
        StaticToolRegistry::for_p4_m3(), NativeAndLegacyToolExecutor::for_p4_m3(),
        BuiltinPromptInjectionGuard::default(), BuiltinToolOutputCompactor::default(),
        StubChatModel, StaticPersonalPolicyEvaluator::for_p4_m4(), store.clone(),
        StaticSandboxProfileCatalog::for_p4_m4(), StaticExtensionCatalog::for_p5_m1(),
        store.clone(), store.clone(), store.clone(), store.clone(), Arc::new(store.clone()),
        store.clone(), store.clone(), store, workspace_root,
        PersonalBudgetLimit::session_tool_units(max_tool_units),
    ))
}

fn unique_database_url() -> String {
    let path = std::env::temp_dir().join(format!(
        "zen-agent-runtime-{}.sqlite3",
        uuid::Uuid::new_v4()
    ));
    format!("sqlite://{}", path.to_string_lossy().replace('\\', "/"))
}

fn unique_workspace_root() -> PathBuf {
    std::env::temp_dir().join(format!(
        "zen-agent-runtime-workspace-{}",
        uuid::Uuid::new_v4()
    ))
}

pub(crate) trait RuntimeArchitectureSource {
    fn runtime_architecture(&self) -> &RuntimeArchitecture;
}

pub(crate) fn build_runtime_architecture<
    S,
    E,
    T,
    TE,
    TC,
    AR,
    BJ,
    N,
    P,
    R,
    X,
    M,
    Y,
    Z,
    Q,
    K,
    H,
    I,
    J,
    L,
    G,
    U,
>(
    session_store: &S,
    runtime_event_store: &E,
    task_store: &T,
    task_event_store: &TE,
    tool_call_store: &TC,
    approval_request_store: &AR,
    background_job_store: &BJ,
    memory_store: &N,
    context_projection_store: &P,
    tool_registry: &R,
    tool_executor: &X,
    prompt_guard: &BuiltinPromptInjectionGuard,
    tool_output_compactor: &BuiltinToolOutputCompactor,
    chat_model: &M,
    policy_evaluator: &Y,
    budget_ledger: &Z,
    sandbox_profile_catalog: &Q,
    extension_catalog: &K,
    experience_record_store: &H,
    profile_fact_store: &I,
    skill_candidate_store: &J,
    skill_registry_store: &L,
    skill_package_state_store: Arc<dyn SkillPackageStateStorePort>,
    gateway_binding_store: &G,
    stewardship_store: &U,
    autonomy_store: &U,
    workspace_root: PathBuf,
    session_tool_budget_limit: PersonalBudgetLimit,
    skill_attachment_policy_source: SkillAttachmentPolicySource,
    runtime_options: RuntimeOptions,
) -> RuntimeArchitecture
where
    S: SessionStorePort + Clone + 'static,
    E: RuntimeEventStorePort + Clone + 'static,
    T: TaskStorePort + TaskGraphStorePort + TaskDelegationPlanStorePort + Clone + 'static,
    TE: TaskEventStorePort + Clone + 'static,
    TC: ToolCallStorePort + Clone + 'static,
    AR: ApprovalRequestStorePort + Clone + 'static,
    BJ: BackgroundJobStorePort + Clone + 'static,
    N: MemoryStorePort + MemoryEvidenceStorePort + Clone + 'static,
    P: ContextProjectionStorePort + Clone + 'static,
    R: ToolRegistryPort + Clone + 'static,
    X: ToolExecutorPort + Clone + 'static,
    M: ChatModelPort + Clone + 'static,
    Y: PolicyEvaluatorPort + Clone + 'static,
    Z: BudgetLedgerPort + Clone + 'static,
    Q: SandboxProfileCatalogPort + Clone + 'static,
    K: ExtensionCatalogPort + Clone + 'static,
    H: ExperienceRecordStorePort + LearningIntentStorePort + Clone + Send + Sync + 'static,
    I: ProfileFactStorePort + Clone + 'static,
    J: SkillCandidateStorePort + Clone + 'static,
    L: SkillRegistryStorePort + Clone + 'static,
    G: GatewayBindingStorePort + ChannelStorePort + Clone + 'static,
    U: StewardshipStorePort + AutonomyStorePort + Clone + 'static,
{
    let memory_handle = Arc::new(memory_store.clone());
    let learning_handle = Arc::new(experience_record_store.clone());
    let channel_handle = Arc::new(gateway_binding_store.clone());
    let stewardship_handle = Arc::new(stewardship_store.clone());

    RuntimeArchitecture::new(
        RuntimeDependencyHandles {
            sessions: Arc::new(session_store.clone()),
            runtime_events: Arc::new(runtime_event_store.clone()),
            tasks: Arc::new(task_store.clone()),
            task_graphs: Arc::new(task_store.clone()),
            task_events: Arc::new(task_event_store.clone()),
            tool_calls: Arc::new(tool_call_store.clone()),
            approvals: Arc::new(approval_request_store.clone()),
            background_jobs: Arc::new(background_job_store.clone()),
            memories: memory_handle.clone(),
            memory_evidence: memory_handle,
            context_projections: Arc::new(context_projection_store.clone()),
            tool_registry: Arc::new(tool_registry.clone()),
            tool_executor: Arc::new(tool_executor.clone()),
            prompt_guard: Arc::new(prompt_guard.clone()),
            tool_output_compactor: Arc::new(tool_output_compactor.clone()),
            chat_model: Arc::new(chat_model.clone()),
            policy: Arc::new(policy_evaluator.clone()),
            budget: Arc::new(budget_ledger.clone()),
            sandbox_profiles: Arc::new(sandbox_profile_catalog.clone()),
            extensions: Arc::new(extension_catalog.clone()),
            experiences: learning_handle.clone(),
            learning_intents: learning_handle,
            profiles: Arc::new(profile_fact_store.clone()),
            skill_candidates: Arc::new(skill_candidate_store.clone()),
            skill_registry: Arc::new(skill_registry_store.clone()),
            skill_package_state: skill_package_state_store,
            gateway_bindings: channel_handle.clone(),
            channels: channel_handle,
            stewardship: stewardship_handle,
            autonomy: Arc::new(autonomy_store.clone()),
        },
        runtime_options,
        skill_attachment_policy_source,
        workspace_root,
        session_tool_budget_limit,
    )
}

/// Marker for background/memory store type parameters retained on the compatibility facade.
pub(crate) type RuntimeBuilderStoreMarker = PhantomData<()>;
