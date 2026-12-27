mod compression;
mod deployment_ingress;
mod edition_profiles;
mod history_evidence_config;
pub use edition_profiles::{personal_profile, team_profile};
mod knowledge_feedback_config;
pub use knowledge_feedback_config::KnowledgeFeedbackConfig;
mod local_profile;
mod semantic_memory_config;
pub use history_evidence_config::HistoryEvidenceConfig;
pub use local_profile::{
    SubagentProfileConfig, WebRetrievalCacheConfig, WebRetrievalProfileConfig, WebSearchRoutingConfig,
};
pub use semantic_memory_config::SemanticMemoryConfig;

pub use compression::{
    compress_transcript_for_context, ContextCompressionDecision, ContextCompressionPolicy,
};
pub use deployment_ingress::{
    validate_single_public_ingress_per_adapter, DualIngressWarning, PublicIngressExposure,
};
pub use local_profile::{
    initialize_personal_local_profile, initialize_workspace_local_profile,
    load_client_profile_config, load_service_profile_config, validate_env_secret_ref,
    validate_programs_profile_edition, validate_public_origin, ApprovalPresetProfile,
    ApprovalProfileConfig,
    ApprovalRiskRulesProfileConfig, AuthMode, AuthProfileConfig, BackgroundApprovalProfile,
    BackgroundSchedulerProfileConfig, CapabilityName, CapabilitySupportProfileConfig,
    CapabilitySupportState, ChannelDeliveryTickerProfileConfig, ChannelStreamingProfileConfig,
    ChatModelProfileConfig, ChatModelReliabilityProfileConfig, ClientProfileConfig,
    DockerContainerIdentityProfileConfig, DockerControlProfileConfig, DockerDaemonProfile,
    DockerImageIdentityProfileConfig, DockerInodeLimitProfileConfig, DockerPipeServerProfileConfig,
    DockerPullPolicyProfile, DockerSandboxProfileConfig, DocumentDeliveryProfileConfig,
    FallbackProfileConfig, FallbackRouteProfileConfig, FeishuLoginProfileConfig,
    FeishuProfileConfig, HostElevationProfileConfig, LinuxNativeSandboxProfileConfig,
    LlmCompactionBreakerProfileConfig, LlmCompactionProfileConfig, LocalProfileLayout,
    LocalWorkbenchProfileConfig, MemoryArchivistThresholdProfileConfig, MemoryDepositionProfileConfig,
    MobileHttpProfileConfig,
    ModelProfileEntry, NetworkProfile, ProviderCapabilityProfileConfig, ResolvedApprovalEnablement,
    ResolvedSandboxEnablement, SandboxFallbackProfile, SandboxProfileConfig, SandboxRouteProfile,
    SandboxRoutingProfileConfig, SchedulerProfileConfig, SchedulerRetryProfileConfig,
    SchedulerWorkerProfileConfig, SemanticFoldProfileConfig, SemanticFoldRouteProfileConfig,
    ServiceProfileConfig, StewardshipSchedulerProfileConfig, TimeoutDecisionProfile,
    validate_local_workbench_origin, validate_local_workbench_profile,
    validate_local_workbench_static_dir,
    UnsupportedCapabilityReason, WindowsNativeSandboxProfileConfig, WorkspaceMountProfile,
    DEFAULT_MAX_GLOBAL_SESSIONS, DEFAULT_PROFILE_MAX_CONTEXT_UNITS, PROGRAMS_CONFIG_FILE_NAME,
};
use zen_agent_domain::WorkspaceId;

pub fn bootstrap_workspace(id: &str) -> WorkspaceId {
    WorkspaceId(id.to_owned())
}
