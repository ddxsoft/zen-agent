mod compression;
mod deployment_ingress;
mod local_profile;

pub use compression::{
    compress_transcript_for_context, ContextCompressionDecision, ContextCompressionPolicy,
};
pub use deployment_ingress::{
    validate_single_public_ingress_per_adapter, DualIngressWarning, PublicIngressExposure,
};
pub use local_profile::{
    initialize_workspace_local_profile, load_client_profile_config, load_service_profile_config,
    BackgroundSchedulerProfileConfig, CapabilityName, CapabilitySupportProfileConfig,
    CapabilitySupportState, ChannelDeliveryTickerProfileConfig, ChannelStreamingProfileConfig,
    ChatModelProfileConfig, ChatModelReliabilityProfileConfig, ClientProfileConfig,
    FallbackProfileConfig, FallbackRouteProfileConfig, LlmCompactionBreakerProfileConfig,
    LlmCompactionProfileConfig, LocalProfileLayout, MemoryArchivistThresholdProfileConfig,
    MemoryDepositionProfileConfig, ModelProfileEntry, ProviderCapabilityProfileConfig,
    SchedulerProfileConfig, SchedulerRetryProfileConfig, SchedulerWorkerProfileConfig,
    SemanticFoldProfileConfig, SemanticFoldRouteProfileConfig, ServiceProfileConfig,
    StewardshipSchedulerProfileConfig, UnsupportedCapabilityReason,
    DEFAULT_PROFILE_MAX_CONTEXT_UNITS,
};
use zen_agent_domain::WorkspaceId;

pub fn bootstrap_workspace(id: &str) -> WorkspaceId {
    WorkspaceId(id.to_owned())
}
