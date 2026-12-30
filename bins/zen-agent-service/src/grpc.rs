#![allow(clippy::result_large_err)] // tonic::Status is required by generated gRPC service traits.

mod skill_usage;

use crate::approval_expiry::ApprovalExpirySupervisor;
use crate::config::{
    ResolvedChatModelConfig, ResolvedModelEntry, ResolvedModelReliabilityConfig,
    ResolvedProviderStatus, ResolvedServiceConfig,
};
use anyhow::Result;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::{Arc, RwLock};
use std::time::Duration as StdDuration;
use time::OffsetDateTime;
use tokio::net::TcpListener;
use tokio::sync::mpsc;
use tokio::sync::watch;
use tokio::time::{sleep, Duration};
use tokio_stream::{
    wrappers::{ReceiverStream, TcpListenerStream},
    Stream,
};
use tonic::transport::Server;
use zen_agent_adapters::{
    load_mcp_server_configs_from_dir, AnthropicCompatibleChatModel, CredentialDefinition,
    FeishuCallbackVerifier, FileRemoteRegistryCatalog, FilesystemSkillCatalog, LocalCredentialPool,
    LocalRuntimeBootstrapper, LocalRuntimeCacheLifecycle, LocalRuntimeResolver, McpClientRouter,
    McpHttpClient, McpHttpServerConfig, McpOAuthCredentialPool, McpOAuthCredentialSource,
    McpOAuthHttpClient, McpOAuthProtectedTokenStore, McpPkceLoopbackCallbackListenerFactory,
    McpRoute, McpServerConfig, McpSseClient, McpSseServerConfig, OpenAiCompatibleChatModel,
    SqliteRuntimeStateStore, StaticCompatibilityCatalog, StubChatModel,
};
#[cfg(feature = "test-support")]
use zen_agent_app::ConstrainedProcessDescriptorRegistrationForTest;
use zen_agent_app::{
    AutonomyDecisionRequest as AppAutonomyDecisionRequest, ChannelBindingReviewRequest,
    ChannelIngressRequest, ChannelPairingAction, CompatibilityAppService,
    McpOperatorConfigCatalogInput, McpOperatorConfigErrorInput, McpOperatorConfigInput,
    McpOperatorOAuthRegistrationSummary, ProviderCheckRequest as AppProviderCheckRequest,
    ProviderCheckRunInput, ProviderCheckRunOutput, ProviderCheckRunner,
    ProviderCheckSnapshot as AppProviderCheckSnapshot, RuntimeBuilder,
    SandboxRuntimeBootstrapConfig, SchedulerHealthState as AppSchedulerHealthState,
    SchedulerLeaseState as AppSchedulerLeaseState,
    SchedulerOperationSnapshot as AppSchedulerOperationSnapshot, SchedulerOperationsService,
    SchedulerQueueFilter, SchedulerQueueItemSnapshot as AppSchedulerQueueItemSnapshot,
    SchedulerRecoveryPreviewSnapshot as AppSchedulerRecoveryPreviewSnapshot, SchedulerRetryRequest,
    SchedulerRuntimeConfig, SchedulerShutdownOutcome,
    SchedulerStatusSnapshot as AppSchedulerStatusSnapshot, SchedulerSupervisor,
    SchedulerWorkerState as AppSchedulerWorkerState, ServiceShellAppService,
    SessionSkillMaintenancePolicy, SubmitChannelPairingRequest, ZenAgentApp,
};
use zen_agent_domain::{
    ApprovalTtlPolicy, AssistantTurnCompletedPayload, AssistantTurnFailedPayload,
    AssistantTurnInterruptedPayload, ChatCompletionOutcome, ChatCompletionRequest,
    ContextPolicySource, CredentialKind, CredentialReference, CredentialScope,
    DependencyManagerKind, DependencyPreparationDeclaration, DependencyPreparationProposal,
    DependencyPreparationReviewDecision, EffectiveToolNamePolicy, ExternalSourceId,
    ExternalSourceKind, ExternalSourceTrustPolicy, ExternalSourceTrustPolicyId,
    ExternalSourceTrustReadinessState, ManagedRuntimeConfig, ManagedRuntimeKind,
    MemoryImportanceRecord, MemoryImportanceSignal, MemoryImportanceTag,
    MemoryRecallCitationPayload, ModelCallStartedPayload, ModelFallbackSelectedPayload,
    ModelMessage, ModelReliabilityPolicy, ModelRetryScheduledPayload, NormalizedProviderError,
    ProviderApiFormat, ProviderAuthSource, ProviderClientRebuiltPayload, ProviderModelDescriptor,
    ProviderProfile, ProviderProfileId, ProviderProfileName, ProviderProfileReadinessState,
    ReductionMetricsRollup as DomainReductionMetricsRollup, RuntimeBootstrapEvidence,
    RuntimeCacheCleanupEvidence, RuntimeCacheEntrySnapshot, RuntimeCacheLifecycleReasonCode,
    RuntimeCacheManifestStatus, RuntimeCachePruneProposal, RuntimeCacheVerificationState,
    RuntimeResolutionEvidence, RuntimeSourcePolicy,
    SchedulerExecutionState as DomainSchedulerExecutionState,
    SchedulerOperationResultCode as DomainSchedulerOperationResultCode,
    SchedulerRetryDisposition as DomainSchedulerRetryDisposition,
    SchedulerWorkKind as DomainSchedulerWorkKind, SchedulerWorkRef as DomainSchedulerWorkRef,
    SecretInjectionMode, SourceDiagnosticsVisibility, SourceTransport, ToolNamePolicy,
    ToolPermissionLevel, TurnCancelledPayload,
};
use zen_agent_llm_bridge::{
    config::{provider_status_to_runtime_config, ZenAgentProviderStatusInput},
    model::{SingleRequestLimits, TaiyiChatModel, TaiyiChatModelMetadata},
};
use zen_agent_ports::{
    ChatCompletionWithUsage, ChatModelCapabilityMetadata, ChatModelPort, ChatModelStream,
    ExternalSourceTrustPolicyQuery, ExternalSourceTrustPolicyStorePort,
    FeishuOutboundTransportPort, ModelAttemptContext, ModelRouteDescriptor, ProviderCheckStorePort,
    ProviderProfileStorePort, SwitchActiveModelRequest, SwitchActiveProfileRequest,
};
use zen_agent_proto::control::{
    approval_control_server::{ApprovalControl, ApprovalControlServer},
    autonomy_control_server::{AutonomyControl, AutonomyControlServer},
    channel_control_server::{ChannelControl, ChannelControlServer},
    compatibility_control_server::{CompatibilityControl, CompatibilityControlServer},
    diagnostics_control_server::{DiagnosticsControl, DiagnosticsControlServer},
    extension_control_server::{ExtensionControl, ExtensionControlServer},
    health_control_server::{HealthControl, HealthControlServer},
    learning_intent_control_server::{LearningIntentControl, LearningIntentControlServer},
    memory_evidence_control_server::{MemoryEvidenceControl, MemoryEvidenceControlServer},
    profile_control_server::{ProfileControl, ProfileControlServer},
    provider_control_server::{ProviderControl, ProviderControlServer},
    runtime_control_server::{RuntimeControl, RuntimeControlServer},
    session_control_server::{SessionControl, SessionControlServer},
    stewardship_control_server::{StewardshipControl, StewardshipControlServer},
    task_control_server::{TaskControl, TaskControlServer},
    ActivateScheduleIntentReply, ActivateScheduleIntentRequest, ActivateSkillVersionRequest,
    AggregatedDiagnosticsSnapshot as ProtoAggregatedDiagnosticsSnapshot,
    ApplyMcpRegistryDraftReply, ApplyMcpRegistryDraftRequest, ApplyRuntimeCacheCleanupReply,
    ApplyRuntimeCacheCleanupRequest, ApprovalRequestSnapshot, ApprovalScopeValue,
    ApproveChannelBindingReply, ApproveChannelBindingRequest, ApproveRemoteRegistryReviewRequest,
    ApproveScheduleIntentReply, ApproveScheduleIntentRequest, AssemblyEvidenceV2Snapshot,
    AssistantTerminalSnapshot, AutonomyAuditEventSnapshot as ProtoAutonomyAuditEventSnapshot,
    AutonomyDecisionSnapshot as ProtoAutonomyDecisionSnapshot,
    AutonomyLevelSnapshot as ProtoAutonomyLevelSnapshot, BackgroundJobSnapshot,
    BootstrapManagedRuntimeReply, BootstrapManagedRuntimeRequest, BudgetEvidenceV2Snapshot,
    BudgetUsageSnapshot, CalibrationEvidenceV2Snapshot, CanaryPromotionRecordSnapshot,
    CancelChildTaskReply, CancelChildTaskRequest, CancelFollowUpReply, CancelFollowUpRequest,
    CancelRecurringTriggerReply, CancelRecurringTriggerRequest, CancelScheduleIntentReply,
    CancelScheduleIntentRequest, CancelTaskGraphReply, CancelTaskGraphRequest, CancelTaskReply,
    CancelTaskRequest, CancelTurnOutcome as ProtoCancelTurnOutcome, CancelTurnReply,
    CancelTurnRequest, ChannelBindingDecisionSnapshot, ChannelIngressDiagnosticSnapshot,
    ChannelPromptEvidenceSnapshot, ChannelSnapshot as ProtoChannelSnapshot, CheckMcpServerReply,
    CheckMcpServerRequest, CheckProviderProfileReply, CheckProviderProfileRequest,
    CloseStewardshipGoalReply, CloseStewardshipGoalRequest, CommitMemoryImportanceReply,
    CommitMemoryImportanceRequest, CompleteMcpPkceAuthorizationRequest,
    ContextControlEvidenceV2Snapshot, ContextEvidenceReasonCountSnapshot,
    CreateDelegatedTaskPlanReply, CreateDelegatedTaskPlanRequest,
    CreateDependencyPreparationProposalReply, CreateDependencyPreparationProposalRequest,
    CreateFollowUpReply, CreateFollowUpRequest, CreateProviderProfileReply,
    CreateProviderProfileRequest, CreateRuntimeCachePruneProposalReply,
    CreateRuntimeCachePruneProposalRequest, CreateScheduleIntentReply, CreateScheduleIntentRequest,
    CreateStewardshipGoalReply, CreateStewardshipGoalRequest, CreateWatchTriggerReply,
    CreateWatchTriggerRequest, DecideAutonomyReply, DecideAutonomyRequest,
    DelegatedTaskPlanSnapshot as ProtoDelegatedTaskPlanSnapshot,
    DelegatedTaskScopeSnapshot as ProtoDelegatedTaskScopeSnapshot,
    DelegationScopeSnapshot as ProtoDelegationScopeSnapshot, DeliveryAttemptSnapshot,
    DependencyPreparationCommandPreviewSnapshot, DependencyPreparationProposalSnapshot,
    DependencyPreparationSnapshot as ProtoDependencyPreparationSnapshot, DisableProfileFactReply,
    DisableProfileFactRequest, DisableSkillRegistryEntryRequest, DraftFollowUpResumeSnapshot,
    DraftResumeFollowUpReply, DraftResumeFollowUpRequest, EcosystemSourceSnapshot,
    EcosystemToolSnapshot, EvaluateFollowUpTriggersReply, EvaluateFollowUpTriggersRequest,
    ExecutableSourceDiagnosticsSnapshot, ExecutableSourceLifecycleEvidence,
    ExecutableSourceLifecycleSnapshot, ExecuteScheduledAutomationRunsReply,
    ExecuteScheduledAutomationRunsRequest, ExplainFollowUpReply, ExplainFollowUpRequest,
    ExplainProfileFactReply, ExplainProfileFactRequest, ExplainSkillPackageReply,
    ExplainSkillPackageRequest, ExportSkillPackageReply, ExportSkillPackageRequest,
    ExternalSourceTrustPolicySnapshot as ProtoExternalSourceTrustPolicySnapshot,
    FollowUpTaskSnapshot as ProtoFollowUpTaskSnapshot, ForwardFeishuCallbackReply,
    ForwardFeishuCallbackRequest, FrontierEvidenceV2Snapshot, GetAggregatedDiagnosticsReply,
    GetAggregatedDiagnosticsRequest, GetAutonomyLevelReply, GetAutonomyLevelRequest,
    GetCanaryPromotionAssessmentReply, GetCanaryPromotionAssessmentRequest,
    GetChannelBindingStatusReply, GetChannelBindingStatusRequest,
    GetChannelDeliveryWorkerStatusReply, GetChannelDeliveryWorkerStatusRequest, GetFollowUpReply,
    GetFollowUpRequest, GetMcpAuthorizationStatusReply, GetMcpAuthorizationStatusRequest,
    GetMemoryQualityReply, GetMemoryQualityRequest, GetProfileFactReply, GetProfileFactRequest,
    GetProviderStatusReply, GetProviderStatusRequest, GetReadinessReply, GetReadinessRequest,
    GetScheduleIntentReply, GetScheduleIntentRequest, GetSessionDiagnosticsReply,
    GetSessionDiagnosticsRequest, GetSessionReply, GetSessionRequest, GetSessionShellReply,
    GetSessionShellRequest, GetSessionTranscriptReply, GetSessionTranscriptRequest,
    GetSkillCandidateReply, GetSkillCandidateRequest, GetStewardshipGoalReply,
    GetStewardshipGoalRequest, GetTaskDiagnosticsReply, GetTaskDiagnosticsRequest,
    GetTaskGraphReply, GetTaskGraphRequest, GetTaskReply, GetTaskRequest, GetVersionReply,
    GetVersionRequest, GetWorkspaceReductionMetricsReply, GetWorkspaceReductionMetricsRequest,
    GoalMemoryLinkSnapshot as ProtoGoalMemoryLinkSnapshot, GrantDelegationScopeReply,
    GrantDelegationScopeRequest, HealthCheckReply, HealthCheckRequest, ImportSkillCandidateReply,
    ImportSkillCandidateRequest, ImportSkillPackageReply, ImportSkillPackageRequest,
    InspectChannelTraceReply, InspectChannelTraceRequest, InspectDependencyPreparationReply,
    InspectDependencyPreparationRequest, InspectExecutableSourceLifecycleReply,
    InspectExecutableSourceLifecycleRequest, InspectMcpServerReply, InspectMcpServerRequest,
    InspectRemoteCatalogEntryReply, InspectRemoteCatalogEntryRequest, InspectRemoteRegistryReply,
    InspectRemoteRegistryRequest, InspectRuntimeCacheEntryReply, InspectRuntimeCacheEntryRequest,
    InspectSkillPackageReply, InspectSkillPackageRequest, InterruptSessionReply,
    InterruptSessionRequest,
    LearningIntentRouteResultSnapshot as ProtoLearningIntentRouteResultSnapshot,
    LearningIntentSnapshot as ProtoLearningIntentSnapshot,
    LearningIntentSourceSnapshot as ProtoLearningIntentSourceSnapshot,
    ListAutonomyAuditEventsReply, ListAutonomyAuditEventsRequest,
    ListCanaryPromotionAssessmentsReply, ListCanaryPromotionAssessmentsRequest,
    ListChannelBindingDecisionsReply, ListChannelBindingDecisionsRequest, ListChannelBindingsReply,
    ListChannelBindingsRequest, ListChannelDeliveryAttemptsReply,
    ListChannelDeliveryAttemptsRequest, ListChannelIngressDiagnosticsReply,
    ListChannelIngressDiagnosticsRequest, ListChannelPairingChallengesReply,
    ListChannelPairingChallengesRequest, ListChannelThreadBindingsReply,
    ListChannelThreadBindingsRequest, ListChannelTracesReply, ListChannelTracesRequest,
    ListChannelsReply, ListChannelsRequest, ListCompatibilityReply, ListCompatibilityRequest,
    ListDelegationScopesReply, ListDelegationScopesRequest, ListExtensionsReply,
    ListExtensionsRequest, ListExternalSourceTrustPoliciesReply,
    ListExternalSourceTrustPoliciesRequest, ListFollowUpsReply, ListFollowUpsRequest,
    ListGoalMemoryLinksReply, ListGoalMemoryLinksRequest, ListLearningIntentsReply,
    ListLearningIntentsRequest, ListManagedRuntimesReply, ListManagedRuntimesRequest,
    ListMcpServersReply, ListMcpServersRequest, ListMemoryEvidenceReply, ListMemoryEvidenceRequest,
    ListMemoryImportanceReply, ListMemoryImportanceRequest, ListModelsReply, ListModelsRequest,
    ListProfileFactsReply, ListProfileFactsRequest, ListProviderProfilesReply,
    ListProviderProfilesRequest, ListRememberedApprovalsReply, ListRememberedApprovalsRequest,
    ListRemoteCatalogEntriesReply, ListRemoteCatalogEntriesRequest, ListRemoteRegistriesReply,
    ListRemoteRegistriesRequest, ListRemoteRegistryStagedProposalsReply,
    ListRemoteRegistryStagedProposalsRequest, ListRuntimeCacheEntriesReply,
    ListRuntimeCacheEntriesRequest, ListRuntimeSourcePoliciesReply,
    ListRuntimeSourcePoliciesRequest, ListScheduleIntentsReply, ListScheduleIntentsRequest,
    ListScheduledAutomationRunsReply, ListScheduledAutomationRunsRequest, ListSessionItem,
    ListSessionsReply, ListSessionsRequest, ListSkillCandidatesReply, ListSkillCandidatesRequest,
    ListSkillPackagesReply, ListSkillPackagesRequest, ListSkillRegistryEntriesReply,
    ListSkillRegistryEntriesRequest, ListStewardshipGoalsReply, ListStewardshipGoalsRequest,
    ListTaskGraphsReply, ListTaskGraphsRequest, ListTasksReply, ListTasksRequest,
    ListUpcomingSchedulesReply, ListUpcomingSchedulesRequest, ListWatchTriggersReply,
    ListWatchTriggersRequest, LocalEcosystemSnapshot,
    ManagedRuntimeStatusSnapshot as ProtoManagedRuntimeStatusSnapshot, ManualResumeFollowUpReply,
    ManualResumeFollowUpRequest, McpAuthorizationGrantIntent, McpAuthorizationSnapshot,
    McpRegistryApplySnapshot, McpResourceReadOutcomeSnapshot, McpRuntimeDiagnosticsSnapshot,
    McpServerAuthorizationStartSnapshot, McpServerCheckEvidence, McpServerDiagnosticsSnapshot,
    McpServerOperatorSnapshot, McpToolInvokeOutcomeSnapshot,
    MemoryDepositionDiagnosticsSnapshot as ProtoMemoryDepositionDiagnosticsSnapshot,
    MemoryDepositionHygieneSnapshot as ProtoMemoryDepositionHygieneSnapshot,
    MemoryEvidenceChunkSnapshot, MemoryEvidenceProvenanceSnapshot,
    MemoryImportanceSnapshot as ProtoMemoryImportanceSnapshot,
    MemoryQualityAdapterPathRateSnapshot, MemoryQualityRateSnapshot,
    MemoryQualitySnapshot as ProtoMemoryQualitySnapshot, MemoryQualityZeroMatchBucketRateSnapshot,
    MemoryRecallCitationSnapshot,
    MemoryRecallToolDiagnosticsSnapshot as ProtoMemoryRecallToolDiagnosticsSnapshot,
    ModelDescriptor, ModelReliabilitySnapshot, OverrideMemoryImportanceReply,
    OverrideMemoryImportanceRequest, PauseRecurringTriggerReply, PauseRecurringTriggerRequest,
    PollChannelTransportReply, PollChannelTransportRequest, PreviewScheduleReply,
    PreviewScheduleRequest, ProfileFactSnapshot as ProtoProfileFactSnapshot,
    ProviderCheckEvidenceSnapshot, ProviderProfileSnapshot as ProtoProviderProfileSnapshot,
    ProviderRouteSummary, ProviderStatusSnapshot,
    ReadinessCheckSnapshot as ProtoReadinessCheckSnapshot,
    ReadinessSnapshot as ProtoReadinessSnapshot,
    ReadinessSummarySnapshot as ProtoReadinessSummarySnapshot, RebindChannelThreadReply,
    RebindChannelThreadRequest, RecallEvidenceV2Snapshot, RecallMemoryOnDemandReply,
    RecallMemoryOnDemandRequest, RecordCanaryPromotionAssessmentReply,
    RecordCanaryPromotionAssessmentRequest, ReductionEvidenceV2Snapshot,
    ReductionMetricsRollup as ProtoReductionMetricsRollup, ReductionMetricsRollupKey,
    RefreshRemoteRegistryReply, RefreshRemoteRegistryRequest, RejectChannelBindingReply,
    RejectChannelBindingRequest, RejectRemoteRegistryReviewRequest, RejectScheduleIntentReply,
    RejectScheduleIntentRequest, RememberedApprovalDecisionSnapshot,
    RemoteCatalogEntryOperatorSnapshot, RemoteRegistryInstallReviewSnapshot,
    RemoteRegistryRefreshSnapshot, RemoteRegistryReviewReply, RemoteRegistrySourceOperatorSnapshot,
    RemoteRegistryStagedProposalSnapshot, ResetChannelBindingReply, ResetChannelBindingRequest,
    ResetProfileFactsReply, ResetProfileFactsRequest, RespondApprovalReply, RespondApprovalRequest,
    ResumeParentFromTaskGraphReply, ResumeParentFromTaskGraphRequest, ResumeRecurringTriggerReply,
    ResumeRecurringTriggerRequest, ResumeSessionReply, ResumeSessionRequest,
    RetireSkillRegistryEntryRequest, ReviewDelegatedTaskPlanReply, ReviewDelegatedTaskPlanRequest,
    ReviewDependencyPreparationProposalReply, ReviewDependencyPreparationProposalRequest,
    ReviewLearningIntentReply, ReviewLearningIntentRequest, ReviewRemoteCatalogEntryReply,
    ReviewRemoteCatalogEntryRequest, ReviewSkillCandidateReply, ReviewSkillCandidateRequest,
    RevokeDelegationScopeReply, RevokeDelegationScopeRequest, RevokeMcpAuthorizationReply,
    RevokeMcpAuthorizationRequest, RevokeRememberedApprovalReply, RevokeRememberedApprovalRequest,
    RollbackSkillRegistryEntryRequest, RouteLearningIntentReply, RouteLearningIntentRequest,
    RunDependencyPreparationProposalReply, RunDependencyPreparationProposalRequest,
    RuntimeCacheCleanupEvidenceSnapshot,
    RuntimeCacheEntrySnapshot as ProtoRuntimeCacheEntrySnapshot, RuntimeCachePruneProposalSnapshot,
    RuntimeEventSnapshot, RuntimeSourcePolicyRuleSnapshot, RuntimeSourcePolicySnapshot,
    ScheduleIntentSnapshot as ProtoScheduleIntentSnapshot,
    ScheduleRunPreviewSnapshot as ProtoScheduleRunPreviewSnapshot,
    ScheduledAutomationRunSnapshot as ProtoScheduledAutomationRunSnapshot,
    SemanticFoldEvidenceV2Snapshot, SetAutonomyLevelReply, SetAutonomyLevelRequest,
    SetChannelEnabledReply, SetChannelEnabledRequest, SetExecutableSourceLifecycleReply,
    SetExecutableSourceLifecycleRequest, SetMcpServerEnabledReply, SetMcpServerEnabledRequest,
    SetSkillPackageStateReply, SetSkillPackageStateRequest, SkillAuthoringDiagnosticIssue,
    SkillAuthoringDiagnostics, SkillCandidateContentBlock,
    SkillCandidateSnapshot as ProtoSkillCandidateSnapshot,
    SkillCandidateSource as ProtoSkillCandidateSource,
    SkillPackageExportSnapshot as ProtoSkillPackageExportSnapshot, SkillPackageInspectSnapshot,
    SkillPackageLinkedFile, SkillPackageSummary, SkillRegistryEntryReply,
    SkillRegistryEntrySnapshot as ProtoSkillRegistryEntrySnapshot,
    SkillVersionSnapshot as ProtoSkillVersionSnapshot, StartMcpAuthorizationReply,
    StartMcpAuthorizationRequest, StartSessionReply, StartSessionRequest,
    StewardshipGoalSnapshot as ProtoStewardshipGoalSnapshot, SubmitChannelIngressReply,
    SubmitChannelIngressRequest, SubmitGatewayPromptReply, SubmitGatewayPromptRequest,
    SubmitPairingCodeReply, SubmitPairingCodeRequest, SubmitPromptReply, SubmitPromptRequest,
    SwitchModelReply, SwitchModelRequest, SwitchProviderProfileReply, SwitchProviderProfileRequest,
    TaskEventSnapshot, TaskGraphChildDiagnosticsSnapshot, TaskGraphDiagnosticsSnapshot,
    TaskGraphResumeProjectionSnapshot, TaskSnapshot, TestChannelReply, TestChannelRequest,
    TestChannelTransportReply, TestChannelTransportRequest, TickChannelDeliveryReply,
    TickChannelDeliveryRequest, TickChannelTransportDeliveryReply,
    TickChannelTransportDeliveryRequest, ToolCallSnapshot, ToolDiagnosticsEntrySnapshot,
    ToolDiagnosticsSnapshot, ToolRegistryConflictSnapshot, TranscriptItem,
    UpsertExternalSourceTrustPolicyReply, UpsertExternalSourceTrustPolicyRequest,
    ValidateSessionResourcePathReply, ValidateSessionResourcePathRequest,
    VerifyRuntimeCacheEntryReply, VerifyRuntimeCacheEntryRequest, ViewSkillPackageFileReply,
    ViewSkillPackageFileRequest, WaitForMcpPkceCallbackRequest, WatchSessionEventsReply,
    WatchSessionEventsRequest, WatchTaskEventsReply, WatchTaskEventsRequest,
    WatchTriggerSnapshot as ProtoWatchTriggerSnapshot,
};

use zen_agent_proto::control::{
    knowledge_control_server::{KnowledgeControl, KnowledgeControlServer},
    CheckKnowledgeBackendReply, CheckKnowledgeBackendRequest, InspectKnowledgeBackendReply,
    InspectKnowledgeBackendRequest, KnowledgeBackendCapabilitiesSnapshot,
    KnowledgeBackendDiagnosticSnapshot, KnowledgeBackendPolicySnapshot, KnowledgeBackendSnapshot,
    KnowledgeCheckEvidenceSnapshot, KnowledgeCheckStateValue, KnowledgeCitationSnapshot,
    KnowledgeConfigSourceSnapshot, KnowledgeHitSnapshot, KnowledgeReferenceSnapshot,
    KnowledgeSearchDiagnosticsSnapshot, KnowledgeValidationSnapshot, ListKnowledgeBackendsReply,
    ListKnowledgeBackendsRequest, SearchKnowledgeReply, SearchKnowledgeRequest,
};
use zen_agent_proto::control::{
    scheduler_control_server::{SchedulerControl, SchedulerControlServer},
    ApplyRecoverStaleSchedulerWorkReply, ApplyRecoverStaleSchedulerWorkRequest,
    CancelSchedulerWorkReply, CancelSchedulerWorkRequest, GetSchedulerStatusReply,
    GetSchedulerStatusRequest, InspectSchedulerWorkReply, InspectSchedulerWorkRequest,
    ListSchedulerQueueReply, ListSchedulerQueueRequest, PreviewRecoverStaleSchedulerWorkReply,
    PreviewRecoverStaleSchedulerWorkRequest, RetrySchedulerWorkReply, RetrySchedulerWorkRequest,
    SchedulerExecutionState as ProtoSchedulerExecutionState,
    SchedulerExecutionStateValue as ProtoSchedulerExecutionStateValue,
    SchedulerHealthReasonSnapshot as ProtoSchedulerHealthReasonSnapshot,
    SchedulerHealthState as ProtoSchedulerHealthState,
    SchedulerHealthStateValue as ProtoSchedulerHealthStateValue,
    SchedulerLeaseState as ProtoSchedulerLeaseState,
    SchedulerLeaseStateValue as ProtoSchedulerLeaseStateValue,
    SchedulerOperationResult as ProtoSchedulerOperationResult,
    SchedulerOperationResultValue as ProtoSchedulerOperationResultValue,
    SchedulerOperationSnapshot as ProtoSchedulerOperationSnapshot,
    SchedulerProcessMetricsSnapshot as ProtoSchedulerProcessMetricsSnapshot,
    SchedulerQueueItemSnapshot as ProtoSchedulerQueueItemSnapshot,
    SchedulerQueueMetricsSnapshot as ProtoSchedulerQueueMetricsSnapshot,
    SchedulerRecoveryPreviewSnapshot as ProtoSchedulerRecoveryPreviewSnapshot,
    SchedulerRetryDisposition as ProtoSchedulerRetryDisposition,
    SchedulerRetryDispositionValue as ProtoSchedulerRetryDispositionValue,
    SchedulerStatusSnapshot as ProtoSchedulerStatusSnapshot,
    SchedulerWorkDetailSnapshot as ProtoSchedulerWorkDetailSnapshot,
    SchedulerWorkRef as ProtoSchedulerWorkRef,
    SchedulerWorkerSnapshot as ProtoSchedulerWorkerSnapshot,
    SchedulerWorkerState as ProtoSchedulerWorkerState,
    SchedulerWorkerStateValue as ProtoSchedulerWorkerStateValue,
};

mod channel_stewardship_control;
mod chat_model;
mod diagnostics_ecosystem_mappers;
mod ecosystem_event_mappers;
mod mappers;
mod memory_evidence_control;
mod provider_approval_profile_control;
mod runtime_extension_control;
mod session_control;
mod skill_control;
mod skill_lifecycle_candidate_control;
mod skill_package_session_handlers;
mod task_knowledge_diagnostics_control;

pub(crate) use chat_model::provider_profile_from_json;
pub(crate) use chat_model::sqlite_database_path;
#[allow(unused_imports)]
use chat_model::*;
#[allow(unused_imports)]
pub use chat_model::{ConfiguredChatModel, SwitchableChatModel};
#[allow(unused_imports)]
pub use diagnostics_ecosystem_mappers::map_context_control_evidence_v2;
#[allow(unused_imports)]
use diagnostics_ecosystem_mappers::*;
#[allow(unused_imports)]
use ecosystem_event_mappers::*;
#[allow(unused_imports)]
use mappers::*;
#[allow(unused_imports)]
use task_knowledge_diagnostics_control::*;

#[derive(Clone)]
pub struct ControlPlaneGrpc {
    pub(crate) team_ingress: crate::team_auth::TeamIngress,
    semantic_memory: Option<Arc<crate::memory_retrieval::SemanticMemorySupervisor>>,
    history_evidence: Option<Arc<crate::history_evidence::HistoryEvidenceSupervisor>>,
    #[cfg(feature = "edition-personal")]
    pub(crate) mobile_setup: Option<Arc<crate::mobile::PreparedMobile>>,
    knowledge_feedback: Option<Arc<crate::knowledge_feedback::KnowledgeFeedbackSupervisor>>,
    channel_bridge_secret_ref: Option<String>,
    team_channel_callback_configured: bool,
    control_plane_listener: std::net::SocketAddr,
    subagents: zen_agent_core::SubagentProfileConfig,
    shell: ServiceShellAppService,
    app: ZenAgentApp,
    compatibility: CompatibilityAppService<StaticCompatibilityCatalog>,
    provider_state: SwitchableChatModel,
    provider_profiles: SqliteRuntimeStateStore,
    provider_switch_lock: Arc<tokio::sync::RwLock<()>>,
    web_result_cache: Option<Arc<zen_agent_adapters::SqliteWebResultCache>>,
    provider_credential_env_keys: Arc<BTreeMap<String, String>>,
    zenkb_authorizations: zen_agent_adapters::ZenKbProfileAuthorizations,
    channel_delivery_ticker_enabled: bool,
    channel_delivery_worker_holder_id: String,
    latest_runtime_bootstrap: Arc<RwLock<BTreeMap<String, RuntimeBootstrapEvidence>>>,
    workspace_root: PathBuf,
    dependency_preparation_proposals: Arc<RwLock<BTreeMap<String, DependencyPreparationProposal>>>,
    scheduler_operations: Option<SchedulerOperationsService>,
}

#[derive(Debug)]
pub(crate) enum ProviderControlError {
    InvalidInput(String),
    NotFound(String),
    Build(anyhow::Error),
    Internal(anyhow::Error),
}

impl ProviderControlError {
    pub(crate) fn into_tonic_status(self) -> tonic::Status {
        match self {
            Self::InvalidInput(message) => tonic::Status::invalid_argument(message),
            Self::NotFound(message) => tonic::Status::not_found(message),
            Self::Build(error) | Self::Internal(error) => internal_error(error),
        }
    }
}

#[derive(Debug, Clone)]
#[cfg_attr(not(feature = "edition-personal"), allow(dead_code))]
pub(crate) struct SharedProviderStatusView {
    pub provider: String,
    pub active_model: String,
    pub active_profile_name: Option<String>,
    pub base_url: Option<String>,
    pub runtime_implementation: String,
    pub configured_model_count: usize,
    pub latest_check_status: Option<String>,
}

#[derive(Debug, Clone)]
pub(crate) struct SharedProviderModelsView {
    pub active_model: String,
    pub models: Vec<ResolvedModelEntry>,
}

#[derive(Debug, Clone)]
#[cfg_attr(not(feature = "edition-personal"), allow(dead_code))]
pub(crate) struct SharedProviderModelSwitchOutcome {
    pub previous_model: String,
    pub status: SharedProviderStatusView,
    pub status_snapshot: ProviderStatusSnapshot,
}

#[derive(Debug, Clone)]
#[cfg_attr(not(feature = "edition-personal"), allow(dead_code))]
pub(crate) struct SharedProviderProfileView {
    pub profile_name: String,
    pub provider: String,
    pub active_model: String,
    pub base_url: Option<String>,
    pub model_count: usize,
    pub latest_check_status: Option<String>,
}

#[derive(Debug, Clone)]
#[cfg_attr(not(feature = "edition-personal"), allow(dead_code))]
pub(crate) struct SharedProviderProfilesView {
    pub active_profile_name: Option<String>,
    pub profiles: Vec<SharedProviderProfileView>,
    pub snapshots: Vec<ProtoProviderProfileSnapshot>,
}

#[derive(Debug, Clone)]
#[cfg_attr(not(feature = "edition-personal"), allow(dead_code))]
pub(crate) struct SharedProviderProfileSwitchOutcome {
    pub previous_profile_name: Option<String>,
    pub status: SharedProviderStatusView,
    pub profile_snapshot: ProtoProviderProfileSnapshot,
}

#[derive(Clone)]
pub(crate) struct SharedProviderControl {
    switch_lock: Arc<tokio::sync::RwLock<()>>,
    provider_state: SwitchableChatModel,
    provider_profiles: SqliteRuntimeStateStore,
    team_enforced: bool,
}

#[cfg_attr(not(feature = "edition-personal"), allow(dead_code))]
impl SharedProviderControl {
    pub(crate) fn new(
        switch_lock: Arc<tokio::sync::RwLock<()>>,
        provider_state: SwitchableChatModel,
        provider_profiles: SqliteRuntimeStateStore,
        team_enforced: bool,
    ) -> Self {
        Self {
            switch_lock,
            provider_state,
            provider_profiles,
            team_enforced,
        }
    }

    pub(crate) fn team_enforced(&self) -> bool {
        self.team_enforced
    }

    fn memory_status(&self) -> Result<ResolvedProviderStatus, ProviderControlError> {
        self.provider_state
            .status
            .read()
            .map(|status| status.clone())
            .map_err(|_| {
                ProviderControlError::Internal(anyhow::anyhow!("provider status lock poisoned"))
            })
    }

    fn runtime_implementation(&self) -> Result<String, ProviderControlError> {
        self.provider_state
            .inner
            .read()
            .map(|model| model.implementation_label().to_owned())
            .map_err(|_| {
                ProviderControlError::Internal(anyhow::anyhow!(
                    "provider implementation lock poisoned"
                ))
            })
    }

    async fn active_status_and_profile(
        &self,
    ) -> Result<(Option<ProviderProfile>, ResolvedProviderStatus), ProviderControlError> {
        let profile = self
            .provider_profiles
            .get_active_provider_profile()
            .await
            .map_err(ProviderControlError::Internal)?;
        let status = match &profile {
            Some(profile) => resolved_status_from_provider_profile(profile),
            None => self.memory_status()?,
        };
        Ok((profile, status))
    }

    fn status_view(
        &self,
        status: &ResolvedProviderStatus,
        runtime_implementation: String,
        active_profile_name: Option<String>,
        latest_check_status: Option<String>,
    ) -> SharedProviderStatusView {
        SharedProviderStatusView {
            provider: status.provider.clone(),
            active_model: status.active_model.clone(),
            active_profile_name,
            base_url: status.base_url.clone(),
            runtime_implementation,
            configured_model_count: status.models.len(),
            latest_check_status,
        }
    }

    pub(crate) async fn status_snapshot(
        &self,
    ) -> Result<ProviderStatusSnapshot, ProviderControlError> {
        let _guard = self.switch_lock.read().await;
        let (profile, mut status) = self.active_status_and_profile().await?;
        apply_service_reliability_timeouts(&mut status, &self.provider_state.reliability);
        let runtime_implementation = self.runtime_implementation()?;
        let latest_check = match &profile {
            Some(profile) => self
                .provider_profiles
                .latest_provider_check_evidence(profile.profile_name.as_str())
                .await
                .map_err(ProviderControlError::Internal)?,
            None => None,
        };
        Ok(map_provider_status_snapshot(
            status,
            runtime_implementation,
            latest_check.as_ref(),
        ))
    }

    pub(crate) async fn provider_status_view(
        &self,
    ) -> Result<SharedProviderStatusView, ProviderControlError> {
        let _guard = self.switch_lock.read().await;
        let (profile, mut status) = self.active_status_and_profile().await?;
        apply_service_reliability_timeouts(&mut status, &self.provider_state.reliability);
        let runtime_implementation = self.runtime_implementation()?;
        let latest_check_status = match &profile {
            Some(profile) => self
                .provider_profiles
                .latest_provider_check_evidence(profile.profile_name.as_str())
                .await
                .map_err(ProviderControlError::Internal)?
                .map(|check| check.status.as_str().to_owned()),
            None => None,
        };
        Ok(self.status_view(
            &status,
            runtime_implementation,
            profile.map(|profile| profile.profile_name.as_str().to_owned()),
            latest_check_status,
        ))
    }

    pub(crate) async fn list_models(
        &self,
    ) -> Result<SharedProviderModelsView, ProviderControlError> {
        let _guard = self.switch_lock.read().await;
        let (_, status) = self.active_status_and_profile().await?;
        Ok(SharedProviderModelsView {
            active_model: status.active_model,
            models: status.models,
        })
    }

    fn install_model(
        &self,
        next_model: ConfiguredChatModel,
        next_status: ResolvedProviderStatus,
    ) -> Result<(), ProviderControlError> {
        // Acquire both locks in the same order as the dispatch snapshot.
        let mut model = self.provider_state.inner.write().map_err(|_| {
            ProviderControlError::Internal(anyhow::anyhow!("chat model lock poisoned"))
        })?;
        let mut status = self.provider_state.status.write().map_err(|_| {
            ProviderControlError::Internal(anyhow::anyhow!("provider status lock poisoned"))
        })?;
        *model = next_model;
        *status = next_status;
        Ok(())
    }

    pub(crate) async fn switch_model(
        &self,
        requested_model: &str,
    ) -> Result<SharedProviderModelSwitchOutcome, ProviderControlError> {
        let _guard = self.switch_lock.write().await;
        let (current_profile, current_status) = self.active_status_and_profile().await?;
        let selected = current_status
            .models
            .iter()
            .find(|entry| entry.model == requested_model)
            .cloned()
            .ok_or_else(|| {
                tracing::warn!(
                    provider = %current_status.provider,
                    requested_model = %requested_model,
                    reason_code = "provider.model_not_configured",
                    "rejected provider model switch"
                );
                ProviderControlError::InvalidInput("requested model is not configured".to_owned())
            })?;
        let previous_model = current_status.active_model.clone();
        let mut next_status = if let Some(profile) = &current_profile {
            let mut next_profile = profile.clone();
            next_profile.active_model = selected.model.clone();
            next_profile.updated_at = OffsetDateTime::now_utc();
            next_profile
                .validate()
                .map_err(|error| ProviderControlError::InvalidInput(error.to_string()))?;
            resolved_status_from_provider_profile(&next_profile)
        } else {
            resolve_switched_provider_status(&current_status, &selected)
        };
        apply_service_reliability_timeouts(&mut next_status, &self.provider_state.reliability);
        let next_model = build_chat_model_from_provider_status(&next_status).map_err(|error| {
            tracing::warn!(
                provider = %next_status.provider,
                previous_model = %previous_model,
                requested_model = %requested_model,
                reason_code = "provider.model_build_failed",
                "provider model switch failed before persisting"
            );
            ProviderControlError::Build(error)
        })?;
        let runtime_implementation = next_model.implementation_label().to_owned();
        if let Some(profile) = &current_profile {
            self.provider_profiles
                .switch_active_model(SwitchActiveModelRequest {
                    profile_name: profile.profile_name.clone(),
                    model: requested_model.to_owned(),
                })
                .await
                .map_err(|error| {
                    tracing::warn!(
                        provider = %next_status.provider,
                        profile_name = %profile.profile_name.as_str(),
                        previous_model = %previous_model,
                        requested_model = %requested_model,
                        reason_code = "provider.model_persist_failed",
                        "failed to persist provider model switch"
                    );
                    ProviderControlError::Internal(error)
                })?
                .ok_or_else(|| {
                    ProviderControlError::NotFound("active provider profile not found".to_owned())
                })?;
        }
        self.install_model(next_model, next_status.clone())?;
        let active_profile_name = current_profile
            .as_ref()
            .map(|profile| profile.profile_name.as_str().to_owned());
        tracing::info!(
            provider = %next_status.provider,
            profile_name = active_profile_name.as_deref().unwrap_or(""),
            previous_model = %previous_model,
            active_model = %next_status.active_model,
            runtime_implementation = %runtime_implementation,
            "switched active provider model"
        );
        let latest_check_status = match &active_profile_name {
            Some(profile_name) => self
                .provider_profiles
                .latest_provider_check_evidence(profile_name)
                .await
                .ok()
                .flatten()
                .map(|check| check.status.as_str().to_owned()),
            None => None,
        };
        let status = self.status_view(
            &next_status,
            runtime_implementation.clone(),
            active_profile_name,
            latest_check_status,
        );
        let status_snapshot =
            map_provider_status_snapshot(next_status, runtime_implementation, None);
        Ok(SharedProviderModelSwitchOutcome {
            previous_model,
            status,
            status_snapshot,
        })
    }

    pub(crate) async fn list_provider_profiles(
        &self,
    ) -> Result<SharedProviderProfilesView, ProviderControlError> {
        let _guard = self.switch_lock.read().await;
        let profiles = self
            .provider_profiles
            .list_provider_profiles()
            .await
            .map_err(ProviderControlError::Internal)?;
        let active_profile_name = self
            .provider_profiles
            .get_active_provider_profile()
            .await
            .map_err(ProviderControlError::Internal)?
            .map(|profile| profile.profile_name.as_str().to_owned());
        let profile_names: Vec<String> = profiles
            .iter()
            .map(|profile| profile.profile_name.as_str().to_owned())
            .collect();
        let latest_checks = self
            .provider_profiles
            .latest_provider_check_evidence_batch(&profile_names)
            .await
            .map_err(ProviderControlError::Internal)?;
        let mut views = Vec::with_capacity(profiles.len());
        let mut snapshots = Vec::with_capacity(profiles.len());
        for profile in &profiles {
            let latest_check = latest_checks.get(profile.profile_name.as_str());
            views.push(SharedProviderProfileView {
                profile_name: profile.profile_name.as_str().to_owned(),
                provider: profile.provider.clone(),
                active_model: profile.active_model.clone(),
                base_url: profile.base_url.clone(),
                model_count: profile.allowed_models.len(),
                latest_check_status: latest_check
                    .map(|check| check.status.as_str().to_owned()),
            });
            let latest_snapshot = latest_check
                .map(|evidence| zen_agent_app::snapshot_from_evidence(evidence.clone()))
                .map(map_provider_check_evidence_snapshot);
            snapshots.push(map_provider_profile_snapshot(profile, latest_snapshot));
        }
        Ok(SharedProviderProfilesView {
            active_profile_name,
            profiles: views,
            snapshots,
        })
    }

    pub(crate) async fn create_provider_profile(
        &self,
        profile_json: &str,
    ) -> Result<ProtoProviderProfileSnapshot, ProviderControlError> {
        let _guard = self.switch_lock.write().await;
        let profile = provider_profile_from_json(profile_json)
            .map_err(|error| ProviderControlError::InvalidInput(error.to_string()))?;
        let profile = self
            .provider_profiles
            .upsert_provider_profile(profile)
            .await
            .map_err(ProviderControlError::Internal)?;
        let latest_check = self
            .provider_profiles
            .latest_provider_check_evidence(profile.profile_name.as_str())
            .await
            .map_err(ProviderControlError::Internal)?;
        let latest_snapshot = latest_check
            .as_ref()
            .map(|evidence| zen_agent_app::snapshot_from_evidence(evidence.clone()))
            .map(map_provider_check_evidence_snapshot);
        Ok(map_provider_profile_snapshot(&profile, latest_snapshot))
    }

    pub(crate) async fn switch_provider_profile(
        &self,
        profile_name: &str,
    ) -> Result<SharedProviderProfileSwitchOutcome, ProviderControlError> {
        let _guard = self.switch_lock.write().await;
        let parsed = ProviderProfileName::new(profile_name.to_owned())
            .map_err(|error| ProviderControlError::InvalidInput(error.to_string()))?;
        let previous_profile_name = self
            .provider_profiles
            .get_active_provider_profile()
            .await
            .map_err(ProviderControlError::Internal)?
            .map(|profile| profile.profile_name.as_str().to_owned());
        let target = self
            .provider_profiles
            .get_provider_profile_by_name(&parsed)
            .await
            .map_err(ProviderControlError::Internal)?
            .ok_or_else(|| {
                tracing::warn!(
                    profile_name = %parsed.as_str(),
                    reason_code = "provider.profile_not_found",
                    "rejected provider profile switch"
                );
                ProviderControlError::NotFound("provider profile not found".to_owned())
            })?;
        let mut next_status = resolved_status_from_provider_profile(&target);
        apply_service_reliability_timeouts(&mut next_status, &self.provider_state.reliability);
        let next_model = build_chat_model_from_provider_status(&next_status).map_err(|error| {
            tracing::warn!(
                provider = %next_status.provider,
                profile_name = %parsed.as_str(),
                reason_code = "provider.profile_build_failed",
                "provider profile switch failed before persisting"
            );
            ProviderControlError::Build(error)
        })?;
        let runtime_implementation = next_model.implementation_label().to_owned();
        let switched = self
            .provider_profiles
            .switch_active_provider_profile(SwitchActiveProfileRequest {
                profile_name: parsed.clone(),
            })
            .await
            .map_err(|error| {
                tracing::warn!(
                    provider = %next_status.provider,
                    profile_name = %parsed.as_str(),
                    reason_code = "provider.profile_persist_failed",
                    "failed to persist provider profile switch"
                );
                ProviderControlError::Internal(error)
            })?
            .ok_or_else(|| ProviderControlError::NotFound("provider profile not found".to_owned()))?;
        self.install_model(next_model, next_status.clone())?;
        tracing::info!(
            provider = %next_status.provider,
            previous_profile_name = previous_profile_name.as_deref().unwrap_or(""),
            profile_name = %switched.profile_name.as_str(),
            active_model = %next_status.active_model,
            runtime_implementation = %runtime_implementation,
            "switched active provider profile"
        );
        let latest_check = self
            .provider_profiles
            .latest_provider_check_evidence(switched.profile_name.as_str())
            .await
            .ok()
            .flatten();
        let status = self.status_view(
            &next_status,
            runtime_implementation.clone(),
            Some(switched.profile_name.as_str().to_owned()),
            latest_check
                .as_ref()
                .map(|check| check.status.as_str().to_owned()),
        );
        let latest_snapshot = latest_check
            .as_ref()
            .map(|evidence| zen_agent_app::snapshot_from_evidence(evidence.clone()))
            .map(map_provider_check_evidence_snapshot);
        let profile_snapshot = map_provider_profile_snapshot(&switched, latest_snapshot);
        Ok(SharedProviderProfileSwitchOutcome {
            previous_profile_name,
            status,
            profile_snapshot,
        })
    }
}

#[derive(Clone)]
struct RetrievalFixtureChatModel(Arc<dyn ChatModelPort>);
#[tonic::async_trait]
impl ChatModelPort for RetrievalFixtureChatModel {
    fn supports_bounded_attempts(&self) -> bool {
        self.0.supports_bounded_attempts()
    }
    async fn complete_bounded_attempt(
        &self,
        request: ChatCompletionRequest,
        attempt: &ModelAttemptContext,
        cap: u32,
    ) -> Result<ChatCompletionWithUsage> {
        self.0.complete_bounded_attempt(request, attempt, cap).await
    }
    async fn stream_bounded_attempt(
        &self,
        request: ChatCompletionRequest,
        attempt: &ModelAttemptContext,
        cap: u32,
    ) -> Result<ChatModelStream> {
        self.0.stream_bounded_attempt(request, attempt, cap).await
    }

    async fn complete(
        &self,
        request: ChatCompletionRequest,
    ) -> Result<zen_agent_domain::ChatCompletionResult> {
        self.0.complete(request).await
    }
    fn primary_route(&self) -> zen_agent_ports::ModelRouteDescriptor {
        self.0.primary_route()
    }
    fn fallback_routes(&self) -> Vec<zen_agent_ports::ModelRouteDescriptor> {
        self.0.fallback_routes()
    }
    fn tool_name_policy(&self) -> zen_agent_domain::EffectiveToolNamePolicy {
        self.0.tool_name_policy()
    }
    fn fallback_tool_name_policy(&self, index: usize) -> zen_agent_domain::EffectiveToolNamePolicy {
        self.0.fallback_tool_name_policy(index)
    }
    fn supports_tools(&self) -> bool {
        self.0.supports_tools()
    }
    fn provider_label(&self) -> String {
        self.0.provider_label()
    }
    fn model_label(&self) -> String {
        self.0.model_label()
    }
    fn max_context_units(&self) -> Option<u32> {
        self.0.max_context_units()
    }
    fn capability_metadata(&self) -> zen_agent_ports::ChatModelCapabilityMetadata {
        self.0.capability_metadata()
    }
    fn cancellation_safety(&self) -> zen_agent_ports::ExecutionCancellationSafety {
        self.0.cancellation_safety()
    }
}

/// Maps a profile `credential_ref` onto its backing environment key.
///
/// The bootstrap provider profile stores the logical reference
/// `provider.openai-compatible.default`, which the credential pool backs with the
/// configured `chat_model.api_key_env`. Operator-created profiles keep using the
/// environment variable name directly as their credential reference.
fn provider_credential_env_keys(config: &ResolvedServiceConfig) -> BTreeMap<String, String> {
    let mut keys = BTreeMap::new();
    if let ResolvedChatModelConfig::OpenAiCompatible { api_key_env, .. } = &config.chat_model {
        keys.insert(
            "provider.openai-compatible.default".to_owned(),
            api_key_env.clone(),
        );
    }
    keys
}

/// Reason-code family for a supported `api_format`.
///
/// The Anthropic family keeps its historic `provider.anthropic.check.*` codes;
/// every other supported format gets codes scoped to itself so a check never
/// reports an unrelated provider's failure.
fn provider_check_family(api_format: &str) -> Option<&'static str> {
    match api_format {
        "anthropic_compatible" => Some("anthropic"),
        "openai_compatible" => Some("openai_compatible"),
        "stub" => Some("stub"),
        _ => None,
    }
}

fn provider_check_reason(family: &str, outcome: &str) -> String {
    format!("provider.{family}.check.{outcome}")
}

#[derive(Debug, Clone, Default)]
struct ProviderCheckRunnerImpl {
    credential_env_keys: Arc<BTreeMap<String, String>>,
}

impl ProviderCheckRunnerImpl {
    fn new(credential_env_keys: BTreeMap<String, String>) -> Self {
        Self {
            credential_env_keys: Arc::new(credential_env_keys),
        }
    }

    fn credential_env_key(&self, credential_ref: &str) -> String {
        self.credential_env_keys
            .get(credential_ref)
            .cloned()
            .unwrap_or_else(|| credential_ref.to_owned())
    }

    fn resolve_api_key(&self, credential_ref: &str) -> std::result::Result<String, String> {
        let env_key = self.credential_env_key(credential_ref);
        std::env::var(&env_key)
            .ok()
            .map(|value| value.trim().to_owned())
            .filter(|value| !value.is_empty())
            .ok_or_else(|| format!("missing api key env value for {env_key}"))
    }
}

#[tonic::async_trait]
impl ProviderCheckRunner for ProviderCheckRunnerImpl {
    async fn check(&self, input: ProviderCheckRunInput) -> Result<ProviderCheckRunOutput> {
        let Some(family) = provider_check_family(&input.api_format) else {
            return Ok(ProviderCheckRunOutput {
                status: "failed".to_owned(),
                reason_code: provider_check_reason(&input.api_format, "failed"),
                message: format!("unsupported provider api_format {}", input.api_format),
            });
        };
        if family == "stub" {
            return Ok(ProviderCheckRunOutput {
                status: "ready".to_owned(),
                reason_code: provider_check_reason(family, "ready"),
                message: "Provider check succeeded; the stub provider performs no inference"
                    .to_owned(),
            });
        }
        let credential_ref = input
            .credential_ref
            .as_deref()
            .ok_or_else(|| anyhow::anyhow!("provider check requires credential_ref"))?;
        let api_key = match self.resolve_api_key(credential_ref) {
            Ok(api_key) => api_key,
            Err(message) => {
                return Ok(ProviderCheckRunOutput {
                    status: "failed".to_owned(),
                    reason_code: provider_check_reason(family, "auth_rejected"),
                    message,
                })
            }
        };
        let request = ChatCompletionRequest {
            messages: vec![ModelMessage::user("provider check")],
            tools: vec![],
        };

        let result = if family == "anthropic" {
            let model = match AnthropicCompatibleChatModel::new(
                input
                    .base_url
                    .clone()
                    .unwrap_or_else(|| "https://api.anthropic.com".to_owned()),
                input.active_model.clone(),
                api_key,
                input
                    .api_version
                    .clone()
                    .unwrap_or_else(|| "2023-06-01".to_owned()),
                StdDuration::from_secs(30),
            ) {
                Ok(model) => model,
                Err(error) => {
                    return Ok(provider_check_output_from_error_for(family, error));
                }
            };
            model.complete(request).await
        } else {
            let model = match OpenAiCompatibleChatModel::new(
                input
                    .base_url
                    .clone()
                    .unwrap_or_else(|| "https://api.openai.com/v1".to_owned()),
                input.active_model.clone(),
                api_key,
                StdDuration::from_secs(30),
            ) {
                Ok(model) => model,
                Err(error) => {
                    return Ok(provider_check_output_from_error_for(family, error));
                }
            };
            model.complete(request).await
        };

        match result {
            Ok(result) => {
                let message = match result.outcome {
                    ChatCompletionOutcome::FinalAssistantMessage { .. } => {
                        "Provider check succeeded"
                    }
                    ChatCompletionOutcome::ToolCalls { .. } => {
                        "Provider check succeeded with tool call response"
                    }
                };
                Ok(ProviderCheckRunOutput {
                    status: "ready".to_owned(),
                    reason_code: provider_check_reason(family, "ready"),
                    message: message.to_owned(),
                })
            }
            Err(error) => Ok(provider_check_output_from_error_for(family, error)),
        }
    }
}

impl ControlPlaneGrpc {
    pub(crate) fn shared_provider_control(&self) -> SharedProviderControl {
        SharedProviderControl::new(
            self.provider_switch_lock.clone(),
            self.provider_state.clone(),
            self.provider_profiles.clone(),
            self.team_ingress.team_enforced(),
        )
    }

    /// Compose the authenticated ingress and its shared Workspace runtime.
    pub fn with_team_ingress(mut self, ingress: crate::team_auth::TeamIngress) -> Self {
        self.team_ingress = ingress.with_governance_app(self.app.clone());
        self
    }

    fn resource_actor<T>(
        &self,
        request: &tonic::Request<T>,
    ) -> Result<Option<zen_agent_domain::ActorContext>, tonic::Status> {
        if !self.team_ingress.team_enforced() {
            return Ok(None);
        }
        request
            .extensions()
            .get::<zen_agent_domain::ActorContext>()
            .cloned()
            .map(Some)
            .ok_or_else(|| tonic::Status::unauthenticated("invalid_token"))
    }
    fn team_resources(
        &self,
    ) -> zen_agent_app::team_resources::TeamResourceService<SqliteRuntimeStateStore> {
        zen_agent_app::team_resources::TeamResourceService::new(Arc::new(
            self.provider_profiles.clone(),
        ))
    }
    async fn require_resource_session(
        &self,
        actor: &zen_agent_domain::ActorContext,
        id: &str,
    ) -> Result<(), tonic::Status> {
        let id = zen_agent_domain::SessionId(
            uuid::Uuid::parse_str(id)
                .map_err(|_| tonic::Status::not_found("resource not found"))?,
        );
        self.team_resources()
            .get_session(actor, &id)
            .await
            .map_err(team_resource_error)?
            .ok_or_else(|| tonic::Status::not_found("resource not found"))?;
        Ok(())
    }

    #[doc(hidden)]
    pub async fn start_subagent_supervisor(
        &self,
        stopping: tokio_util::sync::CancellationToken,
    ) -> Result<Option<tokio::task::JoinHandle<()>>> {
        use zen_agent_ports::{ClaimChild, ClaimResearchResume, SubagentRunStorePort};
        let app = self.app.clone();
        let store = self.provider_profiles.clone();
        let stop = stopping;
        let subagents = self.subagents.clone();
        let research_enabled = subagents.enabled && subagents.research_enabled;
        store
            .reconcile_children(time::OffsetDateTime::now_utc(), subagents.enabled, research_enabled, true)
            .await?;
        Ok(if !subagents.enabled {
            None
        } else {
            Some(tokio::spawn(async move {
                let worker = uuid::Uuid::new_v4();
                let mut interval = tokio::time::interval(StdDuration::from_secs(1));
                let mut active = tokio::task::JoinSet::new();
                let mut prefer_resume = true;
                loop {
                    tokio::select! {
                        biased;
                        _ = stop.cancelled() => break,
                        finished = active.join_next(), if !active.is_empty() => {
                            if let Some(Err(error)) = finished {
                                tracing::warn!(%error, "delegated worker failed");
                            }
                        }
                        _ = interval.tick() => {
                            let now = time::OffsetDateTime::now_utc();
                            if let Err(error) = store.reconcile_children(now, true, research_enabled, false).await {
                                tracing::warn!(%error, "delegated child reconciliation failed");
                                continue;
                            }
                            // Alternate successful claims across ticks, even when only one slot
                            // opens at a time. An empty queue never reserves a worker.
                            let mut resumes = research_enabled;
                            let mut children = true;
                            while (resumes || children) && active.len() < subagents.max_running as usize && !stop.is_cancelled() {
                                if resumes && (prefer_resume || !children) {
                                    let lease = match store.claim_research_resume(ClaimResearchResume {
                                        now: time::OffsetDateTime::now_utc(),
                                        worker,
                                        lease_secs: subagents.lease_secs as u32,
                                    }).await {
                                        Ok(Some(lease)) => lease,
                                        Ok(None) => { resumes = false; continue; },
                                        Err(error) => {
                                            tracing::warn!(%error, "research resume claim failed");
                                            resumes = false;
                                            continue;
                                        }
                                    };
                                    prefer_resume = false;
                                    let (app, stop) = (app.clone(), stop.clone());
                                    active.spawn(async move {
                                        if let Err(error) = app.execute_research_resume(lease, stop).await {
                                            tracing::warn!(%error, "research resume execution ended");
                                        }
                                    });
                                } else {
                                    let lease = match store.claim_child(ClaimChild {
                                        now: time::OffsetDateTime::now_utc(), worker, max_running: subagents.max_running,
                                        lease_secs: subagents.lease_secs as u32,
                                    }).await {
                                        Ok(Some(lease)) => lease,
                                        Ok(None) => { children = false; continue; },
                                        Err(error) => {
                                            tracing::warn!(%error, "delegated child claim failed");
                                            children = false;
                                            continue;
                                        }
                                    };
                                    prefer_resume = true;
                                    let (app, store, config, stop) =
                                        (app.clone(), store.clone(), subagents.clone(), stop.clone());
                                    active.spawn(async move {
                                        if let Err(error) = app.execute_delegated_child(&store, lease, &config, stop).await {
                                            tracing::warn!(%error, "delegated child execution ended");
                                        }
                                    });
                                }
                            }
                        }
                    }
                }
                if let Err(error) = store.reconcile_children(time::OffsetDateTime::now_utc(), false, research_enabled, false).await {
                    tracing::warn!(%error, "delegated child shutdown reconciliation failed");
                }
                while active.join_next().await.is_some() {}
            }))
        })
    }

    pub fn shared_app(&self) -> ZenAgentApp {
        self.app.clone()
    }
    #[doc(hidden)]
    pub fn retrieval_app_for_test(&self) -> ZenAgentApp {
        self.app.clone()
    }

    pub async fn new(config: &ResolvedServiceConfig) -> Result<Self> {
        Self::new_with_test_overrides(
            config,
            None,
            #[cfg(feature = "test-support")]
            None,
            None,
        )
        .await
    }

    #[doc(hidden)]
    pub async fn new_with_retrieval_for_test(
        config: &ResolvedServiceConfig,
        web: Option<zen_agent_app::RuntimeWebRetrievalDeps>,
        model: Arc<dyn ChatModelPort>,
    ) -> Result<Self> {
        Self::new_with_test_overrides(
            config,
            None,
            #[cfg(feature = "test-support")]
            None,
            Some((web, model)),
        )
        .await
    }

    #[doc(hidden)]
    pub fn history_supervisor_for_test(
        &self,
    ) -> Option<Arc<crate::history_evidence::HistoryEvidenceSupervisor>> {
        self.history_evidence.clone()
    }

    #[doc(hidden)]
    pub fn semantic_supervisor_for_test(
        &self,
    ) -> Option<Arc<crate::memory_retrieval::SemanticMemorySupervisor>> {
        self.semantic_memory.clone()
    }

    #[doc(hidden)]
    pub fn retrieval_store_for_test(&self) -> SqliteRuntimeStateStore {
        self.provider_profiles.clone()
    }

    pub(crate) async fn new_with_test_overrides(
        config: &ResolvedServiceConfig,
        feishu_transport_override: Option<Arc<dyn FeishuOutboundTransportPort + Send + Sync>>,
        #[cfg(feature = "test-support")] constrained_descriptor: Option<
            ConstrainedProcessDescriptorRegistrationForTest,
        >,
        retrieval_fixture: Option<(
            Option<zen_agent_app::RuntimeWebRetrievalDeps>,
            Arc<dyn ChatModelPort>,
        )>,
    ) -> Result<Self> {
        if let Some(path) = config.team_open_gate_path()? {
            // A new database is checked after initialization; existing data is
            // checked before schema installation could invalidate old approvals.
            if path.try_exists()? {
                SqliteRuntimeStateStore::inspect_team_open_gate(&path)
                    .await?
                    .require_ready()?;
            }
        } else {
            let ownership_rows = SqliteRuntimeStateStore::prepare_session_ownership(
                &sqlite_database_path(&config.database_url)?,
                true,
            )
            .await?;
            tracing::info!(ownership_rows, "local session ownership preparation");
        }
        #[cfg(feature = "edition-personal")]
        let mobile_setup = crate::mobile::PreparedMobile::load(config)?.map(Arc::new);
        #[cfg(not(feature = "edition-personal"))]
        crate::mobile::ensure_personal_mobile_disabled(config)?;
        let initial_status = config.chat_model.provider_status();
        let provider_profiles = match (&config.sandbox, &config.approval) {
            (Some(_), Some(approval)) => {
                let ttl_policy = ApprovalTtlPolicy::new(
                    approval.request_ttl_seconds,
                    approval.session_grant_ttl_seconds,
                    approval.exact_rule_grant_ttl_seconds,
                )?;
                SqliteRuntimeStateStore::connect_v0200_fenced(
                    &sqlite_database_path(&config.database_url)?,
                    ttl_policy,
                )
                .await?
            }
            (None, None) => {
                SqliteRuntimeStateStore::connect_v0200_fenced(
                    &sqlite_database_path(&config.database_url)?,
                    ApprovalTtlPolicy::new(600, 28_800, 86_400)?,
                )
                .await?
            }
            _ => anyhow::bail!("sandbox and approval profiles must be configured together"),
        };
        let team_ingress =
            crate::team_auth::TeamIngress::from_config(config, provider_profiles.clone()).await?;
        seed_default_provider_profile(&provider_profiles, &initial_status).await?;
        seed_default_provider_trust_policy(&provider_profiles).await?;
        let initial_model = build_chat_model(&config.chat_model)?;
        let provider_state = SwitchableChatModel::new(
            initial_model.clone(),
            initial_status.clone(),
            config.chat_model.reliability().clone(),
        );
        let cred_env_map = provider_credential_env_keys(config);
        let _ = provider_state.set_scoped_model(
            "profile:default",
            initial_model.clone(),
            initial_status.clone(),
        );
        let _ = provider_state.set_scoped_model(
            format!("profile:{}", initial_status.active_model),
            initial_model,
            initial_status.clone(),
        );
        for entry in &initial_status.models {
            let mut entry_status = resolve_switched_provider_status(&initial_status, entry);
            apply_service_reliability_timeouts(&mut entry_status, config.chat_model.reliability());
            if let Ok(model) = build_chat_model_from_provider_status(&entry_status) {
                let _ = provider_state.set_scoped_model(
                    format!("profile:{}", entry.model),
                    model,
                    entry_status,
                );
            }
        }
        if let Ok(saved_profiles) = provider_profiles.list_provider_profiles().await {
            for profile in saved_profiles {
                let mut status = resolved_status_from_provider_profile(&profile);
                if let Some(ref cred_ref) = profile.credential_ref {
                    if let Some(env_key) = cred_env_map.get(cred_ref.as_str()) {
                        status.api_key_env = Some(env_key.clone());
                    }
                }
                apply_service_reliability_timeouts(&mut status, config.chat_model.reliability());
                if let Ok(model) = build_chat_model_from_provider_status(&status) {
                    let _ = provider_state.set_scoped_model(
                        format!("profile:{}", profile.profile_id.0),
                        model.clone(),
                        status.clone(),
                    );
                    let _ = provider_state.set_scoped_model(
                        format!("profile:{}", profile.profile_name.as_str()),
                        model,
                        status,
                    );
                }
            }
        }
        let mcp_report = load_mcp_server_configs_from_dir(
            &config.workspace_root.join(".zen-agent").join("mcp"),
        )?;
        let mcp_operator_config_catalog = McpOperatorConfigCatalogInput {
            configs: mcp_report
                .configs
                .iter()
                .map(|mcp| McpOperatorConfigInput {
                    server_id: mcp.server_id.clone(),
                    display_name: mcp.display_name.clone(),
                    enabled: mcp.enabled,
                    transport: mcp.transport.clone(),
                    command: mcp.command.clone(),
                    runtime_kind: mcp.runtime_kind.clone(),
                    script_entrypoint: mcp.script_entrypoint.clone(),
                    runtime_resolution: None,
                    endpoint_url: mcp.endpoint_url.clone(),
                    args: mcp.args.clone(),
                    working_dir: mcp.working_dir.clone(),
                    env_keys: mcp.env_keys.clone(),
                    credential_ref: mcp
                        .header_bindings
                        .first()
                        .map(|binding| binding.credential_ref.clone()),
                    header_ref_names: mcp
                        .header_bindings
                        .iter()
                        .map(|binding| binding.name.clone())
                        .collect(),
                    credential_env_keys: mcp
                        .credential_definitions
                        .iter()
                        .map(|definition| definition.env_key.clone())
                        .collect(),
                    timeout_secs: mcp.timeout_secs,
                    connect_timeout_secs: mcp.connect_timeout_secs,
                    request_timeout_secs: mcp.request_timeout_secs,
                    tool_execution_timeout_secs: mcp.tool_execution_timeout_secs,
                    max_response_bytes: mcp.max_response_bytes,
                    allow_localhost: mcp.allow_localhost,
                    allow_insecure_http: mcp.allow_insecure_http,
                    startup_policy: mcp.startup_policy.clone(),
                    allowed_tool_name_prefixes: mcp.allowed_tool_name_prefixes.clone(),
                    allowed_tool_names: mcp.allowed_tool_names.clone(),
                    allowed_mutation_tools: mcp.allowed_mutation_tools.clone(),
                    mutation_risk_class: mcp.mutation_risk_class.clone(),
                    mutation_scope: mcp.mutation_scope.clone(),
                    mutation_grant_ttl_secs: mcp.mutation_grant_ttl_secs,
                    mutation_max_input_bytes: mcp.mutation_max_input_bytes,
                    mutation_max_output_bytes: mcp.mutation_max_output_bytes,
                    allowed_resource_uri_prefixes: mcp.allowed_resource_uri_prefixes.clone(),
                    read_only: mcp.read_only,
                    operator_attest_read_only: mcp.operator_attest_read_only,
                    trust_state: None,
                    oauth_registration: mcp.oauth_registration.as_ref().map(|oauth| {
                        McpOperatorOAuthRegistrationSummary {
                            issuer: oauth.issuer.clone(),
                            client_id: oauth.client_id.clone(),
                            scopes: oauth.scopes.clone(),
                            audience: oauth.audience.clone(),
                            resource: oauth.resource.clone(),
                            grant_policy: oauth.grant_policy.clone(),
                        }
                    }),
                })
                .collect(),
            errors: mcp_report
                .errors
                .iter()
                .map(|error| McpOperatorConfigErrorInput {
                    file_name: error.file_name.clone(),
                    reason_code: error.reason_code.clone(),
                    message: error.message.clone(),
                })
                .collect(),
        };
        let mcp_authorization_store = Arc::new(provider_profiles.clone());
        let mcp_oauth_device_store = Arc::new(provider_profiles.clone());
        let mcp_oauth_pkce_store = Arc::new(provider_profiles.clone());
        let mcp_oauth_token_store = Arc::new(McpOAuthProtectedTokenStore::new(
            crate::secret_backend::build_for_profile_dir(&config.profile_dir)?,
        ));
        let program_secret_resolver = Arc::new(
            zen_agent_adapters::ProtectedProgramSecretResolver::new(
                crate::secret_backend::build_for_profile_dir(&config.profile_dir)?,
            ),
        );
        let mcp_oauth_workflow = Arc::new(McpOAuthHttpClient::new(5, 10, 65536)?);
        let credential_pool = Arc::new(McpOAuthCredentialPool::new(
            Arc::new(credential_pool_from_config(config, &mcp_report.configs)?),
            mcp_operator_config_catalog
                .configs
                .iter()
                .filter_map(|mcp| {
                    mcp.oauth_registration.as_ref().map(|registration| {
                        let digest = zen_agent_app::digest_mcp_config(mcp);
                        Ok(McpOAuthCredentialSource {
                            credential_ref: CredentialReference::new(format!(
                                "mcp.oauth.{}",
                                mcp.server_id
                            ))?,
                            workspace_id: zen_agent_app::build_bootstrap_workspace(),
                            server_id: zen_agent_domain::McpServerId::new(mcp.server_id.clone())?,
                            config_digest: digest.trim_start_matches("sha256:").to_owned(),
                            transport: if mcp.transport == "sse" {
                                zen_agent_domain::SourceTransport::Sse
                            } else {
                                zen_agent_domain::SourceTransport::Http
                            },
                            enabled: mcp.enabled,
                            registration: registration.clone(),
                        })
                    })
                })
                .collect::<anyhow::Result<Vec<_>>>()?,
            mcp_oauth_device_store.clone(),
            mcp_authorization_store.clone(),
            mcp_oauth_token_store.clone(),
            Arc::new(provider_profiles.clone()),
            Arc::new(provider_profiles.clone()),
        )?);
        let crate::config::ServiceKnowledgeRuntime {
            deps: knowledge_deps,
            zenkb_authorizations,
        } = crate::config::load_service_knowledge_runtime(
            config,
            Arc::new(provider_profiles.clone()),
            credential_pool.clone(),
            Arc::new(provider_profiles.clone()),
        )?;
        let mcp_outbound_policy = if matches!(
            config.auth.as_ref().map(|a| a.mode),
            Some(zen_agent_core::AuthMode::TeamEnforced)
        ) {
            zen_agent_adapters::McpOutboundPolicy::team_enforced()
        } else {
            zen_agent_adapters::McpOutboundPolicy::default()
        };
        let http_client = Arc::new(McpHttpClient::new_with_policy(
            mcp_report
                .configs
                .iter()
                .filter(|mcp| mcp.transport == "http")
                .map(|mcp| McpHttpServerConfig {
                    server_id: mcp.server_id.clone(),
                    endpoint_url: mcp.endpoint_url.clone().expect("validated http endpoint"),
                    header_bindings: mcp.header_bindings.clone(),
                    connect_timeout_secs: mcp.connect_timeout_secs,
                    request_timeout_secs: mcp.request_timeout_secs,
                    tool_execution_timeout_secs: Some(mcp.tool_execution_timeout_secs),
                    allow_localhost: Some(mcp.allow_localhost),
                    max_response_bytes: mcp.max_response_bytes,
                })
                .collect(),
            credential_pool.clone(),
            mcp_outbound_policy.clone(),
        )?);
        let sse_client = Arc::new(McpSseClient::new_with_credentials_and_policy(
            mcp_report
                .configs
                .iter()
                .filter(|mcp| mcp.transport == "sse")
                .map(|mcp| McpSseServerConfig {
                    server_id: mcp.server_id.clone(),
                    endpoint_url: mcp.endpoint_url.clone().expect("validated sse endpoint"),
                    credential_ref: None,
                    header_ref_names: Vec::new(),
                    connect_timeout_secs: mcp.connect_timeout_secs,
                    request_timeout_secs: mcp.request_timeout_secs,
                    tool_execution_timeout_secs: Some(mcp.tool_execution_timeout_secs),
                    allow_localhost: Some(mcp.allow_localhost),
                    max_response_bytes: mcp.max_response_bytes,
                })
                .collect(),
            credential_pool.clone(),
            mcp_report
                .configs
                .iter()
                .filter(|mcp| mcp.transport == "sse")
                .map(|mcp| (mcp.server_id.clone(), mcp.header_bindings.clone()))
                .collect(),
            mcp_outbound_policy,
        )?);
        let mut routes = Vec::new();
        for config in &mcp_report.configs {
            match config.transport.as_str() {
                // Stdio stays off this context-free router. Operator catalog still lists it.
                "stdio" => {}
                "http" => routes.push(McpRoute::new(
                    &config.server_id,
                    "http",
                    http_client.clone(),
                )),
                "sse" => routes.push(McpRoute::new(&config.server_id, "sse", sse_client.clone())),
                _ => {}
            }
        }
        let mcp_client = Arc::new(McpClientRouter::new(routes)?);
        let web_retrieval = crate::web_retrieval::runtime_deps(
            config.web_retrieval.as_ref(),
            credential_pool.clone(),
        )?;
        let mut app_builder = RuntimeBuilder::sqlite_defaults()
            .with_subagents(config.subagents.clone())
            .with_team_enforced(team_ingress.team_enforced())
            .with_team_model_max_output_tokens(
                crate::config::single_request_output_tokens()?
                    .unwrap_or(zen_agent_app::team_tokens::DEFAULT_TEAM_MAX_OUTPUT_TOKENS),
            )
            .with_team_risk_policy_path(config.profile_dir.join("risk-policy.toml"))
            .with_database_url(&config.database_url)
            .with_sqlite_runtime_state_store(provider_profiles.clone())
            .with_workspace_root(config.workspace_root.clone())
            .with_knowledge_deps(knowledge_deps)
            .with_memory_deposition_policy(config.memory_deposition_policy.clone())
            .with_llm_compaction_policy(config.llm_compaction_policy.clone())
            .with_llm_compaction_breaker_policy(config.llm_compaction_breaker_policy.clone())
            .with_semantic_fold_runtime_config(config.semantic_fold_runtime_config.clone())
            .with_max_model_tool_turns(config.max_model_tool_turns)
            .with_skill_discovery_tools_enabled(config.skill_discovery_tools_enabled)
            .with_skill_daily_use_ui_enabled(config.skill_daily_use_ui_enabled)
            .with_skill_proposal_creation_enabled(config.skill_proposal_creation_enabled)
            .with_session_skill_prompt_inheritance_enabled(
                config.session_skill_prompt_inheritance_enabled,
            )
            .with_session_skill_maintenance_policy(SessionSkillMaintenancePolicy {
                enabled: config.session_skill_cleanup_enabled,
                interval: StdDuration::from_secs(config.session_skill_cleanup_interval_secs),
                terminal_retention: StdDuration::from_secs(
                    config.session_skill_proposal_retention_secs,
                ),
                batch_limit: config.session_skill_cleanup_batch_limit,
            })
            .with_credential_pool(credential_pool.clone())
            .with_mcp_client(mcp_client)
            .with_mcp_operator_store(Arc::new(provider_profiles.clone()))
            .with_mcp_operator_config_catalog(mcp_operator_config_catalog)
            .with_mcp_authorization_store(mcp_authorization_store)
            .with_mcp_oauth_device_authorization_store(mcp_oauth_device_store)
            .with_mcp_oauth_pkce_authorization_store(mcp_oauth_pkce_store)
            .with_mcp_oauth_token_store(mcp_oauth_token_store)
            .with_program_secret_resolver(program_secret_resolver)
            .with_mcp_oauth_authorization_workflow(mcp_oauth_workflow)
            .with_mcp_oauth_pkce_callback_listener_factory(Arc::new(
                McpPkceLoopbackCallbackListenerFactory,
            ))
            .with_executable_source_lifecycle_store(Arc::new(provider_profiles.clone()))
            .with_remote_registry_catalog(Arc::new(FileRemoteRegistryCatalog))
            .with_remote_registry_evidence_store(Arc::new(provider_profiles.clone()))
            .with_remote_registry_review_store(Arc::new(provider_profiles.clone()));
        let semantic_memory =
            crate::memory_retrieval::prepare(config.clone(), provider_profiles.clone()).await;
        app_builder = semantic_memory.apply(app_builder);
        let history_evidence =
            crate::history_evidence::prepare(&config.history_evidence, provider_profiles.clone());
        app_builder = history_evidence.apply(app_builder);
        let knowledge_feedback = crate::knowledge_feedback::prepare(
            &config.knowledge_feedback,
            provider_profiles.clone(),
        )
        .await;
        app_builder = knowledge_feedback.apply(app_builder);
        #[cfg(feature = "edition-personal")]
        if let Some(mobile) = &mobile_setup {
            app_builder = app_builder
                .with_result_admission(mobile.bindings.clone(), mobile.admission.clone());
        }
        if let Some(workspace) = team_ingress
            .workspace_files
            .as_ref()
            .filter(|files| files.session_containers_enabled())
        {
            app_builder = app_builder.with_session_workspace(workspace.clone());
        }
        if let (Some(sandbox), Some(approval)) = (&config.sandbox, &config.approval) {
            app_builder =
                app_builder.with_sandbox_runtime_bootstrap(SandboxRuntimeBootstrapConfig {
                    profile_dir: config.profile_dir.clone(),
                    sandbox: sandbox.clone(),
                    approval: approval.clone(),
                });
        }
        let web_retrieval = retrieval_fixture.as_ref().and_then(|(deps, _)| deps.clone()).or(web_retrieval);
        let web_result_cache = web_retrieval.as_ref().and_then(zen_agent_app::RuntimeWebRetrievalDeps::web_result_cache);
        if let Some(deps) = web_retrieval {
            app_builder = app_builder.with_web_retrieval_deps(deps);
        }
        #[cfg(feature = "test-support")]
        if let Some(registration) = constrained_descriptor {
            app_builder = app_builder.with_constrained_process_descriptor_for_test(registration);
        }
        if let Some(policy) = config.calibration_rollout_policy.clone() {
            app_builder = app_builder.with_calibration_rollout_policy(policy);
        }
        if let Some(max_tool_units) = config.session_tool_budget {
            app_builder = app_builder.with_session_tool_budget(max_tool_units);
        }
        app_builder = app_builder.with_plan_mode_default(config.plan_mode_default);
        if let Some(feishu) = &config.feishu {
            app_builder = app_builder.with_team_feishu(feishu.clone());
        }
        #[cfg(feature = "edition-team")]
        if let Some(transport) = feishu_transport_override {
            let registry = zen_agent_channel_composition::ChannelTransportRegistry::default()
                .with_feishu_outbound_for_test(transport);
            app_builder = app_builder.with_channel_transport_registry(Arc::new(registry));
        }
        #[cfg(not(feature = "edition-team"))]
        let _ = feishu_transport_override;
        let catalog = FilesystemSkillCatalog::new(
            config.profile_dir.join("skills"),
            config.workspace_root.join("skills"),
        );
        let app =
            match retrieval_fixture {
                Some((_, model)) => {
                    Box::pin(app_builder.build_with_chat_model_and_extension_catalog(
                        RetrievalFixtureChatModel(model),
                        catalog,
                    ))
                    .await?
                }
                None => {
                    Box::pin(app_builder.build_with_chat_model_and_extension_catalog(
                        provider_state.clone(),
                        catalog,
                    ))
                    .await?
                }
            };

        if let Some(sandbox) = &config.sandbox {
            provider_profiles.set_max_global_sessions(sandbox.max_global_sessions);
        }
        let team_ingress = team_ingress
            .with_governance_app(app.clone())
            .with_provider_state(provider_state.clone());
        if team_ingress.team_enforced() {
            let reconciled = provider_profiles.reconcile_interrupted_team_tasks().await?;
            if reconciled > 0 {
                tracing::warn!(
                    reconciled,
                    "reconciled residual interrupted team tasks on startup"
                );
            }
        }
        Ok(Self {
            team_ingress,
            semantic_memory: semantic_memory.start(),
            history_evidence: history_evidence.start(),
            knowledge_feedback: knowledge_feedback.start(),
            #[cfg(feature = "edition-personal")]
            mobile_setup,
            shell: ServiceShellAppService::for_phase4_ready(),
            channel_bridge_secret_ref: config
                .auth
                .as_ref()
                .map(|auth| auth.channel_bridge_secret_ref.clone()),
            provider_credential_env_keys: Arc::new(provider_credential_env_keys(config)),
            team_channel_callback_configured: config.feishu.is_some(),
            control_plane_listener: config.bind_address,
            subagents: config.subagents.clone(),
            app,
            compatibility: CompatibilityAppService::new(StaticCompatibilityCatalog::for_p5_m4()),
            provider_state,
            provider_profiles,
            provider_switch_lock: Arc::new(tokio::sync::RwLock::new(())),
            web_result_cache,
            zenkb_authorizations,
            channel_delivery_ticker_enabled: config.channel_delivery_ticker_enabled,
            channel_delivery_worker_holder_id: config.channel_delivery_worker_holder_id.clone(),
            latest_runtime_bootstrap: Arc::new(RwLock::new(BTreeMap::new())),
            workspace_root: config.workspace_root.clone(),
            dependency_preparation_proposals: Arc::new(RwLock::new(BTreeMap::new())),
            scheduler_operations: None,
        })
    }

    fn with_scheduler_operations(
        mut self,
        scheduler_operations: SchedulerOperationsService,
    ) -> Self {
        self.scheduler_operations = Some(scheduler_operations);
        self
    }

    fn scheduler_operations(&self) -> Result<&SchedulerOperationsService, tonic::Status> {
        self.scheduler_operations
            .as_ref()
            .ok_or_else(|| tonic::Status::unavailable("scheduler operations unavailable"))
    }

    async fn build_mcp_trust_policy(
        &self,
        request: UpsertExternalSourceTrustPolicyRequest,
    ) -> Result<ExternalSourceTrustPolicy, tonic::Status> {
        if request.source_kind != "mcp" {
            return Err(mcp_trust_invalid("mcp.trust.source_kind_invalid"));
        }
        let Some(server_id) = request.source_id.strip_prefix("mcp.") else {
            return Err(mcp_trust_invalid("mcp.trust.source_id_invalid"));
        };
        let servers = self
            .app
            .extensions()
            .list_mcp_servers_for_operator()
            .await
            .map_err(internal_error)?;
        let Some(server) = servers.iter().find(|server| server.server_id == server_id) else {
            return Err(mcp_trust_invalid("mcp.trust.source_id_unknown"));
        };
        if request.allowed_credential_scopes != ["mcp"]
            || request.allowed_tool_permission_levels != ["read"]
            || request.allowed_transports.len() != 1
            || request.allowed_transports[0] != server.transport
            || request.secret_injection_mode != "env_reference_only"
            || request.diagnostics_visibility != "redacted_summary"
            || request.readiness_state != "trusted"
        {
            return Err(mcp_trust_invalid("mcp.trust.policy_invalid"));
        }
        match server.transport.as_str() {
            "http" | "sse" if !request.allow_network_egress => {
                return Err(mcp_trust_invalid("mcp.trust.network_egress_denied"));
            }
            "stdio" if !request.allow_local_process => {
                return Err(mcp_trust_invalid("mcp.trust.local_process_denied"));
            }
            "http" | "sse" | "stdio" => {}
            _ => return Err(mcp_trust_invalid("mcp.trust.transport_denied")),
        }
        ExternalSourceTrustPolicy::new(
            ExternalSourceTrustPolicyId(uuid::Uuid::new_v4()),
            ExternalSourceKind::Mcp,
            ExternalSourceId::new(request.source_id)
                .map_err(|_| mcp_trust_invalid("mcp.trust.source_id_invalid"))?,
            vec![CredentialScope::Mcp],
            vec![ToolPermissionLevel::Read],
            vec![match server.transport.as_str() {
                "http" => SourceTransport::Http,
                "sse" => SourceTransport::Sse,
                "stdio" => SourceTransport::Stdio,
                _ => unreachable!("validated above"),
            }],
            request.allow_network_egress,
            request.allow_local_process,
            SecretInjectionMode::EnvReferenceOnly,
            SourceDiagnosticsVisibility::RedactedSummary,
            None,
            None,
            ExternalSourceTrustReadinessState::Trusted,
        )
        .map_err(|_| mcp_trust_invalid("mcp.trust.policy_invalid"))
    }

    async fn bootstrap_managed_runtime_reply(
        &self,
        request: BootstrapManagedRuntimeRequest,
    ) -> Result<BootstrapManagedRuntimeReply, tonic::Status> {
        let kind = parse_managed_runtime_kind(&request.runtime_kind).map_err(internal_error)?;
        let mut config = ManagedRuntimeConfig {
            prefer_system: false,
            auto_download_fallback: true,
            cache_dir: optional_non_empty(request.cache_dir),
            ..ManagedRuntimeConfig::default()
        };

        match kind {
            ManagedRuntimeKind::Node => {
                config.node.download_source = optional_non_empty(request.download_source);
                config.node.checksum = optional_non_empty(request.checksum);
            }
            ManagedRuntimeKind::Python => {
                config.python.download_source = optional_non_empty(request.download_source);
                config.python.checksum = optional_non_empty(request.checksum);
            }
        }

        let output = zen_agent_app::run_managed_runtime_bootstrap_workflow(
            &LocalRuntimeBootstrapper::new(),
            &LocalRuntimeResolver::new(),
            zen_agent_app::ManagedRuntimeBootstrapWorkflowInput {
                kind,
                config,
                source_policy: zen_agent_domain::RuntimeSourcePolicy::default(),
            },
        )
        .await
        .map_err(internal_error)?;

        self.latest_runtime_bootstrap
            .write()
            .map_err(|_| internal_error(anyhow::anyhow!("runtime bootstrap lock poisoned")))?
            .insert(kind.as_str().to_owned(), output.bootstrap.clone());

        Ok(BootstrapManagedRuntimeReply {
            evidence_json: managed_runtime_bootstrap_evidence_json(&output.bootstrap)
                .map_err(|error| internal_error(anyhow::Error::from(error)))?,
            resolved_evidence_json: output
                .resolved
                .map(|resolved| managed_runtime_resolution_evidence_json(&resolved))
                .transpose()
                .map_err(|error| internal_error(anyhow::Error::from(error)))?
                .unwrap_or_default(),
            source_policy_state: output.bootstrap.source_policy_state.clone(),
            source_policy_reason_code: output.bootstrap.source_policy_reason_code.clone(),
            source_policy_label: output.bootstrap.source_policy_label.clone(),
        })
    }

    async fn list_managed_runtime_statuses_reply(
        &self,
        request: ListManagedRuntimesRequest,
    ) -> Result<ListManagedRuntimesReply, tonic::Status> {
        let config = ManagedRuntimeConfig {
            auto_download_fallback: false,
            cache_dir: optional_non_empty(request.cache_dir),
            ..ManagedRuntimeConfig::default()
        };
        let latest_bootstrap = self
            .latest_runtime_bootstrap
            .read()
            .map_err(|_| internal_error(anyhow::anyhow!("runtime bootstrap lock poisoned")))?
            .values()
            .cloned()
            .collect::<Vec<_>>();
        let statuses = zen_agent_app::list_managed_runtime_statuses(
            &LocalRuntimeResolver::new(),
            zen_agent_app::ManagedRuntimeStatusInput {
                config,
                latest_bootstrap,
            },
        )
        .await
        .map_err(internal_error)?;

        Ok(ListManagedRuntimesReply {
            runtimes: statuses
                .into_iter()
                .map(map_managed_runtime_status_snapshot)
                .collect(),
        })
    }
}

pub async fn serve_with_listener_shutdown_and_config<F>(
    listener: TcpListener,
    config: ResolvedServiceConfig,
    shutdown: F,
) -> Result<()>
where
    F: std::future::Future<Output = ()> + Send + 'static,
{
    serve_with_listener_shutdown_config_and_test_overrides(
        listener,
        config,
        None,
        #[cfg(feature = "test-support")]
        None,
        shutdown,
    )
    .await
}

#[doc(hidden)]
pub async fn serve_with_listener_shutdown_config_and_feishu_transport_for_test<F>(
    listener: TcpListener,
    config: ResolvedServiceConfig,
    transport: Arc<dyn FeishuOutboundTransportPort + Send + Sync>,
    shutdown: F,
) -> Result<()>
where
    F: std::future::Future<Output = ()> + Send + 'static,
{
    serve_with_listener_shutdown_config_and_test_overrides(
        listener,
        config,
        Some(transport),
        #[cfg(feature = "test-support")]
        None,
        shutdown,
    )
    .await
}

#[doc(hidden)]
#[cfg(feature = "test-support")]
pub async fn serve_with_listener_shutdown_config_and_constrained_descriptor_for_test<F>(
    listener: TcpListener,
    config: ResolvedServiceConfig,
    descriptor: ConstrainedProcessDescriptorRegistrationForTest,
    shutdown: F,
) -> Result<()>
where
    F: std::future::Future<Output = ()> + Send + 'static,
{
    serve_with_listener_shutdown_config_and_test_overrides(
        listener,
        config,
        None,
        Some(descriptor),
        shutdown,
    )
    .await
}

async fn serve_with_listener_shutdown_config_and_test_overrides<F>(
    listener: TcpListener,
    config: ResolvedServiceConfig,
    feishu_transport_override: Option<Arc<dyn FeishuOutboundTransportPort + Send + Sync>>,
    #[cfg(feature = "test-support")] constrained_descriptor: Option<
        ConstrainedProcessDescriptorRegistrationForTest,
    >,
    shutdown: F,
) -> Result<()>
where
    F: std::future::Future<Output = ()> + Send + 'static,
{
    let profile_owner = crate::mobile::ProfileOwner::acquire(&config.profile_dir)?;
    if crate::team_auth::team_mode(&config)? && config.local_workbench.is_some() {
        anyhow::bail!("workbench.team_edition_denied");
    }
    #[cfg(not(feature = "edition-personal"))]
    if config.local_workbench.is_some() {
        anyhow::bail!("workbench.team_edition_denied");
    }
    #[cfg(feature = "edition-personal")]
    let prepared_workbench = if let Some(wb) = config.local_workbench.as_ref() {
        let wb_listener = TcpListener::bind(wb.listen_address).await?;
        let wb_local_addr = wb_listener.local_addr()?;
        anyhow::ensure!(
            wb_local_addr.ip().is_loopback(),
            "workbench.non_loopback_listen_forbidden"
        );
        let token = crate::workbench::WorkbenchBootstrapToken::generate()?;
        let guard = crate::workbench::WorkbenchRuntimeGuard::write(
            &config.profile_dir,
            std::process::id(),
            wb_local_addr,
            &wb.allowed_origins,
            wb.static_dir.is_some(),
            &token,
        )?;
        Some((
            wb_listener,
            wb_local_addr,
            wb.allowed_origins.clone(),
            wb.static_dir.clone(),
            wb.max_sse_connections,
            token,
            guard,
        ))
    } else {
        None
    };
    let prepared_access = crate::mobile::ServiceComposition::prepare_access_store(&config).await?;
    let mut grpc = Box::pin(ControlPlaneGrpc::new_with_test_overrides(
        &config,
        feishu_transport_override,
        #[cfg(feature = "test-support")]
        constrained_descriptor,
        None,
    ))
    .await?;
    grpc.control_plane_listener = listener.local_addr()?;
    grpc.team_ingress = grpc
        .team_ingress
        .clone()
        .with_grpc_authority(listener.local_addr()?.to_string());
    let mut composition = Box::pin(crate::mobile::ServiceComposition::from_grpc(
        &config,
        grpc.clone(),
        profile_owner,
        prepared_access,
    ))
    .await?;
    let session_workspace = grpc
        .team_ingress
        .workspace_files
        .clone()
        .filter(|files| files.session_containers_enabled());
    let approval_expiry =
        ApprovalExpirySupervisor::start_with_workspace(grpc.app.clone(), session_workspace).await?;
    let approval_expiry_stop_for_shutdown = approval_expiry.stop_signal();
    let mut scheduler_runtime = SchedulerRuntimeConfig::try_from(&config.scheduler)?;
    if config.mobile_http.is_some() {
        scheduler_runtime.shutdown_grace = scheduler_runtime
            .shutdown_grace
            .min(StdDuration::from_secs(5));
    }
    let scheduler = SchedulerSupervisor::start(grpc.app.clone(), scheduler_runtime.clone())?;
    let scheduler_operations = SchedulerOperationsService::new(
        scheduler_runtime,
        scheduler.snapshot_reader(),
        Arc::new(grpc.provider_profiles.clone()),
    );
    let mut grpc = grpc.with_scheduler_operations(scheduler_operations);
    let scheduler_stop_for_shutdown = scheduler.stop_signal();
    let (delivery_stop_tx, mut delivery_stop_rx) = watch::channel(false);
    let delivery_ticker_task = if config.channel_delivery_ticker_enabled {
        let app = grpc.app.clone();
        let adapter_ids = config.channel_delivery_ticker_adapter_ids.clone();
        let batch_limit = config.channel_delivery_tick_batch_limit;
        let lease_enabled = config.channel_delivery_worker_lease_enabled;
        let lease_ttl_ms = config.channel_delivery_worker_lease_ttl_ms;
        let holder_id = config.channel_delivery_worker_holder_id.clone();
        let interval = Duration::from_millis(config.channel_delivery_tick_interval_ms);
        Some(tokio::spawn(async move {
            loop {
                tokio::select! {
                    changed = delivery_stop_rx.changed() => {
                        if changed.is_err() || *delivery_stop_rx.borrow() {
                            break;
                        }
                    }
                    _ = sleep(interval) => {
                        run_channel_delivery_tick_once(
                            app.clone(),
                            adapter_ids.clone(),
                            batch_limit,
                            lease_enabled,
                            lease_ttl_ms,
                            holder_id.clone(),
                        )
                        .await;
                    }
                }
            }
        }))
    } else {
        None
    };
    let delivery_stop_for_shutdown = delivery_stop_tx.clone();
    let (session_skill_cleanup_stop_tx, mut session_skill_cleanup_stop_rx) = watch::channel(false);
    let session_skill_cleanup_task = if config.session_skill_cleanup_enabled {
        let runner = grpc.app.session_skill_maintenance_runner();
        Some(tokio::spawn(async move {
            runner
                .run_until_shutdown(async move {
                    loop {
                        if session_skill_cleanup_stop_rx.changed().await.is_err()
                            || *session_skill_cleanup_stop_rx.borrow()
                        {
                            break;
                        }
                    }
                })
                .await
        }))
    } else {
        None
    };
    let session_skill_cleanup_stop_for_shutdown = session_skill_cleanup_stop_tx.clone();
    let app_for_shutdown_release = grpc.app.clone();
    let semantic_for_shutdown = grpc.semantic_memory.clone();
    let history_for_shutdown = grpc.history_evidence.clone();
    let feedback_for_shutdown = grpc.knowledge_feedback.clone();
    const TEAM_HTTP_SHUTDOWN_GRACE_SECS: u64 = 25;
    let stopping = tokio_util::sync::CancellationToken::new();
    grpc.team_ingress = grpc
        .team_ingress
        .clone()
        .with_shutdown_token(stopping.clone());
    let team_ingress_for_shutdown = grpc.team_ingress.clone();
    let is_team_mode = grpc.team_ingress.team_enforced();
    if is_team_mode && config.local_workbench.is_some() {
        anyhow::bail!("workbench.team_edition_denied");
    }
    #[cfg(feature = "edition-personal")]
    let mut workbench_state_for_shutdown: Option<zen_agent_http::workbench::WorkbenchState> = None;
    #[cfg(feature = "edition-personal")]
    let mut workbench_guard: Option<crate::workbench::WorkbenchRuntimeGuard> = None;
    #[cfg(feature = "edition-personal")]
    let mut workbench_http_task: Option<tokio::task::JoinHandle<std::io::Result<()>>> = None;
    let delegated_subtask_task = grpc.start_subagent_supervisor(stopping.clone()).await?;
    let http_task: Option<tokio::task::JoinHandle<std::io::Result<()>>> = if grpc
        .team_ingress
        .team_enforced()
    {
        #[cfg(feature = "edition-team")]
        {
            let auth = config
                .auth
                .as_ref()
                .ok_or_else(|| anyhow::anyhow!("team.auth.not_configured"))?;
            let http_listener = TcpListener::bind(&auth.listen_address).await?;
            let router = crate::team_auth::router(grpc.team_ingress.clone());
            let stop = stopping.clone();
            Some(tokio::spawn(async move {
                axum::serve(http_listener, router)
                    .with_graceful_shutdown(stop.cancelled_owned())
                    .await
            }))
        }
        #[cfg(not(feature = "edition-team"))]
        {
            anyhow::bail!("team_enforced mode requires the `edition-team` feature; use zen-team");
        }
    } else {
        #[cfg(feature = "edition-personal")]
        let personal_http_task =
            if let (Some(c), Some(state)) = (&config.mobile_http, composition.state()) {
                let http_listener = TcpListener::bind(c.listen_address).await?;
                let stop = stopping.clone();
                Some(tokio::spawn(async move {
                    axum::serve(http_listener, zen_agent_http::router(state))
                        .with_graceful_shutdown(stop.cancelled_owned())
                        .await
                }))
            } else {
                None
            };
        #[cfg(feature = "edition-personal")]
        if let Some((
            wb_listener,
            wb_local_addr,
            wb_allowed_origins,
            wb_static_dir,
            wb_max_sse_connections,
            token,
            guard,
        )) = prepared_workbench
        {
            let provider_profiles_for_workbench = grpc.provider_profiles.clone();
            let wb_state = zen_agent_http::workbench::WorkbenchState::new(
                grpc.app.clone(),
                zen_agent_http::workbench::WorkbenchConfig {
                    listen_address: wb_local_addr,
                    allowed_origins: wb_allowed_origins,
                    static_dir: wb_static_dir,
                    max_sse_connections: wb_max_sse_connections,
                },
                token.as_str(),
            )
            .with_event_notifier(Arc::new(move || {
                provider_profiles_for_workbench.subscribe_runtime_events()
            }))
            .with_provider_control(Arc::new(
                crate::workbench::ServiceWorkbenchProviderControl::new(
                    grpc.shared_provider_control(),
                ),
            ));
            let service = zen_agent_http::workbench::router(wb_state.clone())
                .into_make_service_with_connect_info::<std::net::SocketAddr>();
            let stop = wb_state.shutdown_token();
            workbench_http_task = Some(tokio::spawn(async move {
                axum::serve(wb_listener, service)
                    .with_graceful_shutdown(stop.cancelled_owned())
                    .await
            }));
            workbench_state_for_shutdown = Some(wb_state);
            workbench_guard = Some(guard);
        }
        #[cfg(not(feature = "edition-personal"))]
        let personal_http_task: Option<tokio::task::JoinHandle<std::io::Result<()>>> = {
            if config.mobile_http.is_some() {
                anyhow::bail!(
                    "personal mobile_http requires the `edition-personal` feature; use zen-personal"
                );
            }
            None
        };
        personal_http_task
    };
    let mut http_tasks: Vec<tokio::task::JoinHandle<std::io::Result<()>>> =
        http_task.into_iter().collect();
    composition.ready();
    let grpc_stopping = stopping.clone();

    let mut server = Box::pin(
        Server::builder()
            .layer(crate::team_auth::TeamGrpcLayer(grpc.team_ingress.clone()))
            .add_service(
                zen_agent_proto::control::team_auth_control_server::TeamAuthControlServer::new(
                    grpc.team_ingress.clone(),
                ),
            )
            .add_service(HealthControlServer::new(grpc.clone()))
            .add_service(RuntimeControlServer::new(grpc.clone()))
            .add_service(ExtensionControlServer::new(grpc.clone()))
            .add_service(
                zen_agent_proto::control::skill_control_server::SkillControlServer::new(
                    grpc.clone(),
                ),
            )
            .add_service(ChannelControlServer::new(grpc.clone()))
            .add_service(CompatibilityControlServer::new(grpc.clone()))
            .add_service(StewardshipControlServer::new(grpc.clone()))
            .add_service(AutonomyControlServer::new(grpc.clone()))
            .add_service(ProviderControlServer::new(grpc.clone()))
            .add_service(ApprovalControlServer::new(grpc.clone()))
            .add_service(ProfileControlServer::new(grpc.clone()))
            .add_service(LearningIntentControlServer::new(grpc.clone()))
            .add_service(MemoryEvidenceControlServer::new(grpc.clone()))
            .add_service(KnowledgeControlServer::new(grpc.clone()))
            .add_service(TaskControlServer::new(grpc.clone()))
            .add_service(DiagnosticsControlServer::new(grpc.clone()))
            .add_service(SchedulerControlServer::new(grpc.clone()))
            .add_service(SessionControlServer::new(grpc))
            .serve_with_incoming_shutdown(
                TcpListenerStream::new(listener),
                grpc_stopping.cancelled_owned(),
            ),
    );
    tokio::pin!(shutdown);
    let http_grace = if is_team_mode {
        StdDuration::from_secs(TEAM_HTTP_SHUTDOWN_GRACE_SECS)
    } else {
        StdDuration::from_secs(5)
    };
    let drain_http = |mut tasks: Vec<tokio::task::JoinHandle<std::io::Result<()>>>,
                      deadline: tokio::time::Instant| async move {
        for mut handle in tasks.drain(..) {
            if tokio::time::timeout_at(deadline, &mut handle)
                .await
                .is_err()
            {
                tracing::warn!(
                    grace_secs = http_grace.as_secs(),
                    "HTTP server did not drain within shutdown grace window; aborting"
                );
                handle.abort();
                let _ = handle.await;
            }
        }
    };
    let cancel_active_team_turns = |ingress: &crate::team_auth::TeamIngress, app: &ZenAgentApp| {
        let active_tasks = ingress.active_prompt_tasks.clone();
        let app = app.clone();
        async move {
            let active_sessions: Vec<uuid::Uuid> =
                active_tasks.lock().await.keys().copied().collect();
            for session_id in active_sessions {
                let _ = app
                    .session()
                    .cancel_active_session_turn(
                        session_id.to_string(),
                        "service shutting down".to_owned(),
                        format!("shutdown-cancel-{session_id}"),
                    )
                    .await;
            }
        }
    };
    let (server_result, drain_result) = tokio::select! {
        result=&mut server => {
            if let Some(semantic)=&semantic_for_shutdown {semantic.stop();}
            if let Some(history)=&history_for_shutdown {history.stop();}
            if let Some(feedback)=&feedback_for_shutdown {feedback.stop();}
            team_ingress_for_shutdown.set_data_ready(false);
            composition.stop_ingress(); stopping.cancel();
            #[cfg(feature = "edition-personal")]
            if let Some(state) = workbench_state_for_shutdown.take() {
                let wb_deadline = tokio::time::Instant::now() + http_grace;
                let wb_tasks: Vec<_> = workbench_http_task.take().into_iter().collect();
                tokio::join!(state.shutdown_and_drain(), drain_http(wb_tasks, wb_deadline));
                if let Some(guard) = workbench_guard.take() {
                    guard.cleanup();
                }
            }
            cancel_active_team_turns(&team_ingress_for_shutdown, &app_for_shutdown_release).await;
            let http_deadline = tokio::time::Instant::now() + http_grace;
            let (drain, _) = tokio::join!(
                composition.drain_mobile(),
                drain_http(std::mem::take(&mut http_tasks), http_deadline),
            );
            (result, drain)
        }
        _=&mut shutdown => {
            if let Some(semantic)=&semantic_for_shutdown {semantic.stop();}
            if let Some(history)=&history_for_shutdown {history.stop();}
            if let Some(feedback)=&feedback_for_shutdown {feedback.stop();}
            team_ingress_for_shutdown.set_data_ready(false);
            composition.stop_ingress(); stopping.cancel();
            #[cfg(feature = "edition-personal")]
            if let Some(state) = workbench_state_for_shutdown.take() {
                let wb_deadline = tokio::time::Instant::now() + http_grace;
                let wb_tasks: Vec<_> = workbench_http_task.take().into_iter().collect();
                tokio::join!(state.shutdown_and_drain(), drain_http(wb_tasks, wb_deadline));
                if let Some(guard) = workbench_guard.take() {
                    guard.cleanup();
                }
            }
            cancel_active_team_turns(&team_ingress_for_shutdown, &app_for_shutdown_release).await;
            let deadline = if is_team_mode {
                tokio::time::Instant::now() + http_grace
            } else {
                composition.shutdown_deadline()
            };
            let (drain, result, _) = tokio::join!(
                composition.drain_mobile(),
                tokio::time::timeout_at(deadline, &mut server),
                drain_http(std::mem::take(&mut http_tasks), deadline),
            );
            (match result {Ok(r)=>r,Err(_)=>Ok(())},drain)
        }
    };
    #[cfg(feature = "edition-personal")]
    if let Some(guard) = workbench_guard.take() {
        guard.cleanup();
    }
    if let Err(error) = app_for_shutdown_release.shutdown_shell_async_runs().await {
        tracing::warn!(
            reason_code = "shell.async_shutdown_unterminated",
            error = %error,
            "failed to drain background shell handles during service shutdown"
        );
    }
    scheduler_stop_for_shutdown.stop();
    if let Some(feedback) = &feedback_for_shutdown {
        if feedback.shutdown().await.is_err() {
            tracing::warn!(reason_code = "knowledge.feedback_shutdown_unterminated");
        }
    }
    if let Some(history) = &history_for_shutdown {
        if history.shutdown().await.is_err() {
            tracing::warn!(reason_code = "history.shutdown_unterminated");
        }
    }
    if let Some(semantic) = &semantic_for_shutdown {
        if semantic.shutdown().await.is_err() {
            tracing::warn!(reason_code = "semantic.shutdown_unterminated");
        }
    }
    let _ = approval_expiry_stop_for_shutdown.send(true);
    let _ = delivery_stop_for_shutdown.send(true);
    let _ = session_skill_cleanup_stop_for_shutdown.send(true);

    let _ = delivery_stop_tx.send(true);
    let _ = session_skill_cleanup_stop_tx.send(true);
    // Workers receive stop together. Mobile deployments reserve at most five seconds
    // per phase after the remote drain, leaving room below Compose's 60-second limit.
    let join_worker = |task: Option<tokio::task::JoinHandle<()>>| async move {
        if let Some(mut task) = task {
            if tokio::time::timeout(StdDuration::from_secs(5), &mut task)
                .await
                .is_err()
            {
                task.abort();
                let _ = task.await;
                return false;
            }
        }
        true
    };
    let cleanup_worker = async {
        if let Some(mut task) = session_skill_cleanup_task {
            match tokio::time::timeout(StdDuration::from_secs(5), &mut task).await {
                Ok(result) => {
                    result??;
                }
                Err(_) => {
                    task.abort();
                    let _ = task.await;
                }
            }
        }
        Ok::<_, anyhow::Error>(())
    };
    let (scheduler_result, _, delivery_drained, cleanup_result, _) = tokio::join!(
        scheduler.shutdown(),
        approval_expiry.shutdown(),
        join_worker(delivery_ticker_task),
        cleanup_worker,
        join_worker(delegated_subtask_task),
    );
    cleanup_result?;
    if config.channel_delivery_worker_lease_enabled && delivery_drained {
        let _ = app_for_shutdown_release
            .channel()
            .release_channel_delivery_worker_lease(config.channel_delivery_worker_holder_id.clone())
            .await;
    }
    composition.finish().await?;
    drain_result?;
    if let Err(error) = server_result {
        return Err(error.into());
    }
    match scheduler_result? {
        SchedulerShutdownOutcome::Drained => {}
        SchedulerShutdownOutcome::TimedOutWithLeasesPreserved => {
            tracing::warn!(reason_code = "scheduler.shutdown.grace_timeout");
        }
    }

    Ok(())
}

async fn run_channel_delivery_tick_once(
    app: ZenAgentApp,
    adapter_ids: Vec<String>,
    batch_limit: usize,
    lease_enabled: bool,
    lease_ttl_ms: u64,
    holder_id: String,
) {
    if lease_enabled {
        if let Err(error) = app
            .channel()
            .tick_channel_delivery_under_worker_lease(
                holder_id,
                time::Duration::milliseconds(lease_ttl_ms as i64),
                batch_limit,
                adapter_ids,
            )
            .await
        {
            tracing::warn!(%error, "leased channel delivery tick failed");
        }
        return;
    }

    if let Err(error) = app.channel().tick_channel_delivery(batch_limit).await {
        tracing::warn!(%error, "channel delivery generic tick failed");
    }
    for adapter_id in adapter_ids {
        if adapter_id == "feishu.default" || adapter_id.starts_with("feishu.") {
            if let Err(error) = app
                .channel()
                .tick_feishu_delivery(&adapter_id, batch_limit)
                .await
            {
                tracing::warn!(%error, %adapter_id, "feishu delivery tick failed");
            }
        }
    }
}

#[cfg(test)]
#[path = "web_credential_tests.rs"]
mod v0221_web_credentials;

#[cfg(test)]
#[path = "zenkb_credential_tests.rs"]
mod m4_zenkb_credentials;

#[cfg(test)]
#[path = "provider_check_dispatch_tests.rs"]
mod provider_check_dispatch_tests;
