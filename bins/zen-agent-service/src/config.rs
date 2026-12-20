use anyhow::{anyhow, Context, Result};
use std::collections::HashSet;
use std::env;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::PathBuf;
use std::sync::Arc;
use uuid::Uuid;
use zen_agent_app::{
    KnowledgeCoordinator, KnowledgeHitPolicy, KnowledgeHitPolicyDecision,
    KnowledgeOperatorCatalogInput, KnowledgeOperatorSourceInput, KnowledgeTrustTier,
    RuntimeKnowledgeDeps, RuntimeKnowledgeOperatorDeps,
};
use zen_agent_core::{
    load_service_profile_config, ApprovalProfileConfig, BackgroundSchedulerProfileConfig,
    CapabilitySupportState, ChannelDeliveryTickerProfileConfig, ChannelStreamingProfileConfig,
    ChatModelProfileConfig, ChatModelReliabilityProfileConfig, FallbackRouteProfileConfig,
    LlmCompactionBreakerProfileConfig, LlmCompactionProfileConfig, LocalProfileLayout,
    MemoryDepositionProfileConfig, ModelProfileEntry, ProviderCapabilityProfileConfig,
    SandboxProfileConfig, SchedulerProfileConfig, SchedulerRetryProfileConfig,
    SchedulerWorkerProfileConfig, SemanticFoldProfileConfig, UnsupportedCapabilityReason,
    DEFAULT_PROFILE_MAX_CONTEXT_UNITS,
};
use zen_agent_domain::{
    summarize_channel_delivery_worker_holder, CalibrationRolloutPolicy, EffectiveToolNamePolicy,
    KnowledgeAdapterKind, KnowledgeBackendDescriptor, KnowledgeBackendLocation, KnowledgeHit,
    KnowledgeReasonCode, LlmCompactionBreakerPolicy, LlmCompactionFallbackPolicy,
    LlmCompactionMode, LlmCompactionPolicy, MemoryArchivistMode, MemoryArchivistPreset,
    MemoryArchivistThresholds, MemoryArchivistTrigger, MemoryDepositionPolicy,
    ModelReliabilityPolicy, ProviderApiFormat, SemanticFoldRuntimeConfig,
    SemanticRouteAllowlistEntry, ToolNamePolicy,
};
use zen_agent_ports::KnowledgeCheckStorePort;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedServiceConfig {
    pub feishu: Option<zen_agent_core::FeishuProfileConfig>,
    pub auth: Option<zen_agent_core::AuthProfileConfig>,
    pub mobile_http: Option<ResolvedMobileHttpConfig>,
    pub local_workbench: Option<ResolvedLocalWorkbenchConfig>,
    pub web_retrieval: Option<zen_agent_core::WebRetrievalProfileConfig>,
    pub subagents: zen_agent_core::SubagentProfileConfig,
    pub bind_address: SocketAddr,
    pub database_url: String,
    pub profile_dir: PathBuf,
    pub workspace_root: PathBuf,
    pub sandbox: Option<SandboxProfileConfig>,
    pub approval: Option<ApprovalProfileConfig>,
    pub scheduler: ResolvedSchedulerConfig,
    // Compatibility aliases retained until the legacy service loop is removed in M4 Task 5.
    pub background_scheduler_enabled: bool,
    pub background_scheduler_tick_interval_ms: u64,
    pub channel_delivery_ticker_enabled: bool,
    pub channel_delivery_tick_interval_ms: u64,
    pub channel_delivery_tick_batch_limit: usize,
    pub channel_delivery_ticker_adapter_ids: Vec<String>,
    pub channel_delivery_worker_lease_enabled: bool,
    pub channel_delivery_worker_lease_ttl_ms: u64,
    pub channel_delivery_worker_holder_id: String,
    pub channel_streaming: ResolvedChannelStreamingConfig,
    pub memory_deposition_policy: MemoryDepositionPolicy,
    pub semantic_memory: zen_agent_core::SemanticMemoryConfig,
    pub history_evidence: zen_agent_core::HistoryEvidenceConfig,
    pub knowledge_feedback: zen_agent_core::KnowledgeFeedbackConfig,
    pub max_model_tool_turns: usize,
    /// `None` means the session has no tool-unit cap.
    pub session_tool_budget: Option<u32>,
    pub plan_mode_default: bool,
    pub skill_discovery_tools_enabled: bool,
    pub skill_daily_use_ui_enabled: bool,
    pub skill_proposal_creation_enabled: bool,
    pub session_skill_prompt_inheritance_enabled: bool,
    pub session_skill_cleanup_enabled: bool,
    pub session_skill_cleanup_interval_secs: u64,
    pub session_skill_proposal_retention_secs: u64,
    pub session_skill_cleanup_batch_limit: u32,
    pub llm_compaction_policy: LlmCompactionPolicy,
    pub llm_compaction_breaker_policy: LlmCompactionBreakerPolicy,
    pub calibration_rollout_policy: Option<CalibrationRolloutPolicy>,
    pub semantic_fold_runtime_config: SemanticFoldRuntimeConfig,
    pub chat_model: ResolvedChatModelConfig,
}

impl ResolvedServiceConfig {
    /// Team startup must inspect existing data before any migration or local backfill.
    pub fn team_open_gate_path(&self) -> Result<Option<PathBuf>> {
        if crate::team_auth::team_mode(self)? {
            Ok(Some(crate::grpc::sqlite_database_path(&self.database_url)?))
        } else {
            Ok(None)
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedMobileHttpConfig {
    pub listen_address: SocketAddr,
    pub public_base_url: String,
    pub identity_file: PathBuf,
    pub bindings_file: PathBuf,
    pub bindings_root: PathBuf,
    pub access_database_path: PathBuf,
    pub output_presets_file: Option<PathBuf>,
    pub document_delivery: Option<zen_agent_core::DocumentDeliveryProfileConfig>,
    pub shutdown_grace_seconds: u64,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedLocalWorkbenchConfig {
    pub listen_address: SocketAddr,
    pub allowed_origins: Vec<String>,
    pub max_sse_connections: usize,
}

pub fn resolve_local_workbench(
    configured: Option<&zen_agent_core::LocalWorkbenchProfileConfig>,
    team_enforced: bool,
    bind_address: SocketAddr,
    mobile_http_listen_address: Option<SocketAddr>,
) -> Result<Option<ResolvedLocalWorkbenchConfig>> {
    let Some(configured) = configured.filter(|config| config.enabled) else {
        return Ok(None);
    };
    if team_enforced || !cfg!(feature = "edition-personal") {
        return Err(anyhow!("workbench.team_edition_denied"));
    }
    let listen_address: SocketAddr = configured
        .listen_address
        .parse()
        .map_err(|_| anyhow!("workbench.non_loopback_listen_forbidden"))?;
    if !listen_address.ip().is_loopback() {
        return Err(anyhow!("workbench.non_loopback_listen_forbidden"));
    }
    if configured.allowed_origins.is_empty() || configured.allowed_origins.len() > 16 {
        return Err(anyhow!("workbench.invalid_allowed_origin"));
    }
    if !(1..=16).contains(&configured.max_sse_connections) {
        return Err(anyhow!("workbench.invalid_sse_limit"));
    }
    let mut allowed_origins = Vec::new();
    for raw in &configured.allowed_origins {
        let origin = validate_local_workbench_origin(raw)?;
        if !allowed_origins.contains(&origin) {
            allowed_origins.push(origin);
        }
    }
    let port = listen_address.port();
    if port != 0
        && (bind_address.port() == port
            || mobile_http_listen_address.is_some_and(|address| address.port() == port))
    {
        return Err(anyhow!("workbench.listen_address_conflict"));
    }
    Ok(Some(ResolvedLocalWorkbenchConfig {
        listen_address,
        allowed_origins,
        max_sse_connections: configured.max_sse_connections,
    }))
}

fn validate_local_workbench_origin(raw: &str) -> Result<String> {
    const MAX_ORIGIN_BYTES: usize = 512;
    if raw.is_empty()
        || raw.len() > MAX_ORIGIN_BYTES
        || raw.trim() != raw
        || raw.contains('*')
        || raw.ends_with('/')
    {
        return Err(anyhow!("workbench.invalid_allowed_origin"));
    }
    let Some((_, authority_and_more)) = raw.split_once("://") else {
        return Err(anyhow!("workbench.invalid_allowed_origin"));
    };
    if authority_and_more.is_empty()
        || authority_and_more.contains(['/', '\\', '?', '#', '@'])
    {
        return Err(anyhow!("workbench.invalid_allowed_origin"));
    }
    let url = url::Url::parse(raw).map_err(|_| anyhow!("workbench.invalid_allowed_origin"))?;
    let scheme = url.scheme();
    if !matches!(scheme, "http" | "https" | "tauri" | "app")
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
        || !(url.path().is_empty() || url.path() == "/")
    {
        return Err(anyhow!("workbench.invalid_allowed_origin"));
    }
    let Some(host) = url.host_str() else {
        return Err(anyhow!("workbench.invalid_allowed_origin"));
    };
    if matches!(scheme, "http" | "https")
        && !matches!(host, "localhost" | "127.0.0.1" | "[::1]")
    {
        return Err(anyhow!("workbench.invalid_allowed_origin"));
    }
    let mut origin = format!("{scheme}://{host}");
    if let Some(port) = url.port() {
        origin.push(':');
        origin.push_str(&port.to_string());
    }
    Ok(origin)
}

fn resolve_mobile_http(
    profile: Option<&zen_agent_core::MobileHttpProfileConfig>,
    root: &std::path::Path,
) -> Result<Option<ResolvedMobileHttpConfig>> {
    let Some(p) = profile.filter(|p| p.enabled) else {
        return Ok(None);
    };
    anyhow::ensure!(
        (1..=30).contains(&p.shutdown_grace_seconds),
        "invalid mobile shutdown grace"
    );
    let path = |p: &PathBuf| {
        if p.is_absolute() {
            p.clone()
        } else {
            root.join(p)
        }
    };
    Ok(Some(ResolvedMobileHttpConfig {
        listen_address: p
            .listen_address
            .parse()
            .context("invalid mobile listen_address")?,
        public_base_url: p.public_base_url.clone(),
        identity_file: path(&p.identity_file),
        bindings_file: path(&p.bindings_file),
        bindings_root: path(&p.bindings_root),
        access_database_path: path(&p.access_database_path),
        output_presets_file: p.output_presets_file.as_ref().map(|p| path(p)),
        document_delivery: p.document_delivery.as_ref().map(|d| {
            let mut d = d.clone();
            d.engine_lock_file = path(&d.engine_lock_file);
            d
        }),
        shutdown_grace_seconds: p.shutdown_grace_seconds,
    }))
}

struct ConfiguredKnowledgeHitPolicy {
    authorizations: zen_agent_adapters::ZenKbProfileAuthorizations,
}
impl ConfiguredKnowledgeHitPolicy {
    fn decision(
        &self,
        d: &KnowledgeBackendDescriptor,
        r: &zen_agent_domain::KnowledgeReference,
    ) -> KnowledgeHitPolicyDecision {
        if d.adapter_kind.as_str() == "filesystem" {
            return validated_filesystem_hit_decision(d);
        }
        let valid=self.authorizations.get(&d.backend_id).is_some_and(|a| {
            d.adapter_kind.as_str()=="zenkb_http"
            && r.backend_id==d.backend_id
            && a.collection_ids.iter().any(|id|id.to_string()==r.source_id.as_str())
            && matches!(&d.location,KnowledgeBackendLocation::Endpoint(uri) if uri.as_str()==a.endpoint.as_str())
            && d.access_policy.allow_network && !d.access_policy.allow_local_process
            && d.credential_refs==[a.credential_ref.clone()]
            && d.trust_policy_id.as_ref()==Some(&a.trust_policy_ref)
            && d.capabilities.fetch && d.capabilities.citations
            && d.capabilities.max_query_bytes<=a.max_query_bytes
            && d.capabilities.max_top_k<=a.max_top_k
            && d.capabilities.max_result_count<=a.max_result_count
            && d.capabilities.max_result_bytes<=a.max_result_bytes
        });
        if valid {
            KnowledgeHitPolicyDecision::Allow {
                trust_tier: KnowledgeTrustTier::Unverified,
            }
        } else {
            KnowledgeHitPolicyDecision::Block {
                reason_code: KnowledgeReasonCode::BackendTrustBlocked,
            }
        }
    }
}

impl KnowledgeHitPolicy for ConfiguredKnowledgeHitPolicy {
    fn authorize_reference(
        &self,
        descriptor: &KnowledgeBackendDescriptor,
        reference: &zen_agent_domain::KnowledgeReference,
    ) -> KnowledgeHitPolicyDecision {
        self.decision(descriptor, reference)
    }

    fn evaluate(
        &self,
        descriptor: &KnowledgeBackendDescriptor,
        hit: &KnowledgeHit,
    ) -> KnowledgeHitPolicyDecision {
        self.decision(descriptor, &hit.citation.reference)
    }
}

fn validated_filesystem_hit_decision(
    descriptor: &KnowledgeBackendDescriptor,
) -> KnowledgeHitPolicyDecision {
    let filesystem = KnowledgeAdapterKind::new("filesystem").expect("valid adapter kind");
    if descriptor.adapter_kind == filesystem
        && matches!(
            descriptor.location,
            KnowledgeBackendLocation::FilesystemRoot(_)
        )
        && !descriptor.access_policy.allow_network
        && !descriptor.access_policy.allow_local_process
    {
        KnowledgeHitPolicyDecision::Allow {
            trust_tier: KnowledgeTrustTier::Reviewed,
        }
    } else {
        KnowledgeHitPolicyDecision::Block {
            reason_code: KnowledgeReasonCode::BackendTrustBlocked,
        }
    }
}

pub struct ServiceKnowledgeRuntime {
    pub deps: RuntimeKnowledgeDeps,
    pub zenkb_authorizations: zen_agent_adapters::ZenKbProfileAuthorizations,
}
pub fn load_service_knowledge_runtime(
    config: &ResolvedServiceConfig,
    check_store: Arc<dyn KnowledgeCheckStorePort>,
    credentials: Arc<dyn zen_agent_ports::CredentialPoolPort>,
    trust_store: Arc<dyn zen_agent_ports::ExternalSourceTrustPolicyStorePort>,
) -> Result<ServiceKnowledgeRuntime> {
    let report = zen_agent_adapters::load_knowledge_backend_configs_with_dependencies(
        &config.profile_dir,
        &config.workspace_root,
        credentials,
        trust_store,
    )?;
    let registry: Arc<dyn zen_agent_ports::KnowledgeBackendRegistryPort> =
        Arc::new(zen_agent_adapters::StaticKnowledgeBackendRegistry::new(
            report.registrations,
            report.validation_errors.clone(),
        ));
    let coordinator = Arc::new(KnowledgeCoordinator::new(
        registry.clone(),
        Arc::new(ConfiguredKnowledgeHitPolicy {
            authorizations: report.zenkb_authorizations.clone(),
        }),
    ));
    let catalog = KnowledgeOperatorCatalogInput {
        sources: report
            .source_evidence
            .into_iter()
            .map(|source| KnowledgeOperatorSourceInput {
                backend_id: source.backend_id,
                source_scope: source.source_scope,
                source_label: source.source_label,
                state: source.state,
                final_source: source.final_source,
                shadowed_sources: source.shadowed_sources,
                enabled: source.enabled,
                required: source.required,
                prompt_retrieval: source.prompt_retrieval,
                reason_code: source.reason_code,
            })
            .collect(),
        validation_errors: report.validation_errors,
    };
    let deps = RuntimeKnowledgeDeps::new(registry, coordinator, report.allowed_backend_ids)?
        .with_operator_deps(RuntimeKnowledgeOperatorDeps {
            checker: report.checker,
            check_store,
            catalog: Arc::new(catalog),
            workspace_id: zen_agent_app::build_bootstrap_workspace(),
            authorization_root: std::fs::canonicalize(&config.workspace_root)?,
        })?;
    Ok(ServiceKnowledgeRuntime {
        deps,
        zenkb_authorizations: report.zenkb_authorizations,
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedSchedulerWorkerConfig {
    pub enabled: bool,
    pub interval_ms: u64,
    pub batch_limit: usize,
    pub max_concurrency: usize,
    pub lease_ttl_ms: u64,
    pub execution_timeout_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedStewardshipSchedulerConfig {
    pub enabled: bool,
    pub triggers: ResolvedSchedulerWorkerConfig,
    pub automations: ResolvedSchedulerWorkerConfig,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedSchedulerRetryConfig {
    pub max_attempts: u32,
    pub base_delay_ms: u64,
    pub max_delay_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedSchedulerConfig {
    pub maintenance: ResolvedSchedulerWorkerConfig,
    pub enabled: bool,
    pub holder_id: String,
    pub shutdown_grace_ms: u64,
    pub background_jobs: ResolvedSchedulerWorkerConfig,
    pub stewardship: ResolvedStewardshipSchedulerConfig,
    pub retry: ResolvedSchedulerRetryConfig,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedChannelStreamingConfig {
    pub enabled: bool,
    pub stream_update_interval_ms: u64,
    pub stream_min_chars_delta: usize,
    pub edit_failure_threshold: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedProviderCapability {
    pub streaming: bool,
    pub tool_calls: bool,
    pub max_context_units: Option<u32>,
    pub unsupported_feature_reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedCapabilitySupport {
    pub name: String,
    pub state: String,
    pub unsupported_reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedModelEntry {
    pub model: String,
    pub display_name: String,
    pub max_context_units: Option<u32>,
    pub supports_tools: bool,
    pub supports_streaming: bool,
    pub timeout_secs: Option<u64>,
    pub stream_idle_timeout_secs: Option<u64>,
    pub tool_calls_state: String,
    pub tool_calls_unsupported_reason: Option<String>,
    pub streaming_state: String,
    pub streaming_unsupported_reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedProviderStatus {
    pub provider: String,
    pub api_format: String,
    pub configured_tool_name_policy: ToolNamePolicy,
    pub effective_tool_name_policy: EffectiveToolNamePolicy,
    pub provider_family: Option<String>,
    pub api_version: Option<String>,
    pub active_model: String,
    pub base_url: Option<String>,
    pub api_key_env: Option<String>,
    pub timeout_secs: u64,
    pub stream_idle_timeout_secs: u64,
    pub streaming: bool,
    pub tool_calls: bool,
    pub streaming_state: String,
    pub streaming_unsupported_reason: Option<String>,
    pub tool_calls_state: String,
    pub tool_calls_unsupported_reason: Option<String>,
    pub max_context_units: Option<u32>,
    pub unsupported_feature_reason: Option<String>,
    pub models: Vec<ResolvedModelEntry>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedModelReliabilityConfig {
    pub policy: ModelReliabilityPolicy,
    pub request_timeout_secs: u64,
    pub stream_idle_timeout_secs: u64,
    pub fallback_routes: Vec<ResolvedProviderStatus>,
}

impl Default for ResolvedModelReliabilityConfig {
    fn default() -> Self {
        Self {
            policy: ModelReliabilityPolicy::default(),
            request_timeout_secs: 30,
            stream_idle_timeout_secs: 30,
            fallback_routes: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ResolvedChatModelConfig {
    Stub {
        configured_tool_name_policy: ToolNamePolicy,
        effective_tool_name_policy: EffectiveToolNamePolicy,
        capabilities: ResolvedProviderCapability,
        models: Vec<ResolvedModelEntry>,
        reliability: ResolvedModelReliabilityConfig,
    },
    OpenAiCompatible {
        base_url: String,
        model: String,
        api_key_env: String,
        timeout_secs: u64,
        configured_tool_name_policy: ToolNamePolicy,
        effective_tool_name_policy: EffectiveToolNamePolicy,
        capabilities: ResolvedProviderCapability,
        models: Vec<ResolvedModelEntry>,
        reliability: ResolvedModelReliabilityConfig,
    },
}

impl ResolvedChatModelConfig {
    pub fn stub_default() -> Self {
        Self::Stub {
            configured_tool_name_policy: ToolNamePolicy::Auto,
            effective_tool_name_policy: EffectiveToolNamePolicy::Passthrough,
            capabilities: ResolvedProviderCapability {
                streaming: true,
                tool_calls: true,
                max_context_units: Some(DEFAULT_PROFILE_MAX_CONTEXT_UNITS),
                unsupported_feature_reason: None,
            },
            models: vec![ResolvedModelEntry {
                model: "stub".to_owned(),
                display_name: "Stub".to_owned(),
                max_context_units: Some(DEFAULT_PROFILE_MAX_CONTEXT_UNITS),
                supports_tools: true,
                supports_streaming: true,
                timeout_secs: None,
                stream_idle_timeout_secs: None,
                tool_calls_state: support_state(true),
                tool_calls_unsupported_reason: None,
                streaming_state: support_state(true),
                streaming_unsupported_reason: None,
            }],
            reliability: ResolvedModelReliabilityConfig::default(),
        }
    }

    pub fn openai_compatible(
        base_url: String,
        model: String,
        api_key_env: String,
        timeout_secs: u64,
        capabilities: ResolvedProviderCapability,
        models: Vec<ResolvedModelEntry>,
    ) -> Self {
        Self::openai_compatible_with_policy(
            base_url,
            model,
            api_key_env,
            timeout_secs,
            ToolNamePolicy::Auto,
            capabilities,
            models,
        )
    }

    fn openai_compatible_with_policy(
        base_url: String,
        model: String,
        api_key_env: String,
        timeout_secs: u64,
        configured_tool_name_policy: ToolNamePolicy,
        capabilities: ResolvedProviderCapability,
        models: Vec<ResolvedModelEntry>,
    ) -> Self {
        Self::OpenAiCompatible {
            base_url,
            model,
            api_key_env,
            timeout_secs,
            configured_tool_name_policy,
            effective_tool_name_policy: configured_tool_name_policy
                .resolve(ProviderApiFormat::OpenAiCompatible),
            capabilities,
            models,
            reliability: ResolvedModelReliabilityConfig {
                request_timeout_secs: timeout_secs,
                stream_idle_timeout_secs: timeout_secs,
                ..ResolvedModelReliabilityConfig::default()
            },
        }
    }
    pub fn provider_status(&self) -> ResolvedProviderStatus {
        match self {
            Self::Stub {
                configured_tool_name_policy,
                effective_tool_name_policy,
                capabilities,
                models,
                reliability,
            } => {
                let active_entry = models.first().cloned();
                let active_model = active_entry
                    .as_ref()
                    .map(|entry| entry.model.clone())
                    .unwrap_or_else(|| "stub".to_owned());
                ResolvedProviderStatus {
                    provider: "stub".to_owned(),
                    api_format: "stub".to_owned(),
                    configured_tool_name_policy: *configured_tool_name_policy,
                    effective_tool_name_policy: *effective_tool_name_policy,
                    provider_family: Some("stub".to_owned()),
                    api_version: None,
                    active_model,
                    base_url: None,
                    api_key_env: None,
                    timeout_secs: reliability.request_timeout_secs,
                    stream_idle_timeout_secs: reliability.stream_idle_timeout_secs,
                    streaming: active_entry
                        .as_ref()
                        .map(|entry| entry.supports_streaming)
                        .unwrap_or(capabilities.streaming),
                    tool_calls: active_entry
                        .as_ref()
                        .map(|entry| entry.supports_tools)
                        .unwrap_or(capabilities.tool_calls),
                    streaming_state: active_entry
                        .as_ref()
                        .map(|entry| entry.streaming_state.clone())
                        .unwrap_or_else(|| support_state(capabilities.streaming)),
                    streaming_unsupported_reason: active_entry
                        .as_ref()
                        .and_then(|entry| entry.streaming_unsupported_reason.clone())
                        .or_else(|| {
                            unsupported_reason_from_capability(
                                capabilities.streaming,
                                capabilities.unsupported_feature_reason.clone(),
                            )
                        }),
                    tool_calls_state: active_entry
                        .as_ref()
                        .map(|entry| entry.tool_calls_state.clone())
                        .unwrap_or_else(|| support_state(capabilities.tool_calls)),
                    tool_calls_unsupported_reason: active_entry
                        .as_ref()
                        .and_then(|entry| entry.tool_calls_unsupported_reason.clone())
                        .or_else(|| {
                            unsupported_reason_from_capability(
                                capabilities.tool_calls,
                                capabilities.unsupported_feature_reason.clone(),
                            )
                        }),
                    max_context_units: active_entry
                        .as_ref()
                        .and_then(|entry| entry.max_context_units)
                        .or(capabilities.max_context_units),
                    unsupported_feature_reason: capabilities.unsupported_feature_reason.clone(),
                    models: models.clone(),
                }
            }
            Self::OpenAiCompatible {
                base_url,
                model,
                api_key_env,
                timeout_secs: _,
                configured_tool_name_policy,
                effective_tool_name_policy,
                capabilities,
                models,
                reliability,
            } => {
                let active_entry = models.iter().find(|entry| entry.model == *model);
                ResolvedProviderStatus {
                    provider: "openai-compatible".to_owned(),
                    api_format: "openai_compatible".to_owned(),
                    configured_tool_name_policy: *configured_tool_name_policy,
                    effective_tool_name_policy: *effective_tool_name_policy,
                    provider_family: Some("openai".to_owned()),
                    api_version: None,
                    active_model: model.clone(),
                    base_url: Some(base_url.clone()),
                    api_key_env: Some(api_key_env.clone()),
                    timeout_secs: reliability.request_timeout_secs,
                    stream_idle_timeout_secs: reliability.stream_idle_timeout_secs,
                    streaming: active_entry
                        .map(|entry| entry.supports_streaming)
                        .unwrap_or(capabilities.streaming),
                    tool_calls: active_entry
                        .map(|entry| entry.supports_tools)
                        .unwrap_or(capabilities.tool_calls),
                    streaming_state: active_entry
                        .map(|entry| entry.streaming_state.clone())
                        .unwrap_or_else(|| support_state(capabilities.streaming)),
                    streaming_unsupported_reason: active_entry
                        .and_then(|entry| entry.streaming_unsupported_reason.clone())
                        .or_else(|| {
                            unsupported_reason_from_capability(
                                capabilities.streaming,
                                capabilities.unsupported_feature_reason.clone(),
                            )
                        }),
                    tool_calls_state: active_entry
                        .map(|entry| entry.tool_calls_state.clone())
                        .unwrap_or_else(|| support_state(capabilities.tool_calls)),
                    tool_calls_unsupported_reason: active_entry
                        .and_then(|entry| entry.tool_calls_unsupported_reason.clone())
                        .or_else(|| {
                            unsupported_reason_from_capability(
                                capabilities.tool_calls,
                                capabilities.unsupported_feature_reason.clone(),
                            )
                        }),
                    max_context_units: active_entry
                        .and_then(|entry| entry.max_context_units)
                        .or(capabilities.max_context_units),
                    unsupported_feature_reason: capabilities.unsupported_feature_reason.clone(),
                    models: models.clone(),
                }
            }
        }
    }

    pub fn reliability(&self) -> &ResolvedModelReliabilityConfig {
        match self {
            Self::Stub { reliability, .. } | Self::OpenAiCompatible { reliability, .. } => {
                reliability
            }
        }
    }
}

pub fn default_bind_address() -> SocketAddr {
    SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 50_051)
}

pub fn default_database_url() -> String {
    "sqlite://./.zen-agent/state.sqlite3".to_owned()
}

pub fn default_profile_dir() -> PathBuf {
    PathBuf::from(".zen-agent")
}

pub fn default_background_scheduler_enabled() -> bool {
    true
}

pub fn default_background_scheduler_tick_interval_ms() -> u64 {
    100
}

pub fn default_scheduler_config() -> ResolvedSchedulerConfig {
    ResolvedSchedulerConfig {
        maintenance: ResolvedSchedulerWorkerConfig {
            enabled: true, interval_ms: 1_000, batch_limit: 10, max_concurrency: 1,
            lease_ttl_ms: 30_000, execution_timeout_ms: 300_000,
        },
        enabled: true,
        holder_id: format!("zen-agent-service:{}", Uuid::new_v4()),
        shutdown_grace_ms: 5_000,
        background_jobs: ResolvedSchedulerWorkerConfig {
            enabled: true,
            interval_ms: default_background_scheduler_tick_interval_ms(),
            batch_limit: 100,
            max_concurrency: 1,
            lease_ttl_ms: 30_000,
            execution_timeout_ms: 300_000,
        },
        stewardship: ResolvedStewardshipSchedulerConfig {
            enabled: false,
            triggers: ResolvedSchedulerWorkerConfig {
                enabled: true,
                interval_ms: 1_000,
                batch_limit: 20,
                max_concurrency: 1,
                lease_ttl_ms: 30_000,
                execution_timeout_ms: 300_000,
            },
            automations: ResolvedSchedulerWorkerConfig {
                enabled: true,
                interval_ms: 1_000,
                batch_limit: 20,
                max_concurrency: 1,
                lease_ttl_ms: 30_000,
                execution_timeout_ms: 300_000,
            },
        },
        retry: ResolvedSchedulerRetryConfig {
            max_attempts: 3,
            base_delay_ms: 5_000,
            max_delay_ms: 300_000,
        },
    }
}

pub fn default_channel_delivery_ticker_enabled() -> bool {
    false
}

pub fn default_channel_delivery_tick_interval_ms() -> u64 {
    2_000
}

pub fn default_channel_delivery_tick_batch_limit() -> usize {
    20
}

pub fn default_channel_delivery_ticker_adapter_ids() -> Vec<String> {
    vec!["feishu.default".to_owned()]
}

pub fn default_channel_delivery_worker_lease_enabled() -> bool {
    true
}

pub fn default_channel_delivery_worker_lease_ttl_ms() -> u64 {
    10_000
}

pub fn default_channel_delivery_worker_holder_id() -> String {
    format!("zen-agent-service:{}", Uuid::new_v4())
}

pub fn default_channel_streaming_enabled() -> bool {
    false
}

pub fn default_channel_stream_update_interval_ms() -> u64 {
    1_500
}

pub fn default_channel_stream_min_chars_delta() -> usize {
    48
}

pub fn default_channel_stream_edit_failure_threshold() -> u32 {
    2
}

/// Default Chat model↔tool loop bound when `service.json` omits `max_model_tool_turns`.
pub fn default_max_model_tool_turns() -> usize {
    8
}

fn resolve_max_model_tool_turns(configured: Option<usize>) -> Result<usize> {
    let value = configured.unwrap_or_else(default_max_model_tool_turns);
    if !(1..=64).contains(&value) {
        return Err(anyhow!("max_model_tool_turns must be in 1..=64"));
    }
    Ok(value)
}

fn resolve_session_tool_budget(configured: Option<u32>) -> Result<Option<u32>> {
    if configured == Some(0) {
        return Err(anyhow!(
            "session_tool_budget must be a positive integer or null"
        ));
    }
    Ok(configured)
}

pub fn resolve_service_config(
    explicit_bind_address: Option<SocketAddr>,
    explicit_database_url: Option<String>,
    explicit_profile_dir: Option<PathBuf>,
) -> Result<ResolvedServiceConfig> {
    let profile_dir = explicit_profile_dir
        .or_else(|| env::var_os("ZEN_AGENT_PROFILE_DIR").map(PathBuf::from))
        .unwrap_or_else(default_profile_dir);
    let profile_dir = resolve_profile_dir(profile_dir)?;
    let layout = LocalProfileLayout::from_profile_dir(&profile_dir);
    let profile = load_service_profile_config(&layout.service_config_path)?;
    resolve_service_config_from_profile(
        explicit_bind_address,
        explicit_database_url,
        profile_dir,
        profile,
    )
}

/// Resolves configuration for the `zen-team` edition using FHS defaults
/// (`/etc/zen-agent`) and fail-closed `team_profile` validation. Never falls
/// back to workspace-local `.zen-agent/`.
pub fn resolve_team_service_config(
    explicit_bind_address: Option<SocketAddr>,
    explicit_database_url: Option<String>,
    explicit_profile_dir: Option<PathBuf>,
) -> Result<ResolvedServiceConfig> {
    let profile_dir = explicit_profile_dir
        .or_else(|| env::var_os("ZEN_AGENT_PROFILE_DIR").map(PathBuf::from))
        .unwrap_or_else(|| PathBuf::from(zen_agent_core::team_profile::DEFAULT_TEAM_CONFIG_DIR));
    let profile_dir = resolve_profile_dir(profile_dir)?;
    let profile = zen_agent_core::team_profile::load_team_service_profile_config(&profile_dir)?;
    resolve_service_config_from_profile(
        explicit_bind_address,
        explicit_database_url,
        profile_dir,
        Some(profile),
    )
}

/// Resolves configuration for the `zen-personal` edition using `.zen-agent/`
/// defaults and fail-closed `personal_profile` validation.
pub fn resolve_personal_service_config(
    explicit_bind_address: Option<SocketAddr>,
    explicit_database_url: Option<String>,
    explicit_profile_dir: Option<PathBuf>,
) -> Result<ResolvedServiceConfig> {
    let profile_dir = explicit_profile_dir
        .or_else(|| env::var_os("ZEN_AGENT_PROFILE_DIR").map(PathBuf::from))
        .unwrap_or_else(|| {
            PathBuf::from(zen_agent_core::personal_profile::DEFAULT_PERSONAL_PROFILE_DIR_NAME)
        });
    let profile_dir = resolve_profile_dir(profile_dir)?;
    let profile =
        zen_agent_core::personal_profile::load_personal_service_profile_config(&profile_dir)?;
    resolve_service_config_from_profile(
        explicit_bind_address,
        explicit_database_url,
        profile_dir,
        profile,
    )
}

fn resolve_service_config_from_profile(
    explicit_bind_address: Option<SocketAddr>,
    explicit_database_url: Option<String>,
    profile_dir: PathBuf,
    profile: Option<zen_agent_core::ServiceProfileConfig>,
) -> Result<ResolvedServiceConfig> {
    let layout = LocalProfileLayout::from_profile_dir(&profile_dir);
    let sandbox = profile.as_ref().and_then(|config| config.sandbox.clone());
    let approval = profile.as_ref().and_then(|config| config.approval.clone());

    let bind_address = if let Some(bind_address) = explicit_bind_address {
        bind_address
    } else if let Some(raw) = env::var_os("ZEN_AGENT_BIND_ADDRESS") {
        raw.to_string_lossy()
            .parse()
            .context("invalid ZEN_AGENT_BIND_ADDRESS")?
    } else if let Some(bind_address) = profile.as_ref().map(|config| config.bind_address.as_str()) {
        bind_address
            .parse()
            .context("invalid bind_address in profile service.json")?
    } else {
        default_bind_address()
    };

    let database_url = explicit_database_url
        .or_else(|| env::var("ZEN_AGENT_DATABASE_URL").ok())
        .or_else(|| {
            profile
                .as_ref()
                .and_then(|config| config.database_url.clone())
        })
        .unwrap_or_else(|| layout.database_url());
    let workspace_root = match env::var_os("ZEN_AGENT_WORKSPACE_ROOT")
        .map(PathBuf::from)
        .or_else(|| {
            profile
                .as_ref()
                .and_then(|config| config.workspace_root.as_deref())
                .map(PathBuf::from)
        })
        .or_else(|| layout.profile_dir.parent().map(|path| path.to_path_buf()))
    {
        Some(path) => path,
        None => std::env::current_dir()?,
    };
    let chat_model = resolve_chat_model_config(profile.as_ref().map(|config| &config.chat_model))?;
    let semantic_fold_runtime_config = resolve_semantic_fold_runtime_config(
        profile
            .as_ref()
            .and_then(|config| config.semantic_fold.as_ref()),
        &chat_model,
    )?;
    let scheduler = resolve_scheduler_config(
        profile
            .as_ref()
            .and_then(|config| config.scheduler.as_ref()),
        profile
            .as_ref()
            .and_then(|config| config.background_scheduler.as_ref()),
    )?;
    let background_scheduler_enabled = scheduler.enabled && scheduler.background_jobs.enabled;
    let background_scheduler_tick_interval_ms = scheduler.background_jobs.interval_ms;
    let channel_delivery_ticker_enabled = resolve_channel_delivery_ticker_enabled(
        profile
            .as_ref()
            .and_then(|config| config.channel_delivery_ticker.as_ref()),
    )?;
    let channel_delivery_tick_interval_ms = resolve_channel_delivery_tick_interval_ms(
        profile
            .as_ref()
            .and_then(|config| config.channel_delivery_ticker.as_ref()),
    )?;
    let channel_delivery_tick_batch_limit = resolve_channel_delivery_tick_batch_limit(
        profile
            .as_ref()
            .and_then(|config| config.channel_delivery_ticker.as_ref()),
    )?;
    let channel_delivery_ticker_adapter_ids = resolve_channel_delivery_ticker_adapter_ids(
        profile
            .as_ref()
            .and_then(|config| config.channel_delivery_ticker.as_ref()),
    )?;
    let channel_delivery_worker_lease_enabled = resolve_channel_delivery_worker_lease_enabled(
        profile
            .as_ref()
            .and_then(|config| config.channel_delivery_ticker.as_ref()),
    )?;
    let channel_delivery_worker_lease_ttl_ms = resolve_channel_delivery_worker_lease_ttl_ms(
        profile
            .as_ref()
            .and_then(|config| config.channel_delivery_ticker.as_ref()),
    )?;
    let channel_delivery_worker_holder_id = resolve_channel_delivery_worker_holder_id(
        profile
            .as_ref()
            .and_then(|config| config.channel_delivery_ticker.as_ref()),
    )?;
    let channel_streaming = resolve_channel_streaming_config(
        profile
            .as_ref()
            .and_then(|config| config.channel_streaming.as_ref()),
    )?;
    let memory_deposition_policy = resolve_memory_deposition_policy(
        profile
            .as_ref()
            .and_then(|config| config.memory_deposition.as_ref()),
    )?;
    let semantic_memory = profile
        .as_ref()
        .and_then(|p| p.semantic_memory.clone())
        .unwrap_or_default();
    semantic_memory.validate()?;
    let history_evidence = profile
        .as_ref()
        .and_then(|p| p.history_evidence.clone())
        .unwrap_or_default();
    let knowledge_feedback = profile
        .as_ref()
        .and_then(|p| p.knowledge_feedback.clone())
        .unwrap_or_default();
    let max_model_tool_turns = resolve_max_model_tool_turns(
        profile
            .as_ref()
            .and_then(|config| config.max_model_tool_turns),
    )?;
    let session_tool_budget = resolve_session_tool_budget(
        profile
            .as_ref()
            .and_then(|config| config.session_tool_budget),
    )?;
    let plan_mode_default = profile
        .as_ref()
        .is_some_and(|config| config.plan_mode_default);
    let llm_compaction_policy = resolve_llm_compaction_policy(
        profile
            .as_ref()
            .and_then(|config| config.llm_compaction.as_ref()),
    )?;
    let llm_compaction_breaker_policy = resolve_llm_compaction_breaker_policy(
        profile
            .as_ref()
            .and_then(|config| config.llm_compaction_breaker.as_ref()),
    )?;
    let calibration_rollout_policy = profile
        .as_ref()
        .and_then(|config| config.calibration_rollout.clone());
    if let Some(policy) = &calibration_rollout_policy {
        policy
            .validate()
            .map_err(|_| anyhow!("calibration canary_basis_points must be in 0..=10000"))?;
        if matches!(
            policy.configured_mode,
            zen_agent_domain::CalibrationRolloutMode::ReleaseDefault
        ) {
            return Err(anyhow!(
                "calibration release_default cannot be selected by profile"
            ));
        }
    }
    let skill_discovery_tools_enabled = match env::var("ZEN_AGENT_SKILL_DISCOVERY_TOOLS_ENABLED") {
        Ok(raw) => parse_bool("ZEN_AGENT_SKILL_DISCOVERY_TOOLS_ENABLED", &raw)?,
        Err(env::VarError::NotPresent) => true,
        Err(error) => {
            return Err(anyhow!(
                "ZEN_AGENT_SKILL_DISCOVERY_TOOLS_ENABLED is not valid Unicode: {error}"
            ))
        }
    };
    let skill_daily_use_ui_enabled = match env::var("ZEN_AGENT_SKILL_DAILY_USE_UI_ENABLED") {
        Ok(raw) => parse_bool("ZEN_AGENT_SKILL_DAILY_USE_UI_ENABLED", &raw)?,
        Err(env::VarError::NotPresent) => true,
        Err(_) => {
            return Err(anyhow!(
                "ZEN_AGENT_SKILL_DAILY_USE_UI_ENABLED is not valid Unicode"
            ))
        }
    };
    let skill_proposal_creation_enabled =
        fail_closed_bool_env("ZEN_AGENT_SKILL_PROPOSAL_CREATION_ENABLED", true)?;
    let session_skill_prompt_inheritance_enabled =
        fail_closed_bool_env("ZEN_AGENT_SESSION_SKILL_PROMPT_INHERITANCE_ENABLED", true)?;
    let session_skill_cleanup_enabled = match env::var("ZEN_AGENT_SESSION_SKILL_CLEANUP_ENABLED") {
        Ok(raw) => parse_bool("ZEN_AGENT_SESSION_SKILL_CLEANUP_ENABLED", &raw).unwrap_or(false),
        Err(env::VarError::NotPresent) => true,
        Err(error) => {
            return Err(anyhow!(
                "ZEN_AGENT_SESSION_SKILL_CLEANUP_ENABLED is not valid Unicode: {error}"
            ))
        }
    };
    let session_skill_cleanup_interval_secs = bounded_env_u64(
        "ZEN_AGENT_SESSION_SKILL_CLEANUP_INTERVAL_SECS",
        60,
        1,
        3_600,
    )?;
    let session_skill_proposal_retention_secs = bounded_env_u64(
        "ZEN_AGENT_SESSION_SKILL_PROPOSAL_RETENTION_SECS",
        604_800,
        300,
        2_592_000,
    )?;
    let session_skill_cleanup_batch_limit = u32::try_from(bounded_env_u64(
        "ZEN_AGENT_SESSION_SKILL_CLEANUP_BATCH_LIMIT",
        100,
        1,
        100,
    )?)?;

    let auth = profile.as_ref().and_then(|p| p.auth.as_ref()).ok_or_else(||anyhow!("auth.mode must explicitly select team_enforced or local_dev_single_user"))?;
    if auth.mode==zen_agent_core::AuthMode::LocalDevSingleUser {
        anyhow::ensure!(bind_address.ip().is_loopback(),"local_dev_single_user requires loopback");
    }
    if let Some(feishu) = profile.as_ref().and_then(|p| p.feishu.as_ref()) {
        for reference in [&feishu.app_secret_ref, &feishu.verification_token_ref]
            .into_iter()
            .chain(feishu.encrypt_key_ref.as_ref())
        {
            resolve_feishu_secret(reference)?;
        }
        let auth = profile
            .as_ref()
            .and_then(|p| p.auth.as_ref())
            .ok_or_else(|| anyhow!("auth.channel_bridge_secret_ref is required"))?;
        let secret = resolve_feishu_secret(&auth.channel_bridge_secret_ref)?;
        anyhow::ensure!(
            secret.len() >= 32 && secret.bytes().all(|b| b.is_ascii_graphic()),
            "auth.channel_bridge_secret_ref must resolve to at least 32 visible ASCII bytes"
        );
        anyhow::ensure!(bind_address.ip().is_loopback(),"team service requires loopback and a protected transport proxy");
    }
    let mobile_http = resolve_mobile_http(
        profile.as_ref().and_then(|p| p.mobile_http.as_ref()),
        &profile_dir,
    )?;
    let team_enforced = profile
        .as_ref()
        .and_then(|p| p.auth.as_ref())
        .is_some_and(|auth| auth.mode == zen_agent_core::AuthMode::TeamEnforced);
    let local_workbench = resolve_local_workbench(
        profile
            .as_ref()
            .and_then(|p| p.local_workbench.as_ref()),
        team_enforced,
        bind_address,
        mobile_http.as_ref().map(|mobile| mobile.listen_address),
    )?;
    Ok(ResolvedServiceConfig {
        feishu: profile.as_ref().and_then(|p| p.feishu.clone()),
        auth: profile.as_ref().and_then(|p| p.auth.clone()),
        mobile_http,
        local_workbench,
        web_retrieval: profile.as_ref().and_then(|p| p.web_retrieval.clone()),
        subagents: profile.as_ref().and_then(|p| p.subagents.clone()).unwrap_or_default(),
        bind_address,
        database_url,
        profile_dir,
        workspace_root,
        sandbox,
        approval,
        scheduler,
        background_scheduler_enabled,
        background_scheduler_tick_interval_ms,
        channel_delivery_ticker_enabled,
        channel_delivery_tick_interval_ms,
        channel_delivery_tick_batch_limit,
        channel_delivery_ticker_adapter_ids,
        channel_delivery_worker_lease_enabled,
        channel_delivery_worker_lease_ttl_ms,
        channel_delivery_worker_holder_id,
        channel_streaming,
        memory_deposition_policy,
        semantic_memory,
        history_evidence,
        knowledge_feedback,
        max_model_tool_turns,
        session_tool_budget,
        plan_mode_default,
        skill_discovery_tools_enabled,
        skill_daily_use_ui_enabled,
        skill_proposal_creation_enabled,
        session_skill_prompt_inheritance_enabled,
        session_skill_cleanup_enabled,
        session_skill_cleanup_interval_secs,
        session_skill_proposal_retention_secs,
        session_skill_cleanup_batch_limit,
        llm_compaction_policy,
        llm_compaction_breaker_policy,
        calibration_rollout_policy,
        semantic_fold_runtime_config,
        chat_model,
    })
}

pub fn resolve_semantic_fold_runtime_config(
    configured: Option<&SemanticFoldProfileConfig>,
    chat_model: &ResolvedChatModelConfig,
) -> Result<SemanticFoldRuntimeConfig> {
    let Some(configured) = configured else {
        return Ok(SemanticFoldRuntimeConfig::default());
    };
    configured.validate()?;
    let runtime = SemanticFoldRuntimeConfig {
        enabled: configured.enabled,
        kill_switch: configured.kill_switch,
        workspace_allowlist: configured.workspace_allowlist.clone(),
        route_allowlist: configured
            .routes
            .iter()
            .map(|route| SemanticRouteAllowlistEntry {
                route_id: route.route_id.clone(),
                provider_id: route.provider.clone(),
                model_id: route.model.clone(),
                data_processing_policy_id: route.data_processing_policy_id.clone(),
                data_processing_policy_revision: route.data_processing_policy_revision,
            })
            .collect(),
    };
    runtime.validate().map_err(|error| anyhow!(error))?;
    if runtime.enabled {
        let primary = chat_model.provider_status();
        if runtime.route_allowlist.iter().any(|route| {
            route.route_id != "primary"
                || route.provider_id != primary.provider
                || route.model_id != primary.active_model
        }) {
            return Err(anyhow!(
                "semantic_fold routes must exactly match the configured primary chat model"
            ));
        }
    }
    Ok(runtime)
}

fn fail_closed_bool_env(name: &str, default: bool) -> Result<bool> {
    match env::var(name) {
        Ok(raw) => Ok(parse_bool(name, &raw).unwrap_or(false)),
        Err(env::VarError::NotPresent) => Ok(default),
        Err(error) => Err(anyhow!("{name} is not valid Unicode: {error}")),
    }
}

fn bounded_env_u64(name: &str, default: u64, minimum: u64, maximum: u64) -> Result<u64> {
    let value = match env::var(name) {
        Ok(raw) => raw
            .parse::<u64>()
            .with_context(|| format!("invalid {name}"))?,
        Err(env::VarError::NotPresent) => default,
        Err(error) => return Err(anyhow!("{name} is not valid Unicode: {error}")),
    };
    if !(minimum..=maximum).contains(&value) {
        return Err(anyhow!("{name} must be in {minimum}..={maximum}"));
    }
    Ok(value)
}

fn resolve_scheduler_config(
    profile: Option<&SchedulerProfileConfig>,
    legacy: Option<&BackgroundSchedulerProfileConfig>,
) -> Result<ResolvedSchedulerConfig> {
    let defaults = default_scheduler_config();
    let background_profile = profile.map(|value| &value.background_jobs);
    let trigger_profile = profile.map(|value| &value.stewardship.triggers);
    let automation_profile = profile.map(|value| &value.stewardship.automations);
    let retry_profile = profile.map(|value| &value.retry);
    let mut resolved = ResolvedSchedulerConfig {
        maintenance: resolve_scheduler_worker("ZEN_AGENT_SCHEDULER_MAINTENANCE", profile.map(|value| &value.maintenance), &defaults.maintenance, None, None)?,
        enabled: resolve_bool(
            "ZEN_AGENT_SCHEDULER_ENABLED",
            profile.and_then(|value| value.enabled),
            defaults.enabled,
        )?,
        holder_id: env::var("ZEN_AGENT_SCHEDULER_HOLDER_ID")
            .ok()
            .or_else(|| profile.and_then(|value| value.holder_id.clone()))
            .unwrap_or(defaults.holder_id),
        shutdown_grace_ms: resolve_u64(
            "ZEN_AGENT_SCHEDULER_SHUTDOWN_GRACE_MS",
            profile.and_then(|value| value.shutdown_grace_ms),
            defaults.shutdown_grace_ms,
        )?,
        background_jobs: resolve_scheduler_worker(
            "ZEN_AGENT_SCHEDULER_BACKGROUND_JOBS",
            background_profile,
            &defaults.background_jobs,
            legacy.and_then(|value| value.enabled),
            legacy.and_then(|value| value.tick_interval_ms),
        )?,
        stewardship: ResolvedStewardshipSchedulerConfig {
            enabled: resolve_bool(
                "ZEN_AGENT_SCHEDULER_STEWARDSHIP_ENABLED",
                profile.and_then(|value| value.stewardship.enabled),
                defaults.stewardship.enabled,
            )?,
            triggers: resolve_scheduler_worker(
                "ZEN_AGENT_SCHEDULER_STEWARDSHIP_TRIGGERS",
                trigger_profile,
                &defaults.stewardship.triggers,
                None,
                None,
            )?,
            automations: resolve_scheduler_worker(
                "ZEN_AGENT_SCHEDULER_STEWARDSHIP_AUTOMATIONS",
                automation_profile,
                &defaults.stewardship.automations,
                None,
                None,
            )?,
        },
        retry: resolve_scheduler_retry(retry_profile, &defaults.retry)?,
    };

    // Existing variables remain the final compatibility fallback for Background Jobs.
    if env::var_os("ZEN_AGENT_SCHEDULER_BACKGROUND_JOBS_ENABLED").is_none() {
        resolved.background_jobs.enabled =
            resolve_background_scheduler_enabled(Some(&BackgroundSchedulerProfileConfig {
                enabled: Some(resolved.background_jobs.enabled),
                tick_interval_ms: Some(resolved.background_jobs.interval_ms),
            }))?;
    }
    if env::var_os("ZEN_AGENT_SCHEDULER_BACKGROUND_JOBS_INTERVAL_MS").is_none() {
        resolved.background_jobs.interval_ms = resolve_background_scheduler_tick_interval_ms(
            Some(&BackgroundSchedulerProfileConfig {
                enabled: Some(resolved.background_jobs.enabled),
                tick_interval_ms: Some(resolved.background_jobs.interval_ms),
            }),
        )?;
    }
    validate_scheduler_config(&resolved)?;
    Ok(resolved)
}

fn resolve_scheduler_worker(
    prefix: &str,
    profile: Option<&SchedulerWorkerProfileConfig>,
    defaults: &ResolvedSchedulerWorkerConfig,
    legacy_enabled: Option<bool>,
    legacy_interval_ms: Option<u64>,
) -> Result<ResolvedSchedulerWorkerConfig> {
    Ok(ResolvedSchedulerWorkerConfig {
        enabled: resolve_bool(
            &format!("{prefix}_ENABLED"),
            profile.and_then(|value| value.enabled).or(legacy_enabled),
            defaults.enabled,
        )?,
        interval_ms: resolve_u64(
            &format!("{prefix}_INTERVAL_MS"),
            profile
                .and_then(|value| value.interval_ms)
                .or(legacy_interval_ms),
            defaults.interval_ms,
        )?,
        batch_limit: resolve_usize(
            &format!("{prefix}_BATCH_LIMIT"),
            profile.and_then(|value| value.batch_limit),
            defaults.batch_limit,
        )?,
        max_concurrency: resolve_usize(
            &format!("{prefix}_MAX_CONCURRENCY"),
            profile.and_then(|value| value.max_concurrency),
            defaults.max_concurrency,
        )?,
        lease_ttl_ms: resolve_u64(
            &format!("{prefix}_LEASE_TTL_MS"),
            profile.and_then(|value| value.lease_ttl_ms),
            defaults.lease_ttl_ms,
        )?,
        execution_timeout_ms: resolve_u64(
            &format!("{prefix}_EXECUTION_TIMEOUT_MS"),
            profile.and_then(|value| value.execution_timeout_ms),
            defaults.execution_timeout_ms,
        )?,
    })
}

fn resolve_scheduler_retry(
    profile: Option<&SchedulerRetryProfileConfig>,
    defaults: &ResolvedSchedulerRetryConfig,
) -> Result<ResolvedSchedulerRetryConfig> {
    Ok(ResolvedSchedulerRetryConfig {
        max_attempts: resolve_u32(
            "ZEN_AGENT_SCHEDULER_RETRY_MAX_ATTEMPTS",
            profile.and_then(|value| value.max_attempts),
            defaults.max_attempts,
        )?,
        base_delay_ms: resolve_u64(
            "ZEN_AGENT_SCHEDULER_RETRY_BASE_DELAY_MS",
            profile.and_then(|value| value.base_delay_ms),
            defaults.base_delay_ms,
        )?,
        max_delay_ms: resolve_u64(
            "ZEN_AGENT_SCHEDULER_RETRY_MAX_DELAY_MS",
            profile.and_then(|value| value.max_delay_ms),
            defaults.max_delay_ms,
        )?,
    })
}

fn resolve_bool(name: &str, profile: Option<bool>, default: bool) -> Result<bool> {
    env::var(name)
        .ok()
        .map(|raw| parse_bool(name, &raw))
        .transpose()
        .map(|value| value.or(profile).unwrap_or(default))
}

fn resolve_u64(name: &str, profile: Option<u64>, default: u64) -> Result<u64> {
    env::var(name)
        .ok()
        .map(|raw| {
            raw.parse::<u64>()
                .with_context(|| format!("invalid {name}"))
        })
        .transpose()
        .map(|value| value.or(profile).unwrap_or(default))
}

fn resolve_u32(name: &str, profile: Option<u32>, default: u32) -> Result<u32> {
    env::var(name)
        .ok()
        .map(|raw| {
            raw.parse::<u32>()
                .with_context(|| format!("invalid {name}"))
        })
        .transpose()
        .map(|value| value.or(profile).unwrap_or(default))
}

fn resolve_usize(name: &str, profile: Option<usize>, default: usize) -> Result<usize> {
    env::var(name)
        .ok()
        .map(|raw| {
            raw.parse::<usize>()
                .with_context(|| format!("invalid {name}"))
        })
        .transpose()
        .map(|value| value.or(profile).unwrap_or(default))
}

fn validate_scheduler_config(config: &ResolvedSchedulerConfig) -> Result<()> {
    let holder = config.holder_id.trim();
    if holder.is_empty() || holder.len() > 128 {
        return Err(anyhow!("scheduler holder_id must contain 1..=128 bytes"));
    }
    if config.shutdown_grace_ms == 0 {
        return Err(anyhow!(
            "scheduler shutdown_grace_ms must be greater than 0"
        ));
    }
    for (name, worker) in [
        ("maintenance", &config.maintenance),
        ("background_jobs", &config.background_jobs),
        ("stewardship.triggers", &config.stewardship.triggers),
        ("stewardship.automations", &config.stewardship.automations),
    ] {
        if worker.interval_ms == 0
            || !(1..=100).contains(&worker.batch_limit)
            || worker.max_concurrency == 0
            || worker.lease_ttl_ms == 0
            || worker.execution_timeout_ms == 0
        {
            return Err(anyhow!("scheduler {name} values must be greater than 0"));
        }
        if worker.batch_limit < worker.max_concurrency {
            return Err(anyhow!(
                "scheduler {name} batch_limit must be >= max_concurrency"
            ));
        }
    }
    if config.retry.max_attempts == 0
        || config.retry.base_delay_ms == 0
        || config.retry.max_delay_ms == 0
        || config.retry.base_delay_ms > config.retry.max_delay_ms
    {
        return Err(anyhow!("scheduler retry values are invalid"));
    }
    Ok(())
}

fn resolve_llm_compaction_policy(
    profile: Option<&LlmCompactionProfileConfig>,
) -> Result<LlmCompactionPolicy> {
    let Some(profile) = profile else {
        return Ok(LlmCompactionPolicy::default());
    };
    let defaults = LlmCompactionPolicy::default();
    let mode = match profile.mode.as_deref().unwrap_or(defaults.mode.as_str()) {
        "deterministic" | "Deterministic" => LlmCompactionMode::Deterministic,
        "llm_assisted" | "LlmAssisted" => LlmCompactionMode::LlmAssisted,
        "fallback" | "Fallback" => LlmCompactionMode::Fallback,
        value => {
            return Err(anyhow!(
                "unsupported llm_compaction.mode `{value}` (expected deterministic|llm_assisted|fallback)"
            ))
        }
    };
    let fallback = match profile
        .fallback
        .as_deref()
        .unwrap_or(defaults.fallback.as_str())
    {
        "deterministic" | "Deterministic" => LlmCompactionFallbackPolicy::Deterministic,
        "reject" | "Reject" => LlmCompactionFallbackPolicy::Reject,
        value => {
            return Err(anyhow!(
                "unsupported llm_compaction.fallback `{value}` (expected deterministic|reject)"
            ))
        }
    };
    let policy = LlmCompactionPolicy {
        enabled: profile.enabled,
        mode,
        max_input_units: profile.max_input_units.unwrap_or(defaults.max_input_units),
        max_output_units: profile
            .max_output_units
            .unwrap_or(defaults.max_output_units),
        timeout_ms: profile.timeout_ms.unwrap_or(defaults.timeout_ms),
        min_pressure_state: profile
            .min_pressure_state
            .clone()
            .unwrap_or(defaults.min_pressure_state),
        fallback,
    };
    policy.validate()?;
    Ok(policy)
}

fn resolve_llm_compaction_breaker_policy(
    profile: Option<&LlmCompactionBreakerProfileConfig>,
) -> Result<LlmCompactionBreakerPolicy> {
    let Some(profile) = profile else {
        return Ok(LlmCompactionBreakerPolicy::default());
    };
    let defaults = LlmCompactionBreakerPolicy::default();
    let policy = LlmCompactionBreakerPolicy {
        failure_threshold: profile
            .failure_threshold
            .unwrap_or(defaults.failure_threshold),
        open_cooldown_seconds: profile
            .open_cooldown_seconds
            .unwrap_or(defaults.open_cooldown_seconds),
        max_attempt_cost_micros: profile
            .max_attempt_cost_micros
            .or(defaults.max_attempt_cost_micros),
    };
    policy.validate()?;
    Ok(policy)
}

fn resolve_memory_deposition_policy(
    profile: Option<&MemoryDepositionProfileConfig>,
) -> Result<MemoryDepositionPolicy> {
    let Some(profile) = profile else {
        return Ok(MemoryDepositionPolicy::default());
    };
    let archivist_mode = match profile.archivist_mode.as_str() {
        "off" => MemoryArchivistMode::Off,
        "deterministic" => MemoryArchivistMode::Deterministic,
        "llm_assisted" => {
            return Err(anyhow!(
                "memory deposition llm_assisted archivist is not production ready"
            ))
        }
        value => {
            return Err(anyhow!(
                "unsupported memory deposition archivist_mode `{value}`"
            ))
        }
    };
    let preset = match profile.preset.as_str() {
        "disabled" => MemoryArchivistPreset::Disabled,
        "explicit_only" => MemoryArchivistPreset::ExplicitOnly,
        "background_explicit" => MemoryArchivistPreset::BackgroundExplicit,
        "threshold" => MemoryArchivistPreset::Threshold,
        value => return Err(anyhow!("unsupported memory deposition preset `{value}`")),
    };
    let mut thresholds = MemoryArchivistThresholds::default();
    if let Some(config) = &profile.thresholds {
        thresholds.enabled = config.enabled;
        thresholds.turn_count = config.turn_count.unwrap_or(thresholds.turn_count);
        thresholds.tool_call_count = config.tool_call_count.unwrap_or(thresholds.tool_call_count);
        thresholds.context_pressure_basis_points = config
            .context_pressure_basis_points
            .unwrap_or(thresholds.context_pressure_basis_points);
        thresholds.max_source_events = config
            .max_source_events
            .unwrap_or(thresholds.max_source_events);
        thresholds.max_candidates = config.max_candidates.unwrap_or(thresholds.max_candidates);
        thresholds.max_preview_chars = config
            .max_preview_chars
            .unwrap_or(thresholds.max_preview_chars);
        thresholds.timeout_ms = config.timeout_ms.unwrap_or(thresholds.timeout_ms);
    }
    let policy = MemoryDepositionPolicy {
        enabled: profile.enabled,
        archivist_mode,
        archivist_trigger: if preset == MemoryArchivistPreset::Threshold {
            MemoryArchivistTrigger::Threshold
        } else {
            MemoryArchivistTrigger::ExplicitOnly
        },
        preset,
        max_source_events: thresholds.max_source_events,
        max_candidates: thresholds.max_candidates,
        max_preview_chars: thresholds.max_preview_chars,
        timeout_ms: thresholds.timeout_ms,
        thresholds,
        ..MemoryDepositionPolicy::default()
    };
    policy.validate()?;
    Ok(policy)
}

fn resolve_profile_dir(profile_dir: PathBuf) -> Result<PathBuf> {
    if profile_dir.is_absolute() {
        Ok(profile_dir)
    } else {
        Ok(std::env::current_dir()?.join(profile_dir))
    }
}

fn resolve_background_scheduler_enabled(
    profile: Option<&BackgroundSchedulerProfileConfig>,
) -> Result<bool> {
    env::var("ZEN_AGENT_BACKGROUND_SCHEDULER_ENABLED")
        .ok()
        .map(|raw| parse_bool("ZEN_AGENT_BACKGROUND_SCHEDULER_ENABLED", &raw))
        .transpose()
        .map(|value| {
            value
                .or_else(|| profile.and_then(|config| config.enabled))
                .unwrap_or_else(default_background_scheduler_enabled)
        })
}

fn resolve_background_scheduler_tick_interval_ms(
    profile: Option<&BackgroundSchedulerProfileConfig>,
) -> Result<u64> {
    let value = env::var("ZEN_AGENT_BACKGROUND_SCHEDULER_TICK_INTERVAL_MS")
        .ok()
        .map(|raw| {
            raw.parse::<u64>()
                .context("invalid ZEN_AGENT_BACKGROUND_SCHEDULER_TICK_INTERVAL_MS")
        })
        .transpose()?
        .or_else(|| profile.and_then(|config| config.tick_interval_ms))
        .unwrap_or_else(default_background_scheduler_tick_interval_ms);

    if value == 0 {
        return Err(anyhow!(
            "background scheduler tick_interval_ms must be greater than 0"
        ));
    }

    Ok(value)
}

fn resolve_channel_delivery_ticker_enabled(
    profile: Option<&ChannelDeliveryTickerProfileConfig>,
) -> Result<bool> {
    env::var("ZEN_AGENT_CHANNEL_DELIVERY_TICKER_ENABLED")
        .ok()
        .map(|raw| parse_bool("ZEN_AGENT_CHANNEL_DELIVERY_TICKER_ENABLED", &raw))
        .transpose()
        .map(|value| {
            value
                .or_else(|| profile.and_then(|config| config.enabled))
                .unwrap_or_else(default_channel_delivery_ticker_enabled)
        })
}

fn resolve_channel_delivery_tick_interval_ms(
    profile: Option<&ChannelDeliveryTickerProfileConfig>,
) -> Result<u64> {
    let value = env::var("ZEN_AGENT_CHANNEL_DELIVERY_TICK_INTERVAL_MS")
        .ok()
        .map(|raw| {
            raw.parse::<u64>()
                .context("invalid ZEN_AGENT_CHANNEL_DELIVERY_TICK_INTERVAL_MS")
        })
        .transpose()?
        .or_else(|| profile.and_then(|config| config.tick_interval_ms))
        .unwrap_or_else(default_channel_delivery_tick_interval_ms);

    if value == 0 {
        return Err(anyhow!(
            "channel delivery ticker tick_interval_ms must be greater than 0"
        ));
    }

    Ok(value)
}

fn resolve_channel_delivery_tick_batch_limit(
    profile: Option<&ChannelDeliveryTickerProfileConfig>,
) -> Result<usize> {
    let value = env::var("ZEN_AGENT_CHANNEL_DELIVERY_TICK_BATCH_LIMIT")
        .ok()
        .map(|raw| {
            raw.parse::<usize>()
                .context("invalid ZEN_AGENT_CHANNEL_DELIVERY_TICK_BATCH_LIMIT")
        })
        .transpose()?
        .or_else(|| profile.and_then(|config| config.batch_limit))
        .unwrap_or_else(default_channel_delivery_tick_batch_limit);

    if value == 0 {
        return Err(anyhow!(
            "channel delivery ticker batch_limit must be greater than 0"
        ));
    }

    Ok(value)
}

fn resolve_channel_delivery_ticker_adapter_ids(
    profile: Option<&ChannelDeliveryTickerProfileConfig>,
) -> Result<Vec<String>> {
    let raw_ids = env::var("ZEN_AGENT_CHANNEL_DELIVERY_TICKER_ADAPTER_IDS")
        .ok()
        .map(|raw| {
            raw.split(',')
                .map(str::trim)
                .map(ToOwned::to_owned)
                .collect::<Vec<_>>()
        })
        .or_else(|| profile.map(|config| config.adapter_ids.clone()))
        .unwrap_or_else(default_channel_delivery_ticker_adapter_ids);

    let mut seen = HashSet::new();
    let mut ids = Vec::new();
    for id in raw_ids {
        let id = id.trim().to_owned();
        if id.is_empty() {
            return Err(anyhow!(
                "channel delivery ticker adapter_ids must be non-empty"
            ));
        }
        if seen.insert(id.clone()) {
            ids.push(id);
        }
    }

    Ok(ids)
}

fn resolve_channel_delivery_worker_lease_enabled(
    profile: Option<&ChannelDeliveryTickerProfileConfig>,
) -> Result<bool> {
    env::var("ZEN_AGENT_CHANNEL_DELIVERY_WORKER_LEASE_ENABLED")
        .ok()
        .map(|raw| parse_bool("ZEN_AGENT_CHANNEL_DELIVERY_WORKER_LEASE_ENABLED", &raw))
        .transpose()
        .map(|value| {
            value
                .or_else(|| profile.and_then(|config| config.lease_enabled))
                .unwrap_or_else(default_channel_delivery_worker_lease_enabled)
        })
}

fn resolve_channel_delivery_worker_lease_ttl_ms(
    profile: Option<&ChannelDeliveryTickerProfileConfig>,
) -> Result<u64> {
    let value = env::var("ZEN_AGENT_CHANNEL_DELIVERY_WORKER_LEASE_TTL_MS")
        .ok()
        .map(|raw| {
            raw.parse::<u64>()
                .context("invalid ZEN_AGENT_CHANNEL_DELIVERY_WORKER_LEASE_TTL_MS")
        })
        .transpose()?
        .or_else(|| profile.and_then(|config| config.lease_ttl_ms))
        .unwrap_or_else(default_channel_delivery_worker_lease_ttl_ms);
    if value < 1_000 {
        return Err(anyhow!(
            "channel delivery worker lease_ttl_ms must be at least 1000"
        ));
    }
    Ok(value)
}

fn resolve_channel_delivery_worker_holder_id(
    profile: Option<&ChannelDeliveryTickerProfileConfig>,
) -> Result<String> {
    let holder_id = env::var("ZEN_AGENT_CHANNEL_DELIVERY_WORKER_HOLDER_ID")
        .ok()
        .or_else(|| profile.and_then(|config| config.holder_id.clone()))
        .unwrap_or_else(default_channel_delivery_worker_holder_id);
    summarize_channel_delivery_worker_holder(&holder_id)?;
    Ok(holder_id)
}

fn resolve_channel_streaming_config(
    profile: Option<&ChannelStreamingProfileConfig>,
) -> Result<ResolvedChannelStreamingConfig> {
    let enabled = env::var("ZEN_AGENT_CHANNEL_STREAMING_ENABLED")
        .ok()
        .map(|raw| parse_bool("ZEN_AGENT_CHANNEL_STREAMING_ENABLED", &raw))
        .transpose()?
        .or_else(|| profile.and_then(|config| config.enabled))
        .unwrap_or_else(default_channel_streaming_enabled);
    let stream_update_interval_ms = env::var("ZEN_AGENT_CHANNEL_STREAM_UPDATE_INTERVAL_MS")
        .ok()
        .map(|raw| {
            raw.parse::<u64>()
                .context("invalid ZEN_AGENT_CHANNEL_STREAM_UPDATE_INTERVAL_MS")
        })
        .transpose()?
        .or_else(|| profile.and_then(|config| config.stream_update_interval_ms))
        .unwrap_or_else(default_channel_stream_update_interval_ms);
    let stream_min_chars_delta = env::var("ZEN_AGENT_CHANNEL_STREAM_MIN_CHARS_DELTA")
        .ok()
        .map(|raw| {
            raw.parse::<usize>()
                .context("invalid ZEN_AGENT_CHANNEL_STREAM_MIN_CHARS_DELTA")
        })
        .transpose()?
        .or_else(|| profile.and_then(|config| config.stream_min_chars_delta))
        .unwrap_or_else(default_channel_stream_min_chars_delta);
    let edit_failure_threshold = env::var("ZEN_AGENT_CHANNEL_STREAM_EDIT_FAILURE_THRESHOLD")
        .ok()
        .map(|raw| {
            raw.parse::<u32>()
                .context("invalid ZEN_AGENT_CHANNEL_STREAM_EDIT_FAILURE_THRESHOLD")
        })
        .transpose()?
        .or_else(|| profile.and_then(|config| config.edit_failure_threshold))
        .unwrap_or_else(default_channel_stream_edit_failure_threshold);

    if stream_update_interval_ms == 0 {
        return Err(anyhow!(
            "channel streaming stream_update_interval_ms must be greater than 0"
        ));
    }
    if stream_min_chars_delta == 0 {
        return Err(anyhow!(
            "channel streaming stream_min_chars_delta must be greater than 0"
        ));
    }
    if edit_failure_threshold == 0 {
        return Err(anyhow!(
            "channel streaming edit_failure_threshold must be greater than 0"
        ));
    }

    Ok(ResolvedChannelStreamingConfig {
        enabled,
        stream_update_interval_ms,
        stream_min_chars_delta,
        edit_failure_threshold,
    })
}

fn parse_bool(name: &str, raw: &str) -> Result<bool> {
    match raw.to_ascii_lowercase().as_str() {
        "true" | "1" | "yes" | "on" => Ok(true),
        "false" | "0" | "no" | "off" => Ok(false),
        _ => Err(anyhow!("invalid {name}")),
    }
}

fn resolve_chat_model_config(
    profile: Option<&ChatModelProfileConfig>,
) -> Result<ResolvedChatModelConfig> {
    validate_model_reliability_profile(profile.and_then(|value| value.reliability.as_ref()))?;

    let provider = env::var("ZEN_AGENT_MODEL_PROVIDER")
        .ok()
        .or_else(|| profile.map(|config| config.provider.clone()))
        .unwrap_or_else(|| "stub".to_owned());
    let configured_tool_name_policy = profile
        .and_then(|config| config.tool_name_policy.as_deref())
        .map(ToolNamePolicy::parse)
        .transpose()?
        .unwrap_or(ToolNamePolicy::Auto);

    let resolved = match provider.as_str() {
        "stub" => resolve_stub_chat_model_config(profile, configured_tool_name_policy),
        "openai-compatible" => {
            let base_url = required_chat_model_field(
                "base_url",
                env::var("ZEN_AGENT_MODEL_BASE_URL").ok(),
                profile.and_then(|config| config.base_url.clone()),
            )?;
            let model = required_chat_model_field(
                "model",
                env::var("ZEN_AGENT_MODEL_NAME").ok(),
                profile.and_then(|config| config.model.clone()),
            )?;
            let api_key_env = required_chat_model_field(
                "api_key_env",
                env::var("ZEN_AGENT_MODEL_API_KEY_ENV").ok(),
                profile.and_then(|config| config.api_key_env.clone()),
            )?;
            let timeout_secs = env::var("ZEN_AGENT_MODEL_TIMEOUT_SECS")
                .ok()
                .map(|raw| {
                    raw.parse::<u64>()
                        .context("invalid ZEN_AGENT_MODEL_TIMEOUT_SECS")
                })
                .transpose()?
                .or_else(|| profile.and_then(|config| config.timeout_secs))
                .unwrap_or(30);
            let (capabilities, models) =
                resolve_openai_compatible_provider_state(profile, model.as_str())?;
            let reliability = resolve_model_reliability_config(
                profile,
                model.as_str(),
                timeout_secs,
                configured_tool_name_policy,
                &capabilities,
                &models,
            )?;
            Ok(ResolvedChatModelConfig::OpenAiCompatible {
                base_url,
                model,
                api_key_env,
                timeout_secs,
                configured_tool_name_policy,
                effective_tool_name_policy: configured_tool_name_policy
                    .resolve(ProviderApiFormat::OpenAiCompatible),
                capabilities,
                models,
                reliability,
            })
        }
        _ => Err(anyhow!("unsupported chat model provider `{provider}`")),
    }?;
    if single_request_output_tokens()?.is_some() {
        let reliability = resolved.reliability();
        let policy = &reliability.policy;
        anyhow::ensure!(
            !policy.transient_recovery_enabled
                && policy.max_attempts_per_provider == 1
                && policy.max_total_attempts == 1
                && !policy.fallback_enabled
                && reliability.fallback_routes.is_empty()
                && policy.client_rebuild_after_failures.is_none(),
            "single-request mode requires one outer attempt, no recovery, rebuild or fallback"
        );
        anyhow::ensure!(
            env::var("ZEN_AGENT_LLM_PROVIDER_IMPL")
                .unwrap_or_else(|_| "taiyi".into())
                .eq_ignore_ascii_case("taiyi"),
            "single-request mode requires the bounded taiyi adapter"
        );
    }
    Ok(resolved)
}

/// Opt-in, operator-owned cap. Invalid values refuse startup before any request.
pub fn single_request_output_tokens() -> Result<Option<u32>> {
    match env::var("ZEN_AGENT_MODEL_SINGLE_REQUEST_MAX_OUTPUT_TOKENS") {
        Err(env::VarError::NotPresent) => Ok(None),
        Err(_) => Err(anyhow!("single-request output token cap is not Unicode")),
        Ok(raw) => {
            let value = raw
                .parse::<u32>()
                .context("single-request output token cap must be a positive integer")?;
            anyhow::ensure!(
                value > 0,
                "single-request output token cap must be positive"
            );
            Ok(Some(value))
        }
    }
}

fn resolve_stub_chat_model_config(
    profile: Option<&ChatModelProfileConfig>,
    configured_tool_name_policy: ToolNamePolicy,
) -> Result<ResolvedChatModelConfig> {
    let capabilities = profile
        .and_then(|config| config.capabilities.as_ref())
        .map(resolve_provider_capability_from_profile)
        .transpose()?
        .unwrap_or(ResolvedProviderCapability {
            streaming: true,
            tool_calls: true,
            max_context_units: Some(DEFAULT_PROFILE_MAX_CONTEXT_UNITS),
            unsupported_feature_reason: None,
        });
    let models = resolve_models_from_profile(profile, "stub", &capabilities, "Stub")?;
    let reliability = resolve_model_reliability_config(
        profile,
        "stub",
        profile.and_then(|value| value.timeout_secs).unwrap_or(30),
        configured_tool_name_policy,
        &capabilities,
        &models,
    )?;
    Ok(ResolvedChatModelConfig::Stub {
        configured_tool_name_policy,
        effective_tool_name_policy: configured_tool_name_policy.resolve(ProviderApiFormat::Stub),
        capabilities,
        models,
        reliability,
    })
}

fn validate_model_reliability_profile(
    config: Option<&ChatModelReliabilityProfileConfig>,
) -> Result<()> {
    let defaults = ModelReliabilityPolicy::default();
    let Some(config) = config else {
        return Ok(());
    };
    let per_provider = config
        .max_attempts_per_provider
        .unwrap_or(defaults.max_attempts_per_provider);
    let total = config
        .max_total_attempts
        .unwrap_or(defaults.max_total_attempts);
    let base = config.base_delay_ms.unwrap_or(defaults.base_delay_ms);
    let max = config.max_delay_ms.unwrap_or(defaults.max_delay_ms);
    let recovery = config
        .transient_recovery_enabled
        .unwrap_or(defaults.transient_recovery_enabled);

    if !(1..=5).contains(&per_provider) {
        return Err(anyhow!("max_attempts_per_provider must be in 1..=5"));
    }
    if !(1..=10).contains(&total) {
        return Err(anyhow!("max_total_attempts must be in 1..=10"));
    }
    if total < per_provider {
        return Err(anyhow!(
            "max_total_attempts must be greater than or equal to max_attempts_per_provider"
        ));
    }
    if !(50..=60_000).contains(&base) {
        return Err(anyhow!("base_delay_ms must be in 50..=60000"));
    }
    if max > 60_000 {
        return Err(anyhow!("max_delay_ms must not exceed 60000"));
    }
    if max < base {
        return Err(anyhow!(
            "max_delay_ms must be greater than or equal to base_delay_ms"
        ));
    }
    if let Some(threshold) = config.client_rebuild_after_failures {
        if threshold == 0 {
            return Err(anyhow!(
                "client_rebuild_after_failures must be greater than 0"
            ));
        }
        if threshold >= per_provider {
            return Err(anyhow!(
                "client_rebuild_after_failures must be less than max_attempts_per_provider"
            ));
        }
    }
    if config.fallback.routes.len() > 3 {
        return Err(anyhow!("fallback routes must contain at most 3 entries"));
    }
    if config.fallback.enabled && config.fallback.routes.is_empty() {
        return Err(anyhow!("fallback.enabled requires at least one route"));
    }
    if config.fallback.enabled && !recovery {
        return Err(anyhow!(
            "fallback cannot be enabled when transient recovery is disabled"
        ));
    }
    for route in &config.fallback.routes {
        if route.provider.trim().is_empty()
            || route.model.trim().is_empty()
            || route.api_key_env.trim().is_empty()
        {
            return Err(anyhow!(
                "fallback route provider, model, and api_key_env must be non-empty"
            ));
        }
        if matches!(route.timeout_secs, Some(0))
            || matches!(route.stream_idle_timeout_secs, Some(0))
        {
            return Err(anyhow!("fallback route timeouts must be greater than 0"));
        }
    }
    Ok(())
}

fn resolve_model_reliability_config(
    profile: Option<&ChatModelProfileConfig>,
    active_model: &str,
    request_timeout_default: u64,
    tool_name_policy: ToolNamePolicy,
    capabilities: &ResolvedProviderCapability,
    models: &[ResolvedModelEntry],
) -> Result<ResolvedModelReliabilityConfig> {
    let defaults = ModelReliabilityPolicy::default();
    let configured = profile.and_then(|value| value.reliability.as_ref());
    let policy = ModelReliabilityPolicy {
        transient_recovery_enabled: configured
            .and_then(|value| value.transient_recovery_enabled)
            .unwrap_or(defaults.transient_recovery_enabled),
        max_attempts_per_provider: configured
            .and_then(|value| value.max_attempts_per_provider)
            .unwrap_or(defaults.max_attempts_per_provider),
        max_total_attempts: configured
            .and_then(|value| value.max_total_attempts)
            .unwrap_or(defaults.max_total_attempts),
        base_delay_ms: configured
            .and_then(|value| value.base_delay_ms)
            .unwrap_or(defaults.base_delay_ms),
        max_delay_ms: configured
            .and_then(|value| value.max_delay_ms)
            .unwrap_or(defaults.max_delay_ms),
        client_rebuild_after_failures: configured
            .map(|value| value.client_rebuild_after_failures)
            .unwrap_or(defaults.client_rebuild_after_failures),
        fallback_enabled: configured
            .map(|value| value.fallback.enabled)
            .unwrap_or(false),
    };
    let active_entry = models.iter().find(|entry| entry.model == active_model);
    let request_timeout_secs = active_entry
        .and_then(|entry| entry.timeout_secs)
        .or_else(|| profile.and_then(|value| value.timeout_secs))
        .unwrap_or(request_timeout_default);
    let stream_idle_timeout_secs = active_entry
        .and_then(|entry| entry.stream_idle_timeout_secs)
        .or_else(|| profile.and_then(|value| value.stream_idle_timeout_secs))
        .unwrap_or(request_timeout_secs);
    let fallback_routes = configured
        .map(|value| value.fallback.routes.as_slice())
        .unwrap_or_default()
        .iter()
        .map(|route| resolve_fallback_status(route, tool_name_policy, capabilities))
        .collect();
    Ok(ResolvedModelReliabilityConfig {
        policy,
        request_timeout_secs,
        stream_idle_timeout_secs,
        fallback_routes,
    })
}

fn resolve_fallback_status(
    route: &FallbackRouteProfileConfig,
    tool_name_policy: ToolNamePolicy,
    capabilities: &ResolvedProviderCapability,
) -> ResolvedProviderStatus {
    let api_format = match route.provider.as_str() {
        "stub" => ProviderApiFormat::Stub,
        "anthropic-compatible" => ProviderApiFormat::AnthropicCompatible,
        _ => ProviderApiFormat::OpenAiCompatible,
    };
    let timeout_secs = route.timeout_secs.unwrap_or(30);
    let stream_idle_timeout_secs = route.stream_idle_timeout_secs.unwrap_or(timeout_secs);
    let model = ResolvedModelEntry {
        model: route.model.clone(),
        display_name: route.model.clone(),
        max_context_units: capabilities.max_context_units,
        supports_tools: capabilities.tool_calls,
        supports_streaming: capabilities.streaming,
        timeout_secs: route.timeout_secs,
        stream_idle_timeout_secs: route.stream_idle_timeout_secs,
        tool_calls_state: support_state(capabilities.tool_calls),
        tool_calls_unsupported_reason: unsupported_reason_from_capability(
            capabilities.tool_calls,
            capabilities.unsupported_feature_reason.clone(),
        ),
        streaming_state: support_state(capabilities.streaming),
        streaming_unsupported_reason: unsupported_reason_from_capability(
            capabilities.streaming,
            capabilities.unsupported_feature_reason.clone(),
        ),
    };
    ResolvedProviderStatus {
        provider: route.provider.clone(),
        api_format: api_format.as_str().to_owned(),
        configured_tool_name_policy: tool_name_policy,
        effective_tool_name_policy: tool_name_policy.resolve(api_format),
        provider_family: Some(route.provider.clone()),
        api_version: None,
        active_model: route.model.clone(),
        base_url: route.base_url.clone(),
        api_key_env: Some(route.api_key_env.clone()),
        timeout_secs,
        stream_idle_timeout_secs,
        streaming: capabilities.streaming,
        tool_calls: capabilities.tool_calls,
        streaming_state: support_state(capabilities.streaming),
        streaming_unsupported_reason: model.streaming_unsupported_reason.clone(),
        tool_calls_state: support_state(capabilities.tool_calls),
        tool_calls_unsupported_reason: model.tool_calls_unsupported_reason.clone(),
        max_context_units: capabilities.max_context_units,
        unsupported_feature_reason: capabilities.unsupported_feature_reason.clone(),
        models: vec![model],
    }
}

fn resolve_openai_compatible_provider_state(
    profile: Option<&ChatModelProfileConfig>,
    active_model: &str,
) -> Result<(ResolvedProviderCapability, Vec<ResolvedModelEntry>)> {
    let fallback_capability = ResolvedProviderCapability {
        streaming: false,
        tool_calls: true,
        max_context_units: Some(DEFAULT_PROFILE_MAX_CONTEXT_UNITS),
        unsupported_feature_reason: None,
    };
    let profile_capability = profile
        .and_then(|config| config.capabilities.as_ref())
        .map(resolve_provider_capability_from_profile)
        .transpose()?;
    let base = profile_capability.unwrap_or(fallback_capability);
    let mut models = resolve_models_from_profile(profile, active_model, &base, active_model)?;
    let active_entry = models
        .iter()
        .find(|entry| entry.model == active_model)
        .cloned();
    let capabilities = ResolvedProviderCapability {
        streaming: base.streaming,
        tool_calls: base.tool_calls,
        max_context_units: active_entry
            .as_ref()
            .and_then(|entry| entry.max_context_units)
            .or(base.max_context_units)
            .or(Some(DEFAULT_PROFILE_MAX_CONTEXT_UNITS)),
        unsupported_feature_reason: base.unsupported_feature_reason,
    };
    if !models.iter().any(|entry| entry.model == active_model) {
        models.push(ResolvedModelEntry {
            model: active_model.to_owned(),
            display_name: active_model.to_owned(),
            max_context_units: capabilities.max_context_units,
            supports_tools: capabilities.tool_calls,
            supports_streaming: capabilities.streaming,
            timeout_secs: None,
            stream_idle_timeout_secs: None,
            tool_calls_state: support_state(capabilities.tool_calls),
            tool_calls_unsupported_reason: unsupported_reason_from_capability(
                capabilities.tool_calls,
                capabilities.unsupported_feature_reason.clone(),
            ),
            streaming_state: support_state(capabilities.streaming),
            streaming_unsupported_reason: unsupported_reason_from_capability(
                capabilities.streaming,
                capabilities.unsupported_feature_reason.clone(),
            ),
        });
    }
    Ok((capabilities, models))
}

fn resolve_provider_capability_from_profile(
    profile: &ProviderCapabilityProfileConfig,
) -> Result<ResolvedProviderCapability> {
    if profile.streaming && profile.tool_calls && profile.unsupported_feature_reason.is_some() {
        return Err(anyhow!(
            "unsupported_feature_reason cannot be set for supported provider capabilities"
        ));
    }
    if matches!(profile.max_context_units, Some(0)) {
        return Err(anyhow!("provider max_context_units must be greater than 0"));
    }

    Ok(ResolvedProviderCapability {
        streaming: profile.streaming,
        tool_calls: profile.tool_calls,
        max_context_units: profile.max_context_units,
        unsupported_feature_reason: profile.unsupported_feature_reason.clone(),
    })
}

fn resolve_models_from_profile(
    profile: Option<&ChatModelProfileConfig>,
    active_model: &str,
    capabilities: &ResolvedProviderCapability,
    default_display_name: &str,
) -> Result<Vec<ResolvedModelEntry>> {
    let explicit_models_configured = profile
        .map(|config| !config.models.is_empty())
        .unwrap_or(false);
    let mut models: Vec<ResolvedModelEntry> = profile
        .map(|config| {
            config
                .models
                .iter()
                .map(resolve_model_entry_from_profile)
                .collect::<Result<Vec<_>>>()
        })
        .transpose()?
        .unwrap_or_default();
    if models.is_empty() {
        models.push(ResolvedModelEntry {
            model: active_model.to_owned(),
            display_name: default_display_name.to_owned(),
            max_context_units: capabilities
                .max_context_units
                .or(Some(DEFAULT_PROFILE_MAX_CONTEXT_UNITS)),
            supports_tools: capabilities.tool_calls,
            supports_streaming: capabilities.streaming,
            timeout_secs: None,
            stream_idle_timeout_secs: None,
            tool_calls_state: support_state(capabilities.tool_calls),
            tool_calls_unsupported_reason: unsupported_reason_from_capability(
                capabilities.tool_calls,
                capabilities.unsupported_feature_reason.clone(),
            ),
            streaming_state: support_state(capabilities.streaming),
            streaming_unsupported_reason: unsupported_reason_from_capability(
                capabilities.streaming,
                capabilities.unsupported_feature_reason.clone(),
            ),
        });
    }
    validate_configured_model_set(
        profile
            .map(|config| config.provider.as_str())
            .unwrap_or("stub"),
        active_model,
        &models,
        explicit_models_configured,
    )?;
    Ok(models)
}

fn validate_configured_model_set(
    provider: &str,
    active_model: &str,
    models: &[ResolvedModelEntry],
    explicit_models_configured: bool,
) -> Result<()> {
    let mut seen = HashSet::new();
    for entry in models {
        if entry.model.trim().is_empty() {
            return Err(anyhow!("{provider} configured model id must be non-empty"));
        }
        if !seen.insert(entry.model.as_str()) {
            return Err(anyhow!("duplicate configured model `{}`", entry.model));
        }
    }

    if explicit_models_configured && !models.iter().any(|entry| entry.model == active_model) {
        return Err(anyhow!(
            "{provider} active model `{active_model}` must be present in configured models"
        ));
    }

    Ok(())
}

fn validate_model_capability_reason(
    model: &str,
    capability: &str,
    supported: bool,
    unsupported_reason: Option<&str>,
) -> Result<()> {
    if supported && unsupported_reason.is_some() {
        return Err(anyhow!(
            "{capability}_unsupported_reason cannot be set for supported capability on model `{model}`"
        ));
    }
    if !supported && unsupported_reason.map(str::trim).unwrap_or("").is_empty() {
        return Err(anyhow!(
            "{capability}_unsupported_reason must be set for unsupported capability on model `{model}`"
        ));
    }
    Ok(())
}

fn resolve_model_entry_from_profile(entry: &ModelProfileEntry) -> Result<ResolvedModelEntry> {
    validate_model_capability_reason(
        entry.model.as_str(),
        "tool_calls",
        entry.supports_tools,
        entry.tool_calls_unsupported_reason.as_deref(),
    )?;
    validate_model_capability_reason(
        entry.model.as_str(),
        "streaming",
        entry.supports_streaming,
        entry.streaming_unsupported_reason.as_deref(),
    )?;
    if matches!(entry.max_context_units, Some(0)) {
        return Err(anyhow!(
            "model `{}` max_context_units must be greater than 0",
            entry.model
        ));
    }

    Ok(ResolvedModelEntry {
        model: entry.model.clone(),
        display_name: entry.display_name.clone(),
        max_context_units: entry.max_context_units,
        supports_tools: entry.supports_tools,
        supports_streaming: entry.supports_streaming,
        timeout_secs: entry.timeout_secs,
        stream_idle_timeout_secs: entry.stream_idle_timeout_secs,
        tool_calls_state: support_state(entry.supports_tools),
        tool_calls_unsupported_reason: unsupported_reason_from_model(
            entry.supports_tools,
            entry.tool_calls_unsupported_reason.clone(),
        ),
        streaming_state: support_state(entry.supports_streaming),
        streaming_unsupported_reason: unsupported_reason_from_model(
            entry.supports_streaming,
            entry.streaming_unsupported_reason.clone(),
        ),
    })
}

fn support_state(supported: bool) -> String {
    if supported {
        CapabilitySupportState::Supported.as_str().to_owned()
    } else {
        CapabilitySupportState::Unsupported.as_str().to_owned()
    }
}

fn unsupported_reason_from_capability(supported: bool, reason: Option<String>) -> Option<String> {
    if supported {
        None
    } else {
        default_unsupported_reason(reason, UnsupportedCapabilityReason::ProviderUnsupported)
    }
}

fn unsupported_reason_from_model(supported: bool, reason: Option<String>) -> Option<String> {
    if supported {
        None
    } else {
        default_unsupported_reason(reason, UnsupportedCapabilityReason::ModelUnsupported)
    }
}

fn default_unsupported_reason(
    reason: Option<String>,
    fallback: UnsupportedCapabilityReason,
) -> Option<String> {
    reason.or_else(|| Some(fallback.as_str().to_owned()))
}

fn required_chat_model_field(
    field_name: &str,
    env_value: Option<String>,
    profile_value: Option<String>,
) -> Result<String> {
    let value = env_value.or(profile_value).unwrap_or_default();
    if value.trim().is_empty() {
        return Err(anyhow!(
            "openai-compatible chat_model requires non-empty {field_name}"
        ));
    }

    Ok(value)
}

#[cfg(test)]
mod channel_delivery_ticker_config_tests {
    use super::*;

    #[test]
    fn channel_delivery_ticker_defaults_to_disabled() {
        assert!(!default_channel_delivery_ticker_enabled());
        assert_eq!(default_channel_delivery_tick_interval_ms(), 2_000);
        assert_eq!(default_channel_delivery_tick_batch_limit(), 20);
        assert_eq!(
            default_channel_delivery_ticker_adapter_ids(),
            vec!["feishu.default".to_owned()]
        );
        assert!(default_channel_delivery_worker_lease_enabled());
        assert_eq!(default_channel_delivery_worker_lease_ttl_ms(), 10_000);
        assert!(default_channel_delivery_worker_holder_id().starts_with("zen-agent-service:"));
    }

    #[test]
    fn channel_streaming_defaults_to_disabled() {
        assert!(!default_channel_streaming_enabled());
        assert_eq!(default_channel_stream_update_interval_ms(), 1_500);
        assert_eq!(default_channel_stream_min_chars_delta(), 48);
        assert_eq!(default_channel_stream_edit_failure_threshold(), 2);
    }
}

#[cfg(test)]
mod local_workbench_config_tests {
    use super::*;
    use zen_agent_core::LocalWorkbenchProfileConfig;

    fn valid_workbench_config() -> LocalWorkbenchProfileConfig {
        LocalWorkbenchProfileConfig {
            enabled: true,
            listen_address: "127.0.0.1:0".to_owned(),
            allowed_origins: vec![
                "http://127.0.0.1:5173".to_owned(),
                "http://localhost:5173".to_owned(),
                "tauri://localhost".to_owned(),
            ],
            max_sse_connections: 8,
        }
    }

    #[test]
    fn resolve_local_workbench_fail_closed_matrix() {
        let bind: SocketAddr = "127.0.0.1:50051".parse().unwrap();

        let mut disabled = valid_workbench_config();
        disabled.enabled = false;
        assert_eq!(
            resolve_local_workbench(Some(&disabled), false, bind, None).unwrap(),
            None
        );

        for raw in ["0.0.0.0:8787", "192.168.1.5:8787"] {
            let mut config = valid_workbench_config();
            config.listen_address = raw.to_owned();
            let error = resolve_local_workbench(Some(&config), false, bind, None).unwrap_err();
            assert!(
                error
                    .to_string()
                    .contains("workbench.non_loopback_listen_forbidden"),
                "unexpected error for {raw}: {error}"
            );
        }

        let mut empty_origins = valid_workbench_config();
        empty_origins.allowed_origins.clear();
        let too_many = LocalWorkbenchProfileConfig {
            allowed_origins: (0..17)
                .map(|index| format!("http://127.0.0.1:{}", 5_100 + index))
                .collect(),
            ..valid_workbench_config()
        };
        let wildcard = LocalWorkbenchProfileConfig {
            allowed_origins: vec!["*".to_owned()],
            ..valid_workbench_config()
        };
        let with_path = LocalWorkbenchProfileConfig {
            allowed_origins: vec!["http://localhost:5173/app".to_owned()],
            ..valid_workbench_config()
        };
        let remote_http = LocalWorkbenchProfileConfig {
            allowed_origins: vec!["http://evil.example:5173".to_owned()],
            ..valid_workbench_config()
        };
        let invalid_origin_cases = vec![
            "http://localhost:5173/app".to_owned(),
            "http://localhost:5173/..".to_owned(),
            "http://localhost:5173?x=1".to_owned(),
            "http://localhost:5173#frag".to_owned(),
            "http://user@localhost:5173".to_owned(),
            "http://localhost:5173/".to_owned(),
            format!("tauri://localhost/{}", "a".repeat(512)),
        ];
        for origin in invalid_origin_cases {
            let config = LocalWorkbenchProfileConfig {
                allowed_origins: vec![origin.clone()],
                ..valid_workbench_config()
            };
            let error = resolve_local_workbench(Some(&config), false, bind, None).unwrap_err();
            assert!(
                error
                    .to_string()
                    .contains("workbench.invalid_allowed_origin"),
                "unexpected error for {origin}: {error}"
            );
        }
        let mut invalid_listen = valid_workbench_config();
        invalid_listen.listen_address = "not-a-socket-address".to_owned();
        let error = resolve_local_workbench(Some(&invalid_listen), false, bind, None).unwrap_err();
        assert!(
            error
                .to_string()
                .contains("workbench.non_loopback_listen_forbidden"),
            "unexpected error: {error}"
        );
        let mut ipv6_config = valid_workbench_config();
        ipv6_config.listen_address = "[::1]:0".to_owned();
        ipv6_config.allowed_origins = vec![
            "http://[::1]:5173".to_owned(),
            "app://localhost".to_owned(),
            "http://127.0.0.1:5173".to_owned(),
            "http://127.0.0.1:5173".to_owned(),
        ];
        let ipv6_resolved =
            resolve_local_workbench(Some(&ipv6_config), false, bind, None)
                .unwrap()
                .expect("ipv6 workbench config");
        assert_eq!(
            ipv6_resolved.listen_address,
            "[::1]:0".parse::<SocketAddr>().unwrap()
        );
        assert_eq!(
            ipv6_resolved.allowed_origins,
            vec![
                "http://[::1]:5173".to_owned(),
                "app://localhost".to_owned(),
                "http://127.0.0.1:5173".to_owned()
            ]
        );
        for config in [empty_origins, too_many, wildcard, with_path, remote_http] {
            let error = resolve_local_workbench(Some(&config), false, bind, None).unwrap_err();
            assert!(
                error
                    .to_string()
                    .contains("workbench.invalid_allowed_origin"),
                "unexpected error: {error}"
            );
        }

        for limit in [0, 17] {
            let mut config = valid_workbench_config();
            config.max_sse_connections = limit;
            let error = resolve_local_workbench(Some(&config), false, bind, None).unwrap_err();
            assert!(
                error.to_string().contains("workbench.invalid_sse_limit"),
                "unexpected error for limit {limit}: {error}"
            );
        }

        let mut conflict_bind = valid_workbench_config();
        conflict_bind.listen_address = "127.0.0.1:50051".to_owned();
        let error = resolve_local_workbench(Some(&conflict_bind), false, bind, None).unwrap_err();
        assert!(
            error
                .to_string()
                .contains("workbench.listen_address_conflict"),
            "unexpected error: {error}"
        );

        let mobile: SocketAddr = "127.0.0.1:8787".parse().unwrap();
        let mut conflict_mobile = valid_workbench_config();
        conflict_mobile.listen_address = "127.0.0.1:8787".to_owned();
        let error =
            resolve_local_workbench(Some(&conflict_mobile), false, bind, Some(mobile)).unwrap_err();
        assert!(
            error
                .to_string()
                .contains("workbench.listen_address_conflict"),
            "unexpected error: {error}"
        );

        let team = resolve_local_workbench(Some(&valid_workbench_config()), true, bind, None)
            .unwrap_err();
        assert!(
            team.to_string().contains("workbench.team_edition_denied"),
            "unexpected error: {team}"
        );

        let resolved = resolve_local_workbench(Some(&valid_workbench_config()), false, bind, None);
        if cfg!(feature = "edition-personal") {
            let resolved = resolved.unwrap().expect("resolved workbench config");
            assert_eq!(
                resolved.listen_address,
                "127.0.0.1:0".parse::<SocketAddr>().unwrap()
            );
            assert_eq!(
                resolved.allowed_origins,
                vec![
                    "http://127.0.0.1:5173".to_owned(),
                    "http://localhost:5173".to_owned(),
                    "tauri://localhost".to_owned()
                ]
            );
            assert_eq!(resolved.max_sse_connections, 8);
        } else {
            let error = resolved.unwrap_err();
            assert!(
                error.to_string().contains("workbench.team_edition_denied"),
                "unexpected error: {error}"
            );
        }
    }
}

#[cfg(test)]
mod zenkb_hit_policy_tests {
    use super::*;
    use zen_agent_domain::*;
    #[tokio::test]
    async fn http_hit_policy_uses_profile_anchor_and_unverified_tier() -> anyhow::Result<()> {
        let temp = tempfile::tempdir()?;
        let profile = temp.path().join("profile");
        std::fs::create_dir_all(profile.join("knowledge"))?;
        std::fs::write(
            profile.join("knowledge/kb.toml"),
            include_str!("../../../examples/knowledge/zenkb.toml"),
        )?;
        let store = Arc::new(
            zen_agent_adapters::SqliteRuntimeStateStore::connect(&format!(
                "sqlite://{}?mode=rwc",
                temp.path().join("trust.sqlite").display()
            ))
            .await?,
        );
        let report = zen_agent_adapters::load_knowledge_backend_configs_with_dependencies(
            &profile,
            temp.path(),
            Arc::new(zen_agent_adapters::LocalCredentialPool::new(vec![])),
            store,
        )?;
        let d = report.registrations[0].descriptor.clone();
        let a = report.zenkb_authorizations.values().next().unwrap();
        let r = KnowledgeReference {
            backend_id: d.backend_id.clone(),
            source_id: KnowledgeSourceId::new(a.collection_ids[0].to_string())?,
            document_id: KnowledgeDocumentId::new("doc")?,
            chunk_id: None,
            uri: None,
            content_digest: None,
        };
        let policy = ConfiguredKnowledgeHitPolicy {
            authorizations: report.zenkb_authorizations,
        };
        assert_eq!(
            policy.authorize_reference(&d, &r),
            KnowledgeHitPolicyDecision::Allow {
                trust_tier: KnowledgeTrustTier::Unverified
            }
        );
        for mode in 0..5 {
            let mut changed = d.clone();
            match mode {
                0 => {
                    changed.location = KnowledgeBackendLocation::Endpoint(KnowledgeUri::new(
                        "http://127.0.0.1:9999/api/v1",
                    )?)
                }
                1 => changed.credential_refs.clear(),
                2 => changed.trust_policy_id = None,
                3 => changed.access_policy.allow_local_process = true,
                _ => changed.capabilities.max_top_k = 21,
            };
            assert!(matches!(
                policy.authorize_reference(&changed, &r),
                KnowledgeHitPolicyDecision::Block { .. }
            ));
        }
        Ok(())
    }
}

pub(crate) fn resolve_feishu_secret(reference: &str) -> Result<String> {
    let key = reference
        .strip_prefix("env:")
        .filter(|key| !key.is_empty())
        .ok_or_else(|| anyhow!("feishu credential requires env:NAME"))?;
    std::env::var(key)
        .ok()
        .filter(|value| !value.trim().is_empty())
        .ok_or_else(|| anyhow!("feishu credential unavailable: {reference}"))
}
