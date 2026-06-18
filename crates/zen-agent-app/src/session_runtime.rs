//! This module is the compatibility facade for the legacy `SessionRuntimeAppService` entrypoint.
//!
//! Do not add business logic here. New behavior must live behind
//! `RuntimeArchitecture` or the bounded application services, with this module
//! limited to constructor/builders/accessors and thin compatibility forwards.

include!("session_runtime_support.rs");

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
    pub(crate) session_store: S,
    pub(crate) runtime_event_store: E,
    pub(crate) task_store: T,
    pub(crate) task_event_store: TE,
    pub(crate) tool_call_store: TC,
    pub(crate) approval_request_store: AR,
    pub(crate) background_job_store: PhantomData<BJ>,
    pub(crate) memory_store: N,
    pub(crate) context_projection_store: P,
    #[allow(dead_code)]
    pub(crate) tool_registry: R,
    #[allow(dead_code)]
    pub(crate) tool_executor: X,
    pub(crate) prompt_guard: BuiltinPromptInjectionGuard,
    pub(crate) tool_output_compactor: BuiltinToolOutputCompactor,
    pub(crate) chat_model: M,
    #[allow(dead_code)]
    pub(crate) policy_evaluator: Y,
    pub(crate) budget_ledger: Z,
    #[allow(dead_code)]
    pub(crate) sandbox_profile_catalog: Q,
    pub(crate) extension_catalog: K,
    pub(crate) experience_record_store: H,
    pub(crate) profile_fact_store: I,
    pub(crate) skill_candidate_store: J,
    pub(crate) skill_registry_store: L,
    pub(crate) skill_package_state_store: Arc<dyn SkillPackageStateStorePort>,
    pub(crate) gateway_binding_store: G,
    pub(crate) stewardship_store: U,
    pub(crate) autonomy_store: U,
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
    pub(crate) runtime_architecture: RuntimeArchitecture,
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
        let memory_handle = Arc::new(memory_store.clone());
        let learning_handle = Arc::new(experience_record_store.clone());
        let channel_handle = Arc::new(gateway_binding_store.clone());
        let stewardship_handle = Arc::new(stewardship_store.clone());
        let runtime_options = RuntimeOptions::default();
        let skill_attachment_policy_source = SkillAttachmentPolicySource::default();
        let runtime_architecture = RuntimeArchitecture::new(
            RuntimeDependencyHandles {
                sessions: Arc::new(session_store.clone()),
                runtime_events: Arc::new(runtime_event_store.clone()),
                tasks: Arc::new(task_store.clone()),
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
                skill_package_state: skill_package_state_store.clone(),
                gateway_bindings: channel_handle.clone(),
                channels: channel_handle,
                stewardship: stewardship_handle,
                autonomy: Arc::new(autonomy_store.clone()),
            },
            runtime_options,
            skill_attachment_policy_source.clone(),
            workspace_root.clone(),
            session_tool_budget_limit.clone(),
        );
        Self {
            session_store,
            runtime_event_store,
            task_store,
            task_event_store,
            tool_call_store,
            approval_request_store,
            background_job_store: PhantomData,
            memory_store,
            context_projection_store,
            tool_registry,
            tool_executor,
            prompt_guard,
            tool_output_compactor,
            chat_model,
            policy_evaluator,
            budget_ledger,
            sandbox_profile_catalog,
            extension_catalog,
            experience_record_store,
            profile_fact_store,
            skill_candidate_store,
            skill_registry_store,
            skill_package_state_store,
            gateway_binding_store,
            stewardship_store,
            autonomy_store,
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
            runtime_architecture,
        }
    }

    pub fn runtime_options_for_test(&self) -> RuntimeOptionsSnapshot {
        self.runtime_architecture.options().snapshot()
    }

    pub fn runtime_service_names_for_test(&self) -> Vec<&'static str> {
        self.runtime_architecture.service_names()
    }

    pub fn runtime_architecture_snapshot_for_test(&self) -> RuntimeArchitectureSnapshot {
        self.runtime_architecture.snapshot()
    }

    pub fn with_credential_pool(mut self, credential_pool: Arc<dyn CredentialPoolPort>) -> Self {
        self.credential_pool = OptionalCredentialPool(Some(credential_pool.clone()));
        self.runtime_architecture
            .update_options(|options| options.credential_pool = Some(credential_pool));
        self
    }

    pub fn with_mcp_client(mut self, mcp_client: Arc<dyn McpClientPort>) -> Self {
        self.mcp_client = OptionalMcpClient(Some(mcp_client.clone()));
        self.runtime_architecture
            .update_options(|options| options.mcp_client = Some(mcp_client));
        self
    }

    pub fn with_mcp_operator_store(mut self, store: Arc<dyn McpOperatorStorePort>) -> Self {
        self.mcp_operator_store = OptionalMcpOperatorStore(Some(store.clone()));
        self.runtime_architecture
            .update_options(|options| options.mcp_operator_store = Some(store));
        self
    }

    pub fn with_mcp_operator_config_catalog(
        mut self,
        catalog: McpOperatorConfigCatalogInput,
    ) -> Self {
        self.mcp_operator_config_catalog = catalog.clone();
        self.runtime_architecture
            .update_options(|options| options.mcp_operator_config_catalog = catalog);
        self
    }

    pub fn with_executable_source_lifecycle_store(
        mut self,
        store: Arc<dyn ExecutableSourceLifecycleStorePort>,
    ) -> Self {
        self.executable_source_lifecycle_store =
            OptionalExecutableSourceLifecycleStore(Some(store.clone()));
        self.runtime_architecture
            .update_options(|options| options.executable_source_lifecycle_store = Some(store));
        self
    }

    pub fn with_external_source_trust_policy_store(
        mut self,
        trust_policy_store: Arc<dyn ExternalSourceTrustPolicyStorePort>,
    ) -> Self {
        self.external_source_trust_policy_store =
            OptionalExternalSourceTrustPolicyStore(Some(trust_policy_store.clone()));
        self.runtime_architecture.update_options(|options| {
            options.external_source_trust_policy_store = Some(trust_policy_store)
        });
        self
    }

    pub fn with_hook_registry(mut self, hook_registry: Arc<dyn HookRegistryPort>) -> Self {
        self.hook_registry = OptionalHookRegistry(Some(hook_registry.clone()));
        self.runtime_architecture
            .update_options(|options| options.hook_registry = Some(hook_registry));
        self
    }

    pub fn with_hook_lifecycle_observer(
        mut self,
        observer: Arc<dyn HookLifecycleObserverPort>,
    ) -> Self {
        self.hook_lifecycle_observer = OptionalHookLifecycleObserver(Some(observer.clone()));
        self.runtime_architecture
            .update_options(|options| options.hook_lifecycle_observer = Some(observer));
        self
    }

    pub fn with_remote_registry_catalog(
        mut self,
        catalog: Arc<dyn RemoteRegistryCatalogPort>,
    ) -> Self {
        self.remote_registry_catalog = OptionalRemoteRegistryCatalog(Some(catalog.clone()));
        self.runtime_architecture
            .update_options(|options| options.remote_registry_catalog = Some(catalog));
        self
    }

    pub fn with_remote_registry_evidence_store(
        mut self,
        store: Arc<dyn RemoteRegistryEvidenceStorePort>,
    ) -> Self {
        self.remote_registry_evidence_store =
            OptionalRemoteRegistryEvidenceStore(Some(store.clone()));
        self.runtime_architecture
            .update_options(|options| options.remote_registry_evidence_store = Some(store));
        self
    }

    pub fn with_remote_registry_review_store(
        mut self,
        store: Arc<dyn RemoteRegistryReviewStorePort>,
    ) -> Self {
        self.remote_registry_review_store = OptionalRemoteRegistryReviewStore(Some(store.clone()));
        self.runtime_architecture
            .update_options(|options| options.remote_registry_review_store = Some(store));
        self
    }

    pub fn with_provider_cost_estimator(
        mut self,
        estimator: impl Fn(ProviderCostEstimateRequest) -> ProviderCostEstimate + Send + Sync + 'static,
    ) -> Self {
        let estimator = Arc::new(estimator);
        self.provider_cost_estimator = OptionalProviderCostEstimator(Some(estimator.clone()));
        self.runtime_architecture
            .update_options(|options| options.provider_cost_estimator = Some(estimator));
        self
    }

    pub fn with_llm_compaction_policy_for_test(mut self, policy: LlmCompactionPolicy) -> Self {
        self.llm_compaction.policy = policy.clone();
        self.runtime_architecture
            .update_options(|options| options.llm_compaction_policy = policy);
        self
    }

    pub(crate) fn disable_skill_package_for_test(&self, skill_name: impl Into<String>) {
        self.skill_attachment_policy_source
            .disable_for_test(skill_name);
    }

    #[allow(dead_code)]
    pub(crate) fn tool_registry_ref(&self) -> &R {
        &self.tool_registry
    }

    pub(crate) fn task_store_ref(&self) -> &T {
        &self.task_store
    }

    pub(crate) fn runtime_architecture_ref(&self) -> &RuntimeArchitecture {
        &self.runtime_architecture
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
        self.runtime_architecture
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
        self.runtime_architecture
            .captured_messages_for_test(&self.chat_model)
    }

    pub fn captured_requests_for_test(&self) -> CapturedModelRequests
    where
        M: CapturedMessagesPort,
    {
        self.runtime_architecture
            .captured_requests_for_test(&self.chat_model)
    }
}

include!("session_runtime_domain_impls.rs");

include!("session_runtime_adapter_impls.rs");

include!("session_runtime_helpers.rs");

include!("session_runtime_hot_path.rs");

#[cfg(test)]
mod tests {
    use super::*;
    use zen_agent_domain::MemoryFailureCategory;

    #[test]
    fn classifies_memory_validation_errors() {
        assert_eq!(
            classify_memory_error_category(
                "SESSION memory must carry both workspace_id and session_id"
            ),
            MemoryFailureCategory::Validation
        );
    }
}
