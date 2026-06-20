//! This module is the compatibility facade for the legacy `SessionRuntimeAppService` entrypoint.
//!
//! Do not add business logic here. New behavior must live behind
//! `RuntimeArchitecture` or the bounded application services, with this module
//! limited to constructor/builders/accessors and thin compatibility forwards.

#![allow(deprecated)]

#[path = "session_runtime_facade_support.rs"]
mod session_runtime_facade_support;
pub use self::session_runtime_facade_support::*;

#[path = "session_runtime_facade_accessors.rs"]
mod session_runtime_facade_accessors;
#[path = "session_runtime_facade_delegates.rs"]
mod session_runtime_facade_delegates;

#[derive(Debug, Clone)]
pub struct LlmCompactionRuntimeConfig {
    pub policy: LlmCompactionPolicy,
    pub breaker_policy: LlmCompactionBreakerPolicy,
}

impl Default for LlmCompactionRuntimeConfig {
    fn default() -> Self {
        Self {
            policy: LlmCompactionPolicy::default(),
            breaker_policy: LlmCompactionBreakerPolicy::default(),
        }
    }
}

#[deprecated(
    since = "0.8.2.6",
    note = "use ZenAgentApp and RuntimeBuilder for production runtime construction; use RuntimeTestBuilder for tests"
)]
#[derive(Debug, Clone)]
pub struct SessionRuntimeAppService<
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
    pub(crate) legacy_marker_a: PhantomData<(S, E, TE, TC, AR, BJ, N, P, R, X, Y)>,
    pub(crate) legacy_marker_b: PhantomData<(Q, K, H, I, J, L, G, U)>,
    pub(crate) task_store: T,
    pub(crate) chat_model: M,
    pub(crate) budget_ledger: Z,
    pub(crate) session_tool_budget_limit: PersonalBudgetLimit,
    pub(crate) skill_attachment_policy_source: SkillAttachmentPolicySource,
    pub(crate) credential_pool: OptionalCredentialPool,
    pub(crate) mcp_client: OptionalMcpClient,
    pub(crate) mcp_operator_store: OptionalMcpOperatorStore,
    pub(crate) mcp_operator_config_catalog: McpOperatorConfigCatalogInput,
    pub(crate) executable_source_lifecycle_store: OptionalExecutableSourceLifecycleStore,
    pub(crate) external_source_trust_policy_store: OptionalExternalSourceTrustPolicyStore,
    pub(crate) hook_registry: OptionalHookRegistry,
    pub(crate) hook_lifecycle_observer: OptionalHookLifecycleObserver,
    pub(crate) remote_registry_catalog: OptionalRemoteRegistryCatalog,
    pub(crate) remote_registry_evidence_store: OptionalRemoteRegistryEvidenceStore,
    pub(crate) remote_registry_review_store: OptionalRemoteRegistryReviewStore,
    pub(crate) provider_cost_estimator: OptionalProviderCostEstimator,
    pub(crate) llm_compaction: LlmCompactionRuntimeConfig,
    pub(crate) app: crate::app::runtime::ZenAgentApp,
}

impl<S, E, T, TE, TC, AR, BJ, N, P, R, X, M, Y, Z, Q, K, H, I, J, L, G, U>
    SessionRuntimeAppService<S, E, T, TE, TC, AR, BJ, N, P, R, X, M, Y, Z, Q, K, H, I, J, L, G, U>
{
    pub fn new(
        session_store: S,
        runtime_event_store: E,
        task_store: T,
        task_event_store: TE,
        tool_call_store: TC,
        approval_request_store: AR,
        background_job_store: BJ,
        memory_store: N,
        context_projection_store: P,
        tool_registry: R,
        tool_executor: X,
        prompt_guard: BuiltinPromptInjectionGuard,
        tool_output_compactor: BuiltinToolOutputCompactor,
        chat_model: M,
        policy_evaluator: Y,
        budget_ledger: Z,
        sandbox_profile_catalog: Q,
        extension_catalog: K,
        experience_record_store: H,
        profile_fact_store: I,
        skill_candidate_store: J,
        skill_registry_store: L,
        skill_package_state_store: Arc<dyn SkillPackageStateStorePort>,
        gateway_binding_store: G,
        stewardship_store: U,
        autonomy_store: U,
        workspace_root: PathBuf,
        session_tool_budget_limit: PersonalBudgetLimit,
    ) -> Self
    where
        S: SessionStorePort + Clone + 'static,
        E: RuntimeEventStorePort + Clone + 'static,
        T: TaskStorePort + Clone + 'static,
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
        let runtime_options = RuntimeOptions::default();
        let skill_attachment_policy_source = SkillAttachmentPolicySource::default();
        let runtime_architecture = crate::app::runtime_builder::build_runtime_architecture(
            &session_store,
            &runtime_event_store,
            &task_store,
            &task_event_store,
            &tool_call_store,
            &approval_request_store,
            &background_job_store,
            &memory_store,
            &context_projection_store,
            &tool_registry,
            &tool_executor,
            &prompt_guard,
            &tool_output_compactor,
            &chat_model,
            &policy_evaluator,
            &budget_ledger,
            &sandbox_profile_catalog,
            &extension_catalog,
            &experience_record_store,
            &profile_fact_store,
            &skill_candidate_store,
            &skill_registry_store,
            skill_package_state_store.clone(),
            &gateway_binding_store,
            &stewardship_store,
            &autonomy_store,
            workspace_root.clone(),
            session_tool_budget_limit.clone(),
            skill_attachment_policy_source.clone(),
            runtime_options,
        );
        Self {
            legacy_marker_a: PhantomData,
            legacy_marker_b: PhantomData,
            task_store,
            chat_model,
            budget_ledger,
            session_tool_budget_limit,
            skill_attachment_policy_source,
            credential_pool: OptionalCredentialPool::default(),
            mcp_client: OptionalMcpClient::default(),
            mcp_operator_store: OptionalMcpOperatorStore::default(),
            mcp_operator_config_catalog: McpOperatorConfigCatalogInput::default(),
            executable_source_lifecycle_store: OptionalExecutableSourceLifecycleStore::default(),
            external_source_trust_policy_store: OptionalExternalSourceTrustPolicyStore::default(),
            hook_registry: OptionalHookRegistry::default(),
            hook_lifecycle_observer: OptionalHookLifecycleObserver::default(),
            remote_registry_catalog: OptionalRemoteRegistryCatalog::default(),
            remote_registry_evidence_store: OptionalRemoteRegistryEvidenceStore::default(),
            remote_registry_review_store: OptionalRemoteRegistryReviewStore::default(),
            provider_cost_estimator: OptionalProviderCostEstimator::default(),
            llm_compaction: LlmCompactionRuntimeConfig::default(),
            app: crate::app::runtime::ZenAgentApp::from_architecture(runtime_architecture),
        }
    }

    pub fn runtime_options_for_test(&self) -> RuntimeOptionsSnapshot {
        self.arch().options().snapshot()
    }

    pub fn runtime_service_names_for_test(&self) -> Vec<&'static str> {
        self.arch().service_names()
    }

    pub fn runtime_architecture_snapshot_for_test(&self) -> RuntimeArchitectureSnapshot {
        self.arch().snapshot()
    }

    pub fn with_credential_pool(mut self, credential_pool: Arc<dyn CredentialPoolPort>) -> Self {
        self.credential_pool = OptionalCredentialPool(Some(credential_pool.clone()));
        self.arch_mut()
            .update_options(|options| options.credential_pool = Some(credential_pool));
        self
    }

    pub fn with_mcp_client(mut self, mcp_client: Arc<dyn McpClientPort>) -> Self {
        self.mcp_client = OptionalMcpClient(Some(mcp_client.clone()));
        self.arch_mut()
            .update_options(|options| options.mcp_client = Some(mcp_client));
        self
    }

    pub fn with_mcp_operator_store(mut self, store: Arc<dyn McpOperatorStorePort>) -> Self {
        self.mcp_operator_store = OptionalMcpOperatorStore(Some(store.clone()));
        self.arch_mut()
            .update_options(|options| options.mcp_operator_store = Some(store));
        self
    }

    pub fn with_mcp_operator_config_catalog(
        mut self,
        catalog: McpOperatorConfigCatalogInput,
    ) -> Self {
        self.mcp_operator_config_catalog = catalog.clone();
        self.arch_mut()
            .update_options(|options| options.mcp_operator_config_catalog = catalog);
        self
    }

    pub fn with_executable_source_lifecycle_store(
        mut self,
        store: Arc<dyn ExecutableSourceLifecycleStorePort>,
    ) -> Self {
        self.executable_source_lifecycle_store =
            OptionalExecutableSourceLifecycleStore(Some(store.clone()));
        self.arch_mut()
            .update_options(|options| options.executable_source_lifecycle_store = Some(store));
        self
    }

    pub fn with_external_source_trust_policy_store(
        mut self,
        trust_policy_store: Arc<dyn ExternalSourceTrustPolicyStorePort>,
    ) -> Self {
        self.external_source_trust_policy_store =
            OptionalExternalSourceTrustPolicyStore(Some(trust_policy_store.clone()));
        self.arch_mut().update_options(|options| {
            options.external_source_trust_policy_store = Some(trust_policy_store)
        });
        self
    }

    pub fn with_hook_registry(mut self, hook_registry: Arc<dyn HookRegistryPort>) -> Self {
        self.hook_registry = OptionalHookRegistry(Some(hook_registry.clone()));
        self.arch_mut()
            .update_options(|options| options.hook_registry = Some(hook_registry));
        self
    }

    pub fn with_hook_lifecycle_observer(
        mut self,
        observer: Arc<dyn HookLifecycleObserverPort>,
    ) -> Self {
        self.hook_lifecycle_observer = OptionalHookLifecycleObserver(Some(observer.clone()));
        self.arch_mut()
            .update_options(|options| options.hook_lifecycle_observer = Some(observer));
        self
    }

    pub fn with_remote_registry_catalog(
        mut self,
        catalog: Arc<dyn RemoteRegistryCatalogPort>,
    ) -> Self {
        self.remote_registry_catalog = OptionalRemoteRegistryCatalog(Some(catalog.clone()));
        self.arch_mut()
            .update_options(|options| options.remote_registry_catalog = Some(catalog));
        self
    }

    pub fn with_remote_registry_evidence_store(
        mut self,
        store: Arc<dyn RemoteRegistryEvidenceStorePort>,
    ) -> Self {
        self.remote_registry_evidence_store =
            OptionalRemoteRegistryEvidenceStore(Some(store.clone()));
        self.arch_mut()
            .update_options(|options| options.remote_registry_evidence_store = Some(store));
        self
    }

    pub fn with_remote_registry_review_store(
        mut self,
        store: Arc<dyn RemoteRegistryReviewStorePort>,
    ) -> Self {
        self.remote_registry_review_store = OptionalRemoteRegistryReviewStore(Some(store.clone()));
        self.arch_mut()
            .update_options(|options| options.remote_registry_review_store = Some(store));
        self
    }

    pub fn with_provider_cost_estimator(
        mut self,
        estimator: impl Fn(ProviderCostEstimateRequest) -> ProviderCostEstimate + Send + Sync + 'static,
    ) -> Self {
        let estimator = Arc::new(estimator);
        self.provider_cost_estimator = OptionalProviderCostEstimator(Some(estimator.clone()));
        self.arch_mut()
            .update_options(|options| options.provider_cost_estimator = Some(estimator));
        self
    }

    pub fn with_llm_compaction_policy_for_test(mut self, policy: LlmCompactionPolicy) -> Self {
        self.llm_compaction.policy = policy.clone();
        self.arch_mut()
            .update_options(|options| options.llm_compaction_policy = policy);
        self
    }

    pub(crate) fn task_store_ref(&self) -> &T {
        &self.task_store
    }

    pub(crate) fn runtime_architecture_ref(&self) -> &RuntimeArchitecture {
        self.arch()
    }

    pub(crate) fn arch(&self) -> &RuntimeArchitecture {
        self.app.architecture()
    }

    pub(crate) fn arch_mut(&mut self) -> &mut RuntimeArchitecture {
        self.app.architecture_mut()
    }

    #[allow(dead_code)]
    pub(crate) fn remote_registry_review_store_ref(
        &self,
    ) -> Option<&dyn RemoteRegistryReviewStorePort> {
        self.remote_registry_review_store.0.as_deref()
    }

    pub async fn submit_prompt_and_capture_messages(
        &self,
        session_id: String,
        prompt_text: String,
    ) -> Result<CapturedModelMessages>
    where
        S: SessionStorePort,
        E: RuntimeEventStorePort,
        T: TaskStorePort,
        TE: TaskEventStorePort,
        TC: ToolCallStorePort,
        AR: ApprovalRequestStorePort,
        BJ: BackgroundJobStorePort,
        N: MemoryStorePort + MemoryEvidenceStorePort,
        P: ContextProjectionStorePort,
        R: ToolRegistryPort,
        X: ToolExecutorPort,
        M: ChatModelPort + CapturedMessagesPort,
        Y: PolicyEvaluatorPort,
        Z: BudgetLedgerPort,
        Q: SandboxProfileCatalogPort,
        K: ExtensionCatalogPort,
        H: ExperienceRecordStorePort + LearningIntentStorePort,
        I: ProfileFactStorePort,
        J: SkillCandidateStorePort,
        L: SkillRegistryStorePort,
        G: GatewayBindingStorePort + ChannelStorePort,
        U: StewardshipStorePort + AutonomyStorePort,
    {
        self.arch()
            .submit_prompt_and_capture_messages(
                self.submit_prompt(session_id, prompt_text),
                &self.chat_model,
            )
            .await
    }

    pub fn captured_messages_for_test(&self) -> CapturedModelMessages
    where
        M: CapturedMessagesPort,
    {
        self.arch().captured_messages_for_test(&self.chat_model)
    }

    pub fn captured_requests_for_test(&self) -> CapturedModelRequests
    where
        M: CapturedMessagesPort,
    {
        self.arch().captured_requests_for_test(&self.chat_model)
    }
}

impl<S, E, T, TE, TC, AR, BJ, N, P, R, X, M, Y, Z, Q, K, H, I, J, L, G, U>
    crate::app::runtime_builder::RuntimeArchitectureSource
    for SessionRuntimeAppService<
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
    >
{
    fn runtime_architecture(&self) -> &RuntimeArchitecture {
        self.runtime_architecture_ref()
    }
}
