use std::{
    collections::{BTreeMap, BTreeSet},
    path::PathBuf,
    sync::Arc,
};

use async_trait::async_trait;

use zen_agent_adapters::{
    inspect_docker_service_root_policy, BuiltinPromptInjectionGuard, BuiltinToolOutputCompactor,
    DockerSandboxRuntime, EmptyKnowledgeBackendRegistry,
    EmptyProductionDockerActivationEnvironmentProvider, McpPkceLoopbackCallbackListenerFactory,
    NativeAndLegacyToolExecutor, ProcessDockerCliTransport, SqliteRuntimeStateStore,
    StaticExtensionCatalog, StaticPersonalPolicyEvaluator, StaticSandboxProfileCatalog,
    StaticToolRegistry, StubChatModel,
};
use zen_agent_core::{ApprovalProfileConfig, SandboxProfileConfig};
use zen_agent_domain::{
    AuditBreakerHealth, BackendGeneration, BackendHealth, CalibrationRolloutPolicy,
    ContextBudgetPolicy, ContextBudgetPolicyOverride, ContextReductionPolicy, FrontierRuntimeMode,
    KnowledgeBackendDescriptor, KnowledgeBackendId, KnowledgeBackendSourceScope, KnowledgeHit,
    KnowledgePromptRetrievalPolicy, KnowledgeReasonCode, KnowledgeStaticValidationError,
    LlmCompactionBreakerPolicy, LlmCompactionPolicy, MemoryDepositionPolicy, PersonalBudgetLimit,
    RecallRolloutPolicy, SemanticFoldRuntimeConfig, WorkspaceId, MAX_KNOWLEDGE_ALLOWED_BACKENDS,
};
use zen_agent_ports::{
    ApprovalAuthorityStorePort, AutonomyStorePort, BackgroundJobStorePort, BudgetLedgerPort,
    CalibrationStorePort, CanaryPromotionStorePort, ChannelDeliveryGovernanceStatePort,
    ChannelPairingStorePort, ChannelStorePort, ChannelTraceStorePort, ChannelTransportRegistryPort,
    ChatModelPort, ContextGuardStorePort, ContextProjectionStorePort, CredentialPoolPort,
    ExecutableSourceLifecycleStorePort, ExperienceRecordStorePort, ExtensionCatalogPort,
    ExternalSourceTrustPolicyStorePort, GatewayBindingStorePort, HookLifecycleObserverPort,
    HookRegistryPort, KnowledgeBackendCheckPort, KnowledgeBackendRegistryPort,
    KnowledgeCheckStorePort, LearningIntentStorePort, LegacyApprovalHistoryReader,
    McpAuthorizationStorePort, McpClientPort, McpConfigStorePort,
    McpOAuthAuthorizationWorkflowPort, McpOAuthDeviceAuthorizationStorePort,
    McpOAuthPkceAuthorizationStorePort, McpOAuthPkceCallbackListenerFactoryPort,
    McpOAuthTokenStorePort, McpOperatorStorePort, McpRegistryStorePort, McpToolGrantStorePort,
    MemoryDepositionStorePort, MemoryEvidenceStorePort, MemoryStorePort, MemoryVectorIndexPort,
    PolicyEvaluatorPort, ProfileFactStorePort, PromptGuardPort, ReductionMetricsStorePort,
    RemoteRegistryCatalogPort, RemoteRegistryEvidenceStorePort, RemoteRegistryReviewStorePort,
    RuntimeEventStorePort, SandboxProfileCatalogPort, SemanticRendererPort,
    SessionSkillConfirmationStorePort, SessionSkillOperationsStorePort, SessionSkillStateStorePort,
    SessionStorePort, SkillAttachmentProposalStorePort, SkillCandidateStorePort,
    SkillEffectivenessFeedbackStorePort, SkillPackageStateStorePort, SkillRegistryStorePort,
    StewardshipStorePort, TaskEventStorePort, TaskStorePort, ToolCallStorePort, ToolExecutorPort,
    ToolOutputCompactorPort, ToolRegistryPort, WorkspaceFrontierRuntimePolicyStorePort,
    WorkspaceReductionPolicyStorePort,
};

use crate::readiness::snapshot::SandboxReadinessProvider;
use crate::{
    app::composition::{
        derive_trust_policy_revision, RuntimeArchitecture, RuntimeOptions, RuntimeServicePorts,
        TaskGraphRuntimeStore,
    },
    app::constrained_process_descriptor::constrained_process_tool_spec_for_test,
    app::policy_tool_approval_handoff::PolicyToolApprovalHandoff,
    app::runtime::ZenAgentApp,
    app::sandbox_process_bootstrap::{
        install_recovered_bridge, is_windows_reparse, load_or_create_service_identity,
    },
    app::scoped_approval_handoff::ScopedApprovalHandoff,
    knowledge::{KnowledgeCoordinator, KnowledgeHitPolicy, KnowledgeHitPolicyDecision},
    session::session_skill_state::{SessionSkillRuntimePorts, SplitSessionSkillStore},
    session::workflow::skill_attachment::SkillAttachmentPolicySource,
    McpOperatorConfigCatalogInput, SandboxReadinessInput,
};

#[cfg(any(test, feature = "test-support"))]
use crate::app::constrained_process_descriptor::{
    ConstrainedProcessDescriptor, ConstrainedProcessDescriptorRegistration,
};

struct UnavailableCalibrationStore;

#[async_trait::async_trait]
impl CalibrationStorePort for UnavailableCalibrationStore {
    async fn get_calibration_state(
        &self,
        _key: &zen_agent_domain::CalibrationKey,
        _policy_revision: u16,
    ) -> anyhow::Result<Option<zen_agent_domain::CalibrationState>> {
        Ok(None)
    }

    async fn observe_valid_sample(
        &self,
        _request: zen_agent_ports::ObserveCalibrationSampleRequest,
    ) -> anyhow::Result<zen_agent_ports::ObserveCalibrationSampleOutcome> {
        anyhow::bail!("calibration store unavailable")
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct KnowledgePromptRetrievalOverrides {
    pub top_k: Option<usize>,
    pub timeout_ms: Option<i64>,
    pub score_threshold: Option<f64>,
    pub include_citations: Option<bool>,
}

#[derive(Clone)]
pub struct RuntimeKnowledgeDeps {
    pub(crate) registry: Arc<dyn KnowledgeBackendRegistryPort>,
    pub(crate) coordinator: Arc<KnowledgeCoordinator>,
    pub(crate) allowed_backend_ids: Arc<BTreeSet<KnowledgeBackendId>>,
    pub(crate) operator: Option<RuntimeKnowledgeOperatorDeps>,
    pub(crate) prompt_retrieval_overrides: Option<KnowledgePromptRetrievalOverrides>,
}

/// Thread-safe handle allowing personal-edition workbench configuration updates
/// to hot-reload the active knowledge registry, coordinator, allowlist, operator
/// catalog, and prompt retrieval overrides without restarting the service.
#[derive(Clone)]
pub struct ReloadableKnowledgeRuntime {
    inner: Arc<std::sync::RwLock<RuntimeKnowledgeDeps>>,
}

impl ReloadableKnowledgeRuntime {
    pub fn new(initial: RuntimeKnowledgeDeps) -> Self {
        Self {
            inner: Arc::new(std::sync::RwLock::new(initial)),
        }
    }

    pub fn snapshot(&self) -> RuntimeKnowledgeDeps {
        self.inner
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }

    pub fn replace(&self, next: RuntimeKnowledgeDeps) {
        *self
            .inner
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = next;
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WebSearchPolicyOverrides {
    pub max_results: usize,
    pub safe_search: String,
    pub allowed_domains: Vec<String>,
    pub blocked_domains: Vec<String>,
}

/// Thread-safe handle allowing personal-edition workbench configuration updates
/// to hot-reload web search/fetch runtime dependencies without restarting.
#[derive(Clone)]
pub struct ReloadableWebRetrievalRuntime {
    inner: Arc<std::sync::RwLock<Option<RuntimeWebRetrievalDeps>>>,
}

impl ReloadableWebRetrievalRuntime {
    pub fn new(initial: Option<RuntimeWebRetrievalDeps>) -> Self {
        Self {
            inner: Arc::new(std::sync::RwLock::new(initial)),
        }
    }

    pub fn snapshot(&self) -> Option<RuntimeWebRetrievalDeps> {
        self.inner
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }

    pub fn replace(&self, next: Option<RuntimeWebRetrievalDeps>) {
        *self
            .inner
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = next;
    }
}

#[derive(Clone)]
pub struct RuntimeWebRetrievalDeps {
    pub(crate) config: zen_agent_adapters::ValidatedWebConfig,
    pub(crate) port: Arc<dyn zen_agent_ports::WebRetrievalPort>,
    pub(crate) credentials: Arc<dyn CredentialPoolPort>,
    pub(crate) research_snapshot_stable: bool,
    pub(crate) result_cache: Option<Arc<zen_agent_adapters::SqliteWebResultCache>>,
    pub(crate) result_cache_unavailable: bool,
    pub(crate) search_policy_overrides: Option<WebSearchPolicyOverrides>,
    #[cfg(feature = "web-test-fixture")]
    pub(crate) brave_search_fixture: Option<Arc<zen_agent_adapters::BraveSearchFixture>>,
}
impl RuntimeWebRetrievalDeps {
    pub fn new(
        config: zen_agent_adapters::ValidatedWebConfig,
        port: Arc<dyn zen_agent_ports::WebRetrievalPort>,
        credentials: Arc<dyn CredentialPoolPort>,
    ) -> Self {
        Self {
            config,
            port,
            credentials,
            research_snapshot_stable: false,
            result_cache: None,
            result_cache_unavailable: false,
            search_policy_overrides: None,
            #[cfg(feature = "web-test-fixture")]
            brave_search_fixture: None,
        }
    }

    pub fn with_search_policy_overrides(mut self, overrides: WebSearchPolicyOverrides) -> Self {
        self.search_policy_overrides = Some(overrides);
        self
    }

    pub async fn with_web_result_cache_database(mut self, path: &std::path::Path) -> Self {
        let config = &self.config.profile().cache;
        if !config.enabled {
            return self;
        }
        match zen_agent_adapters::SqliteWebResultCache::open(
            path,
            config.max_bytes,
            time::OffsetDateTime::now_utc(),
        )
        .await
        {
            Ok(cache) => self.attach_web_result_cache(Arc::new(cache)),
            Err(_) => {
                self.result_cache_unavailable = true;
                tracing::warn!(
                    reason_code = "web.cache_unavailable",
                    "could not open web result cache"
                );
                self
            }
        }
    }

    pub fn web_result_cache(&self) -> Option<Arc<zen_agent_adapters::SqliteWebResultCache>> {
        self.result_cache.clone()
    }

    fn attach_web_result_cache(
        mut self,
        cache: Arc<zen_agent_adapters::SqliteWebResultCache>,
    ) -> Self {
        let cleanup_cache = Arc::downgrade(&cache);
        tokio::spawn(async move {
            let mut ticks = tokio::time::interval(std::time::Duration::from_secs(60));
            ticks.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            ticks.tick().await;
            loop {
                ticks.tick().await;
                let Some(cache) = cleanup_cache.upgrade() else {
                    break;
                };
                if cache
                    .cleanup(time::OffsetDateTime::now_utc())
                    .await
                    .is_err()
                {
                    tracing::warn!(
                        reason_code = "web.cache_unavailable",
                        "could not clean web result cache"
                    );
                }
            }
        });
        self.result_cache = Some(cache);
        self.result_cache_unavailable = false;
        self
    }

    #[cfg(feature = "web-test-fixture")]
    pub fn with_immutable_research_fixture(mut self) -> Self {
        self.research_snapshot_stable = true;
        self
    }

    #[cfg(feature = "web-test-fixture")]
    pub fn with_brave_search_fixture(
        mut self,
        fixture: Arc<zen_agent_adapters::BraveSearchFixture>,
    ) -> Self {
        self.brave_search_fixture = Some(fixture);
        self
    }
}

#[derive(Clone)]
pub struct RuntimeSessionSkillDeps {
    pub proposal_store: Arc<dyn SkillAttachmentProposalStorePort>,
    pub state_store: Arc<dyn SessionSkillStateStorePort>,
    pub confirmation_store: Arc<dyn SessionSkillConfirmationStorePort>,
    pub operations_store: Arc<dyn SessionSkillOperationsStorePort>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SandboxRuntimeBootstrapConfig {
    pub profile_dir: PathBuf,
    pub sandbox: SandboxProfileConfig,
    pub approval: ApprovalProfileConfig,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KnowledgeOperatorSourceInput {
    pub backend_id: Option<KnowledgeBackendId>,
    pub source_scope: KnowledgeBackendSourceScope,
    pub source_label: String,
    pub state: String,
    pub final_source: bool,
    pub shadowed_sources: Vec<String>,
    pub enabled: Option<bool>,
    pub required: Option<bool>,
    pub prompt_retrieval: Option<KnowledgePromptRetrievalPolicy>,
    pub reason_code: KnowledgeReasonCode,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct KnowledgeOperatorCatalogInput {
    pub sources: Vec<KnowledgeOperatorSourceInput>,
    pub validation_errors: Vec<KnowledgeStaticValidationError>,
}

#[derive(Clone)]
pub struct RuntimeKnowledgeOperatorDeps {
    pub checker: Arc<dyn KnowledgeBackendCheckPort>,
    pub check_store: Arc<dyn KnowledgeCheckStorePort>,
    pub catalog: Arc<KnowledgeOperatorCatalogInput>,
    pub workspace_id: WorkspaceId,
    pub authorization_root: PathBuf,
}

struct RejectUnconfiguredKnowledgeHits;

impl KnowledgeHitPolicy for RejectUnconfiguredKnowledgeHits {
    fn evaluate(
        &self,
        _descriptor: &KnowledgeBackendDescriptor,
        _hit: &KnowledgeHit,
    ) -> KnowledgeHitPolicyDecision {
        KnowledgeHitPolicyDecision::Block {
            reason_code: KnowledgeReasonCode::BackendTrustBlocked,
        }
    }
}

impl RuntimeKnowledgeDeps {
    pub fn new(
        registry: Arc<dyn KnowledgeBackendRegistryPort>,
        coordinator: Arc<KnowledgeCoordinator>,
        allowed_backend_ids: impl IntoIterator<Item = KnowledgeBackendId>,
    ) -> anyhow::Result<Self> {
        let ids = allowed_backend_ids.into_iter().collect::<Vec<_>>();
        if ids.len() > MAX_KNOWLEDGE_ALLOWED_BACKENDS {
            return Err(anyhow::anyhow!(
                "runtime knowledge allowlist exceeds {MAX_KNOWLEDGE_ALLOWED_BACKENDS} backends"
            ));
        }
        let allowed_backend_ids = ids.iter().cloned().collect::<BTreeSet<_>>();
        if allowed_backend_ids.len() != ids.len() {
            return Err(anyhow::anyhow!(
                "runtime knowledge allowlist contains duplicate backend ids"
            ));
        }
        Ok(Self {
            registry,
            coordinator,
            allowed_backend_ids: Arc::new(allowed_backend_ids),
            operator: None,
            prompt_retrieval_overrides: None,
        })
    }

    pub fn with_prompt_retrieval_overrides(
        mut self,
        overrides: KnowledgePromptRetrievalOverrides,
    ) -> Self {
        self.prompt_retrieval_overrides = Some(overrides);
        self
    }

    pub fn with_operator_deps(
        mut self,
        deps: RuntimeKnowledgeOperatorDeps,
    ) -> anyhow::Result<Self> {
        if !deps.authorization_root.is_absolute() {
            return Err(anyhow::anyhow!(
                "runtime knowledge operator authorization root must be absolute"
            ));
        }
        self.operator = Some(deps);
        Ok(self)
    }

    pub fn configured_backend_ids(&self) -> Vec<KnowledgeBackendId> {
        self.allowed_backend_ids.iter().cloned().collect()
    }

    pub fn operator_configured(&self) -> bool {
        self.operator.is_some()
    }

    pub fn operator_source_count(&self) -> usize {
        self.operator
            .as_ref()
            .map_or(0, |operator| operator.catalog.sources.len())
    }

    pub(crate) fn empty() -> Self {
        let registry: Arc<dyn KnowledgeBackendRegistryPort> =
            Arc::new(EmptyKnowledgeBackendRegistry);
        let coordinator = Arc::new(KnowledgeCoordinator::new(
            registry.clone(),
            Arc::new(RejectUnconfiguredKnowledgeHits),
        ));
        Self {
            registry,
            coordinator,
            allowed_backend_ids: Arc::new(BTreeSet::new()),
            operator: None,
            prompt_retrieval_overrides: None,
        }
    }
}

/// Production runtime construction config. M1 keeps store-level inputs on the builder path
/// via `build_runtime_architecture`; later milestones can fold `.with_*()` state here.
#[derive(Clone, Default)]
pub struct RuntimeDependencyConfig {
    subagents: zen_agent_core::SubagentProfileConfig,
    maintenance: Option<Option<crate::RuntimeMaintenanceDeps>>,
    team_enforced: bool,
    team_model_max_output_tokens: Option<u32>,
    team_risk_policy_path: Option<PathBuf>,
    session_workspace: Option<Arc<crate::workspace::WorkspaceService>>,
    team_feishu: Option<zen_agent_core::FeishuProfileConfig>,
    im_approval_card_transport: Option<Arc<dyn zen_agent_ports::ImApprovalCardPort>>,
    prompt_guard: Option<Arc<dyn zen_agent_ports::PromptGuardPort>>,
    result_admission: Option<crate::mobile_access::dispatch::ResultAdmissionConfig>,
    database_url: Option<String>,
    workspace_root: Option<PathBuf>,
    session_tool_budget: Option<u32>,
    credential_pool: Option<Arc<dyn CredentialPoolPort>>,
    mcp_client: Option<Arc<dyn McpClientPort>>,
    mcp_operator_store: Option<Arc<dyn McpOperatorStorePort>>,
    mcp_registry_store: Option<Arc<dyn McpRegistryStorePort>>,
    mcp_config_store: Option<Arc<dyn McpConfigStorePort>>,
    mcp_tool_grant_store: Option<Arc<dyn McpToolGrantStorePort>>,
    mcp_operator_config_catalog: Option<McpOperatorConfigCatalogInput>,
    mcp_operator_config_catalog_shared:
        Option<Arc<std::sync::RwLock<McpOperatorConfigCatalogInput>>>,
    mcp_tool_metadata: Option<zen_agent_adapters::ReloadableMcpToolMetadata>,
    mcp_authorization_store: Option<Arc<dyn McpAuthorizationStorePort>>,
    mcp_oauth_token_store: Option<Arc<dyn McpOAuthTokenStorePort>>,
    mcp_oauth_device_authorization_store: Option<Arc<dyn McpOAuthDeviceAuthorizationStorePort>>,
    mcp_oauth_pkce_authorization_store: Option<Arc<dyn McpOAuthPkceAuthorizationStorePort>>,
    mcp_oauth_pkce_callback_listener_factory:
        Option<Arc<dyn McpOAuthPkceCallbackListenerFactoryPort>>,
    mcp_oauth_authorization_workflow: Option<Arc<dyn McpOAuthAuthorizationWorkflowPort>>,
    executable_source_lifecycle_store: Option<Arc<dyn ExecutableSourceLifecycleStorePort>>,
    external_source_trust_policy_store: Option<Arc<dyn ExternalSourceTrustPolicyStorePort>>,
    hook_registry: Option<Arc<dyn HookRegistryPort>>,
    hook_lifecycle_observer: Option<Arc<dyn HookLifecycleObserverPort>>,
    remote_registry_catalog: Option<Arc<dyn RemoteRegistryCatalogPort>>,
    remote_registry_evidence_store: Option<Arc<dyn RemoteRegistryEvidenceStorePort>>,
    remote_registry_review_store: Option<Arc<dyn RemoteRegistryReviewStorePort>>,
    memory_deposition_policy: Option<MemoryDepositionPolicy>,
    semantic_memory: Option<crate::RuntimeSemanticMemoryDeps>,
    semantic_memory_setup_reason: Option<String>,
    llm_compaction_policy: Option<LlmCompactionPolicy>,
    llm_compaction_breaker_policy: Option<LlmCompactionBreakerPolicy>,
    context_budget_policy: Option<ContextBudgetPolicy>,
    context_budget_policy_override: Option<ContextBudgetPolicyOverride>,
    context_reduction_policy: Option<ContextReductionPolicy>,
    frontier_release_default: Option<FrontierRuntimeMode>,
    frontier_kill_switch: Option<bool>,
    semantic_fold_runtime_config: Option<SemanticFoldRuntimeConfig>,
    semantic_renderer: Option<Arc<dyn SemanticRendererPort>>,
    skill_semantic_retriever: Option<Arc<dyn zen_agent_ports::SkillSemanticRetrieverPort>>,
    recall_rollout_policy: Option<RecallRolloutPolicy>,
    calibration_rollout_policy: Option<CalibrationRolloutPolicy>,
    frontier_runtime_policy_store: Option<Arc<dyn WorkspaceFrontierRuntimePolicyStorePort>>,
    channel_streaming: Option<crate::channel::workflow::stream::ChannelStreamSupervisorConfig>,
    channel_transport_registry: Option<Arc<dyn ChannelTransportRegistryPort>>,
    max_model_tool_turns: Option<usize>,
    skill_discovery_tools_enabled: bool,
    skill_daily_use_ui_enabled: bool,
    skill_proposal_creation_enabled: Option<bool>,
    session_skill_prompt_inheritance_enabled: Option<bool>,
    session_skill_maintenance_policy: Option<crate::SessionSkillMaintenancePolicy>,
    knowledge: Option<Arc<ReloadableKnowledgeRuntime>>,
    web_retrieval: Option<Arc<ReloadableWebRetrievalRuntime>>,
    history_deps: Option<crate::RuntimeHistoryDeps>,
    knowledge_use_tracker: Option<Arc<crate::KnowledgeUseTracker>>,
    knowledge_feedback: Option<crate::RuntimeKnowledgeFeedbackDeps>,
    session_skills: Option<SessionSkillRuntimePorts>,
    sqlite_runtime_state_store: Option<SqliteRuntimeStateStore>,
    program_secret_resolver: Option<Arc<dyn zen_agent_ports::SecretResolutionPort>>,
    /// `v0.28.0` `trusted_session` grant resolver mounted on the runtime.
    program_session_trust: Option<Arc<dyn zen_agent_ports::ProgramSessionTrustPort>>,
    /// Explicit override of the runtime epoch bound into trust decisions.
    trust_runtime_epoch: Option<String>,
    /// Explicit override of the trust-policy revision bound into trust decisions.
    trust_policy_revision: Option<String>,
    sandbox_runtime_bootstrap: Option<SandboxRuntimeBootstrapConfig>,
    tool_hooks: Option<crate::app::tool_hooks::ToolHookChain>,
    plan_mode_default: bool,
}

#[cfg(any(test, feature = "test-support"))]
#[derive(Clone, Default)]
struct TestOverrides {
    constrained_process: Option<ConstrainedProcessDescriptorRegistration>,
    scoped_approval: Option<Arc<ScopedApprovalHandoff>>,
    policy_tool_approval: Option<Arc<PolicyToolApprovalHandoff>>,
    sandbox_process_bridge: Option<Arc<crate::app::sandbox_process_bridge::SandboxProcessBridge>>,
}

#[cfg(any(test, feature = "test-support"))]
impl TestOverrides {
    fn apply(&self, options: &mut RuntimeOptions) -> anyhow::Result<()> {
        if let Some(registration) = self.constrained_process.clone() {
            options.constrained_process_descriptor = Some(Arc::new(
                ConstrainedProcessDescriptor::register(registration)?,
            ));
        }
        if let Some(handoff) = &self.scoped_approval {
            options.scoped_approval_handoff = Some(handoff.clone());
        }
        if let Some(handoff) = &self.policy_tool_approval {
            options.policy_tool_approval_handoff = Some(handoff.clone());
        }
        if let Some(bridge) = &self.sandbox_process_bridge {
            options.sandbox_process_bridge = Some(bridge.clone());
        }
        Ok(())
    }
}

#[cfg(any(test, feature = "test-support"))]
struct HealthOnlySandboxRuntime(zen_agent_domain::BackendHealth);

#[cfg(any(test, feature = "test-support"))]
#[async_trait]
impl zen_agent_ports::SandboxRuntimePort for HealthOnlySandboxRuntime {
    async fn probe(
        &self,
        _request: zen_agent_domain::SandboxProbeRequest,
    ) -> Result<zen_agent_domain::SandboxAttestation, zen_agent_domain::SandboxRuntimeError> {
        Err(zen_agent_domain::SandboxRuntimeError::from_code(
            zen_agent_domain::SandboxErrorCode::BackendUnavailable,
        ))
    }

    async fn prepare(
        &self,
        _plan: zen_agent_domain::SandboxExecutionPlan,
        _request: zen_agent_domain::SandboxPrepareRequest,
    ) -> Result<zen_agent_domain::SandboxLease, zen_agent_domain::SandboxRuntimeError> {
        Err(zen_agent_domain::SandboxRuntimeError::from_code(
            zen_agent_domain::SandboxErrorCode::BackendUnavailable,
        ))
    }

    async fn activate_one_shot(
        &self,
        _lease: &mut zen_agent_domain::SandboxLease,
        _request: zen_agent_domain::SandboxExecRequest,
    ) -> Result<zen_agent_domain::SandboxExecResult, zen_agent_domain::SandboxRuntimeError> {
        Err(zen_agent_domain::SandboxRuntimeError::from_code(
            zen_agent_domain::SandboxErrorCode::BackendUnavailable,
        ))
    }

    async fn collect_successful_output_candidate(
        &self,
        _lease: &mut zen_agent_domain::SandboxLease,
    ) -> Result<
        Option<zen_agent_domain::BrokeredOutputCandidateEvidence>,
        zen_agent_domain::SandboxRuntimeError,
    > {
        Err(zen_agent_domain::SandboxRuntimeError::from_code(
            zen_agent_domain::SandboxErrorCode::BackendUnavailable,
        ))
    }

    async fn activate_process_session(
        &self,
        _lease: &mut zen_agent_domain::SandboxLease,
        _request: zen_agent_domain::SandboxExecRequest,
    ) -> Result<zen_agent_domain::ProcessSessionHandle, zen_agent_domain::SandboxRuntimeError> {
        Err(zen_agent_domain::SandboxRuntimeError::from_code(
            zen_agent_domain::SandboxErrorCode::BackendUnavailable,
        ))
    }

    async fn exchange(
        &self,
        _session: &zen_agent_domain::ProcessSessionHandle,
        _request: zen_agent_domain::BoundedStdioExchange,
    ) -> Result<zen_agent_domain::BoundedStdioReply, zen_agent_domain::SandboxRuntimeError> {
        Err(zen_agent_domain::SandboxRuntimeError::from_code(
            zen_agent_domain::SandboxErrorCode::BackendUnavailable,
        ))
    }

    async fn terminate(
        &self,
        _lease: &mut zen_agent_domain::SandboxLease,
    ) -> Result<zen_agent_domain::SandboxTermination, zen_agent_domain::SandboxRuntimeError> {
        Err(zen_agent_domain::SandboxRuntimeError::from_code(
            zen_agent_domain::SandboxErrorCode::BackendUnavailable,
        ))
    }

    async fn reconcile(
        &self,
        _request: zen_agent_domain::ReconcileRequest,
    ) -> Result<zen_agent_domain::ReconcileOutcome, zen_agent_domain::SandboxRuntimeError> {
        Err(zen_agent_domain::SandboxRuntimeError::from_code(
            zen_agent_domain::SandboxErrorCode::BackendUnavailable,
        ))
    }

    async fn reconcile_startup(
        &self,
        _request: zen_agent_domain::SandboxStartupReconcileRequest,
    ) -> Result<
        zen_agent_domain::SandboxStartupReconcileReport,
        zen_agent_domain::SandboxRuntimeError,
    > {
        Err(zen_agent_domain::SandboxRuntimeError::from_code(
            zen_agent_domain::SandboxErrorCode::BackendUnavailable,
        ))
    }

    async fn health(&self) -> zen_agent_domain::BackendHealth {
        self.0.clone()
    }
}

#[derive(Clone, Default)]
pub struct RuntimeBuilder {
    config: RuntimeDependencyConfig,
    #[cfg(any(test, feature = "test-support"))]
    test_overrides: TestOverrides,
}

impl RuntimeBuilder {
    /// Explicit None disables the backend; omitted dependencies use the production SQLite store.
    pub fn with_maintenance_deps(mut self, deps: Option<crate::RuntimeMaintenanceDeps>) -> Self {
        self.config.maintenance = Some(deps);
        self
    }

    pub fn from_config(config: RuntimeDependencyConfig) -> Self {
        Self {
            config,
            #[cfg(any(test, feature = "test-support"))]
            test_overrides: TestOverrides::default(),
        }
    }

    pub fn sqlite_defaults() -> Self {
        Self::default()
    }

    pub fn with_database_url(mut self, database_url: impl Into<String>) -> Self {
        self.config.database_url = Some(database_url.into());
        self
    }

    /// Reuse an already-opened SQLite store (shared connection pool).
    /// Service wiring should pass the same store used for provider/MCP tables so
    /// concurrent writers do not open independent pools on one database file.
    pub fn with_sqlite_runtime_state_store(mut self, store: SqliteRuntimeStateStore) -> Self {
        self.config.sqlite_runtime_state_store = Some(store);
        self
    }

    pub fn with_sandbox_runtime_bootstrap(mut self, config: SandboxRuntimeBootstrapConfig) -> Self {
        self.config.sandbox_runtime_bootstrap = Some(config);
        self
    }

    #[doc(hidden)]
    #[cfg(any(test, feature = "test-support"))]
    #[allow(dead_code)]
    pub fn with_constrained_process_descriptor_for_test(
        mut self,
        registration: ConstrainedProcessDescriptorRegistration,
    ) -> Self {
        self.test_overrides.constrained_process = Some(registration);
        self
    }

    /// Mounts the `v0.28.0` `trusted_session` grant resolver that backs the
    /// `trusted_session` G2 read gate (spec §4).
    ///
    /// This is the formal extension point for the `v0.28.0` user-state trust
    /// store: until that store ships, callers leave it unset and the runtime
    /// keeps [`zen_agent_ports::NoopProgramSessionTrustPort`] (fail closed, no
    /// grant is ever resolved).
    pub fn with_program_session_trust(
        mut self,
        port: Arc<dyn zen_agent_ports::ProgramSessionTrustPort>,
    ) -> Self {
        self.config.program_session_trust = Some(port);
        self
    }

    /// Pins the `(runtime_epoch, trust_policy_revision)` pair a
    /// `trusted_session` grant must match.
    ///
    /// Omitted values keep the production defaults: a fresh runtime epoch per
    /// service instance (so a restart invalidates every previous grant) and the
    /// registry-derived trust-policy revision.
    pub fn with_trust_mode_binding(
        mut self,
        runtime_epoch: impl Into<String>,
        trust_policy_revision: impl Into<String>,
    ) -> Self {
        self.config.trust_runtime_epoch = Some(runtime_epoch.into());
        self.config.trust_policy_revision = Some(trust_policy_revision.into());
        self
    }

    /// Test-only: install a bridge sharing the supplied approval authority.
    #[doc(hidden)]
    #[cfg(any(test, feature = "test-support"))]
    pub async fn with_sandbox_runtime_and_authority_for_test(
        mut self,
        runtime: Arc<dyn zen_agent_ports::SandboxRuntimePort>,
        authority: Arc<dyn ApprovalAuthorityStorePort>,
    ) -> anyhow::Result<Self> {
        let ttl = zen_agent_domain::ApprovalTtlPolicy::new(600, 28_800, 86_400)?;
        let admission = authority.load_effect_admission().await?;
        let startup = authority
            .verify_startup_audit_health(admission.epoch, time::OffsetDateTime::now_utc())
            .await?;
        anyhow::ensure!(
            matches!(
                startup,
                zen_agent_ports::BreakerMutationOutcome::AlreadyApplied(_)
            ),
            "test sandbox authority audit health is not closed"
        );
        self.test_overrides.scoped_approval = Some(Arc::new(
            crate::app::scoped_approval_handoff::ScopedApprovalHandoff::new(
                authority.clone(),
                ttl.clone(),
            ),
        ));
        self.test_overrides.policy_tool_approval = Some(Arc::new(PolicyToolApprovalHandoff::new(
            authority.clone(),
            ttl,
        )));
        let gate = Arc::new(crate::sandbox_execution::EffectAdmissionGate::new());
        gate.mark_startup_complete_after_empty_recovery();
        let bridge = Arc::new(
            crate::app::sandbox_process_bridge::SandboxProcessBridge::new(authority, runtime, gate),
        );
        self.test_overrides.sandbox_process_bridge = Some(bridge);
        Ok(self)
    }

    /// Test-only: install a bridge backed by the supplied sandbox runtime.
    #[doc(hidden)]
    #[cfg(any(test, feature = "test-support"))]
    pub async fn with_sandbox_runtime_for_test(
        self,
        runtime: Arc<dyn zen_agent_ports::SandboxRuntimePort>,
    ) -> anyhow::Result<Self> {
        let ttl = zen_agent_domain::ApprovalTtlPolicy::new(600, 28_800, 86_400)?;
        let authority = Arc::new(
            zen_agent_adapters::SqliteApprovalAuthorityStore::connect_in_memory_for_test(ttl)
                .await?,
        );
        self.with_sandbox_runtime_and_authority_for_test(runtime, authority)
            .await
    }

    /// Test-only: install a bridge whose runtime reports the supplied health.
    #[doc(hidden)]
    #[cfg(any(test, feature = "test-support"))]
    pub async fn with_sandbox_runtime_health_for_test(
        self,
        health: zen_agent_domain::BackendHealth,
    ) -> anyhow::Result<Self> {
        self.with_sandbox_runtime_for_test(Arc::new(HealthOnlySandboxRuntime(health)))
            .await
    }

    /// Test-only: install an in-memory scoped approval authority so policy
    /// approvals work without a fenced database directory.
    #[doc(hidden)]
    #[cfg(any(test, feature = "test-support"))]
    pub async fn with_in_memory_policy_approval_for_test(
        mut self,
    ) -> anyhow::Result<(Self, Arc<zen_agent_adapters::SqliteApprovalAuthorityStore>)> {
        let ttl = zen_agent_domain::ApprovalTtlPolicy::new(600, 28_800, 86_400)?;
        let authority = Arc::new(
            zen_agent_adapters::SqliteApprovalAuthorityStore::connect_in_memory_for_test(
                ttl.clone(),
            )
            .await?,
        );
        self.test_overrides.policy_tool_approval = Some(Arc::new(PolicyToolApprovalHandoff::new(
            authority.clone(),
            ttl,
        )));
        Ok((self, authority))
    }

    /// Test-only: install one in-memory scoped approval authority shared by the
    /// policy-tool and scoped handoffs so explicit prompts and policy tools both
    /// exercise the real single-track ledger.
    #[doc(hidden)]
    #[cfg(any(test, feature = "test-support"))]
    pub(crate) async fn with_in_memory_approved_handoffs_for_test(
        mut self,
    ) -> anyhow::Result<Self> {
        let ttl = zen_agent_domain::ApprovalTtlPolicy::new(600, 28_800, 86_400)?;
        let authority = Arc::new(
            zen_agent_adapters::SqliteApprovalAuthorityStore::connect_in_memory_for_test(
                ttl.clone(),
            )
            .await?,
        );
        self.test_overrides.policy_tool_approval = Some(Arc::new(PolicyToolApprovalHandoff::new(
            authority.clone(),
            ttl.clone(),
        )));
        self.test_overrides.scoped_approval = Some(Arc::new(
            crate::app::scoped_approval_handoff::ScopedApprovalHandoff::new(authority, ttl),
        ));
        Ok(self)
    }

    /// Require a verified actor for team global mutations, including non-Feishu deployments.
    pub fn with_team_enforced(mut self, enforced: bool) -> Self {
        self.config.team_enforced = enforced;
        self
    }

    /// Trusted operator cap, applied to every team model attempt.
    pub fn with_team_model_max_output_tokens(mut self, tokens: u32) -> Self {
        self.config.team_model_max_output_tokens = Some(tokens);
        self
    }

    pub fn with_subagents(mut self, config: zen_agent_core::SubagentProfileConfig) -> Self {
        self.config.subagents = config;
        self
    }

    /// Team mode requires an explicitly installed startup policy.
    pub fn with_team_risk_policy_path(mut self, path: PathBuf) -> Self {
        self.config.team_risk_policy_path = Some(path);
        self
    }

    pub fn with_session_workspace(
        mut self,
        workspace: Arc<crate::workspace::WorkspaceService>,
    ) -> Self {
        self.config.session_workspace = Some(workspace);
        self
    }

    /// Enable only the trusted, scoped Feishu callback path; ordinary ingress is refused.
    pub fn with_team_feishu(mut self, config: zen_agent_core::FeishuProfileConfig) -> Self {
        self.config.team_feishu = Some(config);
        self
    }

    pub fn with_im_approval_card_transport(
        mut self,
        transport: Arc<dyn zen_agent_ports::ImApprovalCardPort>,
    ) -> Self {
        self.config.im_approval_card_transport = Some(transport);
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

    pub fn with_max_model_tool_turns(mut self, max_model_tool_turns: usize) -> Self {
        self.config.max_model_tool_turns = Some(max_model_tool_turns);
        self
    }

    pub fn with_skill_discovery_tools_enabled(mut self, enabled: bool) -> Self {
        self.config.skill_discovery_tools_enabled = enabled;
        self
    }

    pub fn with_skill_daily_use_ui_enabled(mut self, enabled: bool) -> Self {
        self.config.skill_daily_use_ui_enabled = enabled;
        self
    }

    pub fn with_skill_proposal_creation_enabled(mut self, enabled: bool) -> Self {
        self.config.skill_proposal_creation_enabled = Some(enabled);
        self
    }

    pub fn with_session_skill_prompt_inheritance_enabled(mut self, enabled: bool) -> Self {
        self.config.session_skill_prompt_inheritance_enabled = Some(enabled);
        self
    }

    pub fn with_session_skill_maintenance_policy(
        mut self,
        policy: crate::SessionSkillMaintenancePolicy,
    ) -> Self {
        self.config.session_skill_maintenance_policy = Some(policy);
        self
    }

    /// Host-supplied guard; omission preserves the built-in guard for every path.
    pub fn with_prompt_guard(mut self, guard: Arc<dyn zen_agent_ports::PromptGuardPort>) -> Self {
        self.config.prompt_guard = Some(guard);
        self
    }

    pub fn with_knowledge_deps(mut self, deps: RuntimeKnowledgeDeps) -> Self {
        self.config.knowledge = Some(Arc::new(ReloadableKnowledgeRuntime::new(deps)));
        self
    }

    pub fn with_reloadable_knowledge_runtime(
        mut self,
        runtime: Arc<ReloadableKnowledgeRuntime>,
    ) -> Self {
        self.config.knowledge = Some(runtime);
        self
    }

    pub fn with_history_deps(mut self, deps: crate::RuntimeHistoryDeps) -> Self {
        self.config.history_deps = Some(deps);
        self
    }

    pub fn with_knowledge_use_tracker(mut self, tracker: Arc<crate::KnowledgeUseTracker>) -> Self {
        self.config.knowledge_use_tracker = Some(tracker);
        self
    }
    pub fn with_knowledge_feedback_deps(
        mut self,
        deps: crate::RuntimeKnowledgeFeedbackDeps,
    ) -> Self {
        self.config.knowledge_use_tracker = Some(deps.tracker.clone());
        self.config.knowledge_feedback = Some(deps);
        self
    }

    pub fn with_web_retrieval_deps(mut self, deps: RuntimeWebRetrievalDeps) -> Self {
        self.config.web_retrieval = Some(Arc::new(ReloadableWebRetrievalRuntime::new(Some(deps))));
        self
    }

    pub fn with_reloadable_web_retrieval_runtime(
        mut self,
        runtime: Arc<ReloadableWebRetrievalRuntime>,
    ) -> Self {
        self.config.web_retrieval = Some(runtime);
        self
    }

    pub fn with_session_skill_deps(mut self, deps: RuntimeSessionSkillDeps) -> Self {
        self.config.session_skills = Some(SessionSkillRuntimePorts {
            store: Arc::new(SplitSessionSkillStore {
                proposals: deps.proposal_store,
                states: deps.state_store,
                confirmations: deps.confirmation_store,
            }),
            operations_store: deps.operations_store,
        });
        self
    }

    pub fn with_credential_pool(mut self, credential_pool: Arc<dyn CredentialPoolPort>) -> Self {
        self.config.credential_pool = Some(credential_pool);
        self
    }

    /// Registers a blocking/rewriting PreToolUse / PostToolUse hook interceptor.
    pub fn with_tool_interceptor(
        mut self,
        interceptor: Arc<dyn crate::app::tool_hooks::ToolUseInterceptor>,
    ) -> Self {
        let mut chain = self
            .config
            .tool_hooks
            .take()
            .unwrap_or_else(crate::app::tool_hooks::ToolHookChain::new);
        chain.push(interceptor);
        self.config.tool_hooks = Some(chain);
        self
    }

    /// Sets whether sessions start in read-only Plan Mode by default.
    pub fn with_plan_mode_default(mut self, enabled: bool) -> Self {
        self.config.plan_mode_default = enabled;
        self
    }

    pub fn with_result_admission(
        mut self,
        bindings: Arc<dyn zen_agent_ports::mobile_access::BindingRegistryPort>,
        admission: Arc<dyn zen_agent_ports::mobile_access::ResultAdmissionPort>,
    ) -> Self {
        self.config.result_admission =
            Some(crate::mobile_access::dispatch::ResultAdmissionConfig {
                execution_gate: Arc::new(
                    zen_agent_adapters::mobile_access::execution::ToolExecutionGate::default(),
                ),
                bindings,
                admission,
            });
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

    pub fn with_mcp_registry_store(mut self, store: Arc<dyn McpRegistryStorePort>) -> Self {
        self.config.mcp_registry_store = Some(store);
        self
    }

    pub fn with_mcp_config_store(mut self, store: Arc<dyn McpConfigStorePort>) -> Self {
        self.config.mcp_config_store = Some(store);
        self
    }

    pub fn with_mcp_tool_grant_store(mut self, store: Arc<dyn McpToolGrantStorePort>) -> Self {
        self.config.mcp_tool_grant_store = Some(store);
        self
    }

    pub fn with_mcp_operator_config_catalog(
        mut self,
        catalog: McpOperatorConfigCatalogInput,
    ) -> Self {
        self.config.mcp_operator_config_catalog = Some(catalog.clone());
        self.config.mcp_operator_config_catalog_shared =
            Some(Arc::new(std::sync::RwLock::new(catalog)));
        self
    }

    pub fn with_shared_mcp_operator_config_catalog(
        mut self,
        catalog: Arc<std::sync::RwLock<McpOperatorConfigCatalogInput>>,
    ) -> Self {
        self.config.mcp_operator_config_catalog = Some(
            catalog
                .read()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .clone(),
        );
        self.config.mcp_operator_config_catalog_shared = Some(catalog);
        self
    }

    pub fn with_reloadable_mcp_tool_metadata(
        mut self,
        metadata: zen_agent_adapters::ReloadableMcpToolMetadata,
    ) -> Self {
        self.config.mcp_tool_metadata = Some(metadata);
        self
    }

    pub fn with_mcp_authorization_store(
        mut self,
        store: Arc<dyn McpAuthorizationStorePort>,
    ) -> Self {
        self.config.mcp_authorization_store = Some(store);
        self
    }

    pub fn with_mcp_oauth_token_store(mut self, store: Arc<dyn McpOAuthTokenStorePort>) -> Self {
        self.config.mcp_oauth_token_store = Some(store);
        self
    }

    pub fn with_program_secret_resolver(
        mut self,
        resolver: Arc<dyn zen_agent_ports::SecretResolutionPort>,
    ) -> Self {
        self.config.program_secret_resolver = Some(resolver);
        self
    }

    pub fn with_mcp_oauth_device_authorization_store(
        mut self,
        store: Arc<dyn McpOAuthDeviceAuthorizationStorePort>,
    ) -> Self {
        self.config.mcp_oauth_device_authorization_store = Some(store);
        self
    }

    pub fn with_mcp_oauth_pkce_authorization_store(
        mut self,
        store: Arc<dyn McpOAuthPkceAuthorizationStorePort>,
    ) -> Self {
        self.config.mcp_oauth_pkce_authorization_store = Some(store);
        self
    }

    pub fn with_mcp_oauth_pkce_callback_listener_factory(
        mut self,
        factory: Arc<dyn McpOAuthPkceCallbackListenerFactoryPort>,
    ) -> Self {
        self.config.mcp_oauth_pkce_callback_listener_factory = Some(factory);
        self
    }

    pub fn with_mcp_oauth_authorization_workflow(
        mut self,
        workflow: Arc<dyn McpOAuthAuthorizationWorkflowPort>,
    ) -> Self {
        self.config.mcp_oauth_authorization_workflow = Some(workflow);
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

    pub fn with_memory_deposition_policy(mut self, policy: MemoryDepositionPolicy) -> Self {
        self.config.memory_deposition_policy = Some(policy);
        self
    }
    pub fn with_semantic_memory_deps(mut self, deps: crate::RuntimeSemanticMemoryDeps) -> Self {
        self.config.semantic_memory = Some(deps);
        self
    }
    pub fn with_semantic_memory_setup_needed(mut self) -> Self {
        self.config.semantic_memory_setup_reason = Some("semantic.setup_needed".into());
        self
    }

    pub fn with_llm_compaction_policy(mut self, policy: LlmCompactionPolicy) -> Self {
        self.config.llm_compaction_policy = Some(policy);
        self
    }

    pub fn with_llm_compaction_breaker_policy(
        mut self,
        policy: LlmCompactionBreakerPolicy,
    ) -> Self {
        self.config.llm_compaction_breaker_policy = Some(policy);
        self
    }

    pub fn with_context_budget_policy(mut self, policy: ContextBudgetPolicy) -> Self {
        self.config.context_budget_policy_override = Some(ContextBudgetPolicyOverride {
            max_context_units: policy.max_context_units,
            warn_context_percent: Some(policy.warn_context_percent),
            critical_context_percent: Some(policy.critical_context_percent),
            memory_recall_limit: Some(policy.memory_recall_limit),
            memory_recall_char_budget: Some(policy.memory_recall_char_budget),
            memory_recall_min_score: Some(policy.memory_recall_min_score),
            tool_rule_prompt_char_cap: Some(policy.tool_rule_prompt_char_cap),
            memory_evidence_limit: Some(policy.memory_evidence_limit),
            profile_fact_limit: Some(policy.profile_fact_limit),
            skill_block_limit: Some(policy.skill_block_limit),
            hybrid_recall_enabled: Some(policy.hybrid_recall_enabled),
            remote_embedding_enabled: Some(policy.remote_embedding_enabled),
            embedding_query_max_chars: Some(policy.embedding_query_max_chars),
            require_vector_triage_evidence: Some(policy.require_vector_triage_evidence),
            working_memory_enabled: Some(policy.working_memory_enabled),
            working_memory_key_prefix: Some(policy.working_memory_key_prefix.clone()),
            working_memory_limit: Some(policy.working_memory_limit),
            working_memory_char_budget: Some(policy.working_memory_char_budget),
            global_context_planner_shadow_enabled: Some(
                policy.global_context_planner_shadow_enabled,
            ),
        });
        self.config.context_budget_policy = Some(policy);
        self
    }

    pub fn with_context_reduction_policy(mut self, policy: ContextReductionPolicy) -> Self {
        self.config.context_reduction_policy = Some(policy);
        self
    }

    pub fn with_frontier_release_default(mut self, mode: FrontierRuntimeMode) -> Self {
        self.config.frontier_release_default = Some(mode);
        self
    }

    pub fn with_frontier_kill_switch(mut self, enabled: bool) -> Self {
        self.config.frontier_kill_switch = Some(enabled);
        self
    }

    pub fn with_semantic_fold_runtime_config(mut self, config: SemanticFoldRuntimeConfig) -> Self {
        self.config.semantic_fold_runtime_config = Some(config);
        self
    }

    pub fn with_skill_semantic_retriever(
        mut self,
        retriever: Arc<dyn zen_agent_ports::SkillSemanticRetrieverPort>,
    ) -> Self {
        self.config.skill_semantic_retriever = Some(retriever);
        self
    }

    pub fn with_semantic_renderer(mut self, renderer: Arc<dyn SemanticRendererPort>) -> Self {
        self.config.semantic_renderer = Some(renderer);
        self
    }

    pub fn with_recall_rollout_policy(mut self, policy: RecallRolloutPolicy) -> Self {
        self.config.recall_rollout_policy = Some(policy);
        self
    }

    pub fn with_calibration_rollout_policy(mut self, policy: CalibrationRolloutPolicy) -> Self {
        self.config.calibration_rollout_policy = Some(policy);
        self
    }

    pub fn with_frontier_runtime_policy_store(
        mut self,
        store: Arc<dyn WorkspaceFrontierRuntimePolicyStorePort>,
    ) -> Self {
        self.config.frontier_runtime_policy_store = Some(store);
        self
    }

    pub fn with_channel_transport_registry(
        mut self,
        registry: Arc<dyn ChannelTransportRegistryPort>,
    ) -> Self {
        self.config.channel_transport_registry = Some(registry);
        self
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn with_channel_streaming_config_for_test(
        mut self,
        config: crate::channel::workflow::stream::ChannelStreamSupervisorConfig,
    ) -> Self {
        self.config.channel_streaming = Some(config);
        self
    }

    pub async fn build(self) -> anyhow::Result<ZenAgentApp> {
        self.validate_semantic_fold_config()?;
        let config = self.config.clone();
        let runtime_options = self.runtime_options_with_sandbox().await?;
        let database_url = config.database_url.unwrap_or_else(unique_database_url);
        let workspace_root = config.workspace_root.unwrap_or_else(unique_workspace_root);
        let session_tool_budget_limit =
            PersonalBudgetLimit::from_configured_session_cap(config.session_tool_budget);
        let architecture = build_sqlite_runtime_architecture(
            &database_url,
            workspace_root,
            StubChatModel,
            StaticExtensionCatalog::for_p5_m1(),
            session_tool_budget_limit,
            runtime_options,
            config.sqlite_runtime_state_store,
        )
        .await?;
        Ok(ZenAgentApp::from_architecture(architecture))
    }

    pub async fn build_with_chat_model<M>(self, chat_model: M) -> anyhow::Result<ZenAgentApp>
    where
        M: ChatModelPort + Clone + 'static,
    {
        self.validate_semantic_fold_config()?;
        let preopened_store = self.config.sqlite_runtime_state_store.clone();
        let runtime_options = self.runtime_options_with_sandbox().await?;
        let database_url = self.config.database_url.ok_or_else(|| {
            anyhow::anyhow!("RuntimeBuilder requires database_url for configured chat model")
        })?;
        let workspace_root = self.config.workspace_root.ok_or_else(|| {
            anyhow::anyhow!("RuntimeBuilder requires workspace_root for configured chat model")
        })?;
        let session_tool_budget = self.config.session_tool_budget;
        let architecture = build_sqlite_runtime_architecture(
            &database_url,
            workspace_root,
            chat_model,
            StaticExtensionCatalog::for_p5_m1(),
            PersonalBudgetLimit::from_configured_session_cap(session_tool_budget),
            runtime_options,
            preopened_store,
        )
        .await?;
        Ok(ZenAgentApp::from_architecture(architecture))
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
        self.validate_semantic_fold_config()?;
        let preopened_store = self.config.sqlite_runtime_state_store.clone();
        let runtime_options = self.runtime_options_with_sandbox().await?;
        let database_url = self.config.database_url.clone().ok_or_else(|| {
            anyhow::anyhow!("RuntimeBuilder requires database_url for configured catalog")
        })?;
        let workspace_root = self.config.workspace_root.clone().ok_or_else(|| {
            anyhow::anyhow!("RuntimeBuilder requires workspace_root for configured catalog")
        })?;
        let session_tool_budget = self.config.session_tool_budget;
        let architecture = build_sqlite_runtime_architecture(
            &database_url,
            workspace_root,
            chat_model,
            extension_catalog,
            PersonalBudgetLimit::from_configured_session_cap(session_tool_budget),
            runtime_options,
            preopened_store,
        )
        .await?;
        Ok(ZenAgentApp::from_architecture(architecture))
    }

    async fn runtime_options_with_sandbox(&self) -> anyhow::Result<RuntimeOptions> {
        let mut runtime_options = self.clone().runtime_options();
        #[cfg(any(test, feature = "test-support"))]
        self.test_overrides.apply(&mut runtime_options)?;
        let Some(config) = &self.config.sandbox_runtime_bootstrap else {
            return Ok(runtime_options);
        };
        if !config.sandbox.enabled || !config.approval.enabled {
            return Ok(runtime_options);
        }
        if !config.approval.require_execution_audit {
            anyhow::bail!("M5 sandbox bootstrap requires execution audit");
        }
        let native_local_config = if self.config.team_enforced {
            None
        } else {
            resolve_native_local_sandbox_config(&config.sandbox)
        };
        let docker_config = config
            .sandbox
            .docker
            .clone()
            .filter(|docker| docker.enabled);
        let prefer_native_local = !self.config.team_enforced
            && native_local_config.is_some()
            && (docker_config.is_none()
                || config.sandbox.routing.local_interactive
                    == zen_agent_core::SandboxRouteProfile::NativePreferred);

        let readiness_provider = if let Some(ref docker) = docker_config {
            Arc::new(SandboxReadinessProvider::new(configured_docker_readiness(
                &docker.image,
            )))
        } else if let Some(ref native) = native_local_config {
            Arc::new(SandboxReadinessProvider::new(
                configured_native_local_readiness(native.backend),
            ))
        } else {
            anyhow::bail!("M5 sandbox bootstrap requires enabled Docker");
        };
        runtime_options.sandbox_readiness_provider = readiness_provider.clone();
        let ttl_policy = zen_agent_domain::ApprovalTtlPolicy::new(
            config.approval.request_ttl_seconds,
            config.approval.session_grant_ttl_seconds,
            config.approval.exact_rule_grant_ttl_seconds,
        )?;
        let store = self
            .config
            .sqlite_runtime_state_store
            .as_ref()
            .ok_or_else(|| {
                anyhow::anyhow!("M5 sandbox bootstrap requires a fenced shared SQLite store")
            })?;
        let authority: Arc<dyn ApprovalAuthorityStorePort> = match store
            .v0200_approval_authority_store(ttl_policy.clone())
            .await
        {
            Ok(authority) => Arc::new(authority),
            Err(error) => {
                publish_sandbox_failure(
                    &readiness_provider,
                    "authority_store_state",
                    "readiness.sandbox.authority_unavailable",
                );
                tracing::warn!(reason_code = %error, "sandbox approval authority unavailable");
                return Ok(runtime_options);
            }
        };
        // Approval truth remains available even when backend bootstrap later
        // fails. The process bridge is an executor; it is not the authority.
        runtime_options.scoped_approval_handoff = Some(Arc::new(ScopedApprovalHandoff::new(
            authority.clone(),
            ttl_policy.clone(),
        )));
        runtime_options.policy_tool_approval_handoff = Some(Arc::new(
            PolicyToolApprovalHandoff::new(authority.clone(), ttl_policy),
        ));

        if prefer_native_local {
            let native_cfg = native_local_config.expect("checked above");
            return bootstrap_native_local_sandbox(
                runtime_options,
                authority,
                readiness_provider,
                native_cfg,
                config.profile_dir.clone(),
                self.config.program_secret_resolver.clone(),
            )
            .await;
        }

        let Some(docker_config) = docker_config else {
            if let Some(native_cfg) = native_local_config {
                return bootstrap_native_local_sandbox(
                    runtime_options,
                    authority,
                    readiness_provider,
                    native_cfg,
                    config.profile_dir.clone(),
                    self.config.program_secret_resolver.clone(),
                )
                .await;
            }
            anyhow::bail!("M5 sandbox bootstrap requires enabled Docker");
        };
        let pending_intents = match authority.list_recovery_candidates(1).await {
            Ok(candidates) => !candidates.is_empty(),
            Err(error) => {
                publish_sandbox_failure(
                    &readiness_provider,
                    "authority_store_state",
                    "readiness.sandbox.authority_unavailable",
                );
                tracing::warn!(reason_code = %error, "sandbox authority recovery scan unavailable");
                return Ok(runtime_options);
            }
        };
        let service_root = config.profile_dir.join("sandbox-runtime");
        match std::fs::symlink_metadata(&service_root) {
            Ok(metadata)
                if metadata.is_dir()
                    && !metadata.file_type().is_symlink()
                    && !is_windows_reparse(&metadata) => {}
            Ok(_) => anyhow::bail!("sandbox service root is not a plain directory"),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound && !pending_intents => {
                std::fs::create_dir(&service_root)?;
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                anyhow::bail!("sandbox service root missing beside pending execution intents")
            }
            Err(error) => return Err(error.into()),
        }
        let mut root_policy = inspect_docker_service_root_policy(&service_root)?;
        root_policy.allowed_write_principals =
            BTreeSet::from([root_policy.service_identity.clone()]);
        let transport = Arc::new(ProcessDockerCliTransport);
        let environment = Arc::new(EmptyProductionDockerActivationEnvironmentProvider::new());
        let first_generation = BackendGeneration::new(1)?;
        let first_runtime = match DockerSandboxRuntime::new(
            docker_config.clone(),
            root_policy.clone(),
            first_generation,
            transport.clone(),
            environment.clone(),
        ) {
            Ok(runtime) => runtime,
            Err(error) => {
                let mut readiness = readiness_provider.snapshot();
                readiness.backend_state = "unavailable".to_owned();
                readiness.backend_reason = Some(error.code().as_str().to_owned());
                readiness.image_state = match error.code() {
                    zen_agent_domain::SandboxErrorCode::ImageStale => "stale",
                    _ => "unavailable",
                }
                .to_owned();
                readiness
                    .blocking_reasons
                    .push(error.code().as_str().to_owned());
                readiness_provider.replace(readiness);
                tracing::warn!(
                    reason_code = error.code().as_str(),
                    "Docker sandbox unavailable"
                );
                return Ok(runtime_options);
            }
        };
        let generation = match load_or_create_service_identity(
            &service_root,
            first_runtime.service_instance(),
            pending_intents,
        ) {
            Ok(generation) => generation,
            Err(error) => {
                publish_sandbox_failure(
                    &readiness_provider,
                    "backend_state",
                    "readiness.sandbox.service_identity_unavailable",
                );
                tracing::warn!(reason_code = %error, "sandbox service identity unavailable");
                return Ok(runtime_options);
            }
        };
        let output_broker = match
            zen_agent_adapters::FilesystemWorkspaceOutputBroker::from_docker_service_root_policy(
                root_policy.clone(),
                generation,
            ) {
                Ok(output) => Arc::new(output),
                Err(error) => {
                    publish_sandbox_failure(
                        &readiness_provider,
                        "output_broker_state",
                        "readiness.sandbox.output_broker_unavailable",
                    );
                    tracing::warn!(reason_code = %error, "sandbox output broker unavailable");
                    return Ok(runtime_options);
                }
            };
        let runtime = if generation == first_generation {
            first_runtime
        } else {
            DockerSandboxRuntime::new(
                docker_config,
                root_policy,
                generation,
                transport,
                environment,
            )?
        };
        let runtime = Arc::new(runtime);
        let bridge =
            match install_recovered_bridge(authority.clone(), runtime.clone(), output_broker).await
            {
                Ok(bridge) => bridge,
                Err(error) => {
                    let mut readiness = readiness_provider.snapshot();
                    readiness.backend_state = "unavailable".to_owned();
                    readiness.backend_reason = Some("sandbox.startup_recovery_failed".to_owned());
                    readiness.startup_recovery_state = "incomplete".to_owned();
                    readiness.startup_more_work = Some(true);
                    readiness
                        .blocking_reasons
                        .push("readiness.sandbox.startup_recovery_incomplete".to_owned());
                    readiness_provider.replace(readiness);
                    tracing::warn!(
                        reason_code = %format_args!("{error:#}"),
                        "sandbox startup recovery blocked admission"
                    );
                    return Ok(runtime_options);
                }
            };
        let admission = match authority.load_effect_admission().await {
            Ok(admission) => admission,
            Err(error) => {
                publish_sandbox_failure(
                    &readiness_provider,
                    "authority_store_state",
                    "readiness.sandbox.authority_unavailable",
                );
                tracing::warn!(reason_code = %error, "sandbox admission snapshot unavailable");
                return Ok(runtime_options);
            }
        };
        let mut readiness = readiness_provider.snapshot();
        readiness.authority_store_state = "ready".to_owned();
        readiness.authority_schema = "v0.20.0-m6".to_owned();
        readiness.runtime_epoch = Some(admission.epoch);
        readiness.audit_breaker_state = match admission.health {
            AuditBreakerHealth::Unknown => "unknown",
            AuditBreakerHealth::Open => "open",
            AuditBreakerHealth::Closed => "closed",
        }
        .to_owned();
        readiness.unresolved_incidents = Some(admission.unresolved_incidents);
        readiness.output_broker_state = "ready".to_owned();
        readiness.startup_recovery_state = "complete".to_owned();
        readiness.startup_more_work = Some(false);
        match bridge.backend_health().await {
            BackendHealth::Ready(attestation) => {
                readiness.backend = attestation.backend().as_str().to_owned();
                readiness.backend_state = "ready".to_owned();
                readiness.capability_state = "resolved".to_owned();
                readiness.attestation = Some(attestation.attestation_digest().as_str().to_owned());
                readiness.image_state = "available".to_owned();
                readiness.image_digest = attestation
                    .image_digest()
                    .map(|digest| digest.as_str().to_owned());
                readiness.docker_cli_state = "ready".to_owned();
                readiness.docker_daemon_state = "ready".to_owned();
            }
            BackendHealth::Unavailable(error) => {
                readiness.backend_state = "unavailable".to_owned();
                readiness.backend_reason = Some(error.code().as_str().to_owned());
                readiness
                    .blocking_reasons
                    .push(error.code().as_str().to_owned());
            }
        }
        readiness_provider.replace(readiness);
        runtime_options.production_docker_runtime = Some(runtime);
        runtime_options.sandbox_process_bridge = Some(bridge);
        Ok(runtime_options)
    }

    fn runtime_options(self) -> RuntimeOptions {
        let profile_dir = self
            .config
            .sandbox_runtime_bootstrap
            .as_ref()
            .map(|bootstrap| bootstrap.profile_dir.clone())
            .unwrap_or_else(|| std::path::PathBuf::from(".zen-agent"));
        let (execpolicy, execpolicy_diagnostics) = load_runtime_execpolicy(
            &profile_dir,
            self.config.team_enforced,
            self.config.team_feishu.is_some(),
        );
        RuntimeOptions {
            execpolicy,
            execpolicy_diagnostics,
            subagents: self.config.subagents,
            subagent_runs: None,
            maintenance_explicit: self.config.maintenance.is_some(),
            maintenance: self
                .config
                .maintenance
                .flatten()
                .map(|deps| Arc::new(crate::maintenance::service::MaintenanceService::new(deps))),
            team_enforced: self.config.team_enforced,
            team_model_max_output_tokens: self.config.team_model_max_output_tokens,
            team_risk_policy_path: self.config.team_risk_policy_path,
            session_workspace: self.config.session_workspace,
            team_feishu: self.config.team_feishu,
            im_approval_card_transport: self.config.im_approval_card_transport,
            approval_cards: None,
            prompt_guard: self.config.prompt_guard,
            result_admission: self.config.result_admission,
            credential_pool: self.config.credential_pool,
            mcp_client: self.config.mcp_client,
            mcp_operator_store: self.config.mcp_operator_store,
            mcp_registry_store: self.config.mcp_registry_store,
            mcp_config_store: self.config.mcp_config_store,
            mcp_tool_grant_store: self.config.mcp_tool_grant_store,
            mcp_operator_config_catalog: self
                .config
                .mcp_operator_config_catalog
                .clone()
                .unwrap_or_default(),
            mcp_operator_config_catalog_shared: self
                .config
                .mcp_operator_config_catalog_shared
                .unwrap_or_else(|| {
                    Arc::new(std::sync::RwLock::new(
                        self.config.mcp_operator_config_catalog.unwrap_or_default(),
                    ))
                }),
            mcp_tool_metadata: self.config.mcp_tool_metadata,
            mcp_authorization_store: self.config.mcp_authorization_store,
            mcp_oauth_token_store: self.config.mcp_oauth_token_store,
            mcp_oauth_device_authorization_store: self.config.mcp_oauth_device_authorization_store,
            mcp_oauth_pkce_authorization_store: self.config.mcp_oauth_pkce_authorization_store,
            mcp_oauth_pkce_callback_listener_factory: Some(
                self.config
                    .mcp_oauth_pkce_callback_listener_factory
                    .unwrap_or_else(|| Arc::new(McpPkceLoopbackCallbackListenerFactory)),
            ),
            mcp_oauth_authorization_workflow: self.config.mcp_oauth_authorization_workflow,
            executable_source_lifecycle_store: self.config.executable_source_lifecycle_store,
            external_source_trust_policy_store: self.config.external_source_trust_policy_store,
            tool_hooks: self.config.tool_hooks.map(Arc::new),
            plan_mode: Arc::new(crate::app::tool_hooks::PlanModeRegistry::new(
                self.config.plan_mode_default,
            )),
            hook_registry: self.config.hook_registry,
            hook_lifecycle_observer: self.config.hook_lifecycle_observer,
            remote_registry_catalog: self.config.remote_registry_catalog,
            remote_registry_evidence_store: self.config.remote_registry_evidence_store,
            remote_registry_review_store: self.config.remote_registry_review_store,
            memory_deposition_policy: self.config.memory_deposition_policy.unwrap_or_default(),
            semantic_memory: self.config.semantic_memory,
            semantic_memory_setup_reason: self.config.semantic_memory_setup_reason,
            llm_compaction_policy: self.config.llm_compaction_policy.unwrap_or_default(),
            llm_compaction_breaker_policy: self
                .config
                .llm_compaction_breaker_policy
                .unwrap_or_default(),
            context_budget_policy: self.config.context_budget_policy.unwrap_or_default(),
            context_budget_policy_override: self.config.context_budget_policy_override,
            context_reduction_policy: self.config.context_reduction_policy.unwrap_or_default(),
            frontier_release_default: self.config.frontier_release_default.unwrap_or_default(),
            frontier_kill_switch: self.config.frontier_kill_switch.unwrap_or(false),
            semantic_fold_runtime_config: self
                .config
                .semantic_fold_runtime_config
                .unwrap_or_default(),
            semantic_renderer: self.config.semantic_renderer,
            skill_semantic_retriever: self.config.skill_semantic_retriever,
            recall_rollout_policy: self
                .config
                .recall_rollout_policy
                .unwrap_or_else(RecallRolloutPolicy::release_default),
            calibration_rollout_policy: self
                .config
                .calibration_rollout_policy
                .unwrap_or_else(CalibrationRolloutPolicy::release_default),
            frontier_runtime_policy_store: self.config.frontier_runtime_policy_store,
            channel_streaming: self.config.channel_streaming.unwrap_or_default(),
            channel_transport_registry: self.config.channel_transport_registry,
            max_model_tool_turns: self.config.max_model_tool_turns,
            skill_discovery_tools_enabled: self.config.skill_discovery_tools_enabled,
            skill_daily_use_ui_enabled: self.config.skill_daily_use_ui_enabled,
            skill_proposal_creation_enabled: self
                .config
                .skill_proposal_creation_enabled
                .unwrap_or(true),
            session_skill_prompt_inheritance_enabled: self
                .config
                .session_skill_prompt_inheritance_enabled
                .unwrap_or(true),
            session_skill_maintenance_policy: self
                .config
                .session_skill_maintenance_policy
                .unwrap_or_default(),
            knowledge: self.config.knowledge,
            web_retrieval: self.config.web_retrieval,
            history_deps: self.config.history_deps,
            knowledge_use_tracker: self.config.knowledge_use_tracker,
            knowledge_feedback: self.config.knowledge_feedback,
            session_skill_deps: self.config.session_skills,
            team_stores: self
                .config
                .sqlite_runtime_state_store
                .as_ref()
                .map(|store| {
                    zen_agent_ports::TeamWorkspaceStoreBundle::from_store(Arc::new(store.clone()))
                }),
            team_knowledge_store: self
                .config
                .sqlite_runtime_state_store
                .as_ref()
                .map(|store| {
                    Arc::new(store.clone()) as Arc<dyn zen_agent_ports::TeamKnowledgeStorePort>
                }),
            calibration_store: self
                .config
                .sqlite_runtime_state_store
                .as_ref()
                .map(|store| Arc::new(store.clone()) as Arc<dyn CalibrationStorePort>),
            program_session_trust: self.config.program_session_trust,
            trust_runtime_epoch: self.config.trust_runtime_epoch,
            trust_policy_revision: self.config.trust_policy_revision,
            ..RuntimeOptions::default()
        }
    }

    fn validate_semantic_fold_config(&self) -> anyhow::Result<()> {
        if let Some(config) = &self.config.semantic_fold_runtime_config {
            config.validate().map_err(|error| anyhow::anyhow!(error))?;
        }
        Ok(())
    }
}

fn load_runtime_execpolicy(
    profile_dir: &std::path::Path,
    team_enforced: bool,
    team_feishu: bool,
) -> (Option<Arc<zen_agent_domain::ExecPolicy>>, Vec<String>) {
    if team_enforced || team_feishu {
        return (
            Some(Arc::new(zen_agent_domain::ExecPolicy::disabled())),
            Vec::new(),
        );
    }
    let loaded = zen_agent_adapters::load_execpolicy(profile_dir);
    let diagnostics: Vec<String> = loaded.diagnostic.into_iter().collect();
    if let Some(diagnostic) = diagnostics.first() {
        tracing::warn!(
            diagnostic = %diagnostic,
            "execpolicy configuration failed closed; shell read-only reuse disabled"
        );
    }
    (Some(Arc::new(loaded.policy)), diagnostics)
}

fn resolve_native_local_sandbox_config(
    sandbox: &zen_agent_core::SandboxProfileConfig,
) -> Option<zen_agent_adapters::NativeLocalSandboxConfig> {
    #[cfg(windows)]
    {
        sandbox
            .windows_native
            .as_ref()
            .filter(|profile| profile.enabled)
            .map(zen_agent_adapters::NativeLocalSandboxConfig::from_windows_profile)
    }
    #[cfg(not(windows))]
    {
        sandbox
            .linux_native
            .as_ref()
            .filter(|profile| profile.enabled)
            .map(zen_agent_adapters::NativeLocalSandboxConfig::from_linux_profile)
    }
}

fn configured_native_local_readiness(
    backend: zen_agent_domain::BackendKind,
) -> SandboxReadinessInput {
    SandboxReadinessInput {
        configured: true,
        backend: backend.as_str().to_owned(),
        backend_state: "unknown".to_owned(),
        backend_reason: None,
        capability_state: "unknown".to_owned(),
        attestation: None,
        authority_store_state: "unknown".to_owned(),
        authority_schema: String::new(),
        runtime_epoch: None,
        audit_breaker_state: "unknown".to_owned(),
        unresolved_incidents: None,
        image_state: "not_applicable".to_owned(),
        image_digest: None,
        docker_cli_state: "not_required".to_owned(),
        docker_daemon_state: "not_required".to_owned(),
        output_broker_state: "not_applicable".to_owned(),
        startup_recovery_state: "unknown".to_owned(),
        startup_more_work: None,
        blocking_reasons: Vec::new(),
    }
}

fn default_program_secret_resolver(
    profile_dir: &std::path::Path,
) -> Arc<dyn zen_agent_ports::SecretResolutionPort> {
    #[cfg(feature = "desktop-keyring")]
    {
        let _ = profile_dir;
        Arc::new(zen_agent_adapters::ProtectedProgramSecretResolver::new(
            zen_agent_adapters::KeyringProtectedSecretBackend,
        ))
    }
    #[cfg(not(feature = "desktop-keyring"))]
    {
        Arc::new(zen_agent_adapters::ProtectedProgramSecretResolver::new(
            zen_agent_adapters::EncryptedFileSecretBackend::new(
                zen_agent_adapters::EncryptedFileSecretConfig::for_profile_dir(profile_dir),
            ),
        ))
    }
}

async fn bootstrap_native_local_sandbox(
    mut runtime_options: RuntimeOptions,
    authority: Arc<dyn ApprovalAuthorityStorePort>,
    readiness_provider: Arc<SandboxReadinessProvider>,
    native_cfg: zen_agent_adapters::NativeLocalSandboxConfig,
    profile_dir: std::path::PathBuf,
    program_secret_resolver: Option<Arc<dyn zen_agent_ports::SecretResolutionPort>>,
) -> anyhow::Result<RuntimeOptions> {
    let program_registry: Arc<dyn zen_agent_ports::ProgramRegistryPort> = match runtime_options
        .program_registry
        .clone()
    {
        Some(existing) => existing,
        None => {
            let toml_path = profile_dir.join("programs.toml");
            let limits = zen_agent_adapters::ProgramRegistryLimits::from(&native_cfg);
            let snapshot = zen_agent_adapters::load_program_registry_from_toml(&toml_path, limits)
                    .unwrap_or_else(|err| {
                        tracing::warn!(error = %err, "failed to load programs.toml; using empty registry");
                        zen_agent_domain::ProgramRegistrySnapshot {
                            registry_digest: zen_agent_domain::SecurityDigest::parse(
                                "sha256:e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
                            )
                            .expect("empty sha256"),
                            programs: Default::default(),
                            diagnostics: vec![zen_agent_domain::ProgramRegistryDiagnostic {
                                program_id: None,
                                reason_code: "program.config.load_failed".to_owned(),
                                message: err.to_string(),
                            }],
                        }
                    });
            let reg = Arc::new(zen_agent_adapters::InMemoryProgramRegistry::new(snapshot));
            runtime_options.program_registry = Some(reg.clone());
            reg
        }
    };
    // The `v0.28.0` trust-policy revision follows the resolved `programs.toml`
    // registry plus the approval TTL policy: any configuration change rotates it
    // and therefore invalidates every grant issued under the old revision. An
    // explicit `RuntimeOptions` override always wins.
    if runtime_options.trust_policy_revision.is_none() {
        let registry_digest = match program_registry.snapshot().await {
            Ok(snapshot) => snapshot.registry_digest.as_str().to_owned(),
            Err(error) => {
                tracing::warn!(
                    error = %error,
                    "program registry digest unavailable; trust policy revision derives from an empty registry"
                );
                "sha256:e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855".to_owned()
            }
        };
        let (request_ttl, session_ttl, exact_ttl) = match runtime_options
            .scoped_approval_handoff
            .as_ref()
            .map(|handoff| handoff.ttl_policy().clone())
        {
            Some(ttl) => (
                ttl.request_ttl_seconds(),
                ttl.max_grant_ttl_seconds(zen_agent_domain::ApprovalScope::Session)
                    .unwrap_or(0),
                ttl.max_grant_ttl_seconds(zen_agent_domain::ApprovalScope::ExactRule)
                    .unwrap_or(0),
            ),
            None => (
                zen_agent_domain::DEFAULT_APPROVAL_REQUEST_TTL_SECONDS,
                zen_agent_domain::MAX_SESSION_GRANT_TTL_SECONDS,
                zen_agent_domain::MAX_EXACT_RULE_GRANT_TTL_SECONDS,
            ),
        };
        runtime_options.trust_policy_revision = Some(derive_trust_policy_revision(
            &registry_digest,
            request_ttl,
            session_ttl,
            exact_ttl,
        ));
    }
    // Redacted large-output artifacts live under the profile directory; the tool
    // face reads them back through the same port. A store that cannot be
    // provisioned degrades the offload feature instead of aborting bootstrap,
    // matching the surrounding `programs.toml` / sandbox degradations.
    if runtime_options.program_output_artifacts.is_none() {
        match zen_agent_adapters::LocalProgramOutputArtifactStore::new(profile_dir.clone()) {
            Ok(store) => {
                let store = Arc::new(store);
                if tokio::runtime::Handle::try_current().is_ok() {
                    let startup_store = Arc::clone(&store);
                    let sweep_store = Arc::downgrade(&store);
                    let ttl = std::time::Duration::from_secs(
                        zen_agent_adapters::DEFAULT_PROGRAM_OUTPUT_ARTIFACT_TTL_SECS,
                    );
                    tokio::spawn(async move {
                        let _ = startup_store.cleanup_expired(ttl).await;
                    });
                    tokio::spawn(async move {
                        let mut ticks =
                            tokio::time::interval(std::time::Duration::from_secs(15 * 60));
                        ticks.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
                        ticks.tick().await;
                        loop {
                            ticks.tick().await;
                            let Some(store) = sweep_store.upgrade() else {
                                break;
                            };
                            if let Err(error) = store.cleanup_expired(ttl).await {
                                tracing::warn!(
                                    reason_code = "program.output_cleanup_failed",
                                    error = %error,
                                    "failed to sweep expired managed-program output artifacts"
                                );
                            }
                        }
                    });
                }
                runtime_options.program_output_artifacts = Some(store);
            }
            Err(error) => {
                tracing::warn!(
                    error = %error,
                    "failed to provision the managed-program output artifact store; large-output offload stays unavailable"
                );
            }
        }
    }
    let secret_resolver =
        program_secret_resolver.unwrap_or_else(|| default_program_secret_resolver(&profile_dir));
    // One hub is shared by the sandbox runtime and the tool service so approved
    // continuations can observe the exact executions this runtime dispatches.
    let program_observer_hub = runtime_options.program_observer_hub.clone();
    let generation = BackendGeneration::new(1)?;
    let runtime = match zen_agent_adapters::NativeLocalSandboxRuntime::new(native_cfg, generation) {
        Ok(runtime) => Arc::new(
            runtime
                .with_program_runtime(program_registry, secret_resolver)
                .with_program_observer_hub(program_observer_hub),
        ),
        Err(error) => {
            let mut readiness = readiness_provider.snapshot();
            readiness.backend_state = "unavailable".to_owned();
            readiness.backend_reason = Some(error.code().as_str().to_owned());
            readiness
                .blocking_reasons
                .push(error.code().as_str().to_owned());
            readiness_provider.replace(readiness);
            tracing::warn!(
                reason_code = error.code().as_str(),
                "native local sandbox unavailable"
            );
            return Ok(runtime_options);
        }
    };
    let output_broker: Arc<dyn zen_agent_ports::WorkspaceOutputApplyPort> =
        Arc::new(zen_agent_adapters::NativeLocalOutputBroker);
    let bridge = match install_recovered_bridge(authority.clone(), runtime, output_broker).await {
        Ok(bridge) => bridge,
        Err(error) => {
            let mut readiness = readiness_provider.snapshot();
            readiness.backend_state = "unavailable".to_owned();
            readiness.backend_reason = Some("sandbox.startup_recovery_failed".to_owned());
            readiness.startup_recovery_state = "incomplete".to_owned();
            readiness.startup_more_work = Some(true);
            readiness
                .blocking_reasons
                .push("readiness.sandbox.startup_recovery_incomplete".to_owned());
            readiness_provider.replace(readiness);
            tracing::warn!(
                reason_code = %format_args!("{error:#}"),
                "native local sandbox startup recovery blocked admission"
            );
            return Ok(runtime_options);
        }
    };
    let admission = match authority.load_effect_admission().await {
        Ok(admission) => admission,
        Err(error) => {
            publish_sandbox_failure(
                &readiness_provider,
                "authority_store_state",
                "readiness.sandbox.authority_unavailable",
            );
            tracing::warn!(reason_code = %error, "sandbox admission snapshot unavailable");
            return Ok(runtime_options);
        }
    };
    let mut readiness = readiness_provider.snapshot();
    readiness.authority_store_state = "ready".to_owned();
    readiness.authority_schema = "v0.20.0-m6".to_owned();
    readiness.runtime_epoch = Some(admission.epoch);
    readiness.audit_breaker_state = match admission.health {
        AuditBreakerHealth::Unknown => "unknown",
        AuditBreakerHealth::Open => "open",
        AuditBreakerHealth::Closed => "closed",
    }
    .to_owned();
    readiness.unresolved_incidents = Some(admission.unresolved_incidents);
    readiness.startup_recovery_state = "complete".to_owned();
    readiness.startup_more_work = Some(false);
    match bridge.backend_health().await {
        BackendHealth::Ready(attestation) => {
            readiness.backend = attestation.backend().as_str().to_owned();
            readiness.backend_state = "ready".to_owned();
            readiness.capability_state = "resolved".to_owned();
            readiness.attestation = Some(attestation.attestation_digest().as_str().to_owned());
        }
        BackendHealth::Unavailable(error) => {
            readiness.backend_state = "unavailable".to_owned();
            readiness.backend_reason = Some(error.code().as_str().to_owned());
            readiness
                .blocking_reasons
                .push(error.code().as_str().to_owned());
        }
    }
    readiness_provider.replace(readiness);
    runtime_options.sandbox_process_bridge = Some(bridge);
    Ok(runtime_options)
}

fn configured_docker_readiness(image: &str) -> SandboxReadinessInput {
    SandboxReadinessInput {
        configured: true,
        backend: "docker".to_owned(),
        backend_state: "unknown".to_owned(),
        backend_reason: None,
        capability_state: "unknown".to_owned(),
        attestation: None,
        authority_store_state: "unknown".to_owned(),
        authority_schema: String::new(),
        runtime_epoch: None,
        audit_breaker_state: "unknown".to_owned(),
        unresolved_incidents: None,
        image_state: "unknown".to_owned(),
        image_digest: image.split_once("@").map(|(_, digest)| digest.to_owned()),
        docker_cli_state: "unknown".to_owned(),
        docker_daemon_state: "unknown".to_owned(),
        output_broker_state: "unknown".to_owned(),
        startup_recovery_state: "unknown".to_owned(),
        startup_more_work: None,
        blocking_reasons: Vec::new(),
    }
}

fn publish_sandbox_failure(provider: &SandboxReadinessProvider, field: &str, reason: &str) {
    let mut readiness = provider.snapshot();
    match field {
        "authority_store_state" => readiness.authority_store_state = "unavailable".to_owned(),
        "backend_state" => readiness.backend_state = "unavailable".to_owned(),
        "output_broker_state" => readiness.output_broker_state = "unavailable".to_owned(),
        _ => {}
    }
    readiness.blocking_reasons.push(reason.to_owned());
    provider.replace(readiness);
}

pub(crate) async fn build_sqlite_runtime_architecture<M, K>(
    database_url: &str,
    workspace_root: PathBuf,
    chat_model: M,
    extension_catalog: K,
    session_tool_budget_limit: PersonalBudgetLimit,
    runtime_options: RuntimeOptions,
    preopened_store: Option<SqliteRuntimeStateStore>,
) -> anyhow::Result<RuntimeArchitecture>
where
    M: ChatModelPort + Clone + 'static,
    K: ExtensionCatalogPort + Clone + 'static,
{
    std::fs::create_dir_all(&workspace_root)?;
    let store = match preopened_store {
        Some(store) => store,
        None if runtime_options.scoped_approval_handoff.is_some()
            || runtime_options.policy_tool_approval_handoff.is_some() =>
        {
            // Explicit test adapters own their approval ledger.
            SqliteRuntimeStateStore::connect(database_url).await?
        }
        None => {
            let ttl = zen_agent_domain::ApprovalTtlPolicy::new(600, 28_800, 86_400)?;
            if database_url == "sqlite::memory:" {
                SqliteRuntimeStateStore::connect_in_memory_with_authority(ttl).await?
            } else {
                let path = database_url
                    .strip_prefix("sqlite://")
                    .filter(|p| !p.is_empty() && !p.contains(['?', '#']))
                    .ok_or_else(|| {
                        anyhow::anyhow!("approval requires a plain sqlite:// filesystem path")
                    })?;
                SqliteRuntimeStateStore::connect_v0200_fenced(std::path::Path::new(path), ttl)
                    .await?
            }
        }
    };
    let tool_executor = match runtime_options.mcp_client.clone() {
        Some(mcp_client) => {
            if let Some(metadata) = runtime_options.mcp_tool_metadata.clone() {
                NativeAndLegacyToolExecutor::for_p4_m3_with_mcp_client_and_reloadable_metadata(
                    mcp_client, metadata,
                )
            } else {
                NativeAndLegacyToolExecutor::for_p4_m3_with_mcp_client_and_transport_result_bound_and_timeout_maps(
                    mcp_client,
                    runtime_options
                        .mcp_operator_config_catalog
                        .configs
                        .iter()
                        .map(|config| (config.server_id.clone(), config.transport.clone()))
                        .collect::<BTreeMap<_, _>>(),
                    runtime_options
                        .mcp_operator_config_catalog
                        .configs
                        .iter()
                        .map(|config| {
                            (
                                config.server_id.clone(),
                                usize::try_from(config.max_response_bytes).unwrap_or(64 * 1024),
                            )
                        })
                        .collect::<BTreeMap<_, _>>(),
                    runtime_options
                        .mcp_operator_config_catalog
                        .configs
                        .iter()
                        .map(|config| {
                            (
                                config.server_id.clone(),
                                config.tool_execution_timeout_secs,
                            )
                        })
                        .collect::<BTreeMap<_, _>>(),
                )
            }
        }
        None => NativeAndLegacyToolExecutor::for_p4_m3(),
    };
    let tool_registry = if runtime_options.session_workspace.is_some() {
        StaticToolRegistry::for_session_workspace(
            runtime_options.skill_discovery_tools_enabled,
            &extension_catalog.list_local_executable_sources().await?,
        )
    } else {
        tool_registry_for_runtime(
            runtime_options.skill_discovery_tools_enabled,
            runtime_options.constrained_process_descriptor.is_some(),
        )
    };
    build_sqlite_runtime_architecture_with_tooling(
        store,
        workspace_root,
        tool_registry,
        tool_executor,
        chat_model,
        extension_catalog,
        session_tool_budget_limit,
        runtime_options,
    )
    .await
}

#[derive(Clone)]
struct TeamPolicyToolRegistry<R> {
    inner: R,
    policy: Option<zen_agent_adapters::TomlRiskPolicyEvaluator>,
}

impl<R> TeamPolicyToolRegistry<R> {
    fn annotate(&self, tool: zen_agent_domain::ToolSpec) -> zen_agent_domain::ToolSpec {
        match &self.policy {
            Some(policy) => policy.annotate_registered_tool(tool),
            None => tool,
        }
    }
}

#[async_trait]
impl<R: ToolRegistryPort> ToolRegistryPort for TeamPolicyToolRegistry<R> {
    async fn list_tools(
        &self,
        query: zen_agent_ports::ToolSpecQuery,
    ) -> anyhow::Result<Vec<zen_agent_domain::ToolSpec>> {
        Ok(self
            .inner
            .list_tools(query)
            .await?
            .into_iter()
            .map(|tool| self.annotate(tool))
            .collect())
    }

    async fn get_tool(&self, name: &str) -> anyhow::Result<Option<zen_agent_domain::ToolSpec>> {
        Ok(self
            .inner
            .get_tool(name)
            .await?
            .map(|tool| self.annotate(tool)))
    }

    async fn list_conflicts(&self) -> anyhow::Result<Vec<zen_agent_ports::ToolRegistryConflict>> {
        self.inner.list_conflicts().await
    }
}

#[derive(Clone)]
struct RuntimeToolPolicy {
    inner: StaticPersonalPolicyEvaluator,
    team: Option<zen_agent_adapters::TomlRiskPolicyEvaluator>,
    admit_constrained_fixture: bool,
    session_programs: std::collections::BTreeSet<String>,
}

#[async_trait]
impl PolicyEvaluatorPort for RuntimeToolPolicy {
    fn team_policy_summary(&self) -> Option<zen_agent_domain::TeamPolicySummary> {
        self.team
            .as_ref()
            .and_then(|policy| policy.team_policy_summary())
    }
    fn policy_revision(&self) -> Option<&str> {
        self.team
            .as_ref()
            .and_then(|policy| policy.policy_revision())
    }
    fn web_research_policy_revision(
        &self,
        decision: &zen_agent_domain::PolicyDecision,
    ) -> Option<&str> {
        match &self.team {
            Some(policy) => policy.web_research_policy_revision(decision),
            None => self.inner.web_research_policy_revision(decision),
        }
    }
    fn registered_risk_class(
        &self,
        tool: &zen_agent_domain::ToolSpec,
    ) -> Option<zen_agent_domain::ToolRiskClass> {
        self.team
            .as_ref()
            .map_or(tool.risk_class, |policy| policy.registered_risk_class(tool))
    }

    async fn evaluate_tool_request(
        &self,
        request: zen_agent_domain::ToolPolicyRequest,
    ) -> anyhow::Result<zen_agent_domain::PolicyDecision> {
        if let Some(team) = &self.team {
            return team.evaluate_tool_request(request).await;
        }
        if self.session_programs.contains(&request.tool_name) {
            let mut decision = zen_agent_domain::PolicyDecision::require_approval_with_sandbox(
                &request.tool_name,
                "registered Session program",
                "LOCAL_PROCESS",
            );
            decision.estimated_tool_units = request.estimated_tool_units;
            return Ok(decision);
        }
        if self.admit_constrained_fixture && request.tool_name == "constrained.snapshot.test" {
            let units = request.estimated_tool_units;
            let mut decision = zen_agent_domain::PolicyDecision::require_approval_with_sandbox(
                &request.tool_name,
                "closed constrained snapshot test fixture",
                "WORKSPACE_SHELL",
            );
            decision.estimated_tool_units = units;
            return Ok(decision);
        }
        self.inner.evaluate_tool_request(request).await
    }
}

fn tool_registry_for_runtime(
    skill_discovery_enabled: bool,
    constrained_fixture_registered: bool,
) -> StaticToolRegistry {
    if constrained_fixture_registered {
        StaticToolRegistry::for_v0_17_m2_with_skill_discovery_and_fixture(
            skill_discovery_enabled,
            constrained_process_tool_spec_for_test(),
        )
    } else {
        StaticToolRegistry::for_v0_17_m2_with_skill_discovery(skill_discovery_enabled)
    }
}

pub(crate) async fn build_sqlite_runtime_architecture_with_tooling<R, X, M, K>(
    store: SqliteRuntimeStateStore,
    workspace_root: PathBuf,
    tool_registry: R,
    tool_executor: X,
    chat_model: M,
    extension_catalog: K,
    session_tool_budget_limit: PersonalBudgetLimit,
    mut runtime_options: RuntimeOptions,
) -> anyhow::Result<RuntimeArchitecture>
where
    R: ToolRegistryPort + Clone + 'static,
    X: ToolExecutorPort + Clone + 'static,
    M: ChatModelPort + Clone + 'static,
    K: ExtensionCatalogPort + Clone + 'static,
{
    std::fs::create_dir_all(&workspace_root)?;
    let workspace_root = std::fs::canonicalize(workspace_root)?;
    if !runtime_options.maintenance_explicit {
        runtime_options.maintenance = Some(Arc::new(
            crate::maintenance::service::MaintenanceService::new(crate::RuntimeMaintenanceDeps {
                store: Arc::new(store.clone()),
                fts: Arc::new(store.clone()),
            }),
        ));
    }
    let team_policy = if runtime_options.team_enforced || runtime_options.team_feishu.is_some() {
        anyhow::ensure!(
            runtime_options.team_model_max_output_tokens != Some(0),
            "team.tokens.invalid_output_cap"
        );
        anyhow::ensure!(
            runtime_options.semantic_renderer.is_none(),
            "team.tokens.custom_renderer_unsupported"
        );
        let path = runtime_options
            .team_risk_policy_path
            .as_deref()
            .ok_or_else(|| anyhow::anyhow!("policy.config_path_required"))?;
        let tools = tool_registry
            .list_tools(zen_agent_ports::ToolSpecQuery::all())
            .await?;
        Some(zen_agent_adapters::TomlRiskPolicyEvaluator::load(
            path, &tools,
        )?)
    } else {
        None
    };
    apply_sqlite_store_option_defaults(&mut runtime_options, &store);
    // Drain (exactly once) the runs the fenced store closed during startup. The
    // store already owns the runtime event journal at this point, so each
    // converted `outcome_unknown` row can be audited exactly once from here.
    emit_startup_program_run_unknown_events(&store, &runtime_options.program_registry).await;
    if runtime_options.semantic_fold_runtime_config.enabled
        && runtime_options.semantic_renderer.is_none()
        && !(runtime_options.team_enforced || runtime_options.team_feishu.is_some())
    {
        runtime_options.semantic_renderer = Some(Arc::new(crate::ChatModelSemanticRenderer::new(
            Arc::new(chat_model.clone()),
        )));
    }
    if let Some(config) = &runtime_options.team_feishu {
        crate::team_iam::configure_feishu_channel(&store, config).await?;
    }
    store
        .backfill_session_workspace_bindings(&workspace_root)
        .await?;
    // Install authority independently of Docker. A supplied non-fenced store
    // without an explicit test authority is rejected rather than downgraded.
    if runtime_options.scoped_approval_handoff.is_none()
        && runtime_options.policy_tool_approval_handoff.is_none()
    {
        let ttl = zen_agent_domain::ApprovalTtlPolicy::new(600, 28_800, 86_400)?;
        {
            let authority = store.v0200_approval_authority_store(ttl.clone()).await?;
            let authority: Arc<dyn zen_agent_ports::ApprovalAuthorityStorePort> =
                Arc::new(authority);
            runtime_options.scoped_approval_handoff = Some(Arc::new(
                crate::app::scoped_approval_handoff::ScopedApprovalHandoff::new(
                    authority.clone(),
                    ttl.clone(),
                ),
            ));
            runtime_options.policy_tool_approval_handoff =
                Some(Arc::new(PolicyToolApprovalHandoff::new(authority, ttl)));
        }
    }
    if let (Some(policy), Some(handoff)) = (
        team_policy.as_ref(),
        runtime_options.policy_tool_approval_handoff.as_ref(),
    ) {
        runtime_options.policy_tool_approval_handoff = Some(Arc::new(
            handoff
                .as_ref()
                .clone()
                .with_policy_revision(policy.revision()),
        ));
    }
    if runtime_options.team_feishu.is_some() {
        let config = zen_agent_ports::ChannelStorePort::get_feishu_channel_config_by_adapter_id(
            &store,
            "feishu.default",
        )
        .await?
        .ok_or_else(|| anyhow::anyhow!("approval.card.config_missing"))?;
        let transport = match runtime_options.im_approval_card_transport.clone() {
            Some(transport) => transport,
            None => Arc::new(zen_agent_adapters::FeishuApprovalCardTransport::new(
                config.clone(),
                zen_agent_adapters::FeishuOutboundTransport::new(
                    zen_agent_adapters::EnvFeishuOutboundSecretResolver,
                    zen_agent_adapters::BoundedFeishuHttpClient::new()?,
                ),
            )),
        };
        let authority = runtime_options
            .policy_tool_approval_handoff
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("approval.card.authority_missing"))?
            .authority();
        runtime_options.approval_cards = Some(Arc::new(
            crate::team_approval_cards::TeamApprovalCards::new(
                Arc::new(store.clone()),
                authority,
                transport,
                config,
            ),
        ));
    }
    let tool_executor = crate::mobile_access::dispatch::SharedToolExecutor(
        match runtime_options.result_admission.clone() {
            Some(config) => Arc::new(
                zen_agent_adapters::mobile_access::admission::AdmittingMcpExecutor::new(
                    Arc::new(tool_executor),
                    config.bindings,
                    config.admission,
                )?
                .with_execution_gate(config.execution_gate),
            ),
            None => Arc::new(tool_executor),
        },
    );
    let session_programs = if runtime_options.session_workspace.is_some() {
        tool_registry
            .list_tools(zen_agent_ports::ToolSpecQuery::all())
            .await?
            .into_iter()
            .filter(|tool| {
                matches!(
                    tool.backend,
                    zen_agent_domain::ToolBackend::LocalPluginExecutable
                        | zen_agent_domain::ToolBackend::LocalSkillExecutable
                )
            })
            .map(|tool| tool.name)
            .collect()
    } else {
        std::collections::BTreeSet::new()
    };
    let tool_registry = TeamPolicyToolRegistry {
        inner: tool_registry,
        policy: team_policy.clone(),
    };
    if runtime_options.team_enforced || runtime_options.team_feishu.is_some() {
        // Reconcile persisted evidence before task recovery. Failure preserves
        // the original reservation and denies new admission for that owner;
        // do not prevent physical revocation stops or other users' recovery.
        if store.reconcile_team_token_usage(100).await.is_err() {
            tracing::warn!(reason_code = "team.tokens.recovery_pending");
        }
    }
    let repos = StorageRepos::from_sqlite_store(&store);
    let retrieval_state = crate::retrieval::runtime::RetrievalState::default()
        .with_run_store(Arc::new(store.clone()));
    zen_agent_ports::ResearchRunStorePort::recover_research_runs(
        &store,
        time::OffsetDateTime::now_utc(),
    )
    .await?;
    if let Some(run_store) = &retrieval_state.run_store {
        run_store
            .clean_research_evidence(time::OffsetDateTime::now_utc())
            .await?;
        let cleanup_store = Arc::downgrade(run_store);
        tokio::spawn(async move {
            let mut ticks = tokio::time::interval(std::time::Duration::from_secs(3600));
            ticks.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            ticks.tick().await;
            loop {
                ticks.tick().await;
                let Some(store) = cleanup_store.upgrade() else {
                    break;
                };
                if store
                    .clean_research_evidence(time::OffsetDateTime::now_utc())
                    .await
                    .is_err()
                {
                    tracing::warn!(
                        reason_code = "research.state_unavailable",
                        "research evidence cleanup failed"
                    );
                }
            }
        });
    }
    runtime_options.retrieval_state = Some(
        if runtime_options
            .web_retrieval
            .as_ref()
            .and_then(|r| r.snapshot())
            .is_some()
        {
            let retrieval_state = retrieval_state.with_research_store(Arc::new(store.clone()));
            retrieval_state.recover_web_research_budget(&store).await?;
            retrieval_state
        } else {
            retrieval_state
        },
    );
    let adapters = RuntimeAdapters {
        tool_registry: Arc::new(tool_registry),
        tool_executor: Arc::new(tool_executor),
        prompt_guard: Arc::new(BuiltinPromptInjectionGuard),
        tool_output_compactor: Arc::new(BuiltinToolOutputCompactor),
        chat_model: Arc::new(chat_model),
        policy: Arc::new(RuntimeToolPolicy {
            inner: StaticPersonalPolicyEvaluator::new(),
            team: team_policy,
            admit_constrained_fixture: runtime_options.constrained_process_descriptor.is_some(),
            session_programs,
        }),
        sandbox_profiles: Arc::new(StaticSandboxProfileCatalog::standard()),
        extensions: Arc::new(extension_catalog),
    };
    let bootstrap = RuntimeBootstrapContext {
        workspace_root,
        session_tool_budget_limit,
        skill_attachment_policy_source: SkillAttachmentPolicySource::default(),
        runtime_options,
        memory_vector_index: None,
    };
    let architecture = build_runtime_architecture(repos, adapters, bootstrap);
    architecture
        .task_service()
        .reconcile_policy_tool_claims(256)
        .await?;
    Ok(architecture)
}

fn apply_sqlite_store_option_defaults(
    runtime_options: &mut RuntimeOptions,
    store: &SqliteRuntimeStateStore,
) {
    let shared = Arc::new(store.clone());
    runtime_options.subagent_runs = Some(shared.clone());
    if runtime_options.program_run_store.is_none() {
        let program_run_store: Arc<dyn zen_agent_ports::ProgramRunStorePort> = shared.clone();
        runtime_options.program_run_store = Some(program_run_store);
    }
    if runtime_options.team_stores.is_none() {
        runtime_options.team_stores = Some(zen_agent_ports::TeamWorkspaceStoreBundle::from_store(
            shared.clone(),
        ));
    }
    if runtime_options.team_knowledge_store.is_none() {
        runtime_options.team_knowledge_store = Some(shared.clone());
    }
    if runtime_options.calibration_store.is_none() {
        runtime_options.calibration_store = Some(shared.clone());
    }
    if runtime_options.external_source_trust_policy_store.is_none() {
        runtime_options.external_source_trust_policy_store = Some(shared.clone());
    }
    if runtime_options.frontier_runtime_policy_store.is_none() {
        runtime_options.frontier_runtime_policy_store = Some(shared.clone());
    }
    if runtime_options.executable_source_lifecycle_store.is_none() {
        runtime_options.executable_source_lifecycle_store = Some(shared.clone());
    }
    if runtime_options.mcp_operator_store.is_none() {
        runtime_options.mcp_operator_store = Some(shared.clone());
    }
    if runtime_options.mcp_registry_store.is_none() {
        runtime_options.mcp_registry_store = Some(shared.clone());
    }
    if runtime_options.mcp_config_store.is_none() {
        runtime_options.mcp_config_store = Some(shared.clone());
    }
    if runtime_options.mcp_tool_grant_store.is_none() {
        runtime_options.mcp_tool_grant_store = Some(shared.clone());
    }
    if runtime_options.session_skill_deps.is_none() {
        runtime_options.session_skill_deps = Some(SessionSkillRuntimePorts::from_store(shared));
    }
}

/// Emits one `program.run.unknown` audit event per run that the startup
/// reconciliation converted to `FINISHED / outcome_unknown`.
///
/// The fenced store reconciles leftover `STARTED` rows while it opens; the
/// converted records are drained here exactly once, so a fresh database emits
/// nothing and rebuilding the architecture cannot duplicate the audit. The
/// program's registered `reconcile_subcommand` becomes `next_read`; a program
/// that is no longer registered is still audited, but `next_read` is `null`.
async fn emit_startup_program_run_unknown_events(
    store: &SqliteRuntimeStateStore,
    program_registry: &Option<Arc<dyn zen_agent_ports::ProgramRegistryPort>>,
) {
    let reconciled = store.take_startup_reconciled_runs().await;
    for record in reconciled {
        let program = match program_registry.as_ref() {
            Some(registry) => registry
                .get_program(&record.program_id)
                .await
                .ok()
                .flatten(),
            None => None,
        };
        let next_read = program
            .as_ref()
            .and_then(|item| item.reconcile_subcommand.clone());
        if record.link_json.is_none() {
            let schema_version = program
                .as_ref()
                .and_then(|item| item.link_schema_version.clone())
                .unwrap_or_else(|| "zen.program.link/v1".to_owned());
            let link = zen_agent_domain::ProgramRunLink {
                schema_version,
                intent_id: record.intent_id.clone(),
                zen_session_id: record.session_id.clone(),
                workspace_ref: record.workspace_id.clone(),
                fields: std::collections::BTreeMap::new(),
                last_observation: zen_agent_domain::ProgramOutcome::OutcomeUnknown
                    .as_str()
                    .to_owned(),
                next_read: next_read.clone(),
                unresolved_fields: Vec::new(),
                last_recovery_run_id: None,
            };
            match serde_json::to_string(&link) {
                Ok(link_json) => {
                    if let Err(error) =
                        zen_agent_ports::ProgramRunStorePort::update_prior_link_recovery(
                            store,
                            &record.run_id,
                            &link_json,
                        )
                        .await
                    {
                        tracing::warn!(
                            run_id = %record.run_id,
                            reason_code = %error,
                            "failed to backfill link_json for startup-reconciled program run"
                        );
                    }
                }
                Err(error) => {
                    tracing::warn!(
                        run_id = %record.run_id,
                        reason_code = %error,
                        "failed to serialize startup-reconciled link_json"
                    );
                }
            }
        }
        let Ok(session_id) = uuid::Uuid::parse_str(&record.session_id) else {
            tracing::warn!(
                run_id = %record.run_id,
                "startup-reconciled program run has a non-uuid session id"
            );
            continue;
        };
        let payload_json = serde_json::json!({
            "run_id": &record.run_id,
            "workspace_id": &record.workspace_id,
            "session_id": &record.session_id,
            "program_id": &record.program_id,
            "subcommand": &record.subcommand,
            "classification": record.classification.as_str(),
            "intent_id": &record.intent_id,
            "started_at": &record.started_at,
            "finished_at": &record.finished_at,
            "outcome": record.outcome.map(|outcome| outcome.as_str()),
            "reason_code": "program.run.startup_reconciled",
            "next_read": next_read,
        })
        .to_string();
        let event = zen_agent_domain::RuntimeEventRecord {
            event_id: zen_agent_domain::RuntimeEventId(uuid::Uuid::new_v4()),
            session_id: zen_agent_domain::SessionId(session_id),
            sequence_no: 0,
            event_kind: zen_agent_domain::RuntimeEventKind::ProgramRunUnknown,
            payload_json,
            recorded_at: time::OffsetDateTime::now_utc(),
        };
        if let Err(error) = store.append_event(event).await {
            tracing::warn!(
                run_id = %record.run_id,
                reason_code = %error,
                "failed to audit a startup-reconciled program run"
            );
        }
    }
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

struct EmptyWorkspaceFrontierRuntimePolicyStore;

#[async_trait::async_trait]
impl WorkspaceFrontierRuntimePolicyStorePort for EmptyWorkspaceFrontierRuntimePolicyStore {
    async fn upsert_workspace_frontier_runtime_policy_override(
        &self,
        _workspace_id: String,
        _override_policy: zen_agent_domain::FrontierRuntimePolicyOverride,
        _rollback_owner_note: String,
        _updated_at: time::OffsetDateTime,
    ) -> anyhow::Result<zen_agent_ports::WorkspaceFrontierRuntimePolicyOverrideRecord> {
        Err(anyhow::anyhow!(
            "frontier runtime policy store is not configured"
        ))
    }

    async fn get_workspace_frontier_runtime_policy_override(
        &self,
        _workspace_id: &str,
    ) -> anyhow::Result<Option<zen_agent_ports::WorkspaceFrontierRuntimePolicyEnvelope>> {
        Ok(None)
    }

    async fn clear_workspace_frontier_runtime_policy_override(
        &self,
        _workspace_id: &str,
    ) -> anyhow::Result<()> {
        Err(anyhow::anyhow!(
            "frontier runtime policy store is not configured"
        ))
    }
}

#[allow(dead_code)] // optional accessor for layered runtime hosts
pub(crate) trait RuntimeArchitectureSource {
    fn runtime_architecture(&self) -> &RuntimeArchitecture;
}

/// Explicit core runtime storage ports grouped by domain rather than positional generics.
#[derive(Clone)]
pub(crate) struct CoreRuntimeRepos {
    pub sessions: Arc<dyn SessionStorePort>,
    pub interactions: Arc<dyn zen_agent_ports::TurnInteractionStorePort>,
    pub runtime_events: Arc<dyn RuntimeEventStorePort>,
    pub tasks: Arc<dyn TaskStorePort>,
    pub task_graphs: Arc<dyn TaskGraphRuntimeStore>,
    pub task_events: Arc<dyn TaskEventStorePort>,
    pub tool_calls: Arc<dyn ToolCallStorePort>,
    pub approvals: Arc<dyn LegacyApprovalHistoryReader>,
    pub remembered_approval_revoker: Arc<dyn zen_agent_ports::RememberedApprovalRevokerPort>,
    pub background_jobs: Arc<dyn BackgroundJobStorePort>,
    pub budget: Arc<dyn BudgetLedgerPort>,
}

/// Explicit memory and context-reduction storage ports.
/// Semantic memory / vector index remains independently injected via `RuntimeOptions` / `RuntimeBootstrapContext`.
#[derive(Clone)]
pub(crate) struct MemoryAndContextRepos {
    pub memories: Arc<dyn MemoryStorePort>,
    pub memory_evidence: Arc<dyn MemoryEvidenceStorePort>,
    pub memory_deposition: Arc<dyn MemoryDepositionStorePort>,
    pub context_guard: Arc<dyn ContextGuardStorePort>,
    pub context_projections: Arc<dyn ContextProjectionStorePort>,
    pub workspace_reduction_policy: Arc<dyn WorkspaceReductionPolicyStorePort>,
    pub reduction_metrics: Arc<dyn ReductionMetricsStorePort>,
    pub canary_promotion: Arc<dyn CanaryPromotionStorePort>,
}

/// Explicit learning, profile, and skill-registry storage ports.
#[derive(Clone)]
pub(crate) struct LearningAndSkillRepos {
    pub experiences: Arc<dyn ExperienceRecordStorePort + Send + Sync>,
    pub learning_intents: Arc<dyn LearningIntentStorePort + Send + Sync>,
    pub profiles: Arc<dyn ProfileFactStorePort>,
    pub skill_candidates: Arc<dyn SkillCandidateStorePort>,
    pub skill_registry: Arc<dyn SkillRegistryStorePort>,
    pub skill_effectiveness_feedback: Arc<dyn SkillEffectivenessFeedbackStorePort>,
    pub skill_package_state: Arc<dyn SkillPackageStateStorePort>,
}

/// Explicit channel, gateway, stewardship, and autonomy storage ports.
#[derive(Clone)]
pub(crate) struct ChannelAndStewardshipRepos {
    pub gateway_bindings: Arc<dyn GatewayBindingStorePort>,
    pub channels: Arc<dyn ChannelStorePort>,
    pub channel_pairings: Arc<dyn ChannelPairingStorePort>,
    pub channel_traces: Arc<dyn ChannelTraceStorePort>,
    pub channel_delivery_governance: Arc<dyn ChannelDeliveryGovernanceStatePort>,
    pub stewardship: Arc<dyn StewardshipStorePort>,
    pub autonomy: Arc<dyn AutonomyStorePort>,
}

/// Explicit grouped storage dependencies for runtime composition.
/// Keeps every port independently substitutable without introducing an omnibus storage super-trait.
#[derive(Clone)]
pub(crate) struct StorageRepos {
    pub core: CoreRuntimeRepos,
    pub memory_and_context: MemoryAndContextRepos,
    pub learning_and_skills: LearningAndSkillRepos,
    pub channel_and_stewardship: ChannelAndStewardshipRepos,
}

impl StorageRepos {
    pub(crate) fn from_sqlite_store(store: &SqliteRuntimeStateStore) -> Self {
        let shared = Arc::new(store.clone());
        let legacy_history = Arc::new(zen_agent_adapters::SqliteLegacyApprovalHistory::from_store(
            store,
        ));
        let approvals: Arc<dyn LegacyApprovalHistoryReader> = legacy_history.clone();
        let remembered_approval_revoker: Arc<dyn zen_agent_ports::RememberedApprovalRevokerPort> =
            legacy_history;
        Self {
            core: CoreRuntimeRepos {
                sessions: shared.clone(),
                interactions: shared.clone(),
                runtime_events: shared.clone(),
                tasks: shared.clone(),
                task_graphs: shared.clone(),
                task_events: shared.clone(),
                tool_calls: shared.clone(),
                approvals,
                remembered_approval_revoker,
                background_jobs: shared.clone(),
                budget: shared.clone(),
            },
            memory_and_context: MemoryAndContextRepos {
                memories: shared.clone(),
                memory_evidence: shared.clone(),
                memory_deposition: shared.clone(),
                context_guard: shared.clone(),
                context_projections: shared.clone(),
                workspace_reduction_policy: shared.clone(),
                reduction_metrics: shared.clone(),
                canary_promotion: shared.clone(),
            },
            learning_and_skills: LearningAndSkillRepos {
                experiences: shared.clone(),
                learning_intents: shared.clone(),
                profiles: shared.clone(),
                skill_candidates: shared.clone(),
                skill_registry: shared.clone(),
                skill_effectiveness_feedback: shared.clone(),
                skill_package_state: shared.clone(),
            },
            channel_and_stewardship: ChannelAndStewardshipRepos {
                gateway_bindings: shared.clone(),
                channels: shared.clone(),
                channel_pairings: shared.clone(),
                channel_traces: shared.clone(),
                channel_delivery_governance: shared.clone(),
                stewardship: shared.clone(),
                autonomy: shared,
            },
        }
    }
}

/// Explicit non-storage runtime adapters (tooling, model, policy, sandbox, extensions).
#[derive(Clone)]
pub(crate) struct RuntimeAdapters {
    pub tool_registry: Arc<dyn ToolRegistryPort>,
    pub tool_executor: Arc<dyn ToolExecutorPort>,
    pub prompt_guard: Arc<dyn PromptGuardPort>,
    pub tool_output_compactor: Arc<dyn ToolOutputCompactorPort>,
    pub chat_model: Arc<dyn ChatModelPort>,
    pub policy: Arc<dyn PolicyEvaluatorPort>,
    pub sandbox_profiles: Arc<dyn SandboxProfileCatalogPort>,
    pub extensions: Arc<dyn ExtensionCatalogPort>,
}

/// Explicit runtime bootstrap configuration and optional independent accelerators.
pub(crate) struct RuntimeBootstrapContext {
    pub workspace_root: PathBuf,
    pub session_tool_budget_limit: PersonalBudgetLimit,
    pub skill_attachment_policy_source: SkillAttachmentPolicySource,
    pub runtime_options: RuntimeOptions,
    pub memory_vector_index: Option<Arc<dyn MemoryVectorIndexPort>>,
}

#[cfg(not(feature = "channels"))]
struct EmptyChannelTransportRegistry;

#[cfg(not(feature = "channels"))]
#[async_trait::async_trait]
impl zen_agent_ports::ChannelTransportRegistryPort for EmptyChannelTransportRegistry {
    async fn resolve_adapter(
        &self,
        adapter_id: &str,
    ) -> anyhow::Result<Arc<dyn zen_agent_ports::ChannelAdapterPort>> {
        anyhow::bail!(
            "channel transport adapter `{adapter_id}` unavailable without `channels` feature"
        )
    }

    async fn resolve_inbound_transport(
        &self,
        _adapter_id: &str,
    ) -> anyhow::Result<Option<zen_agent_ports::ChannelInboundHandle>> {
        Ok(None)
    }

    async fn resolve_outbound_transport(
        &self,
        _adapter_id: &str,
    ) -> anyhow::Result<Option<zen_agent_ports::ChannelOutboundHandle>> {
        Ok(None)
    }

    async fn resolve_check_transport(
        &self,
        _adapter_id: &str,
    ) -> anyhow::Result<Option<zen_agent_ports::ChannelCheckHandle>> {
        Ok(None)
    }

    async fn resolve_stream_transport(
        &self,
        _adapter_id: &str,
    ) -> anyhow::Result<Option<zen_agent_ports::ChannelStreamHandle>> {
        Ok(None)
    }

    async fn stream_capability(
        &self,
        adapter_id: &str,
    ) -> anyhow::Result<zen_agent_ports::ChannelStreamCapability> {
        Ok(zen_agent_ports::ChannelStreamCapability {
            adapter_id: adapter_id.to_owned(),
            supported: false,
            supports_abandon_draft: false,
            stream_update_interval_ms: 0,
            stream_min_chars_delta: 0,
            reason_code: "channel.channels_feature_disabled".to_owned(),
            redaction_marker: zen_agent_ports::CHANNEL_STREAM_DELIVERY_REDACTION_MARKER.to_owned(),
        })
    }

    async fn diagnose_adapter(
        &self,
        adapter_id: &str,
    ) -> anyhow::Result<zen_agent_ports::ChannelTransportRegistryDiagnostic> {
        Ok(zen_agent_ports::ChannelTransportRegistryDiagnostic {
            adapter_id: adapter_id.to_owned(),
            adapter_kind: "disabled".to_owned(),
            adapter_resolved: false,
            inbound_supported: false,
            outbound_supported: false,
            check_supported: false,
            stream_supported: false,
            stream_reason_code: "channel.channels_feature_disabled".to_owned(),
            reason_code: "channel.channels_feature_disabled".to_owned(),
            redaction_marker: zen_agent_ports::CHANNEL_TRANSPORT_REGISTRY_REDACTION_MARKER
                .to_owned(),
        })
    }
}

pub(crate) fn build_runtime_architecture(
    repos: StorageRepos,
    mut adapters: RuntimeAdapters,
    bootstrap: RuntimeBootstrapContext,
) -> RuntimeArchitecture {
    let RuntimeBootstrapContext {
        workspace_root,
        session_tool_budget_limit,
        skill_attachment_policy_source,
        runtime_options,
        memory_vector_index,
    } = bootstrap;
    let channel_transport_registry: Arc<dyn zen_agent_ports::ChannelTransportRegistryPort> =
        runtime_options
            .channel_transport_registry
            .clone()
            .unwrap_or_else(|| {
                #[cfg(feature = "channels")]
                {
                    Arc::new(zen_agent_channel_composition::ChannelTransportRegistry::default())
                }
                #[cfg(not(feature = "channels"))]
                {
                    Arc::new(EmptyChannelTransportRegistry)
                }
            });
    let frontier_runtime_policy = runtime_options
        .frontier_runtime_policy_store
        .clone()
        .unwrap_or_else(|| Arc::new(EmptyWorkspaceFrontierRuntimePolicyStore));
    let session_skill_deps = runtime_options
        .session_skill_deps
        .clone()
        .expect("runtime session skill dependencies must be configured");
    let calibration: Arc<dyn CalibrationStorePort> = runtime_options
        .calibration_store
        .clone()
        .unwrap_or_else(|| Arc::new(UnavailableCalibrationStore));
    let memory_vector_index = runtime_options
        .semantic_memory
        .as_ref()
        .map(|deps| deps.index.clone())
        .or(memory_vector_index);
    adapters.prompt_guard = runtime_options
        .prompt_guard
        .clone()
        .unwrap_or(adapters.prompt_guard);

    RuntimeArchitecture::new(
        repos,
        adapters,
        RuntimeServicePorts {
            session_skills: session_skill_deps,
            calibration,
            frontier_runtime_policy,
            memory_vector_index,
            channel_transport_registry,
        },
        runtime_options,
        skill_attachment_policy_source,
        workspace_root,
        session_tool_budget_limit,
    )
}

#[cfg(test)]
mod m6_fixture_registry_tests {
    use super::*;

    #[tokio::test]
    async fn runtime_registry_exposes_fixture_only_when_descriptor_is_registered() {
        let default = tool_registry_for_runtime(false, false);
        assert!(default
            .get_tool("constrained.snapshot.test")
            .await
            .unwrap()
            .is_none());

        let fixture = tool_registry_for_runtime(false, true);
        assert!(fixture
            .get_tool("constrained.snapshot.test")
            .await
            .unwrap()
            .is_some());
    }
}

#[cfg(test)]
mod t4_dependency_composition_tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::time::Instant;
    use tokio_util::sync::CancellationToken;

    struct MinimalEmbeddingPort {
        identity: zen_agent_domain::EmbeddingIdentity,
        healthy: AtomicBool,
        calls: AtomicUsize,
    }

    impl MinimalEmbeddingPort {
        fn new(healthy: bool) -> Self {
            Self {
                identity: zen_agent_domain::EmbeddingIdentity {
                    model_id: "m2-t4-fixture".into(),
                    model_revision: "a".repeat(40),
                    weights_sha256: "b".repeat(64),
                    tokenizer_sha256: "c".repeat(64),
                    dimensions: 384,
                    preprocessing_revision: 1,
                    chunk_revision: 1,
                    pooling_revision: 1,
                    runtime_revision: "fixture-1".into(),
                },
                healthy: AtomicBool::new(healthy),
                calls: AtomicUsize::new(0),
            }
        }
    }

    #[async_trait]
    impl zen_agent_ports::EmbeddingPort for MinimalEmbeddingPort {
        fn identity(&self) -> &zen_agent_domain::EmbeddingIdentity {
            &self.identity
        }

        fn is_available(&self) -> bool {
            self.healthy.load(Ordering::SeqCst)
        }

        fn chunk_passage(
            &self,
            text: &str,
        ) -> anyhow::Result<Vec<zen_agent_domain::EmbeddingChunk>> {
            Ok(vec![zen_agent_domain::EmbeddingChunk {
                text: text.to_owned(),
                start_byte: 0,
                end_byte: text.len() as u32,
            }])
        }

        async fn embed(
            &self,
            request: zen_agent_domain::EmbeddingRequest,
            _deadline: Instant,
            _cancel: CancellationToken,
        ) -> anyhow::Result<zen_agent_domain::EmbeddingBatch> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            anyhow::ensure!(self.is_available(), "semantic.unhealthy");
            Ok(zen_agent_domain::EmbeddingBatch {
                identity: self.identity.clone(),
                vectors: request
                    .texts
                    .iter()
                    .map(|text| {
                        let mut v = vec![0.0; 384];
                        v[usize::from(!text.contains("target") && !text.contains("deployment"))] =
                            1.0;
                        v
                    })
                    .collect(),
            })
        }

        async fn shutdown(&self, _deadline: Instant) -> anyhow::Result<()> {
            Ok(())
        }
    }

    #[tokio::test]
    async fn sqlite_only_runtime_runs_without_semantic_memory_index() -> anyhow::Result<()> {
        let app = RuntimeBuilder::sqlite_defaults().build().await?;
        assert!(app.architecture().options().semantic_memory.is_none());
        let session = app.session().start_session().await?;
        assert!(app
            .session()
            .get_session(session.session_id)
            .await?
            .is_some());
        Ok(())
    }

    #[tokio::test]
    async fn semantic_memory_enabled_and_unhealthy_degrades_without_touching_sqlite_storage(
    ) -> anyhow::Result<()> {
        use time::OffsetDateTime;
        use uuid::Uuid;
        use zen_agent_domain::{
            MemoryDepositionCandidate, MemoryDepositionKind, MemoryDepositionSource,
            MemoryDepositionState, MemoryId, MemoryImportanceSignal, MemoryImportanceTag,
            MemoryScope, MemoryVectorIndexScope, MemoryVectorIndexState, RuntimeEventId,
            RuntimeEventKind, RuntimeEventRecord, SessionId, UserId, VectorCandidateReadiness,
        };

        let dir = tempfile::tempdir()?;
        let db_path = dir.path().join("t4-semantic.sqlite3");
        let ttl = zen_agent_domain::ApprovalTtlPolicy::new(600, 28_800, 86_400)?;
        let store = Arc::new(SqliteRuntimeStateStore::connect_v0200_fenced(&db_path, ttl).await?);
        let embedding = Arc::new(MinimalEmbeddingPort::new(true));
        let calibration = zen_agent_domain::SemanticCalibration {
            identity_digest: embedding.identity.fingerprint(),
            revision: 3,
            knots: vec![(0, 0), (500_000, 0), (1_000_000, 1000)],
        };
        let index = Arc::new(crate::SemanticMemoryIndex::new(
            store.clone(),
            store.clone(),
            embedding.clone(),
            crate::SemanticRecallPolicy {
                enabled: true,
                calibration,
            },
        )?);
        let mut semantic = crate::RuntimeSemanticMemoryDeps::new(index.clone(), store.clone(), 1)
            .with_query_boundary(false, Some("t4-local-fixture".into()));
        semantic
            .admissions
            .push(crate::HybridRecallTriageEvidenceInput {
                workspace_id: "default".into(),
                readiness_snapshot_ref: Some("t4-quality-fixture".into()),
                enabled_at_unix_secs: OffsetDateTime::now_utc().unix_timestamp(),
                enabled_by: "t4-test-operator".into(),
                rollback_contact: "t4-test-operator".into(),
                note: None,
            });
        let app = RuntimeBuilder::sqlite_defaults()
            .with_workspace_root(dir.path().join("ws"))
            .with_sqlite_runtime_state_store(store.as_ref().clone())
            .with_semantic_memory_deps(semantic)
            .build()
            .await?;

        assert!(app.architecture().options().semantic_memory.is_some());
        assert!(index.is_available());
        let session = app.session().start_session().await?;
        assert_eq!(session.workspace_id, "default");

        // Seed real historical data sufficient for the production quality gate:
        // 50 memories, 5 committed tags, 100 miss samples and one accepted deposition.
        let mut memories = Vec::new();
        for n in 0..50 {
            let content = match n {
                0 => "target checklist".to_owned(),
                1 => "deployment procedure".to_owned(),
                _ => format!("archive entry {n}"),
            };
            let memory = app
                .memory()
                .remember_workspace_memory(
                    session.workspace_id.clone(),
                    format!("entry {n}"),
                    content,
                )
                .await?;
            if n < 5 {
                app.memory()
                    .override_memory_importance(
                        session.workspace_id.clone(),
                        memory.memory_id.clone(),
                        MemoryImportanceTag::High,
                        MemoryImportanceSignal::StableWorkspaceDecision,
                        "historical operator review".into(),
                    )
                    .await?;
            }
            memories.push(memory);
        }
        let session_id = SessionId(Uuid::parse_str(&session.session_id)?);
        for _ in 0..100 {
            store
                .append_event(RuntimeEventRecord {
                    event_id: RuntimeEventId(Uuid::new_v4()),
                    session_id: session_id.clone(),
                    sequence_no: 0,
                    event_kind: RuntimeEventKind::ToolCallCompleted,
                    payload_json: serde_json::json!({
                        "tool_name": "memory.recall_on_demand",
                        "output_json": serde_json::json!({
                            "state": "skipped", "adapter_path": "keyword_fallback",
                            "selected_count": 0, "zero_match_bucket": "below_min_score",
                        }).to_string(),
                    })
                    .to_string(),
                    recorded_at: OffsetDateTime::now_utc(),
                })
                .await?;
        }
        let mut candidate = MemoryDepositionCandidate::new(
            session.workspace_id.clone(),
            MemoryScope::Workspace,
            MemoryDepositionKind::Decision,
            MemoryDepositionSource::ToolOutcome,
            String::new(),
            "target checklist".into(),
            "target checklist".into(),
            "high".into(),
            OffsetDateTime::now_utc(),
        )?;
        candidate.state = MemoryDepositionState::Accepted;
        candidate.accepted_memory_id = Some(MemoryId(Uuid::parse_str(&memories[0].memory_id)?));
        store.persist_memory_deposition_candidate(candidate).await?;
        assert_eq!(
            app.memory()
                .inspect_memory_quality(&session.workspace_id)
                .await?
                .vector_candidate_readiness,
            VectorCandidateReadiness::CandidateReady,
        );
        let scope = MemoryVectorIndexScope::new(
            UserId::local_single_user(),
            session.workspace_id.clone(),
            vec![MemoryScope::Workspace],
        )?;
        assert_eq!(index.rebuild_committed_memory_vectors(&scope).await?, 50);
        assert_eq!(
            index.inspect_memory_vector_index(&scope).await?,
            MemoryVectorIndexState::Ready
        );
        let input = crate::MemoryOnDemandRecallInput {
            workspace_id: session.workspace_id.clone(),
            session_id: Some(session.session_id.clone()),
            query_text: "target".into(),
            scopes: vec!["WORKSPACE".into()],
            limit: 5,
            min_score: Some(1),
            external_scope: None,
            char_budget: 8192,
        };
        let before_query = embedding.calls.load(Ordering::SeqCst);
        let healthy = app.memory().recall_memory_on_demand(input.clone()).await?;
        assert_eq!(healthy.adapter_path, "hybrid_vector_fts");
        assert_eq!(healthy.degraded_reason, None);
        assert_eq!(embedding.calls.load(Ordering::SeqCst), before_query + 1);
        assert!(
            healthy
                .citations
                .iter()
                .any(|c| c.memory_id == memories[1].memory_id),
            "healthy runtime must return the semantic-only deployment memory"
        );

        embedding.healthy.store(false, Ordering::SeqCst);
        let degraded = app.memory().recall_memory_on_demand(input).await?;
        assert_eq!(degraded.state, "ok");
        assert_eq!(degraded.adapter_path, "fts");
        assert_eq!(
            degraded.degraded_reason.as_deref(),
            Some("vector_index_unavailable")
        );
        assert_eq!(degraded.selected_count, 1);
        assert_eq!(degraded.citations[0].memory_id, memories[0].memory_id);
        assert_eq!(
            embedding.calls.load(Ordering::SeqCst),
            before_query + 1,
            "unavailable embedding must be rejected before inference"
        );
        assert!(app
            .session()
            .get_session(session.session_id)
            .await?
            .is_some());
        let later_session = app.session().start_session().await?;
        assert!(app
            .session()
            .get_session(later_session.session_id)
            .await?
            .is_some());
        let written = app
            .memory()
            .remember_workspace_memory(
                session.workspace_id,
                "after failure".into(),
                "SQLite writes remain available".into(),
            )
            .await?;
        assert!(store
            .get_memory(&MemoryId(Uuid::parse_str(&written.memory_id)?))
            .await?
            .is_some());
        Ok(())
    }

    struct NarrowProfileFactDouble {
        list_calls: Arc<std::sync::atomic::AtomicUsize>,
    }

    #[async_trait]
    impl ProfileFactStorePort for NarrowProfileFactDouble {
        async fn upsert_profile_fact(
            &self,
            fact: zen_agent_domain::ProfileFact,
        ) -> anyhow::Result<zen_agent_domain::ProfileFact> {
            Ok(fact)
        }

        async fn get_profile_fact(
            &self,
            _owner_id: &zen_agent_domain::UserId,
            _profile_fact_id: &zen_agent_domain::ProfileFactId,
        ) -> anyhow::Result<Option<zen_agent_domain::ProfileFact>> {
            Ok(None)
        }

        async fn get_profile_fact_by_key(
            &self,
            _owner_id: &zen_agent_domain::UserId,
            _profile_key: &str,
        ) -> anyhow::Result<Option<zen_agent_domain::ProfileFact>> {
            Ok(None)
        }

        async fn list_profile_facts(
            &self,
            _owner_id: &zen_agent_domain::UserId,
            _state: Option<zen_agent_domain::ProfileFactState>,
            _limit: usize,
        ) -> anyhow::Result<Vec<zen_agent_domain::ProfileFact>> {
            self.list_calls.fetch_add(1, Ordering::SeqCst);
            Ok(Vec::new())
        }

        async fn list_active_profile_facts_for_context(
            &self,
            _owner_id: &zen_agent_domain::UserId,
            _workspace_id: &str,
            _limit: usize,
        ) -> anyhow::Result<Vec<zen_agent_domain::ProfileFact>> {
            Ok(Vec::new())
        }

        async fn disable_profile_fact(
            &self,
            _owner_id: &zen_agent_domain::UserId,
            _profile_fact_id: &zen_agent_domain::ProfileFactId,
            _reason: String,
        ) -> anyhow::Result<Option<zen_agent_domain::ProfileFact>> {
            Ok(None)
        }

        async fn reset_profile_facts(
            &self,
            _owner_id: &zen_agent_domain::UserId,
        ) -> anyhow::Result<u64> {
            Ok(0)
        }
    }

    #[tokio::test]
    async fn storage_repos_allows_swapping_single_narrow_port_without_omnibus_trait(
    ) -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        let db_url = format!(
            "sqlite://{}",
            dir.path()
                .join("narrow-swap.sqlite3")
                .to_string_lossy()
                .replace('\\', "/")
        );
        let store = SqliteRuntimeStateStore::connect(&db_url).await?;
        let list_calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let mut repos = StorageRepos::from_sqlite_store(&store);
        repos.learning_and_skills.profiles = Arc::new(NarrowProfileFactDouble {
            list_calls: list_calls.clone(),
        });

        let mut runtime_options = RuntimeOptions::default();
        apply_sqlite_store_option_defaults(&mut runtime_options, &store);
        let architecture = build_runtime_architecture(
            repos,
            RuntimeAdapters {
                tool_registry: Arc::new(StaticToolRegistry::for_v0_17_m2_with_skill_discovery(
                    false,
                )),
                tool_executor: Arc::new(NativeAndLegacyToolExecutor::for_p4_m3()),
                prompt_guard: Arc::new(BuiltinPromptInjectionGuard),
                tool_output_compactor: Arc::new(BuiltinToolOutputCompactor),
                chat_model: Arc::new(StubChatModel),
                policy: Arc::new(StaticPersonalPolicyEvaluator::new()),
                sandbox_profiles: Arc::new(StaticSandboxProfileCatalog::standard()),
                extensions: Arc::new(StaticExtensionCatalog::for_p5_m1()),
            },
            RuntimeBootstrapContext {
                workspace_root: dir.path().join("ws"),
                session_tool_budget_limit: PersonalBudgetLimit::unlimited_session(),
                skill_attachment_policy_source: SkillAttachmentPolicySource::default(),
                runtime_options,
                memory_vector_index: None,
            },
        );
        let app = ZenAgentApp::from_architecture(architecture);
        let facts = app.learning().list_profile_facts(None, 10).await?;
        assert!(facts.is_empty());
        assert_eq!(list_calls.load(Ordering::SeqCst), 1);
        Ok(())
    }

    #[test]
    fn adapters_crate_has_no_dependency_on_app_crate() {
        let manifest_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let adapters_toml =
            std::fs::read_to_string(manifest_dir.join("../zen-agent-adapters/Cargo.toml"))
                .expect("read zen-agent-adapters Cargo.toml");
        assert!(
            !adapters_toml.contains("zen-agent-app"),
            "zen-agent-adapters must never depend on zen-agent-app"
        );
    }

    #[test]
    fn runtime_builder_uses_explicit_dependency_groups_without_24_generic_positional_wiring() {
        let manifest_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let builder_src = std::fs::read_to_string(manifest_dir.join("src/app/runtime_builder.rs"))
            .expect("read runtime_builder.rs")
            .replace("\r\n", "\n");
        let prod = builder_src
            .split("#[cfg(test)]")
            .next()
            .unwrap_or(&builder_src);

        for required in [
            "pub(crate) struct CoreRuntimeRepos",
            "pub(crate) struct MemoryAndContextRepos",
            "pub(crate) struct LearningAndSkillRepos",
            "pub(crate) struct ChannelAndStewardshipRepos",
            "pub(crate) struct StorageRepos",
            "pub(crate) struct RuntimeAdapters",
            "pub(crate) struct RuntimeBootstrapContext",
            "pub(crate) fn build_runtime_architecture(\n    repos: StorageRepos,",
        ] {
            assert!(
                prod.contains(required),
                "runtime_builder.rs must define explicit dependency group: {required}"
            );
        }

        assert!(
            !prod.contains("fn build_budgeted_sqlite_runtime_architecture("),
            "redundant build_budgeted_sqlite_runtime_architecture wrapper must be retired"
        );

        let memory_repos = prod
            .split("pub(crate) struct MemoryAndContextRepos")
            .nth(1)
            .and_then(|tail| tail.split('}').next())
            .expect("MemoryAndContextRepos body");
        assert!(
            !memory_repos.contains("memory_vector_index")
                && !memory_repos.contains("semantic_memory"),
            "MemoryAndContextRepos must keep semantic memory / vector index independently injected"
        );

        let test_builder_src = std::fs::read_to_string(
            manifest_dir.join("src/app/test_support/runtime_test_builder.rs"),
        )
        .expect("read runtime_test_builder.rs");
        assert!(
            test_builder_src.contains("StorageRepos::from_sqlite_store("),
            "RuntimeTestBuilder fault-injection fixtures must compose via StorageRepos::from_sqlite_store"
        );
    }
}

#[cfg(test)]
mod program_run_startup_audit_tests {
    use super::*;
    use time::OffsetDateTime;
    use uuid::Uuid;
    use zen_agent_domain::{
        ProgramRunRecord, ProgramRunState, ProgramSubcommandClass, RuntimeEventKind,
        SecurityDigest, SessionId, SessionLifecycleState, SessionRecord, UserId,
    };
    use zen_agent_ports::{ProgramRunStorePort, RuntimeEventStorePort, SessionStorePort};

    fn test_digest(fill: char) -> SecurityDigest {
        SecurityDigest::parse(format!("sha256:{}", fill.to_string().repeat(64))).unwrap()
    }

    fn started_run(session_id: &SessionId) -> ProgramRunRecord {
        ProgramRunRecord {
            run_id: "run-t8-startup-audit".to_owned(),
            workspace_id: "ws-t8-startup".to_owned(),
            session_id: session_id.0.to_string(),
            task_id: Uuid::new_v4().to_string(),
            program_id: "anim".to_owned(),
            registry_digest: test_digest('a'),
            subcommand: "shot generate".to_owned(),
            classification: ProgramSubcommandClass::Write,
            argv_json: "[\"--json\",\"shot\",\"generate\"]".to_owned(),
            argv_digest: test_digest('b'),
            intent_id: "intent-t8-startup".to_owned(),
            recovery_of: None,
            state: ProgramRunState::Started,
            outcome: None,
            exit_code: None,
            elapsed_ms: None,
            link_json: None,
            handle_id: None,
            artifact_refs_json: None,
            started_at: "2026-12-14T00:00:00Z".to_owned(),
            finished_at: None,
        }
    }

    async fn seeded_session(
        store: &SqliteRuntimeStateStore,
        root: &std::path::Path,
    ) -> anyhow::Result<SessionId> {
        let now = OffsetDateTime::now_utc();
        let session = store
            .create_session(SessionRecord {
                owner_id: UserId::local_single_user(),
                project_id: None,
                repository_binding_id: None,
                repository_binding_version: None,
                base_sha: None,
                head_branch: None,
                session_id: SessionId(Uuid::new_v4()),
                workspace_id: "ws-t8-startup".to_owned(),
                authorization_root: root.to_path_buf(),
                working_directory: root.to_path_buf(),
                lifecycle_state: SessionLifecycleState::Idle,
                created_at: now,
                updated_at: now,
            })
            .await?;
        Ok(session.session_id)
    }

    async fn fenced_store(path: &std::path::Path) -> anyhow::Result<SqliteRuntimeStateStore> {
        let ttl = zen_agent_domain::ApprovalTtlPolicy::new(600, 28_800, 86_400)?;
        SqliteRuntimeStateStore::connect_v0200_fenced(path, ttl).await
    }

    async fn unknown_run_events(
        store: &SqliteRuntimeStateStore,
        session_id: &SessionId,
    ) -> anyhow::Result<Vec<zen_agent_domain::RuntimeEventRecord>> {
        Ok(store
            .list_session_events(session_id)
            .await?
            .into_iter()
            .filter(|event| event.event_kind == RuntimeEventKind::ProgramRunUnknown)
            .collect())
    }

    #[tokio::test]
    async fn startup_reconciled_run_is_audited_once_and_a_fresh_start_stays_silent(
    ) -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        let db_path = dir.path().join("t8-startup-audit.sqlite3");
        let first = fenced_store(&db_path).await?;
        let session_id = seeded_session(&first, dir.path()).await?;
        first.insert_started(started_run(&session_id)).await?;
        // Dropping the owning store models a process that ended without closing
        // its run: the row stays STARTED and becomes a startup orphan.
        drop(first);

        // Reopening reconciles the orphan to FINISHED / outcome_unknown and
        // retains it once for the runtime builder's audit hand-off.
        let reopened = fenced_store(&db_path).await?;
        let _app = RuntimeBuilder::sqlite_defaults()
            .with_database_url(format!(
                "sqlite://{}",
                db_path.to_string_lossy().replace('\\', "/")
            ))
            .with_workspace_root(dir.path().join("workspace"))
            .with_sqlite_runtime_state_store(reopened.clone())
            .build()
            .await?;

        let events = unknown_run_events(&reopened, &session_id).await?;
        assert_eq!(
            events.len(),
            1,
            "runtime bootstrap must emit exactly one ProgramRunUnknown per converted run"
        );
        let payload: serde_json::Value = serde_json::from_str(&events[0].payload_json)?;
        assert_eq!(payload["run_id"], "run-t8-startup-audit");
        assert_eq!(payload["outcome"], "outcome_unknown");
        assert!(
            payload["next_read"].is_null(),
            "a no-longer-registered program must not invent next_read"
        );

        // The retained records are drained, so another startup pass is silent.
        emit_startup_program_run_unknown_events(&reopened, &None).await;
        assert_eq!(unknown_run_events(&reopened, &session_id).await?.len(), 1);

        // A fresh database has no converted rows and therefore no audit event.
        let fresh_path = dir.path().join("t8-fresh.sqlite3");
        let fresh = fenced_store(&fresh_path).await?;
        let fresh_session = seeded_session(&fresh, dir.path()).await?;
        emit_startup_program_run_unknown_events(&fresh, &None).await;
        assert!(
            unknown_run_events(&fresh, &fresh_session).await?.is_empty(),
            "a fresh start must not emit program.run.unknown"
        );
        Ok(())
    }

    /// A program that is still registered contributes its configured
    /// `reconcile_subcommand` as the audit payload's `next_read`; only an
    /// unregistered program degrades to `null`.
    #[tokio::test]
    async fn startup_audit_reports_registered_reconcile_subcommand_as_next_read(
    ) -> anyhow::Result<()> {
        use std::collections::BTreeMap;
        use std::sync::Arc;
        use zen_agent_adapters::InMemoryProgramRegistry;
        use zen_agent_domain::{
            ExecutionOrigin, ProgramContractSpec, ProgramRegistration, ProgramRegistrySnapshot,
        };

        let dir = tempfile::tempdir()?;
        let db_path = dir.path().join("t8-startup-audit-next-read.sqlite3");
        let first = fenced_store(&db_path).await?;
        let session_id = seeded_session(&first, dir.path()).await?;
        let mut run = started_run(&session_id);
        run.run_id = "run-t8-startup-audit-registered".to_owned();
        first.insert_started(run).await?;
        drop(first);

        let reopened = fenced_store(&db_path).await?;
        let registry: Arc<dyn zen_agent_ports::ProgramRegistryPort> =
            Arc::new(InMemoryProgramRegistry::new(ProgramRegistrySnapshot {
                registry_digest: test_digest('a'),
                programs: BTreeMap::from([(
                    "anim".to_owned(),
                    ProgramRegistration {
                        id: "anim".to_owned(),
                        display_name: "Animation CLI".to_owned(),
                        executable: "C:/tools/anim.exe".to_owned(),
                        executable_sha256: test_digest('c'),
                        cwd_relative: ".".to_owned(),
                        allowed_origins: vec![ExecutionOrigin::LocalInteractive],
                        config_dir: None,
                        timeout_secs: 30,
                        max_output_bytes: 65_536,
                        max_stdin_bytes: 4_096,
                        max_file_size_bytes: 16 * 1024 * 1024,
                        prepend_args: Vec::new(),
                        denied_flags: Vec::new(),
                        pass_env_allowlist: Vec::new(),
                        network: Vec::new(),
                        read_session_grant_allowed: true,
                        env: BTreeMap::new(),
                        secret_env: BTreeMap::new(),
                        subcommands: BTreeMap::from([(
                            "pipeline reconcile".to_owned(),
                            ProgramSubcommandClass::Read,
                        )]),
                        contract: ProgramContractSpec::default(),
                        exit_codes: BTreeMap::new(),
                        reconcile_subcommand: Some("pipeline reconcile".to_owned()),
                        recovery_subcommands: Vec::new(),
                        supports_idempotency_key: false,
                        link_schema_version: None,
                        link_fields: BTreeMap::new(),
                        async_allowed: false,
                        default_wait_secs: None,
                        offload_large_output: false,
                        output_inline_budget_bytes: 32 * 1024,
                        program_output_offload_max_bytes: 16 * 1024 * 1024,
                        trusted_session_eligible: false,
                        async_wakeup: zen_agent_domain::ProgramAsyncWakeupMode::NotifyOnly,
                        max_auto_resume_per_session:
                            zen_agent_domain::DEFAULT_MAX_AUTO_RESUME_PER_SESSION,
                        write_lock_scope: zen_agent_domain::ProgramWriteLockScope::Program,
                        write_lock_arg_flags: Vec::new(),
                        max_concurrent_writes: zen_agent_domain::DEFAULT_MAX_CONCURRENT_WRITES,
                        trace_env: zen_agent_domain::ProgramTraceEnvSpec::default(),
                        pre_confirm_link: None,
                    },
                )]),
                diagnostics: Vec::new(),
            }));

        emit_startup_program_run_unknown_events(&reopened, &Some(registry)).await;

        let events = unknown_run_events(&reopened, &session_id).await?;
        assert_eq!(
            events.len(),
            1,
            "the registered startup orphan must be audited exactly once"
        );
        let payload: serde_json::Value = serde_json::from_str(&events[0].payload_json)?;
        assert_eq!(payload["run_id"], "run-t8-startup-audit-registered");
        assert_eq!(
            payload["next_read"], "pipeline reconcile",
            "a registered program must surface its reconcile_subcommand as next_read"
        );
        Ok(())
    }
}

#[cfg(test)]
mod execpolicy_diagnostics_tests {
    use super::*;

    #[test]
    fn execpolicy_diagnostics_preserve_reason_code_without_path_or_content() {
        let dir = tempfile::tempdir().unwrap();
        let marker = "deadbeef-secret-marker";
        std::fs::write(
            dir.path().join("execpolicy.toml"),
            format!("schema_version = 1\nunknown_field = \"{marker}\"\n"),
        )
        .unwrap();
        let (policy, diagnostics) = load_runtime_execpolicy(dir.path(), false, false);
        assert!(policy.is_some());
        assert_eq!(diagnostics, vec!["execpolicy.config_invalid".to_owned()]);
        let rendered = diagnostics.join("\n");
        assert!(!rendered.contains(marker));
        assert!(!rendered.contains(&dir.path().display().to_string()));
    }

    #[test]
    fn team_editions_disable_execpolicy_without_diagnostics() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("execpolicy.toml"), "invalid toml = [").unwrap();
        for (team_enforced, team_feishu) in [(true, false), (false, true)] {
            let (policy, diagnostics) =
                load_runtime_execpolicy(dir.path(), team_enforced, team_feishu);
            let policy = policy.expect("disabled policy present");
            assert!(!policy.enabled);
            assert!(diagnostics.is_empty());
        }
    }
}

#[cfg(test)]
mod reloadable_web_retrieval_tests {
    use super::*;
    use async_trait::async_trait;
    use zen_agent_adapters::{LocalCredentialPool, ValidatedWebConfig};
    use zen_agent_core::WebRetrievalProfileConfig;
    use zen_agent_domain::{
        WebExtractRequest, WebExtractResult, WebSearchRequest, WebSearchResult,
    };
    use zen_agent_ports::WebRetrievalPort;

    struct DummyWebPort;

    #[async_trait]
    impl WebRetrievalPort for DummyWebPort {
        async fn search(&self, _request: WebSearchRequest) -> anyhow::Result<WebSearchResult> {
            anyhow::bail!("unused")
        }

        async fn extract(&self, _request: WebExtractRequest) -> anyhow::Result<WebExtractResult> {
            anyhow::bail!("unused")
        }
    }

    #[test]
    fn reloadable_web_retrieval_runtime_swaps_none_some_none() {
        let runtime = ReloadableWebRetrievalRuntime::new(None);
        assert!(runtime.snapshot().is_none());

        let profile = WebRetrievalProfileConfig {
            enabled: true,
            credential_ref: "provider.web_search.test".to_owned(),
            ..WebRetrievalProfileConfig::default()
        };
        let config = ValidatedWebConfig::try_from(&profile).unwrap();
        let creds: Arc<dyn CredentialPoolPort> = Arc::new(LocalCredentialPool::empty());
        let deps = RuntimeWebRetrievalDeps::new(config, Arc::new(DummyWebPort), creds)
            .with_search_policy_overrides(WebSearchPolicyOverrides {
                max_results: 7,
                safe_search: "strict".to_owned(),
                allowed_domains: vec!["docs.rs".to_owned()],
                blocked_domains: vec!["spam.example".to_owned()],
            });

        runtime.replace(Some(deps));
        let active = runtime.snapshot().expect("runtime should be attached");
        assert_eq!(
            active.config.profile().credential_ref,
            "provider.web_search.test"
        );
        let overrides = active
            .search_policy_overrides
            .expect("policy overrides should be retained");
        assert_eq!(overrides.max_results, 7);
        assert_eq!(overrides.safe_search, "strict");

        runtime.replace(None);
        assert!(runtime.snapshot().is_none());
    }
}
