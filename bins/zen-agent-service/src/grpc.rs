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
use zen_agent_app::{
    AutonomyDecisionRequest as AppAutonomyDecisionRequest, ChannelBindingReviewRequest,
    ChannelIngressRequest, ChannelPairingAction, CompatibilityAppService,
    ConstrainedProcessDescriptorRegistrationForTest, McpOperatorConfigCatalogInput,
    McpOperatorConfigErrorInput, McpOperatorConfigInput, McpOperatorOAuthRegistrationSummary,
    ProviderCheckRequest as AppProviderCheckRequest, ProviderCheckRunInput, ProviderCheckRunOutput,
    ProviderCheckRunner, ProviderCheckSnapshot as AppProviderCheckSnapshot, RuntimeBuilder,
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
    skill_candidate_control_server::{SkillCandidateControl, SkillCandidateControlServer},
    skill_lifecycle_control_server::{SkillLifecycleControl, SkillLifecycleControlServer},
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

pub(crate) fn sqlite_database_path(database_url: &str) -> Result<PathBuf> {
    let path = database_url
        .strip_prefix("sqlite://")
        .ok_or_else(|| anyhow::anyhow!("M5 sandbox bootstrap requires a sqlite:// database URL"))?;
    if path.is_empty() || path.contains(['?', '#']) {
        anyhow::bail!("M5 sandbox bootstrap requires a plain SQLite filesystem path");
    }
    Ok(PathBuf::from(path))
}

#[derive(Debug, Clone)]
pub enum ConfiguredChatModel {
    Stub(StubChatModel),
    OpenAiCompatible(OpenAiCompatibleChatModel),
    AnthropicCompatible(AnthropicCompatibleChatModel),
    Taiyi(TaiyiChatModel),
}

#[derive(Debug, Clone)]
pub struct SwitchableChatModel {
    inner: Arc<RwLock<ConfiguredChatModel>>,
    status: Arc<RwLock<ResolvedProviderStatus>>,
    reliability: ResolvedModelReliabilityConfig,
}

impl SwitchableChatModel {
    pub fn new(
        inner: ConfiguredChatModel,
        status: ResolvedProviderStatus,
        reliability: ResolvedModelReliabilityConfig,
    ) -> Self {
        Self {
            inner: Arc::new(RwLock::new(inner)),
            status: Arc::new(RwLock::new(status)),
            reliability,
        }
    }

    fn model_for_attempt(&self, attempt: &ModelAttemptContext) -> Result<ConfiguredChatModel> {
        if let Some(index) = attempt.fallback_route_index {
            let status = self
                .reliability
                .fallback_routes
                .get(index)
                .ok_or_else(|| anyhow::anyhow!("unknown fallback route index {index}"))?;
            return build_chat_model_from_provider_status(status);
        }
        if attempt.provider_generation > 0 {
            let status = self
                .status
                .read()
                .map_err(|_| anyhow::anyhow!("switchable chat model status lock poisoned"))?
                .clone();
            return build_chat_model_from_provider_status(&status);
        }
        self.inner
            .read()
            .map_err(|_| anyhow::anyhow!("switchable chat model lock poisoned"))
            .map(|model| model.clone())
    }
}

#[tonic::async_trait]
impl ChatModelPort for ConfiguredChatModel {
    fn supports_bounded_attempts(&self) -> bool {
        match self {
            Self::Stub(m) => m.supports_bounded_attempts(),
            Self::OpenAiCompatible(m) => m.supports_bounded_attempts(),
            Self::AnthropicCompatible(m) => m.supports_bounded_attempts(),
            Self::Taiyi(m) => m.supports_bounded_attempts(),
        }
    }
    async fn complete_bounded_attempt(&self, request: ChatCompletionRequest, attempt: &ModelAttemptContext, cap: u32) -> Result<ChatCompletionWithUsage> {
        match self {
            Self::Stub(m) => m.complete_bounded_attempt(request, attempt, cap).await,
            Self::OpenAiCompatible(m) => m.complete_bounded_attempt(request, attempt, cap).await,
            Self::AnthropicCompatible(m) => m.complete_bounded_attempt(request, attempt, cap).await,
            Self::Taiyi(m) => m.complete_bounded_attempt(request, attempt, cap).await,
        }
    }
    async fn stream_bounded_attempt(&self, request: ChatCompletionRequest, attempt: &ModelAttemptContext, cap: u32) -> Result<ChatModelStream> {
        match self {
            Self::Stub(m) => m.stream_bounded_attempt(request, attempt, cap).await,
            Self::OpenAiCompatible(m) => m.stream_bounded_attempt(request, attempt, cap).await,
            Self::AnthropicCompatible(m) => m.stream_bounded_attempt(request, attempt, cap).await,
            Self::Taiyi(m) => m.stream_bounded_attempt(request, attempt, cap).await,
        }
    }

    async fn complete(
        &self,
        request: zen_agent_domain::ChatCompletionRequest,
    ) -> anyhow::Result<zen_agent_domain::ChatCompletionResult> {
        match self {
            Self::Stub(model) => model.complete(request).await,
            Self::OpenAiCompatible(model) => model.complete(request).await,
            Self::AnthropicCompatible(model) => model.complete(request).await,
            Self::Taiyi(model) => model.complete(request).await,
        }
    }

    async fn complete_attempt_with_usage(
        &self,
        request: zen_agent_domain::ChatCompletionRequest,
        attempt: &ModelAttemptContext,
    ) -> anyhow::Result<ChatCompletionWithUsage> {
        match self {
            Self::Stub(model) => model.complete_attempt_with_usage(request, attempt).await,
            Self::OpenAiCompatible(model) => {
                model.complete_attempt_with_usage(request, attempt).await
            }
            Self::AnthropicCompatible(model) => {
                model.complete_attempt_with_usage(request, attempt).await
            }
            Self::Taiyi(model) => model.complete_attempt_with_usage(request, attempt).await,
        }
    }

    async fn stream(
        &self,
        request: zen_agent_domain::ChatCompletionRequest,
    ) -> anyhow::Result<ChatModelStream> {
        match self {
            Self::Stub(model) => model.stream(request).await,
            Self::OpenAiCompatible(model) => model.stream(request).await,
            Self::AnthropicCompatible(model) => model.stream(request).await,
            Self::Taiyi(model) => model.stream(request).await,
        }
    }
}

impl ConfiguredChatModel {
    pub fn implementation_label(&self) -> &'static str {
        match self {
            Self::Stub(_) => "stub",
            Self::OpenAiCompatible(_) => "openai_compatible",
            Self::AnthropicCompatible(_) => "anthropic_compatible",
            Self::Taiyi(_) => "taiyi",
        }
    }
}

#[tonic::async_trait]
impl ChatModelPort for SwitchableChatModel {
    fn supports_bounded_attempts(&self) -> bool { true }
    async fn complete_bounded_attempt(&self, request: ChatCompletionRequest, attempt: &ModelAttemptContext, cap: u32) -> Result<ChatCompletionWithUsage> {
        let model = self.model_for_attempt(attempt)?;
        tokio::time::timeout(attempt.request_timeout, model.complete_bounded_attempt(request, attempt, cap)).await
            .map_err(|_| NormalizedProviderError::timeout("bounded model request timeout"))?
    }
    async fn stream_bounded_attempt(&self, request: ChatCompletionRequest, attempt: &ModelAttemptContext, cap: u32) -> Result<ChatModelStream> {
        let model = self.model_for_attempt(attempt)?;
        tokio::time::timeout(attempt.request_timeout, model.stream_bounded_attempt(request, attempt, cap)).await
            .map_err(|_| NormalizedProviderError::timeout("bounded model stream timeout"))?
    }

    async fn complete(
        &self,
        request: zen_agent_domain::ChatCompletionRequest,
    ) -> anyhow::Result<zen_agent_domain::ChatCompletionResult> {
        let model = self
            .inner
            .read()
            .map_err(|_| anyhow::anyhow!("switchable chat model lock poisoned"))?
            .clone();
        model.complete(request).await
    }

    async fn complete_attempt(
        &self,
        request: zen_agent_domain::ChatCompletionRequest,
        attempt: &ModelAttemptContext,
    ) -> anyhow::Result<zen_agent_domain::ChatCompletionResult> {
        let model = self.model_for_attempt(attempt)?;
        tokio::time::timeout(attempt.request_timeout, model.complete(request))
            .await
            .map_err(|_| {
                NormalizedProviderError::timeout(format!(
                    "model request exceeded {} ms",
                    attempt.request_timeout.as_millis()
                ))
            })?
    }

    async fn complete_attempt_with_usage(
        &self,
        request: zen_agent_domain::ChatCompletionRequest,
        attempt: &ModelAttemptContext,
    ) -> anyhow::Result<ChatCompletionWithUsage> {
        let model = self.model_for_attempt(attempt)?;
        tokio::time::timeout(
            attempt.request_timeout,
            model.complete_attempt_with_usage(request, attempt),
        )
        .await
        .map_err(|_| {
            NormalizedProviderError::timeout(format!(
                "model request exceeded {} ms",
                attempt.request_timeout.as_millis()
            ))
        })?
    }

    async fn stream_attempt(
        &self,
        request: zen_agent_domain::ChatCompletionRequest,
        attempt: &ModelAttemptContext,
    ) -> anyhow::Result<ChatModelStream> {
        let model = self.model_for_attempt(attempt)?;
        tokio::time::timeout(attempt.request_timeout, model.stream(request))
            .await
            .map_err(|_| {
                NormalizedProviderError::timeout(format!(
                    "model stream establishment exceeded {} ms",
                    attempt.request_timeout.as_millis()
                ))
            })?
    }

    fn reliability_policy(&self) -> zen_agent_domain::ModelReliabilityPolicy {
        self.reliability.policy.clone()
    }

    fn primary_route(&self) -> ModelRouteDescriptor {
        let status = self
            .status
            .read()
            .map(|status| status.clone())
            .unwrap_or_else(|_| ResolvedProviderStatus {
                provider: "configured".to_owned(),
                api_format: "stub".to_owned(),
                configured_tool_name_policy: ToolNamePolicy::Auto,
                effective_tool_name_policy: EffectiveToolNamePolicy::Passthrough,
                provider_family: None,
                api_version: None,
                active_model: "configured".to_owned(),
                base_url: None,
                api_key_env: None,
                timeout_secs: self.reliability.request_timeout_secs,
                stream_idle_timeout_secs: self.reliability.stream_idle_timeout_secs,
                streaming: false,
                tool_calls: true,
                streaming_state: "unsupported".to_owned(),
                streaming_unsupported_reason: None,
                tool_calls_state: "supported".to_owned(),
                tool_calls_unsupported_reason: None,
                max_context_units: None,
                unsupported_feature_reason: None,
                models: Vec::new(),
            });
        ModelRouteDescriptor::from_provider_status(
            "primary",
            status.provider,
            status.active_model,
            status.tool_calls,
            status.streaming,
            status.max_context_units,
            // Reliability config (service.json chat_model.timeout_secs) is SSOT for long-request budgets.
            StdDuration::from_secs(self.reliability.request_timeout_secs),
            StdDuration::from_secs(self.reliability.stream_idle_timeout_secs),
        )
    }

    fn fallback_routes(&self) -> Vec<ModelRouteDescriptor> {
        self.reliability
            .fallback_routes
            .iter()
            .enumerate()
            .map(|(index, status)| provider_status_route(format!("fallback-{index}"), status))
            .collect()
    }

    fn tool_name_policy(&self) -> EffectiveToolNamePolicy {
        self.status
            .read()
            .map(|status| status.effective_tool_name_policy)
            .unwrap_or(EffectiveToolNamePolicy::Passthrough)
    }

    fn provider_label(&self) -> String {
        self.status
            .read()
            .map(|status| status.provider.clone())
            .unwrap_or_else(|_| "configured".to_owned())
    }

    fn model_label(&self) -> String {
        self.status
            .read()
            .map(|status| status.active_model.clone())
            .unwrap_or_else(|_| "configured".to_owned())
    }

    fn supports_tools(&self) -> bool {
        self.status
            .read()
            .map(|status| status.tool_calls)
            .unwrap_or(true)
    }

    fn supports_streaming(&self) -> bool {
        self.status
            .read()
            .map(|status| status.streaming)
            .unwrap_or(false)
    }

    fn max_context_units(&self) -> Option<u32> {
        self.status
            .read()
            .ok()
            .and_then(|status| status.max_context_units)
    }

    fn capability_metadata(&self) -> ChatModelCapabilityMetadata {
        match self.status.read() {
            Ok(status) => ChatModelCapabilityMetadata {
                provider: status.provider.clone(),
                model: status.active_model.clone(),
                streaming_state: status.streaming_state.clone(),
                streaming_unsupported_reason: status.streaming_unsupported_reason.clone(),
                tool_calls_state: status.tool_calls_state.clone(),
                tool_calls_unsupported_reason: status.tool_calls_unsupported_reason.clone(),
                max_context_units: status.max_context_units,
            },
            Err(_) => ChatModelCapabilityMetadata {
                provider: "configured".to_owned(),
                model: "configured".to_owned(),
                streaming_state: "unknown".to_owned(),
                streaming_unsupported_reason: None,
                tool_calls_state: "supported".to_owned(),
                tool_calls_unsupported_reason: None,
                max_context_units: None,
            },
        }
    }
}

#[derive(Clone)]
pub struct ControlPlaneGrpc {
    pub(crate) team_ingress: crate::team_auth::TeamIngress,
    semantic_memory: Option<Arc<crate::memory_retrieval::SemanticMemorySupervisor>>,
    history_evidence: Option<Arc<crate::history_evidence::HistoryEvidenceSupervisor>>,
    pub(crate) mobile_setup: Option<Arc<crate::mobile::PreparedMobile>>,
    knowledge_feedback: Option<Arc<crate::knowledge_feedback::KnowledgeFeedbackSupervisor>>,
    channel_bridge_secret_ref: Option<String>,
    control_plane_listener: std::net::SocketAddr,
    shell: ServiceShellAppService,
    app: ZenAgentApp,
    compatibility: CompatibilityAppService<StaticCompatibilityCatalog>,
    provider_state: SwitchableChatModel,
    provider_profiles: SqliteRuntimeStateStore,
    zenkb_authorizations: zen_agent_adapters::ZenKbProfileAuthorizations,
    channel_delivery_ticker_enabled: bool,
    channel_delivery_worker_holder_id: String,
    latest_runtime_bootstrap: Arc<RwLock<BTreeMap<String, RuntimeBootstrapEvidence>>>,
    workspace_root: PathBuf,
    dependency_preparation_proposals: Arc<RwLock<BTreeMap<String, DependencyPreparationProposal>>>,
    scheduler_operations: Option<SchedulerOperationsService>,
}

#[derive(Clone)]
struct RetrievalFixtureChatModel(Arc<dyn ChatModelPort>);
#[tonic::async_trait]
impl ChatModelPort for RetrievalFixtureChatModel {
    fn supports_bounded_attempts(&self) -> bool { self.0.supports_bounded_attempts() }
    async fn complete_bounded_attempt(&self, request: ChatCompletionRequest, attempt: &ModelAttemptContext, cap: u32) -> Result<ChatCompletionWithUsage> {
        self.0.complete_bounded_attempt(request, attempt, cap).await
    }
    async fn stream_bounded_attempt(&self, request: ChatCompletionRequest, attempt: &ModelAttemptContext, cap: u32) -> Result<ChatModelStream> {
        self.0.stream_bounded_attempt(request, attempt, cap).await
    }

    async fn complete(
        &self,
        request: ChatCompletionRequest,
    ) -> Result<zen_agent_domain::ChatCompletionResult> {
        self.0.complete(request).await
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

#[derive(Debug, Clone)]
struct AnthropicProviderCheckRunner;

#[tonic::async_trait]
impl ProviderCheckRunner for AnthropicProviderCheckRunner {
    async fn check(&self, input: ProviderCheckRunInput) -> Result<ProviderCheckRunOutput> {
        if input.api_format != "anthropic_compatible" {
            return Ok(ProviderCheckRunOutput {
                status: "failed".to_owned(),
                reason_code: "provider.anthropic.check.failed".to_owned(),
                message: format!("unsupported provider api_format {}", input.api_format),
            });
        }
        let credential_ref = input
            .credential_ref
            .as_deref()
            .ok_or_else(|| anyhow::anyhow!("provider check requires credential_ref"))?;
        let api_key = std::env::var(credential_ref).unwrap_or_default();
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
            Err(error) => return Ok(provider_check_output_from_error(error)),
        };

        match model
            .complete(ChatCompletionRequest {
                messages: vec![ModelMessage::user("provider check")],
                tools: vec![],
            })
            .await
        {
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
                    reason_code: "provider.anthropic.check.ready".to_owned(),
                    message: message.to_owned(),
                })
            }
            Err(error) => Ok(provider_check_output_from_error(error)),
        }
    }
}

impl ControlPlaneGrpc {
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

    pub fn shared_app(&self) -> ZenAgentApp {
        self.app.clone()
    }
    #[doc(hidden)]
    pub fn retrieval_app_for_test(&self) -> ZenAgentApp {
        self.app.clone()
    }

    pub async fn new(config: &ResolvedServiceConfig) -> Result<Self> {
        Self::new_with_test_overrides(config, None, None, None).await
    }

    #[doc(hidden)]
    pub async fn new_with_retrieval_for_test(
        config: &ResolvedServiceConfig,
        web: Option<zen_agent_app::RuntimeWebRetrievalDeps>,
        model: Arc<dyn ChatModelPort>,
    ) -> Result<Self> {
        Self::new_with_test_overrides(config, None, None, Some((web, model))).await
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
        constrained_descriptor: Option<ConstrainedProcessDescriptorRegistrationForTest>,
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
        let mobile_setup = crate::mobile::PreparedMobile::load(config)?.map(Arc::new);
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
        let provider_state = SwitchableChatModel::new(
            build_chat_model(&config.chat_model)?,
            initial_status,
            config.chat_model.reliability().clone(),
        );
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
                    startup_policy: mcp.startup_policy.clone(),
                    allowed_tool_name_prefixes: mcp.allowed_tool_name_prefixes.clone(),
                    allowed_tool_names: mcp.allowed_tool_names.clone(),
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
        let mcp_oauth_token_store = Arc::new(McpOAuthProtectedTokenStore::production());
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
        let http_client = Arc::new(McpHttpClient::new(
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
                    max_response_bytes: mcp.max_response_bytes,
                })
                .collect(),
            credential_pool.clone(),
        )?);
        let sse_client = Arc::new(McpSseClient::new_with_credentials(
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
            .with_team_enforced(team_ingress.team_enforced())
            .with_team_model_max_output_tokens(crate::config::single_request_output_tokens()?.unwrap_or(zen_agent_app::team_tokens::DEFAULT_TEAM_MAX_OUTPUT_TOKENS))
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
        if let Some(deps) = web_retrieval {
            app_builder = app_builder.with_web_retrieval_deps(deps);
        }
        if let Some((Some(deps), _)) = &retrieval_fixture {
            app_builder = app_builder.with_web_retrieval_deps(deps.clone());
        }
        if let Some(registration) = constrained_descriptor {
            app_builder = app_builder.with_constrained_process_descriptor_for_test(registration);
        }
        if let Some(policy) = config.calibration_rollout_policy.clone() {
            app_builder = app_builder.with_calibration_rollout_policy(policy);
        }
        if let Some(max_tool_units) = config.session_tool_budget {
            app_builder = app_builder.with_session_tool_budget(max_tool_units);
        }
        if let Some(feishu) = &config.feishu {
            app_builder = app_builder.with_team_feishu(feishu.clone());
        }
        if let Some(transport) = feishu_transport_override {
            let registry = zen_agent_channel_composition::ChannelTransportRegistry::default()
                .with_feishu_outbound_for_test(transport);
            app_builder = app_builder.with_channel_transport_registry(Arc::new(registry));
        }
        let catalog = FilesystemSkillCatalog::new(
            config.profile_dir.join("skills"),
            config.workspace_root.join("skills"),
        );
        let app = match retrieval_fixture {
            Some((_, model)) => {
                app_builder
                    .build_with_chat_model_and_extension_catalog(
                        RetrievalFixtureChatModel(model),
                        catalog,
                    )
                    .await?
            }
            None => {
                app_builder
                    .build_with_chat_model_and_extension_catalog(provider_state.clone(), catalog)
                    .await?
            }
        };

        let team_ingress = team_ingress.with_governance_app(app.clone());
        Ok(Self {
            team_ingress,
            semantic_memory: semantic_memory.start(),
            history_evidence: history_evidence.start(),
            knowledge_feedback: knowledge_feedback.start(),
            mobile_setup,
            shell: ServiceShellAppService::for_phase4_ready(),
            channel_bridge_secret_ref: config
                .auth
                .as_ref()
                .map(|auth| auth.channel_bridge_secret_ref.clone()),
            control_plane_listener: config.bind_address,
            app,
            compatibility: CompatibilityAppService::new(StaticCompatibilityCatalog::for_p5_m4()),
            provider_state,
            provider_profiles,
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
            "http" if !request.allow_network_egress => {
                return Err(mcp_trust_invalid("mcp.trust.network_egress_denied"));
            }
            "stdio" if !request.allow_local_process => {
                return Err(mcp_trust_invalid("mcp.trust.local_process_denied"));
            }
            "http" | "stdio" => {}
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

    fn provider_status(&self) -> Result<ResolvedProviderStatus, tonic::Status> {
        self.provider_state
            .status
            .read()
            .map(|status| status.clone())
            .map_err(|_| tonic::Status::internal("provider status lock poisoned"))
    }

    fn active_runtime_implementation(&self) -> Result<String, tonic::Status> {
        self.provider_state
            .inner
            .read()
            .map(|model| model.implementation_label().to_owned())
            .map_err(|_| tonic::Status::internal("provider implementation lock poisoned"))
    }

    async fn active_provider_status(&self) -> Result<ResolvedProviderStatus, tonic::Status> {
        if let Some(profile) = self
            .provider_profiles
            .get_active_provider_profile()
            .await
            .map_err(internal_error)?
        {
            return Ok(resolved_status_from_provider_profile(&profile));
        }
        self.provider_status()
    }

    async fn provider_status_snapshot(&self) -> Result<ProviderStatusSnapshot, tonic::Status> {
        let mut status = self.active_provider_status().await?;
        apply_service_reliability_timeouts(&mut status, &self.provider_state.reliability);
        let runtime_implementation = self.active_runtime_implementation()?;
        let latest_check = self
            .provider_profiles
            .latest_provider_check_evidence(status.provider.as_str())
            .await
            .map_err(internal_error)?;
        Ok(map_provider_status_snapshot(
            status,
            runtime_implementation,
            latest_check.as_ref(),
        ))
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

#[tonic::async_trait]
impl HealthControl for ControlPlaneGrpc {
    async fn check(
        &self,
        _request: tonic::Request<HealthCheckRequest>,
    ) -> Result<tonic::Response<HealthCheckReply>, tonic::Status> {
        let health = self.shell.health();
        Ok(tonic::Response::new(HealthCheckReply {
            service_name: health.service_name,
            status: health.status,
        }))
    }
}

#[tonic::async_trait]
impl RuntimeControl for ControlPlaneGrpc {
    async fn get_version(
        &self,
        _request: tonic::Request<GetVersionRequest>,
    ) -> Result<tonic::Response<GetVersionReply>, tonic::Status> {
        let version = self.shell.version();
        Ok(tonic::Response::new(GetVersionReply {
            service_name: version.service_name,
            crate_version: version.crate_version,
            protocol_version: version.protocol_version,
            phase: version.phase,
        }))
    }

    async fn list_managed_runtimes(
        &self,
        request: tonic::Request<ListManagedRuntimesRequest>,
    ) -> Result<tonic::Response<ListManagedRuntimesReply>, tonic::Status> {
        Ok(tonic::Response::new(
            self.list_managed_runtime_statuses_reply(request.into_inner())
                .await?,
        ))
    }

    async fn bootstrap_managed_runtime(
        &self,
        request: tonic::Request<BootstrapManagedRuntimeRequest>,
    ) -> Result<tonic::Response<BootstrapManagedRuntimeReply>, tonic::Status> {
        Ok(tonic::Response::new(
            self.bootstrap_managed_runtime_reply(request.into_inner())
                .await?,
        ))
    }

    async fn list_runtime_source_policies(
        &self,
        _request: tonic::Request<ListRuntimeSourcePoliciesRequest>,
    ) -> Result<tonic::Response<ListRuntimeSourcePoliciesReply>, tonic::Status> {
        Ok(tonic::Response::new(ListRuntimeSourcePoliciesReply {
            policies: vec![map_runtime_source_policy_snapshot(
                "runtime-source-default",
                RuntimeSourcePolicy::default(),
            )],
        }))
    }

    async fn inspect_dependency_preparation(
        &self,
        request: tonic::Request<InspectDependencyPreparationRequest>,
    ) -> Result<tonic::Response<InspectDependencyPreparationReply>, tonic::Status> {
        let declaration = dependency_declaration_from_request(request.into_inner())?;
        let snapshot =
            zen_agent_app::inspect_dependency_preparation(&self.workspace_root, declaration)
                .map_err(internal_error)?;
        Ok(tonic::Response::new(InspectDependencyPreparationReply {
            snapshot: Some(map_dependency_preparation_snapshot(snapshot)),
        }))
    }

    async fn create_dependency_preparation_proposal(
        &self,
        request: tonic::Request<CreateDependencyPreparationProposalRequest>,
    ) -> Result<tonic::Response<CreateDependencyPreparationProposalReply>, tonic::Status> {
        let request = request.into_inner();
        let declaration = dependency_declaration_from_values(
            &request.manager,
            request.manifest_path_label,
            request.lockfile_path_label,
            request.dependency_root_label,
        )?;
        let proposal = zen_agent_app::create_dependency_preparation_proposal(
            &self.workspace_root,
            declaration,
        )
        .map_err(internal_error)?;
        self.dependency_preparation_proposals
            .write()
            .map_err(|_| internal_error(anyhow::anyhow!("dependency proposal lock poisoned")))?
            .insert(proposal.proposal_id.clone(), proposal.clone());
        Ok(tonic::Response::new(
            CreateDependencyPreparationProposalReply {
                proposal: Some(map_dependency_preparation_proposal(proposal)),
            },
        ))
    }

    async fn review_dependency_preparation_proposal(
        &self,
        request: tonic::Request<ReviewDependencyPreparationProposalRequest>,
    ) -> Result<tonic::Response<ReviewDependencyPreparationProposalReply>, tonic::Status> {
        let request = request.into_inner();
        let decision = parse_dependency_review_decision(&request.decision)?;
        let proposal = self
            .dependency_preparation_proposals
            .read()
            .map_err(|_| internal_error(anyhow::anyhow!("dependency proposal lock poisoned")))?
            .get(&request.proposal_id)
            .cloned()
            .ok_or_else(|| tonic::Status::not_found("dependency proposal not found"))?;
        let reviewed = zen_agent_app::review_dependency_preparation_proposal(proposal, decision);
        self.dependency_preparation_proposals
            .write()
            .map_err(|_| internal_error(anyhow::anyhow!("dependency proposal lock poisoned")))?
            .insert(reviewed.proposal_id.clone(), reviewed.clone());
        Ok(tonic::Response::new(
            ReviewDependencyPreparationProposalReply {
                proposal: Some(map_dependency_preparation_proposal(reviewed)),
            },
        ))
    }

    async fn run_dependency_preparation_proposal(
        &self,
        request: tonic::Request<RunDependencyPreparationProposalRequest>,
    ) -> Result<tonic::Response<RunDependencyPreparationProposalReply>, tonic::Status> {
        let proposal = self
            .dependency_preparation_proposals
            .read()
            .map_err(|_| internal_error(anyhow::anyhow!("dependency proposal lock poisoned")))?
            .get(&request.into_inner().proposal_id)
            .cloned()
            .ok_or_else(|| tonic::Status::not_found("dependency proposal not found"))?;
        let evidence = zen_agent_app::run_dependency_preparation_proposal(&proposal);
        Ok(tonic::Response::new(
            RunDependencyPreparationProposalReply {
                proposal_id: evidence.proposal_id,
                state: evidence.state,
                reason_code: evidence.reason_code,
                message: evidence.message,
            },
        ))
    }

    async fn list_runtime_cache_entries(
        &self,
        request: tonic::Request<ListRuntimeCacheEntriesRequest>,
    ) -> Result<tonic::Response<ListRuntimeCacheEntriesReply>, tonic::Status> {
        let config = ManagedRuntimeConfig {
            auto_download_fallback: false,
            cache_dir: optional_non_empty(request.into_inner().cache_dir),
            ..ManagedRuntimeConfig::default()
        };
        let entries = zen_agent_app::list_managed_runtime_cache_entries(
            &LocalRuntimeCacheLifecycle::new(),
            zen_agent_app::ManagedRuntimeCacheLifecycleInput { config },
        )
        .await
        .map_err(internal_error)?;
        Ok(tonic::Response::new(ListRuntimeCacheEntriesReply {
            entries: entries
                .into_iter()
                .map(map_runtime_cache_entry_snapshot)
                .collect(),
        }))
    }

    async fn inspect_runtime_cache_entry(
        &self,
        request: tonic::Request<InspectRuntimeCacheEntryRequest>,
    ) -> Result<tonic::Response<InspectRuntimeCacheEntryReply>, tonic::Status> {
        let request = request.into_inner();
        let config = ManagedRuntimeConfig {
            auto_download_fallback: false,
            cache_dir: optional_non_empty(request.cache_dir),
            ..ManagedRuntimeConfig::default()
        };
        let entry = zen_agent_app::inspect_managed_runtime_cache_entry(
            &LocalRuntimeCacheLifecycle::new(),
            zen_agent_app::ManagedRuntimeCacheEntryInput {
                config,
                cache_key: request.cache_key,
            },
        )
        .await
        .map_err(internal_error)?;
        Ok(tonic::Response::new(InspectRuntimeCacheEntryReply {
            entry: Some(map_runtime_cache_entry_snapshot(entry)),
        }))
    }

    async fn verify_runtime_cache_entry(
        &self,
        request: tonic::Request<VerifyRuntimeCacheEntryRequest>,
    ) -> Result<tonic::Response<VerifyRuntimeCacheEntryReply>, tonic::Status> {
        let request = request.into_inner();
        let config = ManagedRuntimeConfig {
            auto_download_fallback: false,
            cache_dir: optional_non_empty(request.cache_dir),
            ..ManagedRuntimeConfig::default()
        };
        let entry = zen_agent_app::verify_managed_runtime_cache_entry(
            &LocalRuntimeCacheLifecycle::new(),
            zen_agent_app::ManagedRuntimeCacheEntryInput {
                config,
                cache_key: request.cache_key,
            },
        )
        .await
        .map_err(internal_error)?;
        Ok(tonic::Response::new(VerifyRuntimeCacheEntryReply {
            entry: Some(map_runtime_cache_entry_snapshot(entry)),
        }))
    }

    async fn create_runtime_cache_prune_proposal(
        &self,
        request: tonic::Request<CreateRuntimeCachePruneProposalRequest>,
    ) -> Result<tonic::Response<CreateRuntimeCachePruneProposalReply>, tonic::Status> {
        let config = ManagedRuntimeConfig {
            auto_download_fallback: false,
            cache_dir: optional_non_empty(request.into_inner().cache_dir),
            ..ManagedRuntimeConfig::default()
        };
        let proposal = zen_agent_app::create_managed_runtime_cache_prune_proposal(
            &LocalRuntimeCacheLifecycle::new(),
            zen_agent_app::ManagedRuntimeCacheLifecycleInput { config },
        )
        .await
        .map_err(internal_error)?;
        Ok(tonic::Response::new(CreateRuntimeCachePruneProposalReply {
            proposal: Some(map_runtime_cache_prune_proposal(proposal)),
        }))
    }

    async fn apply_runtime_cache_cleanup(
        &self,
        request: tonic::Request<ApplyRuntimeCacheCleanupRequest>,
    ) -> Result<tonic::Response<ApplyRuntimeCacheCleanupReply>, tonic::Status> {
        let request = request.into_inner();
        let config = ManagedRuntimeConfig {
            auto_download_fallback: false,
            cache_dir: optional_non_empty(request.cache_dir),
            ..ManagedRuntimeConfig::default()
        };
        let proposal = request
            .proposal
            .ok_or_else(|| tonic::Status::invalid_argument("runtime cache proposal required"))
            .and_then(runtime_cache_prune_proposal_from_proto)?;
        let evidence = zen_agent_app::apply_managed_runtime_cache_cleanup(
            &LocalRuntimeCacheLifecycle::new(),
            zen_agent_app::ManagedRuntimeCacheCleanupInput {
                config,
                proposal,
                apply: request.apply,
            },
        )
        .await
        .map_err(internal_error)?;
        Ok(tonic::Response::new(ApplyRuntimeCacheCleanupReply {
            evidence: Some(map_runtime_cache_cleanup_evidence(evidence)),
        }))
    }
}

#[tonic::async_trait]
impl ExtensionControl for ControlPlaneGrpc {
    async fn prepare_skill_use(
        &self,
        request: tonic::Request<zen_agent_proto::control::PrepareSkillUseRequest>,
    ) -> Result<tonic::Response<zen_agent_proto::control::PrepareSkillUseReply>, tonic::Status>
    {
        let request = request.into_inner();
        let snapshot = self
            .app
            .extensions()
            .prepare_skill_use(zen_agent_app::PrepareSkillUseRequest {
                session_id: request.session_id,
                skill_name: request.skill_name,
                operator_source: parse_session_skill_operator_source(&request.operator_source)?,
            })
            .await
            .map_err(skill_usage::map_usage_error)?;
        Ok(tonic::Response::new(
            zen_agent_proto::control::PrepareSkillUseReply {
                snapshot: Some(skill_usage::map_skill_use_review_snapshot(&snapshot)),
            },
        ))
    }
    async fn confirm_skill_use(
        &self,
        request: tonic::Request<zen_agent_proto::control::ConfirmSkillUseRequest>,
    ) -> Result<tonic::Response<zen_agent_proto::control::ConfirmSkillUseReply>, tonic::Status>
    {
        let request = request.into_inner();
        let snapshot = self
            .app
            .extensions()
            .confirm_skill_use(zen_agent_app::ConfirmSkillUseRequest {
                session_id: request.session_id,
                skill_name: request.skill_name,
                proposal_id: request.proposal_id,
                expected_revision: request.expected_revision,
                operator_source: parse_session_skill_operator_source(&request.operator_source)?,
            })
            .await
            .map_err(skill_usage::map_usage_error)?;
        Ok(tonic::Response::new(
            zen_agent_proto::control::ConfirmSkillUseReply {
                snapshot: Some(skill_usage::map_skill_use_mutation_snapshot(&snapshot)),
            },
        ))
    }
    async fn get_session_skill_usage(
        &self,
        request: tonic::Request<zen_agent_proto::control::GetSessionSkillUsageRequest>,
    ) -> Result<tonic::Response<zen_agent_proto::control::GetSessionSkillUsageReply>, tonic::Status>
    {
        let request = request.into_inner();
        let snapshot = self
            .app
            .extensions()
            .get_session_skill_usage(zen_agent_app::GetSessionSkillUsageRequest {
                session_id: request.session_id,
                page_size: request.page_size,
                page_token: request.page_token,
                refresh: request.refresh,
            })
            .await
            .map_err(skill_usage::map_usage_error)?;
        Ok(tonic::Response::new(
            zen_agent_proto::control::GetSessionSkillUsageReply {
                snapshot: Some(skill_usage::map_session_skill_usage_snapshot(&snapshot)),
            },
        ))
    }

    async fn list_extensions(
        &self,
        _request: tonic::Request<ListExtensionsRequest>,
    ) -> Result<tonic::Response<ListExtensionsReply>, tonic::Status> {
        let snapshot = self
            .app
            .extensions()
            .list_extensions()
            .await
            .map_err(map_app_service_error)?;

        Ok(tonic::Response::new(ListExtensionsReply {
            gateways: snapshot
                .gateways
                .into_iter()
                .map(|gateway| zen_agent_proto::control::GatewayDescriptor {
                    name: gateway.name,
                    description: gateway.description,
                })
                .collect(),
            plugins: snapshot
                .plugins
                .into_iter()
                .map(|plugin| zen_agent_proto::control::PluginDescriptor {
                    name: plugin.name,
                    description: plugin.description,
                    allowed_rpcs: plugin.allowed_rpcs,
                })
                .collect(),
            skills: snapshot
                .skills
                .into_iter()
                .map(|skill| zen_agent_proto::control::SkillDescriptor {
                    name: skill.name,
                    description: skill.description,
                    context_titles: skill.context_titles,
                    source: skill.source,
                    format: skill.format,
                    scan_verdict: skill.scan_verdict,
                    is_attachable: skill.is_attachable,
                    linked_file_count: skill.linked_file_count,
                    required_environment_variables: skill.required_environment_variables,
                    required_config_keys: skill.required_config_keys,
                })
                .collect(),
        }))
    }

    async fn list_skill_packages(
        &self,
        _request: tonic::Request<ListSkillPackagesRequest>,
    ) -> Result<tonic::Response<ListSkillPackagesReply>, tonic::Status> {
        let packages = self
            .app
            .extensions()
            .list_skill_packages()
            .await
            .map_err(map_skill_package_error)?;
        Ok(tonic::Response::new(ListSkillPackagesReply {
            packages: packages
                .into_iter()
                .map(|package| SkillPackageSummary {
                    name: package.name,
                    description: package.description,
                    version: package.version,
                    category: package.category,
                    tags: package.tags,
                    source: package.source,
                    format: package.format,
                    runtime_state: package.runtime_state,
                    disabled_reason: package.disabled_reason.unwrap_or_default(),
                    scan_verdict: package.scan_verdict,
                    is_attachable: package.is_attachable,
                    readiness_state: package.readiness_state,
                    linked_file_count: package.linked_file_count,
                    latest_evidence_kind: package.latest_evidence_kind.unwrap_or_default(),
                    latest_evidence_reason_code: package
                        .latest_evidence_reason_code
                        .unwrap_or_default(),
                    latest_evidence_reason: package.latest_evidence_reason.unwrap_or_default(),
                    reason_code: package.reason_code,
                    attach_decision: package.attach_decision,
                    script_warning_count: package.script_warning_count,
                    unsafe_linked_file_count: package.unsafe_linked_file_count,
                    oversized_linked_file_count: package.oversized_linked_file_count,
                    redaction_marker: package.redaction_marker,
                    authoring_status: package.authoring_status,
                    authoring_issue_count: package.authoring_issue_count as u32,
                    authoring_error_count: package.authoring_error_count as u32,
                    authoring_warning_count: package.authoring_warning_count as u32,
                })
                .collect(),
        }))
    }

    async fn inspect_skill_package(
        &self,
        request: tonic::Request<InspectSkillPackageRequest>,
    ) -> Result<tonic::Response<InspectSkillPackageReply>, tonic::Status> {
        let package = self
            .app
            .extensions()
            .inspect_skill_package(request.into_inner().skill_name)
            .await
            .map_err(map_skill_package_error)?;
        Ok(tonic::Response::new(InspectSkillPackageReply {
            package: Some(SkillPackageInspectSnapshot {
                name: package.name,
                description: package.description,
                version: package.version,
                category: package.category,
                tags: package.tags,
                source: package.source,
                format: package.format,
                runtime_state: package.runtime_state,
                disabled_reason: package.disabled_reason.unwrap_or_default(),
                platforms: package.platforms,
                requires_toolsets: package.requires_toolsets,
                fallback_for_toolsets: package.fallback_for_toolsets,
                requires_tools: package.requires_tools,
                fallback_for_tools: package.fallback_for_tools,
                required_environment_variables: package.required_environment_variables,
                required_config_keys: package.required_config_keys,
                scan_verdict: package.scan_verdict,
                scan_reasons: package.scan_reasons,
                is_attachable: package.is_attachable,
                linked_files: package
                    .linked_files
                    .into_iter()
                    .map(|file| SkillPackageLinkedFile {
                        relative_path: file.relative_path,
                        kind: file.kind,
                        size_bytes: file.size_bytes,
                        scan_state: file.scan_state,
                        reasons: file.reasons,
                    })
                    .collect(),
                latest_evidence_kind: package.latest_evidence_kind.unwrap_or_default(),
                latest_evidence_reason_code: package
                    .latest_evidence_reason_code
                    .unwrap_or_default(),
                latest_evidence_reason: package.latest_evidence_reason.unwrap_or_default(),
                reason_code: package.reason_code,
                attach_decision: package.attach_decision,
                script_warning_count: package.script_warning_count,
                unsafe_linked_file_count: package.unsafe_linked_file_count,
                oversized_linked_file_count: package.oversized_linked_file_count,
                redaction_marker: package.redaction_marker,
                authoring_diagnostics: package.authoring_diagnostics.map(|diagnostics| {
                    SkillAuthoringDiagnostics {
                        skill_name: diagnostics.skill_name,
                        package_path: diagnostics.package_path,
                        status: diagnostics.status,
                        issue_count: diagnostics.issue_count as u32,
                        issues: diagnostics
                            .issues
                            .into_iter()
                            .map(|issue| SkillAuthoringDiagnosticIssue {
                                severity: issue.severity,
                                reason_code: issue.reason_code,
                                source: issue.source.unwrap_or_default(),
                                message: issue.message,
                                next_action: issue.next_action,
                            })
                            .collect(),
                    }
                }),
            }),
        }))
    }

    async fn view_skill_package_file(
        &self,
        request: tonic::Request<ViewSkillPackageFileRequest>,
    ) -> Result<tonic::Response<ViewSkillPackageFileReply>, tonic::Status> {
        let request = request.into_inner();
        let view = self
            .app
            .extensions()
            .view_skill_package_file(request.skill_name, request.relative_path)
            .await
            .map_err(map_skill_package_error)?;
        Ok(tonic::Response::new(ViewSkillPackageFileReply {
            skill_name: view.skill_name,
            relative_path: view.relative_path,
            content: view.content,
            size_bytes: view.size_bytes,
            truncated: view.truncated,
        }))
    }

    async fn set_skill_package_state(
        &self,
        request: tonic::Request<SetSkillPackageStateRequest>,
    ) -> Result<tonic::Response<SetSkillPackageStateReply>, tonic::Status> {
        let request = request.into_inner();
        let state = match request.runtime_state.as_str() {
            "enabled" | "ENABLED" => {
                self.app
                    .extensions()
                    .enable_skill_package(request.skill_name)
                    .await
            }
            "disabled" | "DISABLED" => {
                self.app
                    .extensions()
                    .disable_skill_package(
                        request.skill_name,
                        (!request.disabled_reason.is_empty()).then_some(request.disabled_reason),
                    )
                    .await
            }
            _ => {
                return Err(tonic::Status::invalid_argument(
                    "unknown skill package state",
                ));
            }
        }
        .map_err(map_skill_package_error)?;

        Ok(tonic::Response::new(SetSkillPackageStateReply {
            skill_name: state.skill_name,
            runtime_state: state.runtime_state,
            disabled_reason: state.disabled_reason.unwrap_or_default(),
            updated_at: state.updated_at.unwrap_or_default(),
        }))
    }

    async fn explain_skill_package(
        &self,
        request: tonic::Request<ExplainSkillPackageRequest>,
    ) -> Result<tonic::Response<ExplainSkillPackageReply>, tonic::Status> {
        let explanation = self
            .app
            .extensions()
            .explain_skill_package(request.into_inner().skill_name)
            .await
            .map_err(map_skill_package_error)?;
        Ok(tonic::Response::new(ExplainSkillPackageReply {
            skill_name: explanation.skill_name,
            runtime_state: explanation.runtime_state,
            attach_decision: explanation.attach_decision,
            reason_code: explanation.reason_code,
            reason: explanation.reason,
            scan_verdict: explanation.scan_verdict,
            disabled_reason: explanation.disabled_reason.unwrap_or_default(),
            latest_evidence_kind: explanation.latest_evidence_kind.unwrap_or_default(),
            latest_evidence_reason_code: explanation
                .latest_evidence_reason_code
                .unwrap_or_default(),
            latest_evidence_reason: explanation.latest_evidence_reason.unwrap_or_default(),
        }))
    }

    async fn list_skill_catalog(
        &self,
        request: tonic::Request<zen_agent_proto::control::ListSkillCatalogRequest>,
    ) -> Result<tonic::Response<zen_agent_proto::control::ListSkillCatalogReply>, tonic::Status>
    {
        let request = request.into_inner();
        let projection = self
            .app
            .extensions()
            .list_skill_catalog(zen_agent_app::ListSkillCatalogRequest {
                refresh: request.refresh,
            })
            .await
            .map_err(map_skill_catalog_error)?;
        Ok(tonic::Response::new(
            zen_agent_proto::control::ListSkillCatalogReply {
                projection: Some(map_skill_catalog_projection(projection)?),
            },
        ))
    }

    async fn explain_skill_catalog(
        &self,
        request: tonic::Request<zen_agent_proto::control::ExplainSkillCatalogRequest>,
    ) -> Result<tonic::Response<zen_agent_proto::control::ExplainSkillCatalogReply>, tonic::Status>
    {
        let request = request.into_inner();
        let explained = self
            .app
            .extensions()
            .explain_skill_catalog(zen_agent_app::ExplainSkillCatalogRequest {
                skill_name: request.skill_name,
                refresh: request.refresh,
            })
            .await
            .map_err(map_skill_catalog_error)?;
        let generated_at = explained
            .generated_at()
            .format(&time::format_description::well_known::Rfc3339)
            .map_err(|error| {
                tonic::Status::internal(format!("skill catalog timestamp format failed: {error}"))
            })?;
        let scope = explained.scope().to_metadata();
        Ok(tonic::Response::new(
            zen_agent_proto::control::ExplainSkillCatalogReply {
                entry: Some(map_skill_catalog_entry(explained.entry())),
                scope: Some(map_skill_catalog_scope_metadata(&scope)),
                generated_at,
            },
        ))
    }

    async fn recommend_skills(
        &self,
        request: tonic::Request<zen_agent_proto::control::RecommendSkillsRequest>,
    ) -> Result<tonic::Response<zen_agent_proto::control::RecommendSkillsReply>, tonic::Status>
    {
        let request = request.into_inner();
        let snapshot = self
            .app
            .extensions()
            .recommend_skills(zen_agent_app::RecommendSkillsRequest {
                prompt_preview: request.prompt_preview,
                session_id: request.session_id,
                active_skill_names: request.active_skill_names,
                limit: request.limit,
            })
            .await
            .map_err(map_skill_recommendation_error)?;
        Ok(tonic::Response::new(
            zen_agent_proto::control::RecommendSkillsReply {
                snapshot: Some(map_skill_recommendation_snapshot(&snapshot)?),
            },
        ))
    }
    async fn preview_skill_for_session(
        &self,
        request: tonic::Request<zen_agent_proto::control::PreviewSkillForSessionRequest>,
    ) -> Result<tonic::Response<zen_agent_proto::control::PreviewSkillForSessionReply>, tonic::Status>
    {
        let request = request.into_inner();
        let snapshot = self
            .app
            .extensions()
            .preview_skill_for_session(zen_agent_app::PreviewSkillForSessionRequest {
                session_id: request.session_id,
                skill_name: request.skill_name,
                intent_summary: request.intent_summary,
            })
            .await
            .map_err(map_skill_preview_error)?;
        Ok(tonic::Response::new(
            zen_agent_proto::control::PreviewSkillForSessionReply {
                snapshot: Some(map_skill_preview_snapshot(&snapshot)?),
            },
        ))
    }
    async fn resolve_skill_attachment_proposal(
        &self,
        request: tonic::Request<zen_agent_proto::control::ResolveSkillAttachmentProposalRequest>,
    ) -> Result<
        tonic::Response<zen_agent_proto::control::ResolveSkillAttachmentProposalReply>,
        tonic::Status,
    > {
        let request = request.into_inner();
        let snapshot = self
            .app
            .extensions()
            .resolve_skill_attachment_proposal(
                zen_agent_app::ResolveSkillAttachmentProposalRequest {
                    session_id: request.session_id,
                    proposal_id: request.proposal_id,
                    decision: parse_session_skill_decision(&request.decision)?,
                    expected_revision: request.expected_revision,
                    operator_source: parse_session_skill_operator_source(&request.operator_source)?,
                },
            )
            .await
            .map_err(map_session_skill_attachment_error)?;
        Ok(tonic::Response::new(
            zen_agent_proto::control::ResolveSkillAttachmentProposalReply {
                snapshot: Some(map_session_skill_mutation_snapshot(&snapshot)),
            },
        ))
    }
    async fn attach_session_skill(
        &self,
        request: tonic::Request<zen_agent_proto::control::AttachSessionSkillRequest>,
    ) -> Result<tonic::Response<zen_agent_proto::control::AttachSessionSkillReply>, tonic::Status>
    {
        let request = request.into_inner();
        let snapshot = self
            .app
            .extensions()
            .attach_session_skill_direct(zen_agent_app::AttachSessionSkillDirectRequest {
                session_id: request.session_id,
                skill_name: request.skill_name,
                expected_revision: request.expected_revision,
                operator_source: parse_session_skill_operator_source(&request.operator_source)?,
            })
            .await
            .map_err(map_session_skill_attachment_error)?;
        Ok(tonic::Response::new(
            zen_agent_proto::control::AttachSessionSkillReply {
                snapshot: Some(map_session_skill_mutation_snapshot(&snapshot)),
            },
        ))
    }
    async fn detach_session_skill(
        &self,
        request: tonic::Request<zen_agent_proto::control::DetachSessionSkillRequest>,
    ) -> Result<tonic::Response<zen_agent_proto::control::DetachSessionSkillReply>, tonic::Status>
    {
        let request = request.into_inner();
        let snapshot = self
            .app
            .extensions()
            .detach_session_skill(zen_agent_app::DetachSessionSkillRequest {
                session_id: request.session_id,
                skill_name: request.skill_name,
                expected_revision: request.expected_revision,
                operator_source: parse_session_skill_operator_source(&request.operator_source)?,
            })
            .await
            .map_err(map_session_skill_attachment_error)?;
        Ok(tonic::Response::new(
            zen_agent_proto::control::DetachSessionSkillReply {
                snapshot: Some(map_session_skill_mutation_snapshot(&snapshot)),
            },
        ))
    }
    async fn get_session_skill_state(
        &self,
        request: tonic::Request<zen_agent_proto::control::GetSessionSkillStateRequest>,
    ) -> Result<tonic::Response<zen_agent_proto::control::GetSessionSkillStateReply>, tonic::Status>
    {
        let request = request.into_inner();
        let snapshot = self
            .app
            .extensions()
            .get_session_skill_state(zen_agent_app::GetSessionSkillStateRequest {
                session_id: request.session_id,
            })
            .await
            .map_err(map_session_skill_attachment_error)?;
        Ok(tonic::Response::new(
            zen_agent_proto::control::GetSessionSkillStateReply {
                snapshot: Some(map_session_skill_state_snapshot(&snapshot)),
            },
        ))
    }
    async fn preview_skill_daily_plan(
        &self,
        request: tonic::Request<zen_agent_proto::control::PreviewSkillDailyPlanRequest>,
    ) -> Result<tonic::Response<zen_agent_proto::control::PreviewSkillDailyPlanReply>, tonic::Status>
    {
        let request = request.into_inner();
        let snapshot = self
            .app
            .extensions()
            .preview_skill_daily_plan(zen_agent_app::PreviewSkillDailyPlanRequest {
                workspace_id: request.workspace_id,
                focus_skill_name: request.focus_skill_name,
                prompt_preview: request.prompt_preview,
                active_skill_names: request.active_skill_names,
                limit: request.limit,
            })
            .await
            .map_err(map_skill_daily_plan_error)?;
        Ok(tonic::Response::new(
            zen_agent_proto::control::PreviewSkillDailyPlanReply {
                snapshot: Some(map_skill_daily_plan_snapshot(&snapshot)?),
            },
        ))
    }
    async fn record_explicit_skill_feedback(
        &self,
        request: tonic::Request<zen_agent_proto::control::RecordExplicitSkillFeedbackRequest>,
    ) -> Result<
        tonic::Response<zen_agent_proto::control::RecordExplicitSkillFeedbackReply>,
        tonic::Status,
    > {
        let request = request.into_inner();
        let choice = match request.choice.as_str() {
            "skill.feedback.operator_helpful" => {
                zen_agent_app::ExplicitSkillFeedbackChoice::Helpful
            }
            "skill.feedback.operator_unhelpful" => {
                zen_agent_app::ExplicitSkillFeedbackChoice::Unhelpful
            }
            "skill.feedback.operator_needs_review" => {
                zen_agent_app::ExplicitSkillFeedbackChoice::NeedsReview
            }
            _ => {
                return Err(tonic::Status::invalid_argument(
                    "unknown explicit feedback choice",
                ))
            }
        };
        let occurred_at = OffsetDateTime::parse(
            &request.occurred_at,
            &time::format_description::well_known::Rfc3339,
        )
        .map_err(|_| tonic::Status::invalid_argument("invalid explicit feedback occurred_at"))?;
        let result = self
            .app
            .learning()
            .record_explicit_skill_feedback(zen_agent_app::ExplicitSkillFeedbackRequest {
                workspace_id: request.workspace_id,
                request_id: request.request_id,
                stable_skill_name: request.stable_skill_name,
                lifecycle_version_id: request.lifecycle_version_id,
                session_id: request.session_id,
                task_id: request.task_id,
                choice,
                occurred_at,
            })
            .await
            .map_err(map_explicit_skill_feedback_error)?;
        Ok(tonic::Response::new(
            zen_agent_proto::control::RecordExplicitSkillFeedbackReply {
                status: match result.status {
                    zen_agent_ports::SkillFeedbackApplyStatus::Applied => {
                        "skill.feedback.applied".to_owned()
                    }
                    zen_agent_ports::SkillFeedbackApplyStatus::Duplicate => {
                        "skill.feedback.duplicate".to_owned()
                    }
                },
                stable_snapshot: Some(map_skill_effectiveness_feedback_snapshot(
                    &result.stable_snapshot,
                )),
                version_snapshot: result
                    .version_snapshot
                    .as_ref()
                    .map(map_skill_effectiveness_feedback_snapshot),
            },
        ))
    }

    async fn get_skill_effectiveness_feedback(
        &self,
        request: tonic::Request<zen_agent_proto::control::GetSkillEffectivenessFeedbackRequest>,
    ) -> Result<
        tonic::Response<zen_agent_proto::control::GetSkillEffectivenessFeedbackReply>,
        tonic::Status,
    > {
        let request = request.into_inner();
        let snapshot = self
            .app
            .learning()
            .get_skill_effectiveness_feedback(zen_agent_app::GetSkillEffectivenessFeedbackRequest {
                workspace_id: request.workspace_id,
                stable_skill_name: request.stable_skill_name,
                lifecycle_version_id: request.lifecycle_version_id,
                generated_at: OffsetDateTime::now_utc(),
            })
            .await
            .map_err(map_skill_effectiveness_read_error)?;
        Ok(tonic::Response::new(
            zen_agent_proto::control::GetSkillEffectivenessFeedbackReply {
                snapshot: Some(map_skill_effectiveness_feedback_snapshot(&snapshot)),
            },
        ))
    }
    async fn create_skill_package(
        &self,
        request: tonic::Request<zen_agent_proto::control::CreateSkillPackageRequest>,
    ) -> Result<tonic::Response<zen_agent_proto::control::CreateSkillPackageReply>, tonic::Status>
    {
        let request = request.into_inner();
        let snapshot = self
            .app
            .extensions()
            .create_skill_package(zen_agent_app::CreateSkillPackageRequest {
                workspace_id: request.workspace_id,
                name: request.name,
                description: request.description,
                category: request.category,
                tags: request.tags,
            })
            .await
            .map_err(map_skill_authoring_error)?;
        Ok(tonic::Response::new(
            zen_agent_proto::control::CreateSkillPackageReply {
                snapshot: Some(map_skill_authoring_create_snapshot(&snapshot)),
            },
        ))
    }

    async fn check_skill_package(
        &self,
        request: tonic::Request<zen_agent_proto::control::CheckSkillPackageRequest>,
    ) -> Result<tonic::Response<zen_agent_proto::control::CheckSkillPackageReply>, tonic::Status>
    {
        let request = request.into_inner();
        let snapshot = self
            .app
            .extensions()
            .check_skill_package(zen_agent_app::CheckSkillPackageRequest {
                workspace_id: request.workspace_id,
                name: request.name,
            })
            .await
            .map_err(map_skill_authoring_error)?;
        Ok(tonic::Response::new(
            zen_agent_proto::control::CheckSkillPackageReply {
                snapshot: Some(map_skill_authoring_check_snapshot(&snapshot)),
            },
        ))
    }

    async fn dry_run_skill_package(
        &self,
        request: tonic::Request<zen_agent_proto::control::DryRunSkillPackageRequest>,
    ) -> Result<tonic::Response<zen_agent_proto::control::DryRunSkillPackageReply>, tonic::Status>
    {
        let request = request.into_inner();
        let snapshot = self
            .app
            .extensions()
            .dry_run_skill_package(zen_agent_app::DryRunSkillPackageRequest {
                workspace_id: request.workspace_id,
                name: request.name,
                fixture_prompt: request.fixture_prompt,
            })
            .await
            .map_err(map_skill_authoring_error)?;
        Ok(tonic::Response::new(
            zen_agent_proto::control::DryRunSkillPackageReply {
                snapshot: Some(map_skill_authoring_dry_run_snapshot(&snapshot)),
            },
        ))
    }
    async fn submit_gateway_prompt(
        &self,
        request: tonic::Request<SubmitGatewayPromptRequest>,
    ) -> Result<tonic::Response<SubmitGatewayPromptReply>, tonic::Status> {
        let request = request.into_inner();
        let reply = self
            .app
            .channel()
            .submit_gateway_prompt(
                request.gateway_name,
                request.external_thread_id,
                request.prompt_text,
                request.skill_names,
            )
            .await
            .map_err(map_app_service_error)?;

        Ok(tonic::Response::new(map_gateway_submit_reply(reply)))
    }

    async fn list_mcp_servers(
        &self,
        _request: tonic::Request<ListMcpServersRequest>,
    ) -> Result<tonic::Response<ListMcpServersReply>, tonic::Status> {
        let servers = self
            .app
            .extensions()
            .list_mcp_servers_for_operator()
            .await
            .map_err(map_app_service_error)?;
        Ok(tonic::Response::new(ListMcpServersReply {
            servers: servers
                .into_iter()
                .map(map_mcp_server_operator_snapshot)
                .collect(),
        }))
    }

    async fn inspect_mcp_server(
        &self,
        request: tonic::Request<InspectMcpServerRequest>,
    ) -> Result<tonic::Response<InspectMcpServerReply>, tonic::Status> {
        let server = self
            .app
            .extensions()
            .inspect_mcp_server_for_operator(request.into_inner().server_id)
            .await
            .map_err(map_app_service_error)?;
        Ok(tonic::Response::new(InspectMcpServerReply {
            server: Some(map_mcp_server_operator_snapshot(server)),
        }))
    }

    async fn set_mcp_server_enabled(
        &self,
        request: tonic::Request<SetMcpServerEnabledRequest>,
    ) -> Result<tonic::Response<SetMcpServerEnabledReply>, tonic::Status> {
        let request = request.into_inner();
        let server = if request.enabled {
            self.app
                .extensions()
                .enable_mcp_server_for_operator(request.server_id)
                .await
        } else {
            self.app
                .extensions()
                .disable_mcp_server_for_operator(
                    request.server_id,
                    (!request.reason.is_empty()).then_some(request.reason),
                )
                .await
        }
        .map_err(map_app_service_error)?;
        Ok(tonic::Response::new(SetMcpServerEnabledReply {
            server: Some(map_mcp_server_operator_snapshot(server)),
        }))
    }

    async fn check_mcp_server(
        &self,
        request: tonic::Request<CheckMcpServerRequest>,
    ) -> Result<tonic::Response<CheckMcpServerReply>, tonic::Status> {
        let evidence = self
            .app
            .diagnostics()
            .check_mcp_server_for_operator(&request.into_inner().server_id)
            .await
            .map_err(map_app_service_error)?;
        Ok(tonic::Response::new(CheckMcpServerReply {
            evidence: Some(map_mcp_server_check_evidence(evidence)),
        }))
    }

    async fn start_mcp_authorization(
        &self,
        request: tonic::Request<StartMcpAuthorizationRequest>,
    ) -> Result<tonic::Response<StartMcpAuthorizationReply>, tonic::Status> {
        let request = request.into_inner();
        let grant_intent = McpAuthorizationGrantIntent::try_from(request.grant_intent)
            .unwrap_or(McpAuthorizationGrantIntent::Unspecified);
        let authorization = match grant_intent {
            McpAuthorizationGrantIntent::AuthorizationCodePkce => map_mcp_pkce_authorization_start(
                self.app
                    .mcp_authorization()
                    .authorize_mcp_server_with_pkce_for_operator(&request.server_id)
                    .await
                    .map_err(map_mcp_authorization_error)?,
            )?,
            _ => map_mcp_authorization_start(
                self.app
                    .mcp_authorization()
                    .authorize_mcp_server_for_operator(&request.server_id)
                    .await
                    .map_err(map_mcp_authorization_error)?,
            )?,
        };
        Ok(tonic::Response::new(StartMcpAuthorizationReply {
            authorization: Some(authorization),
        }))
    }

    async fn complete_mcp_pkce_authorization(
        &self,
        request: tonic::Request<CompleteMcpPkceAuthorizationRequest>,
    ) -> Result<tonic::Response<RevokeMcpAuthorizationReply>, tonic::Status> {
        let request = request.into_inner();
        let job_id = zen_agent_domain::McpOAuthPkceAuthorizationJobId::new(request.job_id)
            .map_err(|_| tonic::Status::invalid_argument("mcp.authorization.job_replayed"))?;
        let completed = self
            .app
            .mcp_authorization()
            .complete_mcp_pkce_authorization_for_operator(
                job_id,
                zen_agent_app::McpPkceCallbackInput {
                    authorization_code: request.authorization_code,
                    state: request.state,
                    redirect_uri: request.redirect_uri,
                },
            )
            .await
            .map_err(map_mcp_authorization_error)?;
        Ok(tonic::Response::new(RevokeMcpAuthorizationReply {
            authorization: Some(map_mcp_authorization_revoke(completed)),
        }))
    }

    async fn wait_for_mcp_pkce_callback(
        &self,
        request: tonic::Request<WaitForMcpPkceCallbackRequest>,
    ) -> Result<tonic::Response<RevokeMcpAuthorizationReply>, tonic::Status> {
        let request = request.into_inner();
        let job_id = zen_agent_domain::McpOAuthPkceAuthorizationJobId::new(request.job_id)
            .map_err(|_| tonic::Status::invalid_argument("mcp.authorization.job_replayed"))?;
        let timeout = std::time::Duration::from_millis(request.timeout_millis.min(600_000));
        let completed = self
            .app
            .mcp_authorization()
            .wait_for_mcp_pkce_callback_for_operator(job_id, timeout)
            .await
            .map_err(map_mcp_authorization_error)?;
        Ok(tonic::Response::new(RevokeMcpAuthorizationReply {
            authorization: Some(map_mcp_authorization_revoke(completed)),
        }))
    }

    async fn get_mcp_authorization_status(
        &self,
        request: tonic::Request<GetMcpAuthorizationStatusRequest>,
    ) -> Result<tonic::Response<GetMcpAuthorizationStatusReply>, tonic::Status> {
        let status = self
            .app
            .mcp_authorization()
            .mcp_authorization_status_for_operator(&request.into_inner().server_id)
            .await
            .map_err(map_mcp_authorization_error)?;
        Ok(tonic::Response::new(GetMcpAuthorizationStatusReply {
            authorization: Some(map_mcp_authorization_status(status)),
        }))
    }

    async fn revoke_mcp_authorization(
        &self,
        request: tonic::Request<RevokeMcpAuthorizationRequest>,
    ) -> Result<tonic::Response<RevokeMcpAuthorizationReply>, tonic::Status> {
        let revoked = self
            .app
            .mcp_authorization()
            .revoke_mcp_authorization_for_operator(&request.into_inner().server_id)
            .await
            .map_err(map_mcp_authorization_error)?;
        Ok(tonic::Response::new(RevokeMcpAuthorizationReply {
            authorization: Some(map_mcp_authorization_revoke(revoked)),
        }))
    }

    async fn apply_mcp_registry_draft(
        &self,
        request: tonic::Request<ApplyMcpRegistryDraftRequest>,
    ) -> Result<tonic::Response<ApplyMcpRegistryDraftReply>, tonic::Status> {
        let request = request.into_inner();
        let applied = self
            .app
            .extensions()
            .apply_mcp_registry_draft(zen_agent_app::McpRegistryApplyRequest {
                workspace_id: request.workspace_id,
                candidate_id: request.candidate_id,
                draft_digest: request.draft_digest,
                expected_config_revision: request.expected_config_revision,
            })
            .await
            .map_err(map_app_service_error)?;
        Ok(tonic::Response::new(ApplyMcpRegistryDraftReply {
            apply: Some(McpRegistryApplySnapshot {
                state: applied.state,
                reason_code: applied.reason_code,
                config_revision: applied.config_revision,
                next_action: applied.next_action,
                redaction_marker: applied.redaction_marker,
            }),
        }))
    }

    async fn inspect_executable_source_lifecycle(
        &self,
        request: tonic::Request<InspectExecutableSourceLifecycleRequest>,
    ) -> Result<tonic::Response<InspectExecutableSourceLifecycleReply>, tonic::Status> {
        let request = request.into_inner();
        let source = self
            .app
            .extensions()
            .inspect_executable_source_lifecycle(request.source_kind, request.source_id)
            .await
            .map_err(map_app_service_error)?;
        Ok(tonic::Response::new(
            InspectExecutableSourceLifecycleReply {
                source: Some(map_executable_source_lifecycle_snapshot(source)),
            },
        ))
    }

    async fn set_executable_source_lifecycle(
        &self,
        request: tonic::Request<SetExecutableSourceLifecycleRequest>,
    ) -> Result<tonic::Response<SetExecutableSourceLifecycleReply>, tonic::Status> {
        let request = request.into_inner();
        let extensions = self.app.extensions();
        let evidence = match request.action.as_str() {
            "enable" => {
                extensions
                    .enable_executable_source(
                        request.source_kind.clone(),
                        request.source_id.clone(),
                    )
                    .await
            }
            "disable" => {
                extensions
                    .disable_executable_source(
                        request.source_kind.clone(),
                        request.source_id.clone(),
                        (!request.reason.is_empty()).then_some(request.reason.clone()),
                    )
                    .await
            }
            "degrade" => {
                extensions
                    .degrade_executable_source(
                        request.source_kind.clone(),
                        request.source_id.clone(),
                        request.reason.clone(),
                    )
                    .await
            }
            "recover" => {
                extensions
                    .recover_executable_source(
                        request.source_kind.clone(),
                        request.source_id.clone(),
                    )
                    .await
            }
            "record_rollback" | "rollback_evidence" => {
                extensions
                    .record_executable_source_rollback_evidence(
                        zen_agent_app::ExecutableSourceRollbackEvidenceRequest {
                            source_kind: request.source_kind.clone(),
                            source_id: request.source_id.clone(),
                            reason: request.reason.clone(),
                            rollback_posture: request.rollback_posture.clone(),
                            operator_intent_id: (!request.operator_intent_id.is_empty())
                                .then_some(request.operator_intent_id.clone()),
                        },
                    )
                    .await
            }
            _ => {
                return Err(tonic::Status::invalid_argument(
                    "unknown executable source lifecycle action",
                ));
            }
        }
        .map_err(map_app_service_error)?;
        let source = extensions
            .inspect_executable_source_lifecycle(request.source_kind, request.source_id)
            .await
            .map_err(map_app_service_error)?;
        Ok(tonic::Response::new(SetExecutableSourceLifecycleReply {
            evidence: Some(map_executable_source_lifecycle_evidence(evidence)),
            source: Some(map_executable_source_lifecycle_snapshot(source)),
        }))
    }

    async fn list_remote_registries(
        &self,
        _request: tonic::Request<ListRemoteRegistriesRequest>,
    ) -> Result<tonic::Response<ListRemoteRegistriesReply>, tonic::Status> {
        let registries = self
            .app
            .extensions()
            .list_remote_registries()
            .await
            .map_err(map_remote_registry_error)?;
        Ok(tonic::Response::new(ListRemoteRegistriesReply {
            registries: registries
                .into_iter()
                .map(map_remote_registry_source_operator_snapshot)
                .collect(),
        }))
    }

    async fn inspect_remote_registry(
        &self,
        request: tonic::Request<InspectRemoteRegistryRequest>,
    ) -> Result<tonic::Response<InspectRemoteRegistryReply>, tonic::Status> {
        let request = request.into_inner();
        let registry = self
            .app
            .extensions()
            .inspect_remote_registry(request.registry_id)
            .await
            .map_err(map_remote_registry_error)?
            .map(map_remote_registry_source_operator_snapshot);
        Ok(tonic::Response::new(InspectRemoteRegistryReply {
            registry,
        }))
    }

    async fn refresh_remote_registry(
        &self,
        request: tonic::Request<RefreshRemoteRegistryRequest>,
    ) -> Result<tonic::Response<RefreshRemoteRegistryReply>, tonic::Status> {
        let refresh = self
            .app
            .extensions()
            .refresh_remote_registry(request.into_inner().registry_id)
            .await
            .map_err(map_remote_registry_error)?;
        Ok(tonic::Response::new(RefreshRemoteRegistryReply {
            refresh: Some(map_remote_registry_refresh_snapshot(refresh)),
        }))
    }

    async fn list_remote_catalog_entries(
        &self,
        request: tonic::Request<ListRemoteCatalogEntriesRequest>,
    ) -> Result<tonic::Response<ListRemoteCatalogEntriesReply>, tonic::Status> {
        let entries = self
            .app
            .extensions()
            .list_remote_catalog_entries(request.into_inner().registry_id)
            .await
            .map_err(map_remote_registry_error)?;
        Ok(tonic::Response::new(ListRemoteCatalogEntriesReply {
            entries: entries
                .into_iter()
                .map(map_remote_catalog_entry_operator_snapshot)
                .collect(),
        }))
    }

    async fn inspect_remote_catalog_entry(
        &self,
        request: tonic::Request<InspectRemoteCatalogEntryRequest>,
    ) -> Result<tonic::Response<InspectRemoteCatalogEntryReply>, tonic::Status> {
        let request = request.into_inner();
        let entry = self
            .app
            .extensions()
            .inspect_remote_catalog_entry(request.registry_id, request.entry_id)
            .await
            .map_err(map_remote_registry_error)?
            .map(map_remote_catalog_entry_operator_snapshot);
        Ok(tonic::Response::new(InspectRemoteCatalogEntryReply {
            entry,
        }))
    }

    async fn review_remote_catalog_entry(
        &self,
        request: tonic::Request<ReviewRemoteCatalogEntryRequest>,
    ) -> Result<tonic::Response<ReviewRemoteCatalogEntryReply>, tonic::Status> {
        let request = request.into_inner();
        let review = self
            .app
            .extensions()
            .open_remote_registry_install_review(request.registry_id, request.entry_id)
            .await
            .map_err(map_remote_registry_error)?;
        Ok(tonic::Response::new(ReviewRemoteCatalogEntryReply {
            review: Some(map_remote_registry_install_review_snapshot(review)),
        }))
    }

    async fn approve_remote_registry_review(
        &self,
        request: tonic::Request<ApproveRemoteRegistryReviewRequest>,
    ) -> Result<tonic::Response<RemoteRegistryReviewReply>, tonic::Status> {
        let request = request.into_inner();
        let review = self
            .app
            .extensions()
            .approve_remote_registry_install_review(
                request.review_id,
                request.reviewed_by,
                request.review_note,
            )
            .await
            .map_err(map_remote_registry_error)?;
        Ok(tonic::Response::new(RemoteRegistryReviewReply {
            review: Some(map_remote_registry_install_review_snapshot(review)),
        }))
    }

    async fn reject_remote_registry_review(
        &self,
        request: tonic::Request<RejectRemoteRegistryReviewRequest>,
    ) -> Result<tonic::Response<RemoteRegistryReviewReply>, tonic::Status> {
        let request = request.into_inner();
        let review = self
            .app
            .extensions()
            .reject_remote_registry_install_review(
                request.review_id,
                request.reviewed_by,
                request.review_note,
            )
            .await
            .map_err(map_remote_registry_error)?;
        Ok(tonic::Response::new(RemoteRegistryReviewReply {
            review: Some(map_remote_registry_install_review_snapshot(review)),
        }))
    }

    async fn list_remote_registry_staged_proposals(
        &self,
        _request: tonic::Request<ListRemoteRegistryStagedProposalsRequest>,
    ) -> Result<tonic::Response<ListRemoteRegistryStagedProposalsReply>, tonic::Status> {
        let proposals = self
            .app
            .extensions()
            .list_remote_registry_staged_proposals()
            .await
            .map_err(map_remote_registry_error)?;
        Ok(tonic::Response::new(
            ListRemoteRegistryStagedProposalsReply {
                proposals: proposals
                    .into_iter()
                    .map(map_remote_registry_staged_proposal_snapshot)
                    .collect(),
            },
        ))
    }
}

#[tonic::async_trait]
impl ChannelControl for ControlPlaneGrpc {
    async fn list_channels(
        &self,
        _request: tonic::Request<ListChannelsRequest>,
    ) -> Result<tonic::Response<ListChannelsReply>, tonic::Status> {
        let channels = self
            .app
            .channel()
            .ensure_builtin_channel_seeds()
            .await
            .map_err(map_app_service_error)?;
        Ok(tonic::Response::new(ListChannelsReply {
            channels: channels.into_iter().map(map_channel_snapshot).collect(),
        }))
    }

    async fn set_channel_enabled(
        &self,
        request: tonic::Request<SetChannelEnabledRequest>,
    ) -> Result<tonic::Response<SetChannelEnabledReply>, tonic::Status> {
        let actor = self.resource_actor(&request)?;
        if let Some(actor) = &actor {
            self.team_resources()
                .require_admin(actor)
                .await
                .map_err(team_resource_error)?;
        }
        self.app
            .channel()
            .ensure_builtin_channel_seeds()
            .await
            .map_err(map_app_service_error)?;
        let request = request.into_inner();
        let channel = if let Some(actor) = actor {
            self.app
                .channel()
                .set_channel_enabled_for_actor(&actor, &request.adapter_id, request.enabled)
                .await
        } else if request.enabled {
            self.app
                .channel()
                .enable_channel_by_adapter_id(&request.adapter_id)
                .await
        } else {
            self.app
                .channel()
                .disable_channel_by_adapter_id(&request.adapter_id)
                .await
        }
        .map_err(map_app_service_error)?;
        Ok(tonic::Response::new(SetChannelEnabledReply {
            channel: Some(map_channel_snapshot(channel)),
        }))
    }

    async fn test_channel(
        &self,
        request: tonic::Request<TestChannelRequest>,
    ) -> Result<tonic::Response<TestChannelReply>, tonic::Status> {
        let adapter_id = request.into_inner().adapter_id;
        self.app
            .channel()
            .ensure_builtin_channel_seeds()
            .await
            .map_err(map_app_service_error)?;
        Ok(tonic::Response::new(TestChannelReply {
            adapter_id,
            status: "CONTRACT_READY".to_owned(),
            details: "no-network channel adapter contract ready".to_owned(),
        }))
    }

    async fn test_channel_transport(
        &self,
        request: tonic::Request<TestChannelTransportRequest>,
    ) -> Result<tonic::Response<TestChannelTransportReply>, tonic::Status> {
        let adapter_id = request.into_inner().adapter_id;
        self.app
            .channel()
            .ensure_builtin_channel_seeds()
            .await
            .map_err(map_app_service_error)?;
        let snapshot = self
            .app
            .channel()
            .test_channel_transport(&adapter_id)
            .await
            .map_err(map_app_service_error)?;
        Ok(tonic::Response::new(TestChannelTransportReply {
            adapter_id: snapshot.adapter_id,
            status: snapshot.status,
            details: snapshot.details,
            checked_at: snapshot.checked_at,
        }))
    }

    async fn submit_channel_ingress(
        &self,
        request: tonic::Request<SubmitChannelIngressRequest>,
    ) -> Result<tonic::Response<SubmitChannelIngressReply>, tonic::Status> {
        let request = request.into_inner();
        let result = self
            .app
            .channel()
            .submit_channel_ingress(ChannelIngressRequest {
                adapter_id: request.adapter_id,
                external_message_id: request.external_message_id,
                external_thread_id: request.external_thread_id,
                external_user_id: request.external_user_id,
                text: request.text,
                attachments_json: request.attachments_json,
                cursor: None,
                received_at: None,
                skill_names: request.skill_names,
            })
            .await
            .map_err(map_app_service_error)?;
        Ok(tonic::Response::new(map_channel_ingress_reply(result)))
    }

    async fn submit_ingress(
        &self,
        request: tonic::Request<zen_agent_proto::control::SubmitIngressRequest>,
    ) -> Result<tonic::Response<zen_agent_proto::control::SubmitIngressReply>, tonic::Status> {
        use zen_agent_proto::control::submit_ingress_reply;

        let request = request.into_inner();
        let adapter_id = request.adapter_id.clone();
        let result = self
            .app
            .channel()
            .submit_ingress(zen_agent_app::SubmitIngressRequest {
                ingress_kind: request.ingress_kind,
                adapter_id: request.adapter_id,
                external_message_id: request.external_message_id,
                external_thread_id: request.external_thread_id,
                external_user_id: request.external_user_id,
                text: request.text,
                attachments_json: request.attachments_json,
                skill_names: request.skill_names,
            })
            .await
            .map_err(map_submit_ingress_error)?;

        let (ingress_kind, result) = match result {
            zen_agent_app::SubmitIngressResult::Gateway(result) => (
                "gateway",
                submit_ingress_reply::Result::GatewayResult(map_gateway_submit_reply(result)),
            ),
            zen_agent_app::SubmitIngressResult::Channel(result) => (
                "channel",
                submit_ingress_reply::Result::ChannelResult(map_channel_ingress_reply(result)),
            ),
        };
        Ok(tonic::Response::new(
            zen_agent_proto::control::SubmitIngressReply {
                ingress_kind: ingress_kind.to_owned(),
                adapter_id,
                result: Some(result),
            },
        ))
    }
    async fn submit_pairing_code(
        &self,
        request: tonic::Request<SubmitPairingCodeRequest>,
    ) -> Result<tonic::Response<SubmitPairingCodeReply>, tonic::Status> {
        let request = request.into_inner();
        let code = zen_agent_domain::ChannelPairingCode::parse(&request.code)
            .map_err(|error| tonic::Status::invalid_argument(error.to_string()))?;
        let action = match request.action.trim().to_ascii_uppercase().as_str() {
            "REJECT" => ChannelPairingAction::Reject,
            _ => ChannelPairingAction::Approve,
        };
        let snapshot = self
            .app
            .channel()
            .submit_channel_pairing(SubmitChannelPairingRequest {
                adapter_id: request.adapter_id,
                external_user_id: request.external_user_id,
                external_thread_id: request.external_thread_id,
                code,
                action,
            })
            .await
            .map_err(map_app_service_error)?;
        Ok(tonic::Response::new(SubmitPairingCodeReply {
            snapshot: Some(map_channel_pairing_snapshot(snapshot)),
        }))
    }

    async fn list_channel_pairing_challenges(
        &self,
        request: tonic::Request<ListChannelPairingChallengesRequest>,
    ) -> Result<tonic::Response<ListChannelPairingChallengesReply>, tonic::Status> {
        let request = request.into_inner();
        let challenges = self
            .app
            .channel()
            .list_channel_pairing_challenges(
                (!request.adapter_id.is_empty()).then_some(request.adapter_id.as_str()),
                if request.limit == 0 {
                    20
                } else {
                    request.limit as usize
                },
            )
            .await
            .map_err(map_app_service_error)?;
        Ok(tonic::Response::new(ListChannelPairingChallengesReply {
            challenges: challenges
                .into_iter()
                .map(map_channel_pairing_snapshot)
                .collect(),
        }))
    }

    async fn get_channel_binding_status(
        &self,
        request: tonic::Request<GetChannelBindingStatusRequest>,
    ) -> Result<tonic::Response<GetChannelBindingStatusReply>, tonic::Status> {
        let request = request.into_inner();
        let identities = self
            .app
            .channel()
            .list_channel_identity_bindings(
                (!request.adapter_id.is_empty()).then_some(request.adapter_id.as_str()),
            )
            .await
            .map_err(map_app_service_error)?;
        let threads = self
            .app
            .channel()
            .list_channel_thread_bindings(
                (!request.adapter_id.is_empty()).then_some(request.adapter_id.as_str()),
            )
            .await
            .map_err(map_app_service_error)?;
        let decisions = self
            .app
            .channel()
            .list_channel_binding_decisions(
                (!request.adapter_id.is_empty()).then_some(request.adapter_id.as_str()),
                20,
            )
            .await
            .map_err(map_app_service_error)?;
        let identity = identities
            .into_iter()
            .find(|value| value.external_user_id == request.external_user_id);
        let thread = threads
            .into_iter()
            .find(|value| value.external_thread_id == request.external_thread_id);
        let decision = decisions.into_iter().find(|value| {
            value.external_user_id == request.external_user_id
                && value.external_thread_id == request.external_thread_id
        });
        Ok(tonic::Response::new(GetChannelBindingStatusReply {
            identity_binding: identity.map(map_channel_identity_binding_snapshot),
            thread_binding: thread.map(map_channel_thread_binding_snapshot),
            latest_decision: decision.map(map_channel_binding_decision_snapshot),
        }))
    }

    async fn inspect_channel_trace(
        &self,
        request: tonic::Request<InspectChannelTraceRequest>,
    ) -> Result<tonic::Response<InspectChannelTraceReply>, tonic::Status> {
        let id = request.into_inner().channel_trace_id;
        let snapshot = self
            .app
            .channel()
            .inspect_channel_trace(&id)
            .await
            .map_err(map_app_service_error)?;
        Ok(tonic::Response::new(InspectChannelTraceReply {
            snapshot: Some(map_channel_trace_snapshot(snapshot)),
        }))
    }

    async fn list_channel_traces(
        &self,
        request: tonic::Request<ListChannelTracesRequest>,
    ) -> Result<tonic::Response<ListChannelTracesReply>, tonic::Status> {
        let limit = request.into_inner().limit;
        let traces = self
            .app
            .channel()
            .list_channel_traces(None, if limit == 0 { 20 } else { limit as usize })
            .await
            .map_err(map_app_service_error)?;
        Ok(tonic::Response::new(ListChannelTracesReply {
            traces: traces
                .into_iter()
                .map(map_channel_trace_list_item_snapshot)
                .collect(),
        }))
    }
    async fn forward_feishu_callback(
        &self,
        request: tonic::Request<ForwardFeishuCallbackRequest>,
    ) -> Result<tonic::Response<ForwardFeishuCallbackReply>, tonic::Status> {
        let reference = self
            .channel_bridge_secret_ref
            .as_deref()
            .ok_or_else(|| tonic::Status::unauthenticated("channel bridge credential required"))?;
        let secret = crate::config::resolve_feishu_secret(reference)
            .map_err(|_| tonic::Status::unauthenticated("channel bridge credential unavailable"))?;
        crate::feishu_callback_bridge::authorize_channel_bridge(request.metadata(), &secret)?;
        let verifier =
            FeishuCallbackVerifier::new(zen_agent_adapters::EnvFeishuOutboundSecretResolver);
        let reply = crate::feishu_callback_bridge::forward_feishu_callback_with_verifier(
            &self.app,
            request.into_inner(),
            &verifier,
        )
        .await
        .map_err(map_app_service_error)?;
        Ok(tonic::Response::new(reply))
    }

    async fn list_channel_bindings(
        &self,
        request: tonic::Request<ListChannelBindingsRequest>,
    ) -> Result<tonic::Response<ListChannelBindingsReply>, tonic::Status> {
        let adapter_id = request.into_inner().adapter_id;
        let identity_bindings = self
            .app
            .channel()
            .list_channel_identity_bindings((!adapter_id.is_empty()).then_some(adapter_id.as_str()))
            .await
            .map_err(map_app_service_error)?;
        let thread_bindings = self
            .app
            .channel()
            .list_channel_thread_bindings((!adapter_id.is_empty()).then_some(adapter_id.as_str()))
            .await
            .map_err(map_app_service_error)?;
        Ok(tonic::Response::new(ListChannelBindingsReply {
            identity_bindings: identity_bindings
                .into_iter()
                .map(
                    |binding| zen_agent_proto::control::ChannelIdentityBindingSnapshot {
                        identity_binding_id: binding.identity_binding_id,
                        adapter_id: binding.adapter_id,
                        external_user_id: binding.external_user_id,
                        state: binding.state,
                        workspace_id: binding.workspace_id,
                    },
                )
                .collect(),
            thread_bindings: thread_bindings
                .into_iter()
                .map(
                    |binding| zen_agent_proto::control::ChannelThreadBindingSnapshot {
                        thread_binding_id: binding.thread_binding_id,
                        adapter_id: binding.adapter_id,
                        external_thread_id: binding.external_thread_id,
                        session_id: binding.session_id,
                        state: binding.state,
                    },
                )
                .collect(),
        }))
    }

    async fn approve_channel_binding(
        &self,
        request: tonic::Request<ApproveChannelBindingRequest>,
    ) -> Result<tonic::Response<ApproveChannelBindingReply>, tonic::Status> {
        let request = request.into_inner();
        let decision = self
            .app
            .channel()
            .approve_channel_binding(ChannelBindingReviewRequest {
                adapter_id: request.adapter_id,
                external_user_id: request.external_user_id,
                external_thread_id: request.external_thread_id,
                workspace_id: request.workspace_id,
                session_id: (!request.session_id.is_empty()).then_some(request.session_id),
                reason: request.reason,
                operator_id: request.operator_id,
            })
            .await
            .map_err(map_app_service_error)?;
        Ok(tonic::Response::new(ApproveChannelBindingReply {
            decision: Some(map_channel_binding_decision_snapshot(decision)),
        }))
    }

    async fn reject_channel_binding(
        &self,
        request: tonic::Request<RejectChannelBindingRequest>,
    ) -> Result<tonic::Response<RejectChannelBindingReply>, tonic::Status> {
        let request = request.into_inner();
        let decision = self
            .app
            .channel()
            .reject_channel_binding(ChannelBindingReviewRequest {
                adapter_id: request.adapter_id,
                external_user_id: request.external_user_id,
                external_thread_id: request.external_thread_id,
                workspace_id: request.workspace_id,
                session_id: None,
                reason: request.reason,
                operator_id: request.operator_id,
            })
            .await
            .map_err(map_app_service_error)?;
        Ok(tonic::Response::new(RejectChannelBindingReply {
            decision: Some(map_channel_binding_decision_snapshot(decision)),
        }))
    }

    async fn reset_channel_binding(
        &self,
        request: tonic::Request<ResetChannelBindingRequest>,
    ) -> Result<tonic::Response<ResetChannelBindingReply>, tonic::Status> {
        let request = request.into_inner();
        let (identity_binding, thread_binding) = match request.binding_kind.as_str() {
            "IDENTITY" => (
                self.app
                    .channel()
                    .reset_channel_identity_binding(
                        &request.binding_id,
                        request.reason,
                        request.operator_id,
                    )
                    .await
                    .map_err(map_app_service_error)?,
                None,
            ),
            "THREAD" => (
                None,
                self.app
                    .channel()
                    .reset_channel_thread_binding(
                        &request.binding_id,
                        request.reason,
                        request.operator_id,
                    )
                    .await
                    .map_err(map_app_service_error)?,
            ),
            _ => return Err(tonic::Status::invalid_argument("unsupported binding_kind")),
        };
        Ok(tonic::Response::new(ResetChannelBindingReply {
            identity_binding: identity_binding.map(|binding| {
                zen_agent_proto::control::ChannelIdentityBindingSnapshot {
                    identity_binding_id: binding.identity_binding_id,
                    adapter_id: binding.adapter_id,
                    external_user_id: binding.external_user_id,
                    state: binding.state,
                    workspace_id: binding.workspace_id,
                }
            }),
            thread_binding: thread_binding.map(|binding| {
                zen_agent_proto::control::ChannelThreadBindingSnapshot {
                    thread_binding_id: binding.thread_binding_id,
                    adapter_id: binding.adapter_id,
                    external_thread_id: binding.external_thread_id,
                    session_id: binding.session_id,
                    state: binding.state,
                }
            }),
        }))
    }

    async fn rebind_channel_thread(
        &self,
        request: tonic::Request<RebindChannelThreadRequest>,
    ) -> Result<tonic::Response<RebindChannelThreadReply>, tonic::Status> {
        let request = request.into_inner();
        let thread_binding = self
            .app
            .channel()
            .rebind_channel_thread(
                &request.thread_binding_id,
                &request.session_id,
                request.workspace_id,
                request.reason,
                request.operator_id,
            )
            .await
            .map_err(map_app_service_error)?;
        Ok(tonic::Response::new(RebindChannelThreadReply {
            thread_binding: thread_binding.map(|binding| {
                zen_agent_proto::control::ChannelThreadBindingSnapshot {
                    thread_binding_id: binding.thread_binding_id,
                    adapter_id: binding.adapter_id,
                    external_thread_id: binding.external_thread_id,
                    session_id: binding.session_id,
                    state: binding.state,
                }
            }),
        }))
    }

    async fn list_channel_binding_decisions(
        &self,
        request: tonic::Request<ListChannelBindingDecisionsRequest>,
    ) -> Result<tonic::Response<ListChannelBindingDecisionsReply>, tonic::Status> {
        let request = request.into_inner();
        let decisions = self
            .app
            .channel()
            .list_channel_binding_decisions(
                (!request.adapter_id.is_empty()).then_some(request.adapter_id.as_str()),
                limit_or_default(request.limit, 20),
            )
            .await
            .map_err(map_app_service_error)?;
        Ok(tonic::Response::new(ListChannelBindingDecisionsReply {
            decisions: decisions
                .into_iter()
                .map(map_channel_binding_decision_snapshot)
                .collect(),
        }))
    }

    async fn list_channel_ingress_diagnostics(
        &self,
        request: tonic::Request<ListChannelIngressDiagnosticsRequest>,
    ) -> Result<tonic::Response<ListChannelIngressDiagnosticsReply>, tonic::Status> {
        let request = request.into_inner();
        let diagnostics = self
            .app
            .channel()
            .list_channel_ingress_diagnostics(
                (!request.adapter_id.is_empty()).then_some(request.adapter_id.as_str()),
                limit_or_default(request.limit, 20),
            )
            .await
            .map_err(map_app_service_error)?;
        Ok(tonic::Response::new(ListChannelIngressDiagnosticsReply {
            diagnostics: diagnostics
                .into_iter()
                .map(map_channel_ingress_diagnostic_snapshot)
                .collect(),
        }))
    }

    async fn list_channel_thread_bindings(
        &self,
        request: tonic::Request<ListChannelThreadBindingsRequest>,
    ) -> Result<tonic::Response<ListChannelThreadBindingsReply>, tonic::Status> {
        let adapter_id = request.into_inner().adapter_id;
        let bindings = self
            .app
            .channel()
            .list_channel_thread_bindings((!adapter_id.is_empty()).then_some(adapter_id.as_str()))
            .await
            .map_err(map_app_service_error)?;
        Ok(tonic::Response::new(ListChannelThreadBindingsReply {
            bindings: bindings
                .into_iter()
                .map(
                    |binding| zen_agent_proto::control::ChannelThreadBindingSnapshot {
                        thread_binding_id: binding.thread_binding_id,
                        adapter_id: binding.adapter_id,
                        external_thread_id: binding.external_thread_id,
                        session_id: binding.session_id,
                        state: binding.state,
                    },
                )
                .collect(),
        }))
    }

    async fn list_channel_delivery_attempts(
        &self,
        request: tonic::Request<ListChannelDeliveryAttemptsRequest>,
    ) -> Result<tonic::Response<ListChannelDeliveryAttemptsReply>, tonic::Status> {
        let limit = request.into_inner().limit;
        let attempts = self
            .app
            .channel()
            .list_channel_delivery_attempts(if limit == 0 { 20 } else { limit as usize })
            .await
            .map_err(map_app_service_error)?;
        Ok(tonic::Response::new(ListChannelDeliveryAttemptsReply {
            attempts: attempts
                .into_iter()
                .map(|attempt| DeliveryAttemptSnapshot {
                    delivery_attempt_id: attempt.delivery_attempt_id,
                    egress_event_id: attempt.egress_event_id,
                    state: attempt.state,
                    details: attempt.details,
                    retry_count: attempt.retry_count,
                    max_attempts: attempt.max_attempts,
                    next_attempt_at: attempt.next_attempt_at,
                    last_error: attempt.last_error,
                    terminal_reason: attempt.terminal_reason,
                    adapter_payload_hash: attempt.adapter_payload_hash,
                    channel_trace_id: attempt.channel_trace_id,
                    governance_decision: attempt.governance_decision,
                    governance_reason_code: attempt.governance_reason_code,
                    next_eligible_at: attempt.next_eligible_at,
                })
                .collect(),
        }))
    }

    async fn get_channel_delivery_worker_status(
        &self,
        _request: tonic::Request<GetChannelDeliveryWorkerStatusRequest>,
    ) -> Result<tonic::Response<GetChannelDeliveryWorkerStatusReply>, tonic::Status> {
        let snapshot = self
            .app
            .channel()
            .inspect_channel_delivery_worker_status(
                self.channel_delivery_ticker_enabled,
                &self.channel_delivery_worker_holder_id,
            )
            .await
            .map_err(map_app_service_error)?;
        Ok(tonic::Response::new(GetChannelDeliveryWorkerStatusReply {
            status: Some(
                zen_agent_proto::control::ChannelDeliveryWorkerStatusSnapshot {
                    enabled: snapshot.enabled,
                    lease_name: snapshot.lease_name,
                    lease_acquired: snapshot.lease_acquired,
                    holder_summary: snapshot.holder_summary.unwrap_or_default(),
                    held_by_current_process: snapshot.held_by_current_process,
                    heartbeat_at: snapshot.heartbeat_at.unwrap_or_default(),
                    expires_at: snapshot.expires_at.unwrap_or_default(),
                    last_tick_started_at: snapshot.last_tick_started_at.unwrap_or_default(),
                    last_tick_finished_at: snapshot.last_tick_finished_at.unwrap_or_default(),
                    last_tick_result_summary: snapshot.last_tick_result_summary.unwrap_or_default(),
                    contention_state: snapshot.contention_state,
                    backoff_reason: snapshot.backoff_reason.unwrap_or_default(),
                },
            ),
        }))
    }

    async fn tick_channel_delivery(
        &self,
        request: tonic::Request<TickChannelDeliveryRequest>,
    ) -> Result<tonic::Response<TickChannelDeliveryReply>, tonic::Status> {
        let limit = request.into_inner().limit;
        let result = self
            .app
            .channel()
            .tick_channel_delivery(if limit == 0 { 20 } else { limit as usize })
            .await
            .map_err(map_app_service_error)?;
        Ok(tonic::Response::new(TickChannelDeliveryReply {
            processed_attempts: result.processed_attempts as u32,
            sent: result.sent as u32,
            retry_scheduled: result.retry_scheduled as u32,
            degraded: result.degraded as u32,
            failed: result.failed as u32,
        }))
    }

    async fn poll_channel_transport(
        &self,
        request: tonic::Request<PollChannelTransportRequest>,
    ) -> Result<tonic::Response<PollChannelTransportReply>, tonic::Status> {
        let request = request.into_inner();
        let snapshot = self
            .app
            .channel()
            .poll_channel_transport(
                &request.adapter_id,
                (!request.cursor.is_empty()).then_some(request.cursor),
                if request.limit == 0 {
                    20
                } else {
                    request.limit as usize
                },
            )
            .await
            .map_err(map_app_service_error)?;
        Ok(tonic::Response::new(PollChannelTransportReply {
            adapter_id: snapshot.adapter_id,
            cursor: snapshot.cursor.unwrap_or_default(),
            next_cursor: snapshot.next_cursor.unwrap_or_default(),
            polled_messages: snapshot.polled_messages as u32,
            accepted_messages: snapshot.accepted_messages as u32,
            review_needed: snapshot.review_needed as u32,
            duplicate_messages: snapshot.duplicate_messages as u32,
            degraded_reason: snapshot.degraded_reason.unwrap_or_default(),
        }))
    }

    async fn tick_channel_transport_delivery(
        &self,
        request: tonic::Request<TickChannelTransportDeliveryRequest>,
    ) -> Result<tonic::Response<TickChannelTransportDeliveryReply>, tonic::Status> {
        let request = request.into_inner();
        let result = self
            .app
            .channel()
            .tick_channel_transport_delivery(
                &request.adapter_id,
                if request.limit == 0 {
                    20
                } else {
                    request.limit as usize
                },
            )
            .await
            .map_err(map_app_service_error)?;
        Ok(tonic::Response::new(TickChannelTransportDeliveryReply {
            processed_attempts: result.processed_attempts as u32,
            sent: result.sent as u32,
            retry_scheduled: result.retry_scheduled as u32,
            degraded: result.degraded as u32,
            failed: result.failed as u32,
        }))
    }

    async fn run_feishu_transport_check(
        &self,
        request: tonic::Request<zen_agent_proto::control::RunFeishuTransportCheckRequest>,
    ) -> Result<
        tonic::Response<zen_agent_proto::control::RunFeishuTransportCheckReply>,
        tonic::Status,
    > {
        let request = request.into_inner();
        let snapshot = self
            .app
            .channel()
            .run_feishu_transport_check(zen_agent_app::FeishuTransportCheckRequest {
                adapter_id: request.adapter_id,
                operator_id: request.operator_id,
            })
            .await
            .map_err(map_app_service_error)?;
        Ok(tonic::Response::new(
            zen_agent_proto::control::RunFeishuTransportCheckReply {
                check: Some(map_feishu_check_snapshot(snapshot)),
            },
        ))
    }
}

#[tonic::async_trait]
impl CompatibilityControl for ControlPlaneGrpc {
    async fn list_compatibility(
        &self,
        _request: tonic::Request<ListCompatibilityRequest>,
    ) -> Result<tonic::Response<ListCompatibilityReply>, tonic::Status> {
        let snapshot = self
            .compatibility
            .list_compatibility()
            .await
            .map_err(internal_error)?;

        Ok(tonic::Response::new(ListCompatibilityReply {
            entries: snapshot
                .entries
                .into_iter()
                .map(|entry| zen_agent_proto::control::CompatibilityEntry {
                    entry_id: entry.entry_id,
                    legacy_surface: entry.legacy_surface,
                    replacement_surface: entry.replacement_surface,
                    status: entry.status,
                    operator_action: entry.operator_action,
                    evidence_ref: entry.evidence_ref,
                })
                .collect(),
        }))
    }
}

#[tonic::async_trait]
impl StewardshipControl for ControlPlaneGrpc {
    async fn create_stewardship_goal(
        &self,
        request: tonic::Request<CreateStewardshipGoalRequest>,
    ) -> Result<tonic::Response<CreateStewardshipGoalReply>, tonic::Status> {
        let request = request.into_inner();
        let goal = self
            .app
            .stewardship()
            .create_stewardship_goal(zen_agent_app::CreateStewardshipGoalRequest {
                title: request.title,
                success_criteria: request.success_criteria,
                stewardship_scope: request.stewardship_scope,
            })
            .await
            .map_err(map_stewardship_error)?;
        Ok(tonic::Response::new(CreateStewardshipGoalReply {
            goal: Some(map_stewardship_goal_snapshot(goal)),
        }))
    }

    async fn list_stewardship_goals(
        &self,
        request: tonic::Request<ListStewardshipGoalsRequest>,
    ) -> Result<tonic::Response<ListStewardshipGoalsReply>, tonic::Status> {
        let request = request.into_inner();
        let goals = self
            .app
            .stewardship()
            .list_stewardship_goals(
                (!request.state.is_empty()).then_some(request.state),
                limit_or_default(request.limit, 20),
            )
            .await
            .map_err(map_stewardship_error)?;
        Ok(tonic::Response::new(ListStewardshipGoalsReply {
            goals: goals
                .into_iter()
                .map(map_stewardship_goal_snapshot)
                .collect(),
        }))
    }

    async fn get_stewardship_goal(
        &self,
        request: tonic::Request<GetStewardshipGoalRequest>,
    ) -> Result<tonic::Response<GetStewardshipGoalReply>, tonic::Status> {
        let goal = self
            .app
            .stewardship()
            .get_stewardship_goal(&request.into_inner().goal_id)
            .await
            .map_err(map_stewardship_error)?
            .map(map_stewardship_goal_snapshot);
        Ok(tonic::Response::new(GetStewardshipGoalReply { goal }))
    }

    async fn close_stewardship_goal(
        &self,
        request: tonic::Request<CloseStewardshipGoalRequest>,
    ) -> Result<tonic::Response<CloseStewardshipGoalReply>, tonic::Status> {
        let request = request.into_inner();
        let goal = self
            .app
            .stewardship()
            .close_stewardship_goal(&request.goal_id, request.reason)
            .await
            .map_err(map_stewardship_error)?
            .map(map_stewardship_goal_snapshot);
        Ok(tonic::Response::new(CloseStewardshipGoalReply { goal }))
    }

    async fn create_follow_up(
        &self,
        request: tonic::Request<CreateFollowUpRequest>,
    ) -> Result<tonic::Response<CreateFollowUpReply>, tonic::Status> {
        let request = request.into_inner();
        let follow_up = self
            .app
            .stewardship()
            .create_follow_up(zen_agent_app::CreateFollowUpRequest {
                goal_id: request.goal_id,
                session_id: request.session_id,
                action_summary: request.action_summary,
            })
            .await
            .map_err(map_stewardship_error)?;
        Ok(tonic::Response::new(CreateFollowUpReply {
            follow_up: Some(map_follow_up_snapshot(follow_up)),
        }))
    }

    async fn list_follow_ups(
        &self,
        request: tonic::Request<ListFollowUpsRequest>,
    ) -> Result<tonic::Response<ListFollowUpsReply>, tonic::Status> {
        let request = request.into_inner();
        let follow_ups = self
            .app
            .stewardship()
            .list_follow_ups_for_goal(&request.goal_id, limit_or_default(request.limit, 20))
            .await
            .map_err(map_stewardship_error)?;
        Ok(tonic::Response::new(ListFollowUpsReply {
            follow_ups: follow_ups.into_iter().map(map_follow_up_snapshot).collect(),
        }))
    }

    async fn get_follow_up(
        &self,
        request: tonic::Request<GetFollowUpRequest>,
    ) -> Result<tonic::Response<GetFollowUpReply>, tonic::Status> {
        let follow_up = self
            .app
            .stewardship()
            .get_follow_up(&request.into_inner().follow_up_task_id)
            .await
            .map_err(map_stewardship_error)?
            .map(map_follow_up_snapshot);
        Ok(tonic::Response::new(GetFollowUpReply { follow_up }))
    }

    async fn cancel_follow_up(
        &self,
        request: tonic::Request<CancelFollowUpRequest>,
    ) -> Result<tonic::Response<CancelFollowUpReply>, tonic::Status> {
        let request = request.into_inner();
        let follow_up = self
            .app
            .stewardship()
            .cancel_follow_up(&request.follow_up_task_id, request.reason)
            .await
            .map_err(map_stewardship_error)?;
        Ok(tonic::Response::new(CancelFollowUpReply {
            follow_up: follow_up.map(map_follow_up_snapshot),
        }))
    }

    async fn explain_follow_up(
        &self,
        request: tonic::Request<ExplainFollowUpRequest>,
    ) -> Result<tonic::Response<ExplainFollowUpReply>, tonic::Status> {
        let follow_up_task_id = request.into_inner().follow_up_task_id;
        let explanation = self
            .app
            .stewardship()
            .explain_follow_up(&follow_up_task_id)
            .await
            .map_err(map_stewardship_error)?;
        Ok(tonic::Response::new(ExplainFollowUpReply {
            follow_up_task_id,
            explanation,
        }))
    }

    async fn create_watch_trigger(
        &self,
        request: tonic::Request<CreateWatchTriggerRequest>,
    ) -> Result<tonic::Response<CreateWatchTriggerReply>, tonic::Status> {
        let request = request.into_inner();
        let due_at = if request.due_at.trim().is_empty() {
            None
        } else {
            Some(parse_rfc3339(&request.due_at).map_err(map_stewardship_error)?)
        };
        let trigger = self
            .app
            .stewardship()
            .create_watch_trigger(zen_agent_app::CreateWatchTriggerRequest {
                goal_id: request.goal_id,
                follow_up_task_id: request.follow_up_task_id,
                kind: request.kind,
                due_at,
                channel_adapter_id: (!request.channel_adapter_id.is_empty())
                    .then_some(request.channel_adapter_id),
                external_thread_id: (!request.external_thread_id.is_empty())
                    .then_some(request.external_thread_id),
                task_id: (!request.task_id.is_empty()).then_some(request.task_id),
            })
            .await
            .map_err(map_stewardship_error)?;
        Ok(tonic::Response::new(CreateWatchTriggerReply {
            trigger: Some(map_watch_trigger_snapshot(trigger)),
        }))
    }

    async fn list_watch_triggers(
        &self,
        request: tonic::Request<ListWatchTriggersRequest>,
    ) -> Result<tonic::Response<ListWatchTriggersReply>, tonic::Status> {
        let request = request.into_inner();
        let triggers = self
            .app
            .stewardship()
            .list_watch_triggers_for_goal(&request.goal_id, limit_or_default(request.limit, 20))
            .await
            .map_err(map_stewardship_error)?;
        Ok(tonic::Response::new(ListWatchTriggersReply {
            triggers: triggers
                .into_iter()
                .map(map_watch_trigger_snapshot)
                .collect(),
        }))
    }

    async fn create_schedule_intent(
        &self,
        request: tonic::Request<CreateScheduleIntentRequest>,
    ) -> Result<tonic::Response<CreateScheduleIntentReply>, tonic::Status> {
        let request = request.into_inner();
        let intent = self
            .app
            .stewardship()
            .create_schedule_intent(zen_agent_app::CreateScheduleIntentRequest {
                workspace_id: request.workspace_id,
                goal_id: (!request.goal_id.is_empty()).then_some(request.goal_id),
                natural_language: request.natural_language,
                target_channel_id: (!request.target_channel_id.is_empty())
                    .then_some(request.target_channel_id),
                allowed_tools: request.allowed_tools,
                required_autonomy_level: request.required_autonomy_level,
            })
            .await
            .map_err(map_stewardship_error)?;
        Ok(tonic::Response::new(CreateScheduleIntentReply {
            intent: Some(map_schedule_intent_snapshot(intent)),
        }))
    }

    async fn list_schedule_intents(
        &self,
        request: tonic::Request<ListScheduleIntentsRequest>,
    ) -> Result<tonic::Response<ListScheduleIntentsReply>, tonic::Status> {
        let request = request.into_inner();
        let intents = self
            .app
            .stewardship()
            .list_schedule_intents(
                &request.workspace_id,
                (!request.state.is_empty()).then_some(request.state),
                limit_or_default(request.limit, 20),
            )
            .await
            .map_err(map_stewardship_error)?;
        Ok(tonic::Response::new(ListScheduleIntentsReply {
            intents: intents
                .into_iter()
                .map(map_schedule_intent_snapshot)
                .collect(),
        }))
    }

    async fn get_schedule_intent(
        &self,
        request: tonic::Request<GetScheduleIntentRequest>,
    ) -> Result<tonic::Response<GetScheduleIntentReply>, tonic::Status> {
        let intent = self
            .app
            .stewardship()
            .get_schedule_intent(&request.into_inner().schedule_intent_id)
            .await
            .map_err(map_stewardship_error)?
            .map(map_schedule_intent_snapshot);
        Ok(tonic::Response::new(GetScheduleIntentReply { intent }))
    }

    async fn preview_schedule(
        &self,
        request: tonic::Request<PreviewScheduleRequest>,
    ) -> Result<tonic::Response<PreviewScheduleReply>, tonic::Status> {
        let request = request.into_inner();
        let preview = self
            .app
            .stewardship()
            .preview_schedule(zen_agent_app::PreviewScheduleRequest {
                schedule_intent_id: request.schedule_intent_id,
                now: parse_rfc3339(&request.now).map_err(map_stewardship_error)?,
            })
            .await
            .map_err(map_stewardship_error)?
            .map(map_schedule_run_preview_snapshot);
        Ok(tonic::Response::new(PreviewScheduleReply { preview }))
    }

    async fn approve_schedule_intent(
        &self,
        request: tonic::Request<ApproveScheduleIntentRequest>,
    ) -> Result<tonic::Response<ApproveScheduleIntentReply>, tonic::Status> {
        let request = request.into_inner();
        let intent = self
            .app
            .stewardship()
            .approve_schedule_intent(&request.schedule_intent_id, request.review_note)
            .await
            .map_err(map_stewardship_error)?
            .map(map_schedule_intent_snapshot);
        Ok(tonic::Response::new(ApproveScheduleIntentReply { intent }))
    }

    async fn cancel_schedule_intent(
        &self,
        request: tonic::Request<CancelScheduleIntentRequest>,
    ) -> Result<tonic::Response<CancelScheduleIntentReply>, tonic::Status> {
        let request = request.into_inner();
        let intent = self
            .app
            .stewardship()
            .cancel_schedule_intent(&request.schedule_intent_id, request.reason)
            .await
            .map_err(map_stewardship_error)?
            .map(map_schedule_intent_snapshot);
        Ok(tonic::Response::new(CancelScheduleIntentReply { intent }))
    }

    async fn reject_schedule_intent(
        &self,
        request: tonic::Request<RejectScheduleIntentRequest>,
    ) -> Result<tonic::Response<RejectScheduleIntentReply>, tonic::Status> {
        let request = request.into_inner();
        let intent = self
            .app
            .stewardship()
            .reject_schedule_intent(zen_agent_app::RejectScheduleIntentRequest {
                schedule_intent_id: request.schedule_intent_id,
                review_note: request.review_note,
            })
            .await
            .map_err(map_stewardship_error)?
            .map(map_schedule_intent_snapshot);
        Ok(tonic::Response::new(RejectScheduleIntentReply { intent }))
    }

    async fn activate_schedule_intent(
        &self,
        request: tonic::Request<ActivateScheduleIntentRequest>,
    ) -> Result<tonic::Response<ActivateScheduleIntentReply>, tonic::Status> {
        let request = request.into_inner();
        let result = self
            .app
            .stewardship()
            .activate_schedule_intent(zen_agent_app::ActivateScheduleIntentRequest {
                schedule_intent_id: request.schedule_intent_id,
                operator_note: request.operator_note,
            })
            .await
            .map_err(map_stewardship_error)?;
        Ok(tonic::Response::new(ActivateScheduleIntentReply {
            intent: Some(map_schedule_intent_snapshot(result.schedule_intent)),
            follow_up_task_id: result.follow_up_task_id,
            watch_trigger_id: result.watch_trigger_id,
            created: result.created,
        }))
    }

    async fn pause_recurring_trigger(
        &self,
        request: tonic::Request<PauseRecurringTriggerRequest>,
    ) -> Result<tonic::Response<PauseRecurringTriggerReply>, tonic::Status> {
        let request = request.into_inner();
        let trigger = self
            .app
            .stewardship()
            .pause_recurring_trigger(zen_agent_app::PauseRecurringTriggerRequest {
                watch_trigger_id: request.watch_trigger_id,
                reason: request.reason,
            })
            .await
            .map_err(map_stewardship_error)?
            .map(map_watch_trigger_snapshot);
        Ok(tonic::Response::new(PauseRecurringTriggerReply { trigger }))
    }

    async fn resume_recurring_trigger(
        &self,
        request: tonic::Request<ResumeRecurringTriggerRequest>,
    ) -> Result<tonic::Response<ResumeRecurringTriggerReply>, tonic::Status> {
        let request = request.into_inner();
        let trigger = self
            .app
            .stewardship()
            .resume_recurring_trigger(zen_agent_app::ResumeRecurringTriggerRequest {
                watch_trigger_id: request.watch_trigger_id,
                reason: request.reason,
            })
            .await
            .map_err(map_stewardship_error)?
            .map(map_watch_trigger_snapshot);
        Ok(tonic::Response::new(ResumeRecurringTriggerReply {
            trigger,
        }))
    }

    async fn cancel_recurring_trigger(
        &self,
        request: tonic::Request<CancelRecurringTriggerRequest>,
    ) -> Result<tonic::Response<CancelRecurringTriggerReply>, tonic::Status> {
        let request = request.into_inner();
        let trigger = self
            .app
            .stewardship()
            .cancel_recurring_trigger(zen_agent_app::CancelRecurringTriggerRequest {
                watch_trigger_id: request.watch_trigger_id,
                reason: request.reason,
            })
            .await
            .map_err(map_stewardship_error)?
            .map(map_watch_trigger_snapshot);
        Ok(tonic::Response::new(CancelRecurringTriggerReply {
            trigger,
        }))
    }

    async fn list_upcoming_schedules(
        &self,
        request: tonic::Request<ListUpcomingSchedulesRequest>,
    ) -> Result<tonic::Response<ListUpcomingSchedulesReply>, tonic::Status> {
        let request = request.into_inner();
        let previews = self
            .app
            .stewardship()
            .list_upcoming_schedules(zen_agent_app::ListUpcomingSchedulesRequest {
                workspace_id: if request.workspace_id.is_empty() {
                    "default".to_owned()
                } else {
                    request.workspace_id
                },
                now: parse_rfc3339(&request.now).map_err(map_stewardship_error)?,
                limit: limit_or_default(request.limit, 20),
            })
            .await
            .map_err(map_stewardship_error)?
            .into_iter()
            .map(map_schedule_run_preview_snapshot)
            .collect();
        Ok(tonic::Response::new(ListUpcomingSchedulesReply {
            previews,
        }))
    }

    async fn evaluate_follow_up_triggers(
        &self,
        request: tonic::Request<EvaluateFollowUpTriggersRequest>,
    ) -> Result<tonic::Response<EvaluateFollowUpTriggersReply>, tonic::Status> {
        let result = self
            .app
            .stewardship()
            .evaluate_follow_up_triggers(
                OffsetDateTime::now_utc(),
                limit_or_default(request.into_inner().limit, 20),
            )
            .await
            .map_err(map_stewardship_error)?;
        Ok(tonic::Response::new(EvaluateFollowUpTriggersReply {
            fired_trigger_count: result.fired_trigger_count as u64,
            ready_follow_up_count: result.ready_follow_up_count as u64,
            rescheduled_trigger_count: result.rescheduled_trigger_count as u64,
            skipped_trigger_count: result.skipped_trigger_count as u64,
            gated_trigger_count: result.gated_trigger_count as u64,
            degraded_trigger_count: result.degraded_trigger_count as u64,
        }))
    }

    async fn execute_scheduled_automation_runs(
        &self,
        request: tonic::Request<ExecuteScheduledAutomationRunsRequest>,
    ) -> Result<tonic::Response<ExecuteScheduledAutomationRunsReply>, tonic::Status> {
        let request = request.into_inner();
        let result = self
            .app
            .stewardship()
            .execute_scheduled_automation_runs(
                zen_agent_app::ExecuteScheduledAutomationRunsRequest {
                    workspace_id: if request.workspace_id.is_empty() {
                        "default".to_owned()
                    } else {
                        request.workspace_id
                    },
                    now: OffsetDateTime::now_utc(),
                    limit: limit_or_default(request.limit, 20),
                },
            )
            .await
            .map_err(map_stewardship_error)?;
        Ok(tonic::Response::new(ExecuteScheduledAutomationRunsReply {
            inspected_count: result.inspected_count as u64,
            observed_count: result.observed_count as u64,
            draft_created_count: result.draft_created_count as u64,
            approval_created_count: result.approval_created_count as u64,
            delivery_queued_count: result.delivery_queued_count as u64,
            tool_executed_count: result.tool_executed_count as u64,
            blocked_count: result.blocked_count as u64,
            degraded_count: result.degraded_count as u64,
            deduped_count: result.deduped_count as u64,
            missed_count: result.missed_count as u64,
            retry_scheduled_count: result.retry_scheduled_count as u64,
        }))
    }

    async fn list_scheduled_automation_runs(
        &self,
        request: tonic::Request<ListScheduledAutomationRunsRequest>,
    ) -> Result<tonic::Response<ListScheduledAutomationRunsReply>, tonic::Status> {
        let request = request.into_inner();
        let runs = self
            .app
            .stewardship()
            .list_scheduled_automation_runs_for_goal(
                &request.goal_id,
                limit_or_default(request.limit, 20),
            )
            .await
            .map_err(map_stewardship_error)?
            .into_iter()
            .map(map_scheduled_automation_run_snapshot)
            .collect();
        Ok(tonic::Response::new(ListScheduledAutomationRunsReply {
            runs,
        }))
    }

    async fn manual_resume_follow_up(
        &self,
        request: tonic::Request<ManualResumeFollowUpRequest>,
    ) -> Result<tonic::Response<ManualResumeFollowUpReply>, tonic::Status> {
        let request = request.into_inner();
        let follow_up = self
            .app
            .stewardship()
            .manual_resume_follow_up(&request.follow_up_task_id, request.reason)
            .await
            .map_err(map_stewardship_error)?;
        Ok(tonic::Response::new(ManualResumeFollowUpReply {
            follow_up: Some(map_follow_up_snapshot(follow_up)),
        }))
    }

    async fn draft_resume_follow_up(
        &self,
        request: tonic::Request<DraftResumeFollowUpRequest>,
    ) -> Result<tonic::Response<DraftResumeFollowUpReply>, tonic::Status> {
        let request = request.into_inner();
        let draft = self
            .app
            .stewardship()
            .draft_resume_follow_up(zen_agent_app::DraftFollowUpResumeRequest {
                follow_up_task_id: request.follow_up_task_id,
                operator_reason: request.operator_reason,
            })
            .await
            .map_err(map_stewardship_error)?;
        Ok(tonic::Response::new(DraftResumeFollowUpReply {
            draft: Some(map_draft_follow_up_resume_snapshot(draft)),
        }))
    }

    async fn list_goal_memory_links(
        &self,
        request: tonic::Request<ListGoalMemoryLinksRequest>,
    ) -> Result<tonic::Response<ListGoalMemoryLinksReply>, tonic::Status> {
        let request = request.into_inner();
        let links = self
            .app
            .stewardship()
            .list_goal_memory_links(&request.goal_id, limit_or_default(request.limit, 20))
            .await
            .map_err(map_stewardship_error)?;
        Ok(tonic::Response::new(ListGoalMemoryLinksReply {
            links: links
                .into_iter()
                .map(map_goal_memory_link_snapshot)
                .collect(),
        }))
    }
}

#[tonic::async_trait]
impl AutonomyControl for ControlPlaneGrpc {
    async fn set_autonomy_level(
        &self,
        request: tonic::Request<SetAutonomyLevelRequest>,
    ) -> Result<tonic::Response<SetAutonomyLevelReply>, tonic::Status> {
        let request = request.into_inner();
        let level = self
            .app
            .autonomy()
            .set_workspace_autonomy_level(&request.workspace_id, &request.level)
            .await
            .map_err(map_app_service_error)?;
        Ok(tonic::Response::new(SetAutonomyLevelReply {
            level: Some(map_autonomy_level_snapshot(level)),
        }))
    }

    async fn get_autonomy_level(
        &self,
        request: tonic::Request<GetAutonomyLevelRequest>,
    ) -> Result<tonic::Response<GetAutonomyLevelReply>, tonic::Status> {
        let level = self
            .app
            .autonomy()
            .get_workspace_autonomy_level(&request.into_inner().workspace_id)
            .await
            .map_err(map_app_service_error)?;
        Ok(tonic::Response::new(GetAutonomyLevelReply {
            level: Some(map_autonomy_level_snapshot(level)),
        }))
    }

    async fn grant_delegation_scope(
        &self,
        request: tonic::Request<GrantDelegationScopeRequest>,
    ) -> Result<tonic::Response<GrantDelegationScopeReply>, tonic::Status> {
        let request = request.into_inner();
        let now = OffsetDateTime::now_utc();
        let starts_at = if request.starts_at.trim().is_empty() {
            now
        } else {
            parse_rfc3339(&request.starts_at).map_err(map_app_service_error)?
        };
        let expires_at = if request.expires_at.trim().is_empty() {
            now + time::Duration::hours(1)
        } else {
            parse_rfc3339(&request.expires_at).map_err(map_app_service_error)?
        };
        let scope = self
            .app
            .autonomy()
            .grant_delegation_scope(zen_agent_app::GrantDelegationScopeRequest {
                workspace_id: request.workspace_id,
                goal_id: request.goal_id,
                autonomy_level: request.autonomy_level,
                allowed_actions: request.allowed_actions,
                allowed_tools: request.allowed_tools,
                allowed_channels: request.allowed_channels,
                starts_at,
                expires_at,
                grant_reason: request.grant_reason,
            })
            .await
            .map_err(map_app_service_error)?;
        Ok(tonic::Response::new(GrantDelegationScopeReply {
            scope: Some(map_delegation_scope_snapshot(scope)),
        }))
    }

    async fn list_delegation_scopes(
        &self,
        request: tonic::Request<ListDelegationScopesRequest>,
    ) -> Result<tonic::Response<ListDelegationScopesReply>, tonic::Status> {
        let request = request.into_inner();
        let scopes = self
            .app
            .autonomy()
            .list_delegation_scopes(
                &request.workspace_id,
                (!request.state.is_empty()).then_some(request.state),
                limit_or_default(request.limit, 20),
            )
            .await
            .map_err(map_app_service_error)?;
        Ok(tonic::Response::new(ListDelegationScopesReply {
            scopes: scopes
                .into_iter()
                .map(map_delegation_scope_snapshot)
                .collect(),
        }))
    }

    async fn revoke_delegation_scope(
        &self,
        request: tonic::Request<RevokeDelegationScopeRequest>,
    ) -> Result<tonic::Response<RevokeDelegationScopeReply>, tonic::Status> {
        let request = request.into_inner();
        let scope = self
            .app
            .autonomy()
            .revoke_delegation_scope(&request.delegation_scope_id, request.reason)
            .await
            .map_err(map_app_service_error)?
            .map(map_delegation_scope_snapshot);
        Ok(tonic::Response::new(RevokeDelegationScopeReply { scope }))
    }

    async fn decide_autonomy(
        &self,
        request: tonic::Request<DecideAutonomyRequest>,
    ) -> Result<tonic::Response<DecideAutonomyReply>, tonic::Status> {
        let request = request.into_inner();
        let decision = self
            .app
            .autonomy()
            .decide_autonomy(AppAutonomyDecisionRequest {
                workspace_id: request.workspace_id,
                goal_id: (!request.goal_id.is_empty()).then_some(request.goal_id),
                session_id: (!request.session_id.is_empty()).then_some(request.session_id),
                action_kind: request.action_kind,
                channel_adapter_id: (!request.channel_adapter_id.is_empty())
                    .then_some(request.channel_adapter_id),
                tool_name: (!request.tool_name.is_empty()).then_some(request.tool_name),
                reason: request.reason,
            })
            .await
            .map_err(map_app_service_error)?;
        Ok(tonic::Response::new(DecideAutonomyReply {
            decision: Some(map_autonomy_decision_snapshot(decision)),
        }))
    }

    async fn list_autonomy_audit_events(
        &self,
        request: tonic::Request<ListAutonomyAuditEventsRequest>,
    ) -> Result<tonic::Response<ListAutonomyAuditEventsReply>, tonic::Status> {
        let request = request.into_inner();
        let events = self
            .app
            .autonomy()
            .list_autonomy_audit_events(&request.workspace_id, limit_or_default(request.limit, 20))
            .await
            .map_err(map_app_service_error)?;
        Ok(tonic::Response::new(ListAutonomyAuditEventsReply {
            events: events
                .into_iter()
                .map(map_autonomy_audit_event_snapshot)
                .collect(),
        }))
    }
}

#[tonic::async_trait]
impl ProviderControl for ControlPlaneGrpc {
    async fn get_provider_status(
        &self,
        _request: tonic::Request<GetProviderStatusRequest>,
    ) -> Result<tonic::Response<GetProviderStatusReply>, tonic::Status> {
        Ok(tonic::Response::new(GetProviderStatusReply {
            status: Some(self.provider_status_snapshot().await?),
        }))
    }

    async fn list_models(
        &self,
        _request: tonic::Request<ListModelsRequest>,
    ) -> Result<tonic::Response<ListModelsReply>, tonic::Status> {
        let status = self.active_provider_status().await?;
        Ok(tonic::Response::new(ListModelsReply {
            active_model: status.active_model,
            models: status
                .models
                .into_iter()
                .map(map_model_descriptor)
                .collect(),
        }))
    }

    async fn switch_model(
        &self,
        request: tonic::Request<SwitchModelRequest>,
    ) -> Result<tonic::Response<SwitchModelReply>, tonic::Status> {
        if let Some(actor) = self.resource_actor(&request)? {
            self.team_resources()
                .require_admin(&actor)
                .await
                .map_err(team_resource_error)?;
        }
        let requested_model = request.into_inner().model;
        let current_profile = self
            .provider_profiles
            .get_active_provider_profile()
            .await
            .map_err(internal_error)?;
        let current_status = current_profile
            .as_ref()
            .map(resolved_status_from_provider_profile)
            .unwrap_or(self.provider_status()?);
        let selected = current_status
            .models
            .iter()
            .find(|entry| entry.model == requested_model)
            .cloned()
            .ok_or_else(|| tonic::Status::invalid_argument("requested model is not configured"))?;
        let mut next_status = if let Some(profile) = current_profile {
            self.provider_profiles
                .switch_active_model(SwitchActiveModelRequest {
                    profile_name: profile.profile_name,
                    model: requested_model,
                })
                .await
                .map_err(|error| {
                    tonic::Status::invalid_argument(format!(
                        "requested model is not configured: {error}"
                    ))
                })?
                .map(|profile| resolved_status_from_provider_profile(&profile))
                .ok_or_else(|| tonic::Status::not_found("active provider profile not found"))?
        } else {
            resolve_switched_provider_status(&current_status, &selected)
        };
        apply_service_reliability_timeouts(&mut next_status, &self.provider_state.reliability);
        let next_model =
            build_chat_model_from_provider_status(&next_status).map_err(internal_error)?;
        {
            let mut model = self
                .provider_state
                .inner
                .write()
                .map_err(|_| tonic::Status::internal("chat model lock poisoned"))?;
            *model = next_model;
        }
        {
            let mut status = self
                .provider_state
                .status
                .write()
                .map_err(|_| tonic::Status::internal("provider status lock poisoned"))?;
            *status = next_status.clone();
        }

        Ok(tonic::Response::new(SwitchModelReply {
            status: Some(map_provider_status_snapshot(
                next_status,
                self.active_runtime_implementation()?,
                None,
            )),
            previous_model: current_status.active_model,
        }))
    }

    async fn list_provider_profiles(
        &self,
        _request: tonic::Request<ListProviderProfilesRequest>,
    ) -> Result<tonic::Response<ListProviderProfilesReply>, tonic::Status> {
        let profiles = self
            .provider_profiles
            .list_provider_profiles()
            .await
            .map_err(internal_error)?;
        let active_profile_name = self
            .provider_profiles
            .get_active_provider_profile()
            .await
            .map_err(internal_error)?
            .map(|profile| profile.profile_name.as_str().to_owned())
            .unwrap_or_default();
        Ok(tonic::Response::new(ListProviderProfilesReply {
            active_profile_name,
            profiles: map_provider_profile_snapshots_with_latest(
                &self.provider_profiles,
                &profiles,
            )
            .await
            .map_err(internal_error)?,
        }))
    }

    async fn create_provider_profile(
        &self,
        request: tonic::Request<CreateProviderProfileRequest>,
    ) -> Result<tonic::Response<CreateProviderProfileReply>, tonic::Status> {
        let profile = provider_profile_from_json(&request.into_inner().profile_json)
            .map_err(|error| tonic::Status::invalid_argument(error.to_string()))?;
        let profile = self
            .provider_profiles
            .upsert_provider_profile(profile)
            .await
            .map_err(internal_error)?;
        Ok(tonic::Response::new(CreateProviderProfileReply {
            profile: Some(
                map_provider_profile_snapshot_with_latest(&self.provider_profiles, &profile)
                    .await
                    .map_err(internal_error)?,
            ),
        }))
    }

    async fn switch_provider_profile(
        &self,
        request: tonic::Request<SwitchProviderProfileRequest>,
    ) -> Result<tonic::Response<SwitchProviderProfileReply>, tonic::Status> {
        if let Some(actor) = self.resource_actor(&request)? {
            self.team_resources()
                .require_admin(&actor)
                .await
                .map_err(team_resource_error)?;
        }
        let previous_profile_name = self
            .provider_profiles
            .get_active_provider_profile()
            .await
            .map_err(internal_error)?
            .map(|profile| profile.profile_name.as_str().to_owned())
            .unwrap_or_default();
        let profile_name = ProviderProfileName::new(request.into_inner().profile_name)
            .map_err(|error| tonic::Status::invalid_argument(error.to_string()))?;
        let profile = self
            .provider_profiles
            .switch_active_provider_profile(SwitchActiveProfileRequest { profile_name })
            .await
            .map_err(internal_error)?
            .ok_or_else(|| tonic::Status::not_found("provider profile not found"))?;
        let mut next_status = resolved_status_from_provider_profile(&profile);
        apply_service_reliability_timeouts(&mut next_status, &self.provider_state.reliability);
        let next_model =
            build_chat_model_from_provider_status(&next_status).map_err(internal_error)?;
        {
            let mut model = self
                .provider_state
                .inner
                .write()
                .map_err(|_| tonic::Status::internal("chat model lock poisoned"))?;
            *model = next_model;
        }
        {
            let mut status = self
                .provider_state
                .status
                .write()
                .map_err(|_| tonic::Status::internal("provider status lock poisoned"))?;
            *status = next_status;
        }

        Ok(tonic::Response::new(SwitchProviderProfileReply {
            profile: Some(
                map_provider_profile_snapshot_with_latest(&self.provider_profiles, &profile)
                    .await
                    .map_err(internal_error)?,
            ),
            previous_profile_name,
        }))
    }

    async fn check_provider_profile(
        &self,
        request: tonic::Request<CheckProviderProfileRequest>,
    ) -> Result<tonic::Response<CheckProviderProfileReply>, tonic::Status> {
        let request = request.into_inner();
        let evidence = zen_agent_app::run_provider_check(
            Arc::new(self.provider_profiles.clone()),
            Arc::new(self.provider_profiles.clone()),
            Arc::new(AnthropicProviderCheckRunner),
            AppProviderCheckRequest {
                profile_name: request.profile_name,
            },
        )
        .await
        .map_err(internal_error)?;

        Ok(tonic::Response::new(CheckProviderProfileReply {
            evidence: Some(map_provider_check_evidence_snapshot(evidence)),
        }))
    }
}

#[tonic::async_trait]
impl ApprovalControl for ControlPlaneGrpc {
    async fn get_approval_decision_summary(
        &self,
        request: tonic::Request<zen_agent_proto::control::GetApprovalDecisionSummaryRequest>,
    ) -> Result<tonic::Response<zen_agent_proto::control::GetApprovalDecisionSummaryReply>, tonic::Status> {
        let actor = self.resource_actor(&request)?
            .ok_or_else(|| tonic::Status::unauthenticated("team actor required"))?;
        let summary = self.app.task().get_approval_decision_summary(
            request.into_inner().approval_request_id, actor,
        ).await.map_err(map_approval_error)?;
        Ok(tonic::Response::new(zen_agent_proto::control::GetApprovalDecisionSummaryReply {
            approval_request_id: summary.approval_request_id,
            approval_state: summary.approval_state,
            approver_route: summary.approver_route,
            target_project_id: summary.target_project_id,
            safe_action: summary.safe_action,
            argument_shape_json: summary.argument_shape_json,
            expires_at: summary.expires_at,
            updated_at: summary.updated_at,
        }))
    }

    async fn respond_approval(
        &self,
        request: tonic::Request<RespondApprovalRequest>,
    ) -> Result<tonic::Response<RespondApprovalReply>, tonic::Status> {
        let observed_peer = request
            .extensions()
            .get::<tonic::transport::server::TcpConnectInfo>()
            .and_then(|info| info.remote_addr);
        let ingress = if let Some(actor) = self.resource_actor(&request)? {
            // The approval application authorizes this single decision route.
            // A project reviewer never needs access to the owner's private Task.
            zen_agent_app::TrustedIngressContext::remote_http()
                .with_actor(actor)
                .map_err(internal_error)?
        } else {
            zen_agent_app::TrustedIngressContext::local_loopback_control_plane(
                self.control_plane_listener,
                observed_peer,
            )
            .unwrap_or_else(|_| zen_agent_app::TrustedIngressContext::unclassified_control_plane())
        };
        let request = request.into_inner();
        let requested_scope = parse_requested_approval_scope(request.approval_scope)?;
        let app = self.app.clone();
        // Approval resolution also runs the accepted tool/model continuation.
        // Own it independently of this RPC: a client deadline or disconnect must
        // not drop execution after the decision has already been persisted.
        // Awaiting the handle preserves terminal replies for connected callers;
        // dropping the handle leaves the server-owned operation running.
        let reply = tokio::spawn(async move {
            let approval_request_id = request.approval_request_id;
            let result = app
                .task()
                .respond_approval_from_ingress(
                    approval_request_id.clone(),
                    request.decision,
                    request.note,
                    zen_agent_app::RespondApprovalOptions {
                        expected_updated_at: None,
                        remember_for_profile: request.remember_for_profile,
                        requested_scope,
                        session_id: optional_non_blank(request.session_id),
                        turn_id: optional_non_blank(request.turn_id),
                        tool_call_id: optional_non_blank(request.tool_call_id),
                        request_id: optional_non_blank(request.request_id),
                    },
                    ingress,
                )
                .await;
            if result.is_err() {
                tracing::warn!(
                    %approval_request_id,
                    reason_code = "approval.continuation_failed",
                    "approval operation ended with an error"
                );
            }
            result
        })
        .await
        .map_err(|_| tonic::Status::internal("approval.continuation_worker_failed"))?
        .map_err(map_approval_error)?;

        Ok(tonic::Response::new(RespondApprovalReply {
            approval_request_id: reply.approval_request_id,
            approval_state: reply.approval_state,
            task_id: reply.task_id,
            task_lifecycle_state: reply.task_lifecycle_state,
            session_id: reply.session_id,
            turn_id: reply.turn_id,
            tool_call_id: reply.tool_call_id,
            request_id: reply.request_id,
            effective_scope: approval_scope_to_proto(reply.effective_scope),
        }))
    }

    async fn list_remembered_approvals(
        &self,
        _request: tonic::Request<ListRememberedApprovalsRequest>,
    ) -> Result<tonic::Response<ListRememberedApprovalsReply>, tonic::Status> {
        let decisions = self
            .app
            .task()
            .list_remembered_approvals()
            .await
            .map_err(map_approval_error)?;
        Ok(tonic::Response::new(ListRememberedApprovalsReply {
            decisions: decisions
                .into_iter()
                .map(|decision| RememberedApprovalDecisionSnapshot {
                    remembered_approval_id: decision.remembered_approval_id,
                    profile_id: decision.profile_id,
                    pattern_key: decision.pattern_key,
                    decision: decision.decision,
                    note: decision.note,
                    created_at: decision.created_at,
                })
                .collect(),
        }))
    }

    async fn revoke_remembered_approval(
        &self,
        request: tonic::Request<RevokeRememberedApprovalRequest>,
    ) -> Result<tonic::Response<RevokeRememberedApprovalReply>, tonic::Status> {
        let revoked = self
            .app
            .task()
            .revoke_remembered_approval(request.into_inner().remembered_approval_id)
            .await
            .map_err(map_approval_error)?;
        Ok(tonic::Response::new(RevokeRememberedApprovalReply {
            revoked,
        }))
    }
}

#[tonic::async_trait]
impl ProfileControl for ControlPlaneGrpc {
    async fn list_profile_facts(
        &self,
        request: tonic::Request<ListProfileFactsRequest>,
    ) -> Result<tonic::Response<ListProfileFactsReply>, tonic::Status> {
        let request = request.into_inner();
        let state = if request.state.is_empty() {
            None
        } else {
            Some(request.state)
        };
        let facts = self
            .app
            .learning()
            .list_profile_facts(state, request.limit as usize)
            .await
            .map_err(internal_error)?;
        Ok(tonic::Response::new(ListProfileFactsReply {
            facts: facts.into_iter().map(map_profile_fact_snapshot).collect(),
        }))
    }

    async fn get_profile_fact(
        &self,
        request: tonic::Request<GetProfileFactRequest>,
    ) -> Result<tonic::Response<GetProfileFactReply>, tonic::Status> {
        let fact = self
            .app
            .learning()
            .get_profile_fact(request.into_inner().profile_fact_id)
            .await
            .map_err(internal_error)?;
        Ok(tonic::Response::new(GetProfileFactReply {
            fact: fact.map(map_profile_fact_snapshot),
        }))
    }

    async fn explain_profile_fact(
        &self,
        request: tonic::Request<ExplainProfileFactRequest>,
    ) -> Result<tonic::Response<ExplainProfileFactReply>, tonic::Status> {
        let profile_fact_id = request.into_inner().profile_fact_id;
        let fact = self
            .app
            .learning()
            .get_profile_fact(profile_fact_id.clone())
            .await
            .map_err(internal_error)?;
        let Some(fact) = fact else {
            return Err(tonic::Status::not_found("profile fact not found"));
        };
        Ok(tonic::Response::new(ExplainProfileFactReply {
            profile_fact_id,
            explanation: fact.explanation,
            source_experience_ids: fact.source_experience_ids,
        }))
    }

    async fn disable_profile_fact(
        &self,
        request: tonic::Request<DisableProfileFactRequest>,
    ) -> Result<tonic::Response<DisableProfileFactReply>, tonic::Status> {
        let request = request.into_inner();
        let fact = self
            .app
            .learning()
            .disable_profile_fact(request.profile_fact_id, request.reason)
            .await
            .map_err(internal_error)?;
        Ok(tonic::Response::new(DisableProfileFactReply {
            fact: fact.map(map_profile_fact_snapshot),
        }))
    }

    async fn reset_profile_facts(
        &self,
        _request: tonic::Request<ResetProfileFactsRequest>,
    ) -> Result<tonic::Response<ResetProfileFactsReply>, tonic::Status> {
        let reset_count = self
            .app
            .learning()
            .reset_profile_facts()
            .await
            .map_err(internal_error)?;
        Ok(tonic::Response::new(ResetProfileFactsReply { reset_count }))
    }
}

#[tonic::async_trait]
impl SkillLifecycleControl for ControlPlaneGrpc {
    async fn import_skill_candidate(
        &self,
        request: tonic::Request<ImportSkillCandidateRequest>,
    ) -> Result<tonic::Response<ImportSkillCandidateReply>, tonic::Status> {
        let request = request.into_inner();
        let entry = self
            .app
            .learning()
            .import_skill_candidate(request.skill_candidate_id, request.operator_note)
            .await
            .map_err(internal_error)?;
        Ok(tonic::Response::new(ImportSkillCandidateReply {
            entry: entry.map(map_skill_registry_entry_snapshot),
        }))
    }

    async fn import_skill_package(
        &self,
        request: tonic::Request<ImportSkillPackageRequest>,
    ) -> Result<tonic::Response<ImportSkillPackageReply>, tonic::Status> {
        let request = request.into_inner();
        let entry = self
            .app
            .learning()
            .import_filesystem_skill_package(request.skill_name, request.operator_note)
            .await
            .map_err(map_skill_lifecycle_error)?;
        Ok(tonic::Response::new(ImportSkillPackageReply {
            entry: entry.map(map_skill_registry_entry_snapshot),
        }))
    }

    async fn export_skill_package(
        &self,
        request: tonic::Request<ExportSkillPackageRequest>,
    ) -> Result<tonic::Response<ExportSkillPackageReply>, tonic::Status> {
        let request = request.into_inner();
        let target_package_dir = if request.target_package_dir.is_empty() {
            None
        } else {
            Some(request.target_package_dir)
        };
        let export = self
            .app
            .learning()
            .export_active_skill_version(
                request.skill_registry_entry_id,
                target_package_dir,
                request.overwrite,
                request.operator_note,
            )
            .await
            .map_err(map_skill_lifecycle_error)?;
        Ok(tonic::Response::new(ExportSkillPackageReply {
            export: export.map(map_skill_package_export_snapshot),
        }))
    }

    async fn list_skill_registry_entries(
        &self,
        request: tonic::Request<ListSkillRegistryEntriesRequest>,
    ) -> Result<tonic::Response<ListSkillRegistryEntriesReply>, tonic::Status> {
        let request = request.into_inner();
        let state = if request.state.is_empty() {
            None
        } else {
            Some(request.state)
        };
        let entries = self
            .app
            .learning()
            .list_skill_registry_entries(state, request.limit as usize)
            .await
            .map_err(internal_error)?;
        Ok(tonic::Response::new(ListSkillRegistryEntriesReply {
            entries: entries
                .into_iter()
                .map(map_skill_registry_entry_snapshot)
                .collect(),
        }))
    }

    async fn activate_skill_version(
        &self,
        request: tonic::Request<ActivateSkillVersionRequest>,
    ) -> Result<tonic::Response<SkillRegistryEntryReply>, tonic::Status> {
        let request = request.into_inner();
        let entry = self
            .app
            .learning()
            .activate_skill_version(request.skill_registry_entry_id, request.skill_version_id)
            .await
            .map_err(internal_error)?;
        Ok(tonic::Response::new(SkillRegistryEntryReply {
            entry: entry.map(map_skill_registry_entry_snapshot),
        }))
    }

    async fn disable_skill_registry_entry(
        &self,
        request: tonic::Request<DisableSkillRegistryEntryRequest>,
    ) -> Result<tonic::Response<SkillRegistryEntryReply>, tonic::Status> {
        let entry = self
            .app
            .learning()
            .disable_skill_registry_entry(request.into_inner().skill_registry_entry_id)
            .await
            .map_err(internal_error)?;
        Ok(tonic::Response::new(SkillRegistryEntryReply {
            entry: entry.map(map_skill_registry_entry_snapshot),
        }))
    }

    async fn retire_skill_registry_entry(
        &self,
        request: tonic::Request<RetireSkillRegistryEntryRequest>,
    ) -> Result<tonic::Response<SkillRegistryEntryReply>, tonic::Status> {
        let entry = self
            .app
            .learning()
            .retire_skill_registry_entry(request.into_inner().skill_registry_entry_id)
            .await
            .map_err(internal_error)?;
        Ok(tonic::Response::new(SkillRegistryEntryReply {
            entry: entry.map(map_skill_registry_entry_snapshot),
        }))
    }

    async fn rollback_skill_registry_entry(
        &self,
        request: tonic::Request<RollbackSkillRegistryEntryRequest>,
    ) -> Result<tonic::Response<SkillRegistryEntryReply>, tonic::Status> {
        let request = request.into_inner();
        let entry = self
            .app
            .learning()
            .rollback_skill_registry_entry(
                request.skill_registry_entry_id,
                request.target_skill_version_id,
            )
            .await
            .map_err(internal_error)?;
        Ok(tonic::Response::new(SkillRegistryEntryReply {
            entry: entry.map(map_skill_registry_entry_snapshot),
        }))
    }
}

#[tonic::async_trait]
impl SkillCandidateControl for ControlPlaneGrpc {
    async fn list_skill_candidates(
        &self,
        request: tonic::Request<ListSkillCandidatesRequest>,
    ) -> Result<tonic::Response<ListSkillCandidatesReply>, tonic::Status> {
        let request = request.into_inner();
        let state = if request.state.is_empty() {
            None
        } else {
            Some(request.state)
        };
        let candidates = self
            .app
            .learning()
            .list_skill_candidates(state, request.limit as usize)
            .await
            .map_err(internal_error)?;
        Ok(tonic::Response::new(ListSkillCandidatesReply {
            candidates: candidates
                .into_iter()
                .map(map_skill_candidate_snapshot)
                .collect(),
        }))
    }

    async fn get_skill_candidate(
        &self,
        request: tonic::Request<GetSkillCandidateRequest>,
    ) -> Result<tonic::Response<GetSkillCandidateReply>, tonic::Status> {
        let candidate = self
            .app
            .learning()
            .get_skill_candidate(request.into_inner().skill_candidate_id)
            .await
            .map_err(internal_error)?;
        Ok(tonic::Response::new(GetSkillCandidateReply {
            candidate: candidate.map(map_skill_candidate_snapshot),
        }))
    }

    async fn review_skill_candidate(
        &self,
        request: tonic::Request<ReviewSkillCandidateRequest>,
    ) -> Result<tonic::Response<ReviewSkillCandidateReply>, tonic::Status> {
        let request = request.into_inner();
        let candidate = match request.decision.as_str() {
            "ACCEPTED" => {
                self.app
                    .learning()
                    .accept_skill_candidate(request.skill_candidate_id, request.operator_note)
                    .await
            }
            "REJECTED" => {
                self.app
                    .learning()
                    .reject_skill_candidate(request.skill_candidate_id, request.operator_note)
                    .await
            }
            "ARCHIVED" => {
                self.app
                    .learning()
                    .archive_skill_candidate(request.skill_candidate_id, request.operator_note)
                    .await
            }
            other => {
                return Err(tonic::Status::invalid_argument(format!(
                    "unsupported skill candidate review decision: {other}"
                )));
            }
        }
        .map_err(internal_error)?;
        Ok(tonic::Response::new(ReviewSkillCandidateReply {
            candidate: candidate.map(map_skill_candidate_snapshot),
        }))
    }
}

#[tonic::async_trait]
impl LearningIntentControl for ControlPlaneGrpc {
    async fn list_learning_intents(
        &self,
        request: tonic::Request<ListLearningIntentsRequest>,
    ) -> Result<tonic::Response<ListLearningIntentsReply>, tonic::Status> {
        let request = request.into_inner();
        let state = if request.state_filter.is_empty() {
            None
        } else {
            Some(request.state_filter)
        };
        let workspace_id = if request.workspace_id.is_empty() {
            "default".to_owned()
        } else {
            request.workspace_id
        };
        let intents = self
            .app
            .learning()
            .list_learning_intents(workspace_id, state, limit_or_default(request.limit, 20))
            .await
            .map_err(internal_error)?;
        Ok(tonic::Response::new(ListLearningIntentsReply {
            intents: intents
                .into_iter()
                .map(map_learning_intent_snapshot)
                .collect(),
        }))
    }

    async fn review_learning_intent(
        &self,
        request: tonic::Request<ReviewLearningIntentRequest>,
    ) -> Result<tonic::Response<ReviewLearningIntentReply>, tonic::Status> {
        let request = request.into_inner();
        let intent = self
            .app
            .learning()
            .review_learning_intent(
                request.learning_intent_id,
                request.decision,
                request.reviewed_by,
                request.review_note,
            )
            .await
            .map_err(internal_error)?;
        Ok(tonic::Response::new(ReviewLearningIntentReply {
            intent: intent.map(map_learning_intent_snapshot),
        }))
    }

    async fn route_learning_intent(
        &self,
        request: tonic::Request<RouteLearningIntentRequest>,
    ) -> Result<tonic::Response<RouteLearningIntentReply>, tonic::Status> {
        let request = request.into_inner();
        let intent = self
            .app
            .learning()
            .route_learning_intent(
                request.learning_intent_id,
                request.operator_id,
                request.route_note,
            )
            .await
            .map_err(internal_error)?;
        Ok(tonic::Response::new(RouteLearningIntentReply {
            intent: intent.map(map_learning_intent_snapshot),
        }))
    }
}

#[tonic::async_trait]
impl SessionControl for ControlPlaneGrpc {
    type WatchSessionEventsStream =
        Pin<Box<dyn Stream<Item = Result<WatchSessionEventsReply, tonic::Status>> + Send>>;

    async fn get_session_shell(
        &self,
        _request: tonic::Request<GetSessionShellRequest>,
    ) -> Result<tonic::Response<GetSessionShellReply>, tonic::Status> {
        let shell = self.shell.session_shell();
        Ok(tonic::Response::new(GetSessionShellReply {
            service_name: shell.service_name,
            phase: shell.phase,
            session_store_ready: shell.session_store_ready,
            supported_rpcs: shell.supported_rpcs,
        }))
    }

    async fn start_session(
        &self,
        request: tonic::Request<StartSessionRequest>,
    ) -> Result<tonic::Response<StartSessionReply>, tonic::Status> {
        let actor = self.resource_actor(&request)?;
        let working_directory = request.into_inner().working_directory;
        if let Some(actor) = actor {
            let workspace = self
                .team_ingress
                .workspace_files
                .as_ref()
                .ok_or_else(|| tonic::Status::unavailable("workspace unavailable"))?;
            let record = workspace
                .create_session(
                    &actor,
                    None,
                    (!working_directory.is_empty())
                        .then(|| PathBuf::from(working_directory))
                        .as_deref(),
                )
                .await
                .map_err(team_resource_error)?;
            if workspace.session_containers_enabled() {
                workspace
                    .prepare_session(&actor, &record.session_id, &[])
                    .await
                    .map_err(team_resource_error)?;
            }
            return Ok(tonic::Response::new(StartSessionReply {
                session_id: record.session_id.0.to_string(),
                lifecycle_state: record.lifecycle_state.as_str().into(),
                workspace_id: record.workspace_id,
                runtime_event_count: 1,
                last_event_type: "SessionStarted".into(),
                authorization_root: record.authorization_root.to_string_lossy().into_owned(),
                working_directory: record.working_directory.to_string_lossy().into_owned(),
            }));
        }
        let snapshot = self
            .app
            .session()
            .start_session_with_input(zen_agent_app::StartSessionInput {
                requested_working_directory: if working_directory.is_empty() {
                    None
                } else {
                    Some(std::path::PathBuf::from(working_directory))
                },
            })
            .await
            .map_err(map_start_session_error)?;
        Ok(tonic::Response::new(StartSessionReply {
            session_id: snapshot.session_id,
            lifecycle_state: snapshot.lifecycle_state,
            workspace_id: snapshot.workspace_id,
            runtime_event_count: snapshot.runtime_event_count as u64,
            last_event_type: snapshot.last_event_type.unwrap_or_default(),
            authorization_root: snapshot.authorization_root.to_string_lossy().to_string(),
            working_directory: snapshot.working_directory.to_string_lossy().to_string(),
        }))
    }

    async fn validate_session_resource_path(
        &self,
        request: tonic::Request<ValidateSessionResourcePathRequest>,
    ) -> Result<tonic::Response<ValidateSessionResourcePathReply>, tonic::Status> {
        if let Some(actor) = self.resource_actor(&request)? {
            self.require_resource_session(&actor, &request.get_ref().session_id)
                .await?;
        }
        let request = request.into_inner();
        let session = self
            .app
            .session()
            .get_session(request.session_id)
            .await
            .map_err(|_| tonic::Status::not_found("session not found"))?
            .ok_or_else(|| tonic::Status::not_found("session not found"))?;
        let candidate = PathBuf::from(request.candidate_path);
        if !candidate.is_absolute() {
            return Err(tonic::Status::invalid_argument(
                "session.resource_path.must_be_absolute",
            ));
        }
        let authorization_root = std::fs::canonicalize(&session.authorization_root)
            .map_err(|_| tonic::Status::internal("session authorization root unavailable"))?;
        let canonical_path = std::fs::canonicalize(candidate).map_err(|_| {
            tonic::Status::invalid_argument("session.resource_path.canonicalization_failed")
        })?;
        if !canonical_path.starts_with(&authorization_root) {
            return Err(tonic::Status::invalid_argument(
                "session.resource_path.outside_authorization_root",
            ));
        }

        Ok(tonic::Response::new(ValidateSessionResourcePathReply {
            canonical_path: canonical_path.to_string_lossy().to_string(),
        }))
    }

    async fn get_session(
        &self,
        request: tonic::Request<GetSessionRequest>,
    ) -> Result<tonic::Response<GetSessionReply>, tonic::Status> {
        if let Some(actor) = self.resource_actor(&request)? {
            self.require_resource_session(&actor, &request.get_ref().session_id)
                .await?;
        }
        let snapshot = self
            .app
            .session()
            .get_session(request.into_inner().session_id)
            .await
            .map_err(internal_error)?;
        let Some(snapshot) = snapshot else {
            return Err(tonic::Status::not_found("session not found"));
        };
        Ok(tonic::Response::new(GetSessionReply {
            session_id: snapshot.session_id,
            lifecycle_state: snapshot.lifecycle_state,
            workspace_id: snapshot.workspace_id,
            runtime_event_count: snapshot.runtime_event_count as u64,
            last_event_type: snapshot.last_event_type.unwrap_or_default(),
            latest_task_id: snapshot.latest_task_id.unwrap_or_default(),
            latest_task_lifecycle_state: snapshot.latest_task_lifecycle_state.unwrap_or_default(),
            latest_approval_request_id: snapshot.latest_approval_request_id.unwrap_or_default(),
            latest_approval_request_state: snapshot
                .latest_approval_request_state
                .unwrap_or_default(),
            latest_background_job_id: snapshot.latest_background_job_id.unwrap_or_default(),
            latest_background_job_state: snapshot.latest_background_job_state.unwrap_or_default(),
            authorization_root: snapshot.authorization_root.to_string_lossy().to_string(),
            working_directory: snapshot.working_directory.to_string_lossy().to_string(),
        }))
    }

    async fn list_sessions(
        &self,
        request: tonic::Request<ListSessionsRequest>,
    ) -> Result<tonic::Response<ListSessionsReply>, tonic::Status> {
        let actor = self.resource_actor(&request)?;
        let request = request.into_inner();
        let status_filter =
            (!request.status_filter.trim().is_empty()).then_some(request.status_filter);
        let snapshot = if let Some(actor) = actor {
            let query = zen_agent_ports::SessionListQuery {
                limit: request.limit as usize,
                status_filter: status_filter
                    .as_deref()
                    .map(|v| match v.trim().to_ascii_uppercase().as_str() {
                        "IDLE" => Ok(zen_agent_domain::SessionLifecycleState::Idle),
                        "INTERRUPTED" => Ok(zen_agent_domain::SessionLifecycleState::Interrupted),
                        _ => Err(tonic::Status::invalid_argument("invalid status")),
                    })
                    .transpose()?,
            };
            let records = self
                .team_resources()
                .list_sessions(&actor, query, None)
                .await
                .map_err(team_resource_error)?;
            let mut items = Vec::with_capacity(records.len());
            for record in records {
                let snapshot = self
                    .app
                    .session()
                    .get_session(record.session_id.0.to_string())
                    .await
                    .map_err(team_resource_error)?
                    .ok_or_else(|| tonic::Status::not_found("resource not found"))?;
                items.push(zen_agent_app::SessionListItemSnapshot {
                    session_id: snapshot.session_id,
                    lifecycle_state: snapshot.lifecycle_state,
                    workspace_id: snapshot.workspace_id,
                    runtime_event_count: snapshot.runtime_event_count,
                    last_event_type: snapshot.last_event_type,
                    last_activity_at: record
                        .updated_at
                        .format(&time::format_description::well_known::Rfc3339)
                        .map_err(|_| tonic::Status::internal("resource unavailable"))?,
                    title_summary: String::new(),
                    authorization_root: snapshot.authorization_root,
                    working_directory: snapshot.working_directory,
                });
            }
            zen_agent_app::SessionListSnapshot { items }
        } else {
            self.app
                .session()
                .list_sessions(request.limit as usize, status_filter)
                .await
                .map_err(map_app_service_error)?
        };
        Ok(tonic::Response::new(ListSessionsReply {
            items: snapshot
                .items
                .into_iter()
                .map(|item| ListSessionItem {
                    session_id: item.session_id,
                    lifecycle_state: item.lifecycle_state,
                    workspace_id: item.workspace_id,
                    runtime_event_count: item.runtime_event_count as u64,
                    last_event_type: item.last_event_type.unwrap_or_default(),
                    last_activity_at: item.last_activity_at,
                    title_summary: item.title_summary,
                    authorization_root: item.authorization_root.to_string_lossy().to_string(),
                    working_directory: item.working_directory.to_string_lossy().to_string(),
                })
                .collect(),
        }))
    }

    async fn submit_prompt(
        &self,
        request: tonic::Request<SubmitPromptRequest>,
    ) -> Result<tonic::Response<SubmitPromptReply>, tonic::Status> {
        let observed_peer = request
            .extensions()
            .get::<tonic::transport::server::TcpConnectInfo>()
            .and_then(|info| info.remote_addr);
        let ingress = if let Some(actor) = self.resource_actor(&request)? {
            self.require_resource_session(&actor, &request.get_ref().session_id)
                .await?;
            zen_agent_app::TrustedIngressContext::remote_http()
                .with_actor(actor)
                .map_err(internal_error)?
        } else {
            zen_agent_app::TrustedIngressContext::local_loopback_control_plane(
                self.control_plane_listener,
                observed_peer,
            )
            .unwrap_or_else(|_| zen_agent_app::TrustedIngressContext::unclassified_control_plane())
        };
        submit_prompt_with_ingress(self, request.into_inner(), ingress).await
    }

    async fn submit_acp_prompt(
        &self,
        request: tonic::Request<SubmitPromptRequest>,
    ) -> Result<tonic::Response<SubmitPromptReply>, tonic::Status> {
        submit_prompt_with_ingress(
            self,
            request.into_inner(),
            zen_agent_app::TrustedIngressContext::acp_bridge(),
        )
        .await
    }

    async fn interrupt_session(
        &self,
        request: tonic::Request<InterruptSessionRequest>,
    ) -> Result<tonic::Response<InterruptSessionReply>, tonic::Status> {
        let reply = self
            .app
            .session()
            .interrupt_session(request.into_inner().session_id)
            .await
            .map_err(map_app_service_error)?;

        Ok(tonic::Response::new(InterruptSessionReply {
            session_id: reply.session_id,
            lifecycle_state: reply.lifecycle_state,
            workspace_id: reply.workspace_id,
            runtime_event_count: reply.runtime_event_count as u64,
            last_event_type: reply.last_event_type.unwrap_or_default(),
            authorization_root: reply.authorization_root.to_string_lossy().to_string(),
            working_directory: reply.working_directory.to_string_lossy().to_string(),
        }))
    }

    async fn cancel_turn(
        &self,
        request: tonic::Request<CancelTurnRequest>,
    ) -> Result<tonic::Response<CancelTurnReply>, tonic::Status> {
        let request = request.into_inner();
        let reply = self
            .app
            .session()
            .cancel_turn(zen_agent_app::CancelTurnInput {
                session_id: request.session_id,
                turn_id: request.turn_id,
                reason: request.reason,
                request_id: request.request_id,
            })
            .await
            .map_err(map_cancel_turn_error)?;

        Ok(tonic::Response::new(CancelTurnReply {
            session_id: reply.session_id,
            turn_id: reply.turn_id,
            outcome: match reply.outcome {
                zen_agent_app::CancelTurnOutcome::Accepted => {
                    ProtoCancelTurnOutcome::Accepted as i32
                }
                zen_agent_app::CancelTurnOutcome::AlreadyCancelling => {
                    ProtoCancelTurnOutcome::AlreadyCancelling as i32
                }
                zen_agent_app::CancelTurnOutcome::AlreadyTerminal => {
                    ProtoCancelTurnOutcome::AlreadyTerminal as i32
                }
                zen_agent_app::CancelTurnOutcome::NotFound => {
                    ProtoCancelTurnOutcome::NotFound as i32
                }
            },
            terminal_state: reply.terminal_state.unwrap_or_default(),
            last_event_sequence: reply.last_event_sequence,
        }))
    }

    async fn resume_session(
        &self,
        request: tonic::Request<ResumeSessionRequest>,
    ) -> Result<tonic::Response<ResumeSessionReply>, tonic::Status> {
        let reply = self
            .app
            .session()
            .resume_session(request.into_inner().session_id)
            .await
            .map_err(map_app_service_error)?;

        Ok(tonic::Response::new(ResumeSessionReply {
            session_id: reply.session_id,
            lifecycle_state: reply.lifecycle_state,
            workspace_id: reply.workspace_id,
            runtime_event_count: reply.runtime_event_count as u64,
            last_event_type: reply.last_event_type.unwrap_or_default(),
            authorization_root: reply.authorization_root.to_string_lossy().to_string(),
            working_directory: reply.working_directory.to_string_lossy().to_string(),
        }))
    }

    async fn get_session_transcript(
        &self,
        request: tonic::Request<GetSessionTranscriptRequest>,
    ) -> Result<tonic::Response<GetSessionTranscriptReply>, tonic::Status> {
        if let Some(actor) = self.resource_actor(&request)? {
            self.require_resource_session(&actor, &request.get_ref().session_id)
                .await?;
        }
        let snapshot = self
            .app
            .session()
            .get_session_transcript(request.into_inner().session_id)
            .await
            .map_err(map_app_service_error)?;

        Ok(tonic::Response::new(GetSessionTranscriptReply {
            session_id: snapshot.session_id,
            items: snapshot
                .items
                .into_iter()
                .map(|item| TranscriptItem {
                    sequence_no: item.sequence_no as u64,
                    role: item.role,
                    text: item.text,
                    source_event_type: item.source_event_type,
                    recorded_at: item.recorded_at,
                })
                .collect(),
            runtime_event_count: snapshot.runtime_event_count as u64,
            last_event_type: snapshot.last_event_type.unwrap_or_default(),
        }))
    }

    async fn watch_session_events(
        &self,
        request: tonic::Request<WatchSessionEventsRequest>,
    ) -> Result<tonic::Response<Self::WatchSessionEventsStream>, tonic::Status> {
        let actor = self.resource_actor(&request)?;
        let stream_token = if actor.is_some() {
            let bearer = request.metadata().get("authorization").and_then(|v| v.to_str().ok())
                .and_then(|v| v.strip_prefix("Bearer "))
                .ok_or_else(|| tonic::Status::unauthenticated("invalid_token"))?;
            Some(crate::team_auth::TeamTokenHash(zen_agent_app::team_auth::credential_hash(bearer)))
        } else { None };
        if let Some(actor) = &actor {
            self.require_resource_session(actor, &request.get_ref().session_id)
                .await?;
        }
        let resource_store = self.provider_profiles.clone();
        let request = request.into_inner();
        let session_id = request.session_id;
        let after_sequence_no = request.after_sequence_no as i64;
        let requested_after_sequence_no = request.after_sequence_no;
        let replay_limit = if request.replay_limit == 0 {
            256usize
        } else {
            (request.replay_limit as usize).clamp(1, 512)
        };

        let snapshot = self
            .app
            .session()
            .get_session(session_id.clone())
            .await
            .map_err(map_app_service_error)?
            .ok_or_else(|| tonic::Status::not_found("session not found"))?;

        if requested_after_sequence_no > snapshot.runtime_event_count as u64 {
            let payload_json = format!(
                "{{\"requested_after_sequence_no\":{},\"latest_sequence_no\":{},\"reason\":\"requested cursor is beyond latest session runtime event\"}}",
                requested_after_sequence_no, snapshot.runtime_event_count
            );
            let reply = WatchSessionEventsReply {
                session_id,
                sequence_no: snapshot.runtime_event_count as u64,
                event_type: "WatchCursorOutOfRange".to_owned(),
                payload_json,
                recorded_at: OffsetDateTime::now_utc()
                    .format(&time::format_description::well_known::Rfc3339)
                    .map_err(|error| internal_error(error.into()))?,
                requested_after_sequence_no,
                latest_sequence_no: snapshot.runtime_event_count as u64,
                replay_kind: "CURSOR_OUT_OF_RANGE".to_owned(),
                stream_terminal: true,
            };
            return Ok(tonic::Response::new(
                Box::pin(tokio_stream::iter(vec![Ok(reply)])) as Self::WatchSessionEventsStream,
            ));
        }

        let runner = self.app.session_event_watch_runner();
        let (tx, rx) = mpsc::channel(16);

        tokio::spawn(async move {
            let mut last_seen = after_sequence_no;
            let mut caught_up_once = false;

            loop {
                if let Some(actor) = &actor {
                    if let Some(token) = &stream_token {
                        if token.require_current(&resource_store,actor).await.is_err() {
                            let _ = tx.send(Err(tonic::Status::unauthenticated("invalid_token"))).await;
                            return;
                        }
                    }
                    let resources = zen_agent_app::team_resources::TeamResourceService::new(
                        Arc::new(resource_store.clone()),
                    );
                    let id =
                        zen_agent_domain::SessionId(match uuid::Uuid::parse_str(&session_id) {
                            Ok(id) => id,
                            Err(_) => return,
                        });
                    if !resources
                        .get_session(actor, &id)
                        .await
                        .is_ok_and(|record| record.is_some())
                    {
                        let _ = tx
                            .send(Err(tonic::Status::permission_denied(
                                "resource not permitted",
                            )))
                            .await;
                        return;
                    }
                }
                let latest_sequence_no = match runner.get_session(session_id.clone()).await {
                    Ok(Some(session)) => session.runtime_event_count as u64,
                    Ok(None) => {
                        let _ = tx
                            .send(Err(tonic::Status::not_found("session not found")))
                            .await;
                        return;
                    }
                    Err(error) => {
                        let _ = tx.send(Err(map_app_service_error(error))).await;
                        return;
                    }
                };
                let events = if let Some(actor) = &actor {
                    let resources = zen_agent_app::team_resources::TeamResourceService::new(
                        Arc::new(resource_store.clone()),
                    );
                    let id = zen_agent_domain::SessionId(
                        uuid::Uuid::parse_str(&session_id).expect("validated session"),
                    );
                    resources
                        .events(actor, &id, last_seen, replay_limit)
                        .await
                        .and_then(|records| {
                            records
                                .into_iter()
                                .map(|record| {
                                    Ok(zen_agent_app::RuntimeEventDeltaSnapshot {
                                        sequence_no: record.sequence_no,
                                        event_kind: record.event_kind.as_str().into(),
                                        payload_json: record.payload_json,
                                        recorded_at: record.recorded_at.format(
                                            &time::format_description::well_known::Rfc3339,
                                        )?,
                                    })
                                })
                                .collect()
                        })
                } else {
                    runner
                        .list_runtime_events_after_bounded(
                            session_id.clone(),
                            last_seen,
                            replay_limit,
                        )
                        .await
                };
                match events {
                    Ok(events) => {
                        let had_events = !events.is_empty();
                        if !had_events {
                            caught_up_once = true;
                        }
                        for event in events {
                            last_seen = event.sequence_no;
                            let replay_kind = if caught_up_once { "LIVE" } else { "REPLAY" };
                            let Ok(permit) = tx.reserve().await else { return; };
                            if let (Some(actor),Some(token)) = (&actor,&stream_token) {
                                let resources = zen_agent_app::team_resources::TeamResourceService::new(Arc::new(resource_store.clone()));
                                let id = zen_agent_domain::SessionId(uuid::Uuid::parse_str(&session_id).expect("validated session"));
                                if token.require_current(&resource_store,actor).await.is_err()
                                    || !resources.get_session(actor,&id).await.is_ok_and(|s| s.is_some()) {
                                    permit.send(Err(tonic::Status::permission_denied("resource not permitted")));
                                    return;
                                }
                            }
                            permit.send(Ok(WatchSessionEventsReply {
                                    session_id: session_id.clone(),
                                    sequence_no: event.sequence_no as u64,
                                    event_type: event.event_kind,
                                    payload_json: event.payload_json,
                                    recorded_at: event.recorded_at,
                                    requested_after_sequence_no,
                                    latest_sequence_no,
                                    replay_kind: replay_kind.to_owned(),
                                    stream_terminal: false,
                                }));
                        }
                        if had_events && last_seen >= latest_sequence_no as i64 {
                            caught_up_once = true;
                        }
                    }
                    Err(error) => {
                        let _ = tx.send(Err(map_app_service_error(error))).await;
                        return;
                    }
                }

                sleep(Duration::from_millis(100)).await;
            }
        });

        Ok(tonic::Response::new(
            Box::pin(ReceiverStream::new(rx)) as Self::WatchSessionEventsStream
        ))
    }
}

#[tonic::async_trait]
impl MemoryEvidenceControl for ControlPlaneGrpc {
    async fn list_memory_evidence(
        &self,
        request: tonic::Request<ListMemoryEvidenceRequest>,
    ) -> Result<tonic::Response<ListMemoryEvidenceReply>, tonic::Status> {
        let request = request.into_inner();
        if request.workspace_id.trim().is_empty() {
            return Err(tonic::Status::invalid_argument("workspace_id is required"));
        }

        let limit = limit_or_default(request.limit, 20);
        let chunks = match request.scope.as_str() {
            "GOAL" => {
                if request.goal_id.trim().is_empty() {
                    return Err(tonic::Status::invalid_argument(
                        "goal_id is required for GOAL scope",
                    ));
                }
                let Some(goal) = self
                    .app
                    .stewardship()
                    .get_stewardship_goal(&request.goal_id)
                    .await
                    .map_err(map_stewardship_error)?
                else {
                    return Ok(tonic::Response::new(ListMemoryEvidenceReply {
                        chunks: Vec::new(),
                    }));
                };
                if goal.workspace_id != request.workspace_id {
                    return Err(tonic::Status::invalid_argument(
                        "goal does not belong to workspace_id",
                    ));
                }
                self.app
                    .memory()
                    .list_memory_evidence_for_goal(request.goal_id, limit)
                    .await
                    .map_err(map_app_service_error)?
            }
            "SESSION" => {
                if request.session_id.trim().is_empty() {
                    return Err(tonic::Status::invalid_argument(
                        "session_id is required for SESSION scope",
                    ));
                }
                let Some(session) = self
                    .app
                    .session()
                    .get_session(request.session_id.clone())
                    .await
                    .map_err(map_app_service_error)?
                else {
                    return Ok(tonic::Response::new(ListMemoryEvidenceReply {
                        chunks: Vec::new(),
                    }));
                };
                if session.workspace_id != request.workspace_id {
                    return Err(tonic::Status::invalid_argument(
                        "session does not belong to workspace_id",
                    ));
                }
                self.app
                    .memory()
                    .list_memory_evidence_for_session(request.session_id, limit)
                    .await
                    .map_err(map_app_service_error)?
            }
            "WORKSPACE" => self
                .app
                .memory()
                .list_memory_evidence_for_workspace(request.workspace_id, limit)
                .await
                .map_err(map_app_service_error)?,
            other => {
                return Err(tonic::Status::invalid_argument(format!(
                    "unsupported memory evidence scope: {other}"
                )));
            }
        };

        Ok(tonic::Response::new(ListMemoryEvidenceReply {
            chunks: chunks
                .into_iter()
                .map(map_memory_evidence_snapshot)
                .collect(),
        }))
    }

    async fn recall_memory_on_demand(
        &self,
        request: tonic::Request<RecallMemoryOnDemandRequest>,
    ) -> Result<tonic::Response<RecallMemoryOnDemandReply>, tonic::Status> {
        let request = request.into_inner();
        let projection = self
            .app
            .memory()
            .recall_memory_on_demand(zen_agent_app::MemoryOnDemandRecallInput {
                workspace_id: request.workspace_id,
                session_id: request.session_id,
                query_text: request.query_text,
                scopes: request.scopes,
                limit: request.limit as usize,
                min_score: request.min_score,
                char_budget: request.char_budget.unwrap_or(4096) as usize,
            })
            .await
            .map_err(map_app_service_error)?;

        Ok(tonic::Response::new(RecallMemoryOnDemandReply {
            state: projection.state,
            reason: projection.reason,
            summary: projection.summary,
            citations: projection
                .citations
                .into_iter()
                .map(map_memory_recall_citation_snapshot)
                .collect(),
            rendered_chars: projection.rendered_chars as u64,
            adapter_path: projection.adapter_path,
            candidate_count: projection.candidate_count,
            scored_count: projection.scored_count,
            post_min_score_count: projection.post_min_score_count,
            selected_count: projection.selected_count,
            zero_match_bucket: projection.zero_match_bucket,
            degraded_reason: projection.degraded_reason,
            top_result_breakdown: projection.top_result_breakdown,
        }))
    }

    async fn get_memory_quality(
        &self,
        request: tonic::Request<GetMemoryQualityRequest>,
    ) -> Result<tonic::Response<GetMemoryQualityReply>, tonic::Status> {
        let request = request.into_inner();
        if request.workspace_id.trim().is_empty() {
            return Err(tonic::Status::invalid_argument("workspace_id is required"));
        }

        let snapshot = self
            .app
            .memory()
            .inspect_memory_quality(&request.workspace_id)
            .await
            .map_err(map_app_service_error)?;

        Ok(tonic::Response::new(GetMemoryQualityReply {
            snapshot: Some(map_memory_quality_snapshot(snapshot)),
        }))
    }

    async fn list_memory_importance(
        &self,
        request: tonic::Request<ListMemoryImportanceRequest>,
    ) -> Result<tonic::Response<ListMemoryImportanceReply>, tonic::Status> {
        let request = request.into_inner();
        if request.workspace_id.trim().is_empty() {
            return Err(tonic::Status::invalid_argument("workspace_id is required"));
        }

        let review_state = request.review_state.trim().to_ascii_lowercase();
        let limit = if request.limit == 0 {
            20
        } else {
            request.limit
        };
        let records = self
            .app
            .memory()
            .list_latest_memory_importance(&request.workspace_id, limit)
            .await
            .map_err(map_app_service_error)?;
        let records = records
            .into_iter()
            .filter(|record| {
                review_state.is_empty() || record.review_state.as_str() == review_state.as_str()
            })
            .map(map_memory_importance_snapshot)
            .collect();

        Ok(tonic::Response::new(ListMemoryImportanceReply { records }))
    }

    async fn commit_memory_importance(
        &self,
        request: tonic::Request<CommitMemoryImportanceRequest>,
    ) -> Result<tonic::Response<CommitMemoryImportanceReply>, tonic::Status> {
        let request = request.into_inner();
        if request.workspace_id.trim().is_empty() {
            return Err(tonic::Status::invalid_argument("workspace_id is required"));
        }
        if request.memory_id.trim().is_empty() {
            return Err(tonic::Status::invalid_argument("memory_id is required"));
        }

        let record = self
            .app
            .memory()
            .commit_memory_importance(
                request.workspace_id,
                request.memory_id,
                request.operator_note,
            )
            .await
            .map_err(map_app_service_error)?;

        Ok(tonic::Response::new(CommitMemoryImportanceReply {
            record: Some(map_memory_importance_snapshot(record)),
        }))
    }

    async fn override_memory_importance(
        &self,
        request: tonic::Request<OverrideMemoryImportanceRequest>,
    ) -> Result<tonic::Response<OverrideMemoryImportanceReply>, tonic::Status> {
        let request = request.into_inner();
        if request.workspace_id.trim().is_empty() {
            return Err(tonic::Status::invalid_argument("workspace_id is required"));
        }
        if request.memory_id.trim().is_empty() {
            return Err(tonic::Status::invalid_argument("memory_id is required"));
        }
        let tag = parse_memory_importance_tag(&request.tag)?;
        let signal = memory_importance_signal_for_tag(tag);
        let record = self
            .app
            .memory()
            .override_memory_importance(
                request.workspace_id,
                request.memory_id,
                tag,
                signal,
                request.operator_note,
            )
            .await
            .map_err(map_app_service_error)?;

        Ok(tonic::Response::new(OverrideMemoryImportanceReply {
            record: Some(map_memory_importance_snapshot(record)),
        }))
    }
}

#[tonic::async_trait]
impl KnowledgeControl for ControlPlaneGrpc {
    async fn record_knowledge_feedback(
        &self,
        request: tonic::Request<zen_agent_proto::control::RecordKnowledgeFeedbackRequest>,
    ) -> Result<
        tonic::Response<zen_agent_proto::control::RecordKnowledgeFeedbackReply>,
        tonic::Status,
    > {
        crate::knowledge_feedback_rpc::record(&self.app, self.control_plane_listener, request).await
    }
    async fn get_knowledge_usage(
        &self,
        request: tonic::Request<zen_agent_proto::control::GetKnowledgeUsageRequest>,
    ) -> Result<tonic::Response<zen_agent_proto::control::GetKnowledgeUsageReply>, tonic::Status>
    {
        crate::knowledge_feedback_rpc::usage(&self.app, self.control_plane_listener, request).await
    }
    async fn list_knowledge_backends(
        &self,
        _request: tonic::Request<ListKnowledgeBackendsRequest>,
    ) -> Result<tonic::Response<ListKnowledgeBackendsReply>, tonic::Status> {
        let snapshot = self
            .app
            .list_knowledge_backends_for_operator()
            .await
            .map_err(map_knowledge_service_error)?;
        Ok(tonic::Response::new(ListKnowledgeBackendsReply {
            backends: snapshot
                .backends
                .into_iter()
                .map(map_knowledge_backend_snapshot)
                .collect(),
            sources: snapshot
                .sources
                .into_iter()
                .map(map_knowledge_source_snapshot)
                .collect(),
            invalid_sources: snapshot
                .invalid_sources
                .into_iter()
                .map(map_knowledge_source_snapshot)
                .collect(),
            validation_errors: snapshot
                .validation_errors
                .into_iter()
                .map(|error| KnowledgeValidationSnapshot {
                    backend_id: error.backend_id.map(|id| id.as_str().to_owned()),
                    reason_code: error.reason_code.as_str().to_owned(),
                    message: error.message.as_str().to_owned(),
                })
                .collect(),
        }))
    }

    async fn inspect_knowledge_backend(
        &self,
        request: tonic::Request<InspectKnowledgeBackendRequest>,
    ) -> Result<tonic::Response<InspectKnowledgeBackendReply>, tonic::Status> {
        let snapshot = self
            .app
            .inspect_knowledge_backend_for_operator(request.into_inner().backend_id)
            .await
            .map_err(map_knowledge_service_error)?;
        Ok(tonic::Response::new(InspectKnowledgeBackendReply {
            backend: Some(map_knowledge_backend_snapshot(snapshot)),
        }))
    }

    async fn check_knowledge_backend(
        &self,
        request: tonic::Request<CheckKnowledgeBackendRequest>,
    ) -> Result<tonic::Response<CheckKnowledgeBackendReply>, tonic::Status> {
        let snapshot = self
            .app
            .check_knowledge_backend_for_operator(request.into_inner().backend_id)
            .await
            .map_err(map_knowledge_service_error)?;
        Ok(tonic::Response::new(CheckKnowledgeBackendReply {
            evidence: Some(map_knowledge_check_evidence(snapshot.evidence)),
        }))
    }

    async fn search_knowledge(
        &self,
        request: tonic::Request<SearchKnowledgeRequest>,
    ) -> Result<tonic::Response<SearchKnowledgeReply>, tonic::Status> {
        let request = request.into_inner();
        let backend_ids = request
            .backend_ids
            .into_iter()
            .map(zen_agent_domain::KnowledgeBackendId::new)
            .collect::<std::result::Result<Vec<_>, _>>()
            .map_err(|_| tonic::Status::invalid_argument("knowledge.backend.invalid_config"))?;
        let source_ids = request
            .source_ids
            .into_iter()
            .map(zen_agent_domain::KnowledgeSourceId::new)
            .collect::<std::result::Result<Vec<_>, _>>()
            .map_err(|_| tonic::Status::invalid_argument("knowledge.backend.invalid_config"))?;
        let metadata_filter =
            zen_agent_domain::KnowledgeMetadata::try_from_iter(request.metadata_filter)
                .map_err(|_| tonic::Status::invalid_argument("knowledge.backend.invalid_config"))?;
        let timeout_ms = if request.timeout_ms == 0 {
            500
        } else {
            request.timeout_ms
        };
        if timeout_ms > 30_000 {
            return Err(tonic::Status::invalid_argument(
                "knowledge.backend.invalid_config",
            ));
        }
        let snapshot = self
            .app
            .search_knowledge_for_operator(zen_agent_app::KnowledgeOperatorSearchRequest {
                query_text: request.query_text,
                backend_ids,
                source_ids,
                metadata_filter,
                top_k: if request.top_k == 0 {
                    8
                } else {
                    request.top_k as usize
                },
                token_budget: if request.token_budget == 0 {
                    1_024
                } else {
                    request.token_budget as usize
                },
                deadline: OffsetDateTime::now_utc()
                    + time::Duration::milliseconds(timeout_ms as i64),
            })
            .await
            .map_err(map_knowledge_service_error)?;
        Ok(tonic::Response::new(SearchKnowledgeReply {
            hits: snapshot
                .hits
                .into_iter()
                .map(map_knowledge_hit_snapshot)
                .collect(),
            diagnostics: Some(map_knowledge_search_diagnostics(snapshot.diagnostics)),
        }))
    }
}

fn map_knowledge_service_error(error: zen_agent_app::KnowledgeServiceError) -> tonic::Status {
    let message = error.reason_code.as_str();
    match error.kind {
        zen_agent_app::KnowledgeServiceErrorKind::InvalidArgument => {
            tonic::Status::invalid_argument(message)
        }
        zen_agent_app::KnowledgeServiceErrorKind::NotFound
        | zen_agent_app::KnowledgeServiceErrorKind::SessionNotFound => {
            tonic::Status::not_found(message)
        }
        zen_agent_app::KnowledgeServiceErrorKind::RequiredBackendUnavailable
        | zen_agent_app::KnowledgeServiceErrorKind::CheckUnavailable => {
            tonic::Status::unavailable(message)
        }
        zen_agent_app::KnowledgeServiceErrorKind::Cancelled => tonic::Status::cancelled(message),
        zen_agent_app::KnowledgeServiceErrorKind::RegistryUnavailable
        | zen_agent_app::KnowledgeServiceErrorKind::PersistenceUnavailable => {
            tonic::Status::internal("knowledge.backend.failed")
        }
    }
}

fn map_knowledge_backend_snapshot(
    snapshot: zen_agent_app::KnowledgeBackendOperatorSnapshot,
) -> KnowledgeBackendSnapshot {
    let capabilities = snapshot.descriptor.capabilities;
    KnowledgeBackendSnapshot {
        backend_id: snapshot.backend_id.as_str().to_owned(),
        display_name: snapshot.descriptor.display_name,
        adapter_kind: snapshot.descriptor.adapter_kind,
        policy: Some(KnowledgeBackendPolicySnapshot {
            enabled: snapshot.descriptor.policy.enabled,
            required: snapshot.descriptor.policy.required,
            prompt_retrieval: match snapshot.descriptor.policy.prompt_retrieval {
                zen_agent_domain::KnowledgePromptRetrievalPolicy::Disabled => "disabled",
                zen_agent_domain::KnowledgePromptRetrievalPolicy::Automatic => "automatic",
            }
            .to_owned(),
        }),
        source_scope: match snapshot.descriptor.source_scope {
            zen_agent_domain::KnowledgeBackendSourceScope::Profile => "profile",
            zen_agent_domain::KnowledgeBackendSourceScope::Workspace => "workspace",
        }
        .to_owned(),
        location_label: snapshot.descriptor.location_label,
        allow_network: snapshot.descriptor.access_policy.allow_network,
        allow_local_process: snapshot.descriptor.access_policy.allow_local_process,
        capabilities: Some(KnowledgeBackendCapabilitiesSnapshot {
            keyword: capabilities.keyword,
            vector: capabilities.vector,
            hybrid: capabilities.hybrid,
            metadata_filter: capabilities.metadata_filter,
            fetch: capabilities.fetch,
            freshness: capabilities.freshness,
            citations: capabilities.citations,
            max_query_bytes: knowledge_u32(capabilities.max_query_bytes),
            max_top_k: knowledge_u32(capabilities.max_top_k),
            max_result_count: knowledge_u32(capabilities.max_result_count),
            max_result_bytes: knowledge_u32(capabilities.max_result_bytes),
        }),
        source: snapshot.source.map(map_knowledge_source_snapshot),
        latest_check: snapshot.latest_check.map(map_knowledge_check_evidence),
    }
}

fn map_knowledge_source_snapshot(
    source: zen_agent_app::KnowledgeOperatorSourceInput,
) -> KnowledgeConfigSourceSnapshot {
    KnowledgeConfigSourceSnapshot {
        backend_id: source.backend_id.map(|id| id.as_str().to_owned()),
        source_scope: match source.source_scope {
            zen_agent_domain::KnowledgeBackendSourceScope::Profile => "profile",
            zen_agent_domain::KnowledgeBackendSourceScope::Workspace => "workspace",
        }
        .to_owned(),
        source_label: source.source_label,
        state: source.state,
        final_source: source.final_source,
        shadowed_sources: source.shadowed_sources,
        enabled: source.enabled,
        required: source.required,
        prompt_retrieval: source.prompt_retrieval.map(|policy| {
            match policy {
                zen_agent_domain::KnowledgePromptRetrievalPolicy::Disabled => "disabled",
                zen_agent_domain::KnowledgePromptRetrievalPolicy::Automatic => "automatic",
            }
            .to_owned()
        }),
        reason_code: source.reason_code.as_str().to_owned(),
    }
}

fn map_knowledge_check_evidence(
    evidence: zen_agent_ports::KnowledgeCheckEvidence,
) -> KnowledgeCheckEvidenceSnapshot {
    KnowledgeCheckEvidenceSnapshot {
        backend_id: evidence.backend_id.as_str().to_owned(),
        state: match evidence.state {
            zen_agent_ports::KnowledgeCheckState::Ready => {
                KnowledgeCheckStateValue::KnowledgeCheckStateReady
            }
            zen_agent_ports::KnowledgeCheckState::Degraded => {
                KnowledgeCheckStateValue::KnowledgeCheckStateDegraded
            }
            zen_agent_ports::KnowledgeCheckState::Blocked => {
                KnowledgeCheckStateValue::KnowledgeCheckStateBlocked
            }
        } as i32,
        reason_code: evidence.reason_code.as_str().to_owned(),
        inspected_count: evidence.inspected_count,
        readable_count: evidence.readable_count,
        failure_count: evidence.failure_count,
        latency_bucket: match evidence.latency_bucket {
            zen_agent_ports::KnowledgeCheckLatencyBucket::Under10Ms => "under_10_ms",
            zen_agent_ports::KnowledgeCheckLatencyBucket::Under50Ms => "under_50_ms",
            zen_agent_ports::KnowledgeCheckLatencyBucket::Under200Ms => "under_200_ms",
            zen_agent_ports::KnowledgeCheckLatencyBucket::UnderOneSecond => "under_one_second",
            zen_agent_ports::KnowledgeCheckLatencyBucket::AtLeastOneSecond => "at_least_one_second",
        }
        .to_owned(),
        checked_at: evidence
            .checked_at
            .format(&time::format_description::well_known::Rfc3339)
            .unwrap_or_else(|_| "unknown".to_owned()),
    }
}

fn map_knowledge_hit_snapshot(hit: zen_agent_domain::KnowledgeHit) -> KnowledgeHitSnapshot {
    KnowledgeHitSnapshot {
        citation: Some(KnowledgeCitationSnapshot {
            reference: Some(KnowledgeReferenceSnapshot {
                backend_id: hit.citation.reference.backend_id.as_str().to_owned(),
                source_id: hit.citation.reference.source_id.as_str().to_owned(),
                document_id: hit.citation.reference.document_id.as_str().to_owned(),
                chunk_id: hit
                    .citation
                    .reference
                    .chunk_id
                    .map(|value| value.as_str().to_owned()),
                uri: hit
                    .citation
                    .reference
                    .uri
                    .map(|value| value.as_str().to_owned()),
                content_digest: hit
                    .citation
                    .reference
                    .content_digest
                    .map(|value| value.as_str().to_owned()),
            }),
            title: hit.citation.title.as_str().to_owned(),
        }),
        excerpt: hit.excerpt.as_str().to_owned(),
        backend_rank: hit.relevance.backend_rank,
        score_millis: hit.relevance.score_millis.map(u32::from),
        updated_at: hit.freshness.updated_at.and_then(|value| {
            value
                .format(&time::format_description::well_known::Rfc3339)
                .ok()
        }),
        metadata: hit.metadata.as_map().clone().into_iter().collect(),
    }
}

fn map_knowledge_search_diagnostics(
    diagnostics: zen_agent_app::KnowledgeAggregateDiagnostics,
) -> KnowledgeSearchDiagnosticsSnapshot {
    KnowledgeSearchDiagnosticsSnapshot {
        state: knowledge_search_state(diagnostics.state).to_owned(),
        reason_code: diagnostics.reason_code.as_str().to_owned(),
        configured_backend_count: knowledge_u32(diagnostics.configured_backend_count),
        selected_backend_count: knowledge_u32(diagnostics.selected_backend_count),
        ready_backend_count: knowledge_u32(diagnostics.ready_backend_count),
        zero_match_backend_count: knowledge_u32(diagnostics.zero_match_backend_count),
        degraded_backend_count: knowledge_u32(diagnostics.degraded_backend_count),
        timeout_backend_count: knowledge_u32(diagnostics.timeout_backend_count),
        candidate_count: knowledge_u32(diagnostics.candidate_count),
        deduplicated_count: knowledge_u32(diagnostics.deduplicated_count),
        selected_hit_count: knowledge_u32(diagnostics.selected_hit_count),
        citation_count: knowledge_u32(diagnostics.citation_count),
        latency_bucket: knowledge_latency_bucket(diagnostics.latency_bucket).to_owned(),
        backend_diagnostics: diagnostics
            .backend_diagnostics
            .into_iter()
            .map(|item| KnowledgeBackendDiagnosticSnapshot {
                backend_id: item.backend_id.as_str().to_owned(),
                state: knowledge_search_state(item.state).to_owned(),
                reason_code: item.reason_code.as_str().to_owned(),
                candidate_count: knowledge_u32(item.candidate_count),
                selected_count: knowledge_u32(item.selected_count),
                latency_bucket: knowledge_latency_bucket(item.latency_bucket).to_owned(),
            })
            .collect(),
        truncated: diagnostics.truncated,
    }
}

fn knowledge_search_state(state: zen_agent_domain::KnowledgeSearchState) -> &'static str {
    match state {
        zen_agent_domain::KnowledgeSearchState::Ready => "ready",
        zen_agent_domain::KnowledgeSearchState::ZeroMatch => "zero_match",
        zen_agent_domain::KnowledgeSearchState::Degraded => "degraded",
        zen_agent_domain::KnowledgeSearchState::Blocked => "blocked",
        zen_agent_domain::KnowledgeSearchState::Timeout => "timeout",
    }
}

fn knowledge_latency_bucket(bucket: zen_agent_app::KnowledgeLatencyBucket) -> &'static str {
    match bucket {
        zen_agent_app::KnowledgeLatencyBucket::Under10Ms => "under_10_ms",
        zen_agent_app::KnowledgeLatencyBucket::Under50Ms => "under_50_ms",
        zen_agent_app::KnowledgeLatencyBucket::Under200Ms => "under_200_ms",
        zen_agent_app::KnowledgeLatencyBucket::UnderOneSecond => "under_one_second",
        zen_agent_app::KnowledgeLatencyBucket::AtLeastOneSecond => "at_least_one_second",
    }
}

fn knowledge_u32(value: usize) -> u32 {
    u32::try_from(value).unwrap_or(u32::MAX)
}

#[tonic::async_trait]
impl TaskControl for ControlPlaneGrpc {
    type WatchTaskEventsStream =
        Pin<Box<dyn Stream<Item = Result<WatchTaskEventsReply, tonic::Status>> + Send>>;

    async fn list_tasks(
        &self,
        request: tonic::Request<ListTasksRequest>,
    ) -> Result<tonic::Response<ListTasksReply>, tonic::Status> {
        let tasks = if let Some(actor) = self.resource_actor(&request)? {
            let records = self
                .team_resources()
                .list_tasks(&actor, 100)
                .await
                .map_err(team_resource_error)?;
            let mut snapshots = Vec::with_capacity(records.len());
            for record in records {
                if let Some(snapshot) = self
                    .app
                    .task()
                    .get_task(record.task_id.0.to_string())
                    .await
                    .map_err(team_resource_error)?
                {
                    snapshots.push(snapshot);
                }
            }
            snapshots
        } else {
            self.app
                .task()
                .list_tasks()
                .await
                .map_err(map_app_service_error)?
        };

        Ok(tonic::Response::new(ListTasksReply {
            tasks: tasks.into_iter().map(map_task_snapshot).collect(),
        }))
    }

    async fn get_task(
        &self,
        request: tonic::Request<GetTaskRequest>,
    ) -> Result<tonic::Response<GetTaskReply>, tonic::Status> {
        if let Some(actor) = self.resource_actor(&request)? {
            let id = zen_agent_domain::TaskId(
                uuid::Uuid::parse_str(&request.get_ref().task_id)
                    .map_err(|_| tonic::Status::not_found("resource not found"))?,
            );
            self.team_resources()
                .get_task(&actor, &id)
                .await
                .map_err(team_resource_error)?
                .ok_or_else(|| tonic::Status::not_found("resource not found"))?;
        }
        let task = self
            .app
            .task()
            .get_task(request.into_inner().task_id)
            .await
            .map_err(map_app_service_error)?;

        Ok(tonic::Response::new(GetTaskReply {
            task: task.map(map_task_snapshot),
        }))
    }

    async fn cancel_task(
        &self,
        request: tonic::Request<CancelTaskRequest>,
    ) -> Result<tonic::Response<CancelTaskReply>, tonic::Status> {
        let actor = self.resource_actor(&request)?;
        let request = request.into_inner();
        let task = if let Some(actor) = actor {
            let id = zen_agent_domain::TaskId(
                uuid::Uuid::parse_str(&request.task_id)
                    .map_err(|_| tonic::Status::not_found("resource not found"))?,
            );
            self.team_resources()
                .cancel_task(&actor, &self.app, &id, &request.note)
                .await
                .map_err(team_resource_error)?
        } else {
            self.app
                .task()
                .cancel_task(request.task_id, request.note)
                .await
                .map_err(map_task_control_error)?
        };

        Ok(tonic::Response::new(CancelTaskReply {
            task: Some(map_task_snapshot(task)),
        }))
    }

    async fn list_task_graphs(
        &self,
        request: tonic::Request<ListTaskGraphsRequest>,
    ) -> Result<tonic::Response<ListTaskGraphsReply>, tonic::Status> {
        let limit = request.into_inner().limit as usize;
        let graphs = self
            .app
            .task()
            .list_task_graph_diagnostics(limit)
            .await
            .map_err(map_task_control_error)?;

        Ok(tonic::Response::new(ListTaskGraphsReply {
            graphs: graphs
                .into_iter()
                .map(map_task_graph_diagnostics_snapshot)
                .collect(),
        }))
    }

    async fn get_task_graph(
        &self,
        request: tonic::Request<GetTaskGraphRequest>,
    ) -> Result<tonic::Response<GetTaskGraphReply>, tonic::Status> {
        let graph = self
            .app
            .task()
            .inspect_task_graph_diagnostics(request.into_inner().task_id)
            .await
            .map_err(map_task_control_error)?;

        Ok(tonic::Response::new(GetTaskGraphReply {
            graph: Some(map_task_graph_diagnostics_snapshot(graph)),
        }))
    }

    async fn create_delegated_task_plan(
        &self,
        request: tonic::Request<CreateDelegatedTaskPlanRequest>,
    ) -> Result<tonic::Response<CreateDelegatedTaskPlanReply>, tonic::Status> {
        let request = request.into_inner();
        let plan = self
            .app
            .task()
            .create_delegated_task_plan(
                request.parent_task_id,
                request.goal,
                request.requested_toolsets,
                request.requested_sandbox_capabilities,
                request.requested_budget_cap_units,
                request.requested_approval_posture,
                request.operator_reason,
            )
            .await
            .map_err(map_task_control_error)?;

        Ok(tonic::Response::new(CreateDelegatedTaskPlanReply {
            plan: Some(map_delegated_task_plan_snapshot(plan)),
        }))
    }

    async fn review_delegated_task_plan(
        &self,
        request: tonic::Request<ReviewDelegatedTaskPlanRequest>,
    ) -> Result<tonic::Response<ReviewDelegatedTaskPlanReply>, tonic::Status> {
        let request = request.into_inner();
        let decision = request.decision.to_ascii_uppercase();
        let plan = match decision.as_str() {
            "APPROVED" | "APPROVE" => {
                self.app
                    .task()
                    .approve_delegated_task_plan(request.plan_id, request.operator_reason)
                    .await
            }
            "REJECTED" | "REJECT" => {
                self.app
                    .task()
                    .reject_delegated_task_plan(request.plan_id, request.operator_reason)
                    .await
            }
            _ => {
                return Err(tonic::Status::invalid_argument(
                    "unsupported plan review decision",
                ));
            }
        }
        .map_err(map_task_control_error)?;

        Ok(tonic::Response::new(ReviewDelegatedTaskPlanReply {
            plan: Some(map_delegated_task_plan_snapshot(plan)),
        }))
    }

    async fn cancel_child_task(
        &self,
        request: tonic::Request<CancelChildTaskRequest>,
    ) -> Result<tonic::Response<CancelChildTaskReply>, tonic::Status> {
        let request = request.into_inner();
        let graph = self
            .app
            .task()
            .cancel_child_task(request.child_task_id, request.note)
            .await
            .map_err(map_task_control_error)?;

        Ok(tonic::Response::new(CancelChildTaskReply {
            graph: Some(map_task_graph_diagnostics_snapshot(graph)),
        }))
    }

    async fn cancel_task_graph(
        &self,
        request: tonic::Request<CancelTaskGraphRequest>,
    ) -> Result<tonic::Response<CancelTaskGraphReply>, tonic::Status> {
        let request = request.into_inner();
        let graph = self
            .app
            .task()
            .cancel_task_graph(request.root_task_id, request.note)
            .await
            .map_err(map_task_control_error)?;

        Ok(tonic::Response::new(CancelTaskGraphReply {
            graph: Some(map_task_graph_diagnostics_snapshot(graph)),
        }))
    }

    async fn resume_parent_from_task_graph(
        &self,
        request: tonic::Request<ResumeParentFromTaskGraphRequest>,
    ) -> Result<tonic::Response<ResumeParentFromTaskGraphReply>, tonic::Status> {
        let request = request.into_inner();
        let projection = self
            .app
            .task()
            .resume_parent_from_task_graph(request.parent_task_id, request.operator_reason)
            .await
            .map_err(map_task_control_error)?;

        Ok(tonic::Response::new(ResumeParentFromTaskGraphReply {
            projection: Some(map_task_graph_resume_projection_snapshot(projection)),
        }))
    }

    async fn watch_task_events(
        &self,
        request: tonic::Request<WatchTaskEventsRequest>,
    ) -> Result<tonic::Response<Self::WatchTaskEventsStream>, tonic::Status> {
        let request = request.into_inner();
        let task_id = request.task_id;
        let after_sequence_no = request.after_sequence_no as i64;

        self.app
            .task()
            .get_task(task_id.clone())
            .await
            .map_err(map_app_service_error)?
            .ok_or_else(|| tonic::Status::not_found("task not found"))?;

        let runner = self.app.task_event_watch_runner();
        let (tx, rx) = mpsc::channel(16);

        tokio::spawn(async move {
            let mut last_seen = after_sequence_no;

            loop {
                match runner
                    .list_task_events_after(task_id.clone(), last_seen)
                    .await
                {
                    Ok(events) => {
                        for event in events {
                            last_seen = event.sequence_no;
                            if tx
                                .send(Ok(WatchTaskEventsReply {
                                    task_id: task_id.clone(),
                                    sequence_no: event.sequence_no as u64,
                                    event_type: event.event_kind,
                                    payload_json: event.payload_json,
                                    recorded_at: event.recorded_at,
                                }))
                                .await
                                .is_err()
                            {
                                return;
                            }
                        }
                    }
                    Err(error) => {
                        let _ = tx.send(Err(map_task_control_error(error))).await;
                        return;
                    }
                }

                sleep(Duration::from_millis(100)).await;
            }
        });

        Ok(tonic::Response::new(
            Box::pin(ReceiverStream::new(rx)) as Self::WatchTaskEventsStream
        ))
    }
}

#[tonic::async_trait]
impl DiagnosticsControl for ControlPlaneGrpc {
    async fn list_external_source_trust_policies(
        &self,
        _request: tonic::Request<ListExternalSourceTrustPoliciesRequest>,
    ) -> Result<tonic::Response<ListExternalSourceTrustPoliciesReply>, tonic::Status> {
        let policies = self
            .provider_profiles
            .list_trust_policies(ExternalSourceTrustPolicyQuery::default())
            .await
            .map_err(internal_error)?;

        Ok(tonic::Response::new(ListExternalSourceTrustPoliciesReply {
            policies: policies
                .iter()
                .map(map_external_source_trust_policy_snapshot)
                .collect(),
        }))
    }

    async fn upsert_external_source_trust_policy(
        &self,
        request: tonic::Request<UpsertExternalSourceTrustPolicyRequest>,
    ) -> Result<tonic::Response<UpsertExternalSourceTrustPolicyReply>, tonic::Status> {
        let request = request.into_inner();
        let policy = if request.source_kind == "knowledge" {
            crate::knowledge_policy::build_zenkb_trust_policy(request, &self.zenkb_authorizations)?
        } else {
            self.build_mcp_trust_policy(request).await?
        };
        let policy = self
            .provider_profiles
            .upsert_trust_policy(policy)
            .await
            .map_err(|_| tonic::Status::invalid_argument("external_source.trust.policy_invalid"))?;
        Ok(tonic::Response::new(UpsertExternalSourceTrustPolicyReply {
            policy: Some(map_external_source_trust_policy_snapshot(&policy)),
        }))
    }

    async fn get_readiness(
        &self,
        request: tonic::Request<GetReadinessRequest>,
    ) -> Result<tonic::Response<GetReadinessReply>, tonic::Status> {
        let request = request.into_inner();
        let mut snapshot = self
            .app
            .get_readiness(zen_agent_app::ReadinessRequest {
                session_id: request.session_id,
                prompt_text: optional_non_empty(request.prompt_text),
                skill_names: request.skill_names,
                shell_command: optional_non_empty(request.shell_command),
                path: optional_non_empty(request.path),
            })
            .await
            .map_err(map_app_service_error)?;
        if let Some(profile) = self
            .provider_profiles
            .get_active_provider_profile()
            .await
            .map_err(internal_error)?
        {
            snapshot.checks.push(
                zen_agent_app::build_provider_profile_readiness_check_for_test(
                    provider_profile_readiness_input(&profile),
                ),
            );
            snapshot = zen_agent_app::build_readiness_snapshot_for_test(
                zen_agent_app::ReadinessBuildInput {
                    workspace_id: snapshot.workspace_id,
                    session_id: snapshot.session_id,
                    checks: snapshot.checks,
                },
            )
            .map_err(internal_error)?;
        }

        Ok(tonic::Response::new(GetReadinessReply {
            snapshot: Some(map_readiness_snapshot(snapshot)),
        }))
    }

    async fn bootstrap_managed_runtime(
        &self,
        request: tonic::Request<BootstrapManagedRuntimeRequest>,
    ) -> Result<tonic::Response<BootstrapManagedRuntimeReply>, tonic::Status> {
        Ok(tonic::Response::new(
            self.bootstrap_managed_runtime_reply(request.into_inner())
                .await?,
        ))
    }

    async fn get_session_diagnostics(
        &self,
        request: tonic::Request<GetSessionDiagnosticsRequest>,
    ) -> Result<tonic::Response<GetSessionDiagnosticsReply>, tonic::Status> {
        let request = request.into_inner();
        let snapshot = self
            .app
            .session()
            .inspect_session(
                request.session_id.clone(),
                request.after_sequence_no as i64,
                request.limit as usize,
            )
            .await
            .map_err(map_app_service_error)?;
        const RELIABILITY_EVENT_TAIL_LIMIT: usize = 4_096;
        let reliability_after = snapshot
            .latest_runtime_sequence_no
            .saturating_sub(RELIABILITY_EVENT_TAIL_LIMIT as i64);
        let reliability_events = self
            .app
            .session()
            .list_runtime_events_after_bounded(
                request.session_id,
                reliability_after,
                RELIABILITY_EVENT_TAIL_LIMIT,
            )
            .await
            .map_err(map_app_service_error)?;
        let (model_reliability, assistant_terminal) = project_model_reliability_snapshots(
            &self.provider_state.reliability.policy,
            reliability_events.as_slice(),
        );
        let context_control_evidence_v2 = snapshot
            .context_control_evidence_v2
            .as_ref()
            .map(map_context_control_evidence_v2);
        let context_evidence_authority_source = snapshot
            .context_evidence_authority_source
            .map(|source| source.canonical_name().to_owned())
            .unwrap_or_default();
        let context_evidence_conflict_count =
            u32::try_from(snapshot.context_evidence_conflicts.len()).unwrap_or(u32::MAX);
        let context_evidence_degraded_reason = snapshot
            .context_evidence_degraded_reason
            .map(|reason| reason.canonical_name().to_owned())
            .unwrap_or_default();

        Ok(tonic::Response::new(GetSessionDiagnosticsReply {
            session: Some(map_session_snapshot(snapshot.session)),
            latest_task: snapshot.latest_task.map(map_task_snapshot),
            latest_approval: snapshot.latest_approval.map(map_approval_snapshot),
            latest_background_job: snapshot
                .latest_background_job
                .map(map_background_job_snapshot),
            budget_usage: Some(map_budget_usage_snapshot(snapshot.budget_usage)),
            runtime_events: snapshot
                .runtime_events
                .into_iter()
                .map(map_runtime_event_snapshot)
                .collect(),
            latest_runtime_sequence_no: snapshot.latest_runtime_sequence_no as u64,
            latest_streaming_event_type: snapshot.latest_streaming_event_type.unwrap_or_default(),
            latest_context_pressure_state: snapshot
                .latest_context_pressure_state
                .unwrap_or_default(),
            latest_context_used_units: snapshot.latest_context_used_units.unwrap_or_default(),
            latest_context_max_units: snapshot.latest_context_max_units.unwrap_or_default(),
            memory_recall_state: snapshot.memory_recall_state.unwrap_or_default(),
            memory_recall_count: snapshot.memory_recall_count.unwrap_or_default(),
            latest_memory_recall_summary: snapshot.latest_memory_recall_summary.unwrap_or_default(),
            memory_recall_citations: snapshot
                .memory_recall_citations
                .into_iter()
                .map(map_memory_recall_citation_snapshot)
                .collect(),
            memory_recall_adapter_path: snapshot.memory_recall_adapter_path.unwrap_or_default(),
            memory_recall_candidate_count: snapshot
                .memory_recall_candidate_count
                .unwrap_or_default(),
            memory_recall_scored_count: snapshot.memory_recall_scored_count.unwrap_or_default(),
            memory_recall_post_min_score_count: snapshot
                .memory_recall_post_min_score_count
                .unwrap_or_default(),
            memory_recall_selected_count: snapshot.memory_recall_selected_count.unwrap_or_default(),
            memory_recall_zero_match_bucket: snapshot
                .memory_recall_zero_match_bucket
                .unwrap_or_default(),
            memory_recall_degraded_reason: snapshot
                .memory_recall_degraded_reason
                .unwrap_or_default(),
            memory_recall_top_result_breakdown: snapshot
                .memory_recall_top_result_breakdown
                .unwrap_or_default(),
            tool_rule_projection_state: snapshot.tool_rule_projection_state.unwrap_or_default(),
            tool_rule_projection_count: snapshot.tool_rule_projection_count.unwrap_or_default(),
            tool_rule_projection_rendered_chars: snapshot
                .tool_rule_projection_rendered_chars
                .unwrap_or_default(),
            tool_rule_projection_truncated: snapshot
                .tool_rule_projection_truncated
                .unwrap_or_default(),
            tool_rule_projection_note: snapshot.tool_rule_projection_note.unwrap_or_default(),
            memory_write_state: snapshot.memory_write_state.unwrap_or_default(),
            recovery_projection_state: snapshot.recovery_projection_state.unwrap_or_default(),
            latest_compression_summary: snapshot.latest_compression_summary.unwrap_or_default(),
            latest_provider_error_category: snapshot
                .latest_provider_error_category
                .unwrap_or_default(),
            latest_provider_error_message: snapshot
                .latest_provider_error_message
                .unwrap_or_default(),
            latest_provider_error_provider: snapshot
                .latest_provider_error_provider
                .unwrap_or_default(),
            latest_provider_error_model: snapshot.latest_provider_error_model.unwrap_or_default(),
            latest_provider_error_note: snapshot.latest_provider_error_note.unwrap_or_default(),
            active_provider: snapshot.active_provider.unwrap_or_default(),
            active_model: snapshot.active_model.unwrap_or_default(),
            active_streaming_state: snapshot.active_streaming_state.unwrap_or_default(),
            active_streaming_unsupported_reason: snapshot.active_streaming_unsupported_reason,
            active_tool_calls_state: snapshot.active_tool_calls_state.unwrap_or_default(),
            active_tool_calls_unsupported_reason: snapshot.active_tool_calls_unsupported_reason,
            active_max_context_units: snapshot.active_max_context_units,
            latest_tool_name: snapshot.latest_tool_name.unwrap_or_default(),
            latest_tool_outcome: snapshot.latest_tool_outcome.unwrap_or_default(),
            latest_tool_contract_kind: snapshot.latest_tool_contract_kind.unwrap_or_default(),
            latest_tool_not_executed: snapshot.latest_tool_not_executed.unwrap_or_default(),
            latest_tool_message: snapshot.latest_tool_message.unwrap_or_default(),
            latest_failure_chain: snapshot.latest_failure_chain.unwrap_or_default(),
            latest_stuck_reason: snapshot.latest_stuck_reason.unwrap_or_default(),
            latest_recovery_path: snapshot.latest_recovery_path.unwrap_or_default(),
            latest_replay_rebuild_source: snapshot.latest_replay_rebuild_source.unwrap_or_default(),
            latest_experience_id: snapshot.latest_experience_id.unwrap_or_default(),
            latest_experience_outcome: snapshot.latest_experience_outcome.unwrap_or_default(),
            latest_experience_extraction_status: snapshot
                .latest_experience_extraction_status
                .unwrap_or_default(),
            latest_experience_summary: snapshot.latest_experience_summary.unwrap_or_default(),
            profile_context_state: snapshot.profile_context_state.unwrap_or_default(),
            profile_context_count: snapshot.profile_context_count.unwrap_or_default(),
            active_skill_version_count: snapshot.active_skill_version_count.unwrap_or_default(),
            latest_active_skill_version_ids: snapshot.latest_active_skill_version_ids,
            skill_context_state: snapshot.skill_context_state.unwrap_or_default(),
            latest_channel_message_id: snapshot.latest_channel_message_id.unwrap_or_default(),
            latest_channel_user_id: snapshot.latest_channel_user_id.unwrap_or_default(),
            latest_channel_identity_binding_id: snapshot
                .latest_channel_identity_binding_id
                .unwrap_or_default(),
            latest_channel_thread_binding_id: snapshot
                .latest_channel_thread_binding_id
                .unwrap_or_default(),
            latest_channel_attachment_skipped_reason: snapshot
                .latest_channel_attachment_skipped_reason
                .unwrap_or_default(),
            latest_channel_ingress_diagnostic_id: snapshot
                .latest_channel_ingress_diagnostic_id
                .unwrap_or_default(),
            latest_channel_source_event_id: snapshot
                .latest_channel_source_event_id
                .unwrap_or_default(),
            learning_intent_count: snapshot.learning_intent_count.unwrap_or_default(),
            pending_learning_intent_count: snapshot
                .pending_learning_intent_count
                .unwrap_or_default(),
            latest_learning_intent_kind: snapshot.latest_learning_intent_kind.unwrap_or_default(),
            latest_learning_intent_state: snapshot.latest_learning_intent_state.unwrap_or_default(),
            latest_learning_route_target: snapshot.latest_learning_route_target.unwrap_or_default(),
            learning_degraded_reason: snapshot.learning_degraded_reason.unwrap_or_default(),
            memory_evidence_chunk_count: snapshot.memory_evidence_chunk_count.unwrap_or_default(),
            memory_evidence_pending_review_count: snapshot
                .memory_evidence_pending_review_count
                .unwrap_or_default(),
            latest_memory_evidence_chunk_id: snapshot
                .latest_memory_evidence_chunk_id
                .unwrap_or_default(),
            latest_memory_evidence_source_kind: snapshot
                .latest_memory_evidence_source_kind
                .unwrap_or_default(),
            latest_memory_evidence_lifecycle_state: snapshot
                .latest_memory_evidence_lifecycle_state
                .unwrap_or_default(),
            memory_evidence_prompt_summary_count: snapshot
                .memory_evidence_prompt_summary_count
                .unwrap_or_default(),
            memory_evidence_source_ordering: snapshot
                .memory_evidence_source_ordering
                .unwrap_or_default(),
            memory_evidence_degraded_reason: snapshot
                .memory_evidence_degraded_reason
                .unwrap_or_default(),
            tool_diagnostics: snapshot.tool_diagnostics.map(map_tool_diagnostics_snapshot),
            latest_policy_tool_category: snapshot.latest_policy_tool_category.unwrap_or_default(),
            latest_policy_tool_scope: snapshot.latest_policy_tool_scope.unwrap_or_default(),
            latest_policy_tool_permission_level: snapshot
                .latest_policy_tool_permission_level
                .unwrap_or_default(),
            latest_policy_tool_toolset: snapshot.latest_policy_tool_toolset.unwrap_or_default(),
            latest_policy_tool_source: snapshot.latest_policy_tool_source.unwrap_or_default(),
            latest_policy_tool_availability: snapshot
                .latest_policy_tool_availability
                .unwrap_or_default(),
            latest_policy_requires_approval_hint: snapshot
                .latest_policy_requires_approval_hint
                .unwrap_or_default(),
            latest_sandbox_required_capabilities: snapshot.latest_sandbox_required_capabilities,
            latest_sandbox_tool_permission_level: snapshot
                .latest_sandbox_tool_permission_level
                .unwrap_or_default(),
            latest_sandbox_tool_toolset: snapshot.latest_sandbox_tool_toolset.unwrap_or_default(),
            latest_budget_tool_toolset: snapshot.latest_budget_tool_toolset.unwrap_or_default(),
            latest_budget_tool_source: snapshot.latest_budget_tool_source.unwrap_or_default(),
            latest_budget_default_compaction_rule: snapshot
                .latest_budget_default_compaction_rule
                .unwrap_or_default(),
            latest_checkpoint_id: snapshot.latest_checkpoint_id.unwrap_or_default(),
            latest_checkpoint_layer: snapshot.latest_checkpoint_layer.unwrap_or_default(),
            latest_checkpoint_trigger_reason: snapshot
                .latest_checkpoint_trigger_reason
                .unwrap_or_default(),
            latest_checkpoint_source_sequence_start: snapshot
                .latest_checkpoint_source_sequence_start
                .unwrap_or_default(),
            latest_checkpoint_source_sequence_end: snapshot
                .latest_checkpoint_source_sequence_end
                .unwrap_or_default(),
            latest_checkpoint_gap: snapshot.latest_checkpoint_gap.unwrap_or_default(),
            microcompact_available: snapshot.microcompact_available.unwrap_or_default(),
            reactive_retry_available: snapshot.reactive_retry_available.unwrap_or_default(),
            latest_retry_attempt_id: snapshot.latest_retry_attempt_id.unwrap_or_default(),
            latest_retry_state: snapshot.latest_retry_state.unwrap_or_default(),
            latest_retry_trigger_error: snapshot.latest_retry_trigger_error.unwrap_or_default(),
            latest_retry_input_units_before: snapshot
                .latest_retry_input_units_before
                .unwrap_or_default(),
            latest_retry_input_units_after: snapshot
                .latest_retry_input_units_after
                .unwrap_or_default(),
            local_ecosystem: snapshot.local_ecosystem.map(map_local_ecosystem_snapshot),
            latest_thinking_delta_count: snapshot.latest_thinking_delta_count.unwrap_or_default(),
            latest_thinking_event_summary: snapshot
                .latest_thinking_event_summary
                .unwrap_or_default(),
            latest_provider_usage_summary: snapshot
                .latest_provider_usage_summary
                .unwrap_or_default(),
            latest_provider_cost_summary: snapshot.latest_provider_cost_summary.unwrap_or_default(),
            llm_compaction_policy_enabled: snapshot
                .llm_compaction_policy_enabled
                .unwrap_or_default(),
            llm_compaction_configured_mode: snapshot
                .llm_compaction_configured_mode
                .unwrap_or_default(),
            llm_compaction_active_mode: snapshot.llm_compaction_active_mode.unwrap_or_default(),
            llm_compaction_breaker_state: snapshot.llm_compaction_breaker_state.unwrap_or_default(),
            llm_compaction_breaker_reason: snapshot
                .llm_compaction_breaker_reason
                .unwrap_or_default(),
            llm_compaction_consecutive_failures: snapshot
                .llm_compaction_consecutive_failures
                .unwrap_or_default(),
            latest_llm_compaction_attempt_id: snapshot
                .latest_llm_compaction_attempt_id
                .unwrap_or_default(),
            latest_llm_compaction_attempt_layer: snapshot
                .latest_llm_compaction_attempt_layer
                .unwrap_or_default(),
            latest_llm_compaction_attempt_state: snapshot
                .latest_llm_compaction_attempt_state
                .unwrap_or_default(),
            latest_llm_compaction_provider: snapshot
                .latest_llm_compaction_provider
                .unwrap_or_default(),
            latest_llm_compaction_model: snapshot.latest_llm_compaction_model.unwrap_or_default(),
            latest_llm_compaction_input_units: snapshot
                .latest_llm_compaction_input_units
                .unwrap_or_default(),
            latest_llm_compaction_output_units: snapshot
                .latest_llm_compaction_output_units
                .unwrap_or_default(),
            latest_llm_compaction_fallback_reason: snapshot
                .latest_llm_compaction_fallback_reason
                .unwrap_or_default(),
            latest_llm_compaction_validation_failure: snapshot
                .latest_llm_compaction_validation_failure
                .unwrap_or_default(),
            latest_llm_compaction_cost_micros: snapshot
                .latest_llm_compaction_cost_micros
                .unwrap_or_default(),
            llm_compaction_deterministic_fallback_available: snapshot
                .llm_compaction_deterministic_fallback_available
                .unwrap_or_default(),
            context_effective_units_before: snapshot
                .context_stats
                .as_ref()
                .and_then(|stats| stats.effective_units_before)
                .unwrap_or_default(),
            context_effective_units_after: snapshot
                .context_stats
                .as_ref()
                .and_then(|stats| stats.effective_units_after)
                .unwrap_or_default(),
            reduction_apply_mode: snapshot
                .context_stats
                .as_ref()
                .map(|stats| stats.reduction_apply_mode.clone())
                .unwrap_or_default(),
            reduction_apply_degraded_reason: snapshot
                .context_stats
                .as_ref()
                .and_then(|stats| stats.reduction_apply_degraded_reason.clone())
                .unwrap_or_default(),
            memory_deposition: snapshot
                .memory_deposition
                .map(map_memory_deposition_diagnostics_snapshot),
            memory_recall_tool: snapshot
                .memory_recall_tool
                .map(map_memory_recall_tool_diagnostics_snapshot),
            model_reliability: Some(model_reliability),
            assistant_terminal,
            context_control_evidence_v2,
            context_evidence_authority_source,
            context_evidence_conflict_count,
            context_evidence_degraded_reason,
        }))
    }

    async fn get_task_diagnostics(
        &self,
        request: tonic::Request<GetTaskDiagnosticsRequest>,
    ) -> Result<tonic::Response<GetTaskDiagnosticsReply>, tonic::Status> {
        let request = request.into_inner();
        let snapshot = self
            .app
            .task()
            .inspect_task(
                request.task_id,
                request.after_sequence_no as i64,
                request.limit as usize,
            )
            .await
            .map_err(map_task_control_error)?;

        Ok(tonic::Response::new(GetTaskDiagnosticsReply {
            task: Some(map_task_snapshot(snapshot.task)),
            latest_approval: snapshot.latest_approval.map(map_approval_snapshot),
            background_jobs: snapshot
                .background_jobs
                .into_iter()
                .map(map_background_job_snapshot)
                .collect(),
            tool_calls: snapshot
                .tool_calls
                .into_iter()
                .map(map_tool_call_snapshot)
                .collect(),
            task_events: snapshot
                .task_events
                .into_iter()
                .map(map_task_event_snapshot)
                .collect(),
            latest_failure_chain: snapshot.latest_failure_chain.unwrap_or_default(),
            latest_stuck_reason: snapshot.latest_stuck_reason.unwrap_or_default(),
            latest_recovery_path: snapshot.latest_recovery_path.unwrap_or_default(),
            latest_replay_rebuild_source: snapshot.latest_replay_rebuild_source.unwrap_or_default(),
            channel_prompt_evidence: snapshot
                .channel_prompt_evidence
                .map(map_channel_prompt_evidence_snapshot),
            draft_follow_up_resume: snapshot
                .draft_follow_up_resume
                .map(map_draft_follow_up_resume_snapshot),
        }))
    }

    async fn get_aggregated_diagnostics(
        &self,
        request: tonic::Request<GetAggregatedDiagnosticsRequest>,
    ) -> Result<tonic::Response<GetAggregatedDiagnosticsReply>, tonic::Status> {
        let request = request.into_inner();
        let snapshot = self
            .app
            .diagnostics()
            .inspect_aggregated_diagnostics(zen_agent_app::AggregatedDiagnosticsRequest {
                session_id: optional_non_empty(request.session_id),
                goal_id: optional_non_empty(request.goal_id),
                channel_adapter_id: optional_non_empty(request.channel_adapter_id),
                limit: limit_or_default(request.limit, 20),
            })
            .await
            .map_err(map_app_service_error)?;

        Ok(tonic::Response::new(GetAggregatedDiagnosticsReply {
            snapshot: Some(map_aggregated_diagnostics_snapshot(snapshot)),
        }))
    }

    async fn get_workspace_reduction_metrics(
        &self,
        request: tonic::Request<GetWorkspaceReductionMetricsRequest>,
    ) -> Result<tonic::Response<GetWorkspaceReductionMetricsReply>, tonic::Status> {
        let request = request.into_inner();
        if request.workspace_id.trim().is_empty() {
            return Err(tonic::Status::invalid_argument("workspace_id is required"));
        }
        if request.window_end_unix_secs <= request.window_start_unix_secs {
            return Err(tonic::Status::invalid_argument(
                "window end must be after start",
            ));
        }

        let rollups = self
            .app
            .diagnostics()
            .inspect_workspace_reduction_metrics(
                request.workspace_id,
                request.window_start_unix_secs,
                request.window_end_unix_secs,
            )
            .await
            .map_err(map_app_service_error)?;

        Ok(tonic::Response::new(GetWorkspaceReductionMetricsReply {
            rollups: rollups
                .into_iter()
                .map(map_reduction_metrics_rollup)
                .collect(),
        }))
    }

    async fn record_canary_promotion_assessment(
        &self,
        request: tonic::Request<RecordCanaryPromotionAssessmentRequest>,
    ) -> Result<tonic::Response<RecordCanaryPromotionAssessmentReply>, tonic::Status> {
        let request = request.into_inner();
        if request.workspace_id.trim().is_empty() {
            return Err(tonic::Status::invalid_argument("workspace_id is required"));
        }
        if request.rollback_owner.trim().is_empty() {
            return Err(tonic::Status::invalid_argument(
                "rollback_owner is required",
            ));
        }
        let baseline_key = request
            .baseline_key
            .ok_or_else(|| tonic::Status::invalid_argument("baseline_key is required"))
            .and_then(proto_reduction_metrics_rollup_key_to_domain)?;
        let canary_key = request
            .canary_key
            .ok_or_else(|| tonic::Status::invalid_argument("canary_key is required"))
            .and_then(proto_reduction_metrics_rollup_key_to_domain)?;
        let intent = parse_canary_promotion_intent(&request.intent)?;
        let record = self
            .app
            .diagnostics()
            .record_canary_promotion_assessment(zen_agent_domain::CanaryPromotionAssessmentInput {
                workspace_id: request.workspace_id,
                baseline_key,
                canary_key,
                baseline_window: zen_agent_domain::ReductionMetricsWindow {
                    start_unix_secs: request.baseline_window_start_unix_secs,
                    end_unix_secs: request.baseline_window_end_unix_secs,
                },
                canary_window: zen_agent_domain::ReductionMetricsWindow {
                    start_unix_secs: request.canary_window_start_unix_secs,
                    end_unix_secs: request.canary_window_end_unix_secs,
                },
                rollback_owner: request.rollback_owner,
                operator_note: request.operator_note,
                intent,
            })
            .await
            .map_err(map_app_service_error)?;

        Ok(tonic::Response::new(RecordCanaryPromotionAssessmentReply {
            record: Some(map_canary_promotion_record(record)),
        }))
    }

    async fn get_canary_promotion_assessment(
        &self,
        request: tonic::Request<GetCanaryPromotionAssessmentRequest>,
    ) -> Result<tonic::Response<GetCanaryPromotionAssessmentReply>, tonic::Status> {
        let request = request.into_inner();
        if request.record_id.trim().is_empty() {
            return Err(tonic::Status::invalid_argument("record_id is required"));
        }
        let record = self
            .app
            .diagnostics()
            .get_canary_promotion_assessment(request.record_id)
            .await
            .map_err(map_app_service_error)?;

        Ok(tonic::Response::new(GetCanaryPromotionAssessmentReply {
            record: record.map(map_canary_promotion_record),
        }))
    }

    async fn list_canary_promotion_assessments(
        &self,
        request: tonic::Request<ListCanaryPromotionAssessmentsRequest>,
    ) -> Result<tonic::Response<ListCanaryPromotionAssessmentsReply>, tonic::Status> {
        let request = request.into_inner();
        if request.workspace_id.trim().is_empty() {
            return Err(tonic::Status::invalid_argument("workspace_id is required"));
        }
        let records = self
            .app
            .diagnostics()
            .list_canary_promotion_assessments(
                request.workspace_id,
                limit_or_default(request.limit, 20),
            )
            .await
            .map_err(map_app_service_error)?;

        Ok(tonic::Response::new(ListCanaryPromotionAssessmentsReply {
            records: records
                .into_iter()
                .map(map_canary_promotion_record)
                .collect(),
        }))
    }
}

#[tonic::async_trait]
impl SchedulerControl for ControlPlaneGrpc {
    async fn get_scheduler_status(
        &self,
        _request: tonic::Request<GetSchedulerStatusRequest>,
    ) -> Result<tonic::Response<GetSchedulerStatusReply>, tonic::Status> {
        let status = self
            .scheduler_operations()?
            .status(OffsetDateTime::now_utc())
            .await
            .map_err(map_scheduler_app_error)?;
        Ok(tonic::Response::new(GetSchedulerStatusReply {
            status: Some(map_scheduler_status(status)?),
        }))
    }

    async fn list_scheduler_queue(
        &self,
        request: tonic::Request<ListSchedulerQueueRequest>,
    ) -> Result<tonic::Response<ListSchedulerQueueReply>, tonic::Status> {
        let request = request.into_inner();
        let filter = SchedulerQueueFilter {
            kind: request
                .kind_code
                .map(|value| parse_scheduler_kind(&value))
                .transpose()?,
            execution_state: request
                .execution_state
                .map(|value| parse_scheduler_execution_state(&value))
                .transpose()?,
            limit: request.limit as usize,
        };
        zen_agent_ports::validate_scheduler_queue_limit(filter.limit)
            .map_err(map_scheduler_input_error)?;
        let items = self
            .scheduler_operations()?
            .list_queue(filter, OffsetDateTime::now_utc())
            .await
            .map_err(map_scheduler_app_error)?
            .into_iter()
            .map(map_scheduler_queue_item)
            .collect::<Result<Vec<_>, _>>()?;
        Ok(tonic::Response::new(ListSchedulerQueueReply { items }))
    }

    async fn inspect_scheduler_work(
        &self,
        request: tonic::Request<InspectSchedulerWorkRequest>,
    ) -> Result<tonic::Response<InspectSchedulerWorkReply>, tonic::Status> {
        let work = parse_scheduler_work_ref(request.into_inner().work)?;
        let work = self
            .scheduler_operations()?
            .inspect(&work, OffsetDateTime::now_utc())
            .await
            .map_err(map_scheduler_app_error)?
            .ok_or_else(|| tonic::Status::not_found("scheduler work not found"))?;
        Ok(tonic::Response::new(InspectSchedulerWorkReply {
            work: Some(map_scheduler_work_detail(work)?),
        }))
    }

    async fn retry_scheduler_work(
        &self,
        request: tonic::Request<RetrySchedulerWorkRequest>,
    ) -> Result<tonic::Response<RetrySchedulerWorkReply>, tonic::Status> {
        let request = request.into_inner();
        zen_agent_ports::validate_scheduler_operator_reason(&request.operator_reason)
            .map_err(map_scheduler_input_error)?;
        let operation = self
            .scheduler_operations()?
            .retry(
                SchedulerRetryRequest {
                    work: parse_scheduler_work_ref(request.work)?,
                    expected_state: parse_required_scheduler_execution_state(
                        request.expected_state,
                    )?,
                    expected_updated_at: parse_scheduler_time(&request.expected_updated_at)?,
                    operator_reason: request.operator_reason,
                },
                OffsetDateTime::now_utc(),
            )
            .await
            .map_err(map_scheduler_app_error)?;
        Ok(tonic::Response::new(RetrySchedulerWorkReply {
            operation: Some(map_applied_scheduler_operation(operation)?),
        }))
    }

    async fn cancel_scheduler_work(
        &self,
        request: tonic::Request<CancelSchedulerWorkRequest>,
    ) -> Result<tonic::Response<CancelSchedulerWorkReply>, tonic::Status> {
        let request = request.into_inner();
        zen_agent_ports::validate_scheduler_operator_reason(&request.operator_reason)
            .map_err(map_scheduler_input_error)?;
        let operation = self
            .scheduler_operations()?
            .cancel(
                SchedulerRetryRequest {
                    work: parse_scheduler_work_ref(request.work)?,
                    expected_state: parse_required_scheduler_execution_state(
                        request.expected_state,
                    )?,
                    expected_updated_at: parse_scheduler_time(&request.expected_updated_at)?,
                    operator_reason: request.operator_reason,
                },
                OffsetDateTime::now_utc(),
            )
            .await
            .map_err(map_scheduler_app_error)?;
        Ok(tonic::Response::new(CancelSchedulerWorkReply {
            operation: Some(map_applied_scheduler_operation(operation)?),
        }))
    }

    async fn preview_recover_stale_scheduler_work(
        &self,
        request: tonic::Request<PreviewRecoverStaleSchedulerWorkRequest>,
    ) -> Result<tonic::Response<PreviewRecoverStaleSchedulerWorkReply>, tonic::Status> {
        let request = request.into_inner();
        let limit = request.limit as usize;
        zen_agent_ports::validate_scheduler_queue_limit(limit)
            .map_err(map_scheduler_input_error)?;
        let kind = request
            .kind_code
            .map(|value| parse_scheduler_kind(&value))
            .transpose()?;
        let candidates = self
            .scheduler_operations()?
            .preview_recover_stale(kind, limit, OffsetDateTime::now_utc())
            .await
            .map_err(map_scheduler_app_error)?
            .into_iter()
            .map(map_scheduler_recovery_preview)
            .collect::<Result<Vec<_>, _>>()?;
        Ok(tonic::Response::new(
            PreviewRecoverStaleSchedulerWorkReply { candidates },
        ))
    }

    async fn apply_recover_stale_scheduler_work(
        &self,
        request: tonic::Request<ApplyRecoverStaleSchedulerWorkRequest>,
    ) -> Result<tonic::Response<ApplyRecoverStaleSchedulerWorkReply>, tonic::Status> {
        let request = request.into_inner();
        if request.preview_token.trim().is_empty() {
            return Err(tonic::Status::invalid_argument(
                "scheduler preview token is required",
            ));
        }
        zen_agent_ports::validate_scheduler_operator_reason(&request.operator_reason)
            .map_err(map_scheduler_input_error)?;
        let operation = self
            .scheduler_operations()?
            .apply_recover_stale(
                &request.preview_token,
                &request.operator_reason,
                OffsetDateTime::now_utc(),
            )
            .await
            .map_err(map_scheduler_app_error)?;
        Ok(tonic::Response::new(ApplyRecoverStaleSchedulerWorkReply {
            operation: Some(map_applied_scheduler_operation(operation)?),
        }))
    }
}

fn map_scheduler_status(
    value: AppSchedulerStatusSnapshot,
) -> Result<ProtoSchedulerStatusSnapshot, tonic::Status> {
    let (health_value, health_code) = map_scheduler_health(value.health);
    Ok(ProtoSchedulerStatusSnapshot {
        observed_at: format_scheduler_time(value.observed_at)?,
        health: Some(ProtoSchedulerHealthStateValue {
            value: health_value as i32,
            code: health_code.to_owned(),
        }),
        health_reasons: value
            .health_reasons
            .into_iter()
            .map(|reason| ProtoSchedulerHealthReasonSnapshot {
                code: reason.code,
                worker_kind_code: reason.worker_kind.map(|kind| kind.as_str().to_owned()),
            })
            .collect(),
        enabled: value.enabled,
        started_at: value.started_at.map(format_scheduler_time).transpose()?,
        workers: value
            .workers
            .into_iter()
            .map(|worker| {
                let (state_value, state_code) = map_scheduler_worker_state(worker.state);
                Ok(ProtoSchedulerWorkerSnapshot {
                    kind_code: worker.kind.as_str().to_owned(),
                    state: Some(ProtoSchedulerWorkerStateValue {
                        value: state_value as i32,
                        code: state_code.to_owned(),
                    }),
                    last_tick_at: worker.last_tick_at.map(format_scheduler_time).transpose()?,
                    last_success_at: worker
                        .last_success_at
                        .map(format_scheduler_time)
                        .transpose()?,
                    last_heartbeat_at: worker
                        .last_heartbeat_at
                        .map(format_scheduler_time)
                        .transpose()?,
                    last_error_code: worker.last_error_code,
                    last_duration_ms: worker.last_duration_ms,
                    completed_tick_count: worker.completed_tick_count,
                    failed_tick_count: worker.failed_tick_count,
                    skipped_overlap_count: worker.skipped_overlap_count,
                    throttle_multiplier: u32::from(worker.throttle_multiplier),
                })
            })
            .collect::<Result<Vec<_>, tonic::Status>>()?,
        queue: Some(ProtoSchedulerQueueMetricsSnapshot {
            due_count: value.queue.due_count,
            running_count: value.queue.running_count,
            retry_scheduled_count: value.queue.retry_scheduled_count,
            recovery_required_count: value.queue.recovery_required_count,
            dead_lettered_count: value.queue.dead_lettered_count,
            oldest_due_age_ms: value.queue.oldest_due_age_ms,
            active_lease_count: value.queue.active_lease_count,
            expired_lease_count: value.queue.expired_lease_count,
        }),
        process: Some(ProtoSchedulerProcessMetricsSnapshot {
            claimed_count: value.process.claimed_count,
            executed_count: value.process.executed_count,
            failed_count: value.process.failed_count,
            retry_scheduled_count: value.process.retry_scheduled_count,
            dead_lettered_count: value.process.dead_lettered_count,
            recovery_required_count: value.process.recovery_required_count,
            stale_fence_count: value.process.stale_fence_count,
            claim_conflict_count: value.process.claim_conflict_count,
            deduplicated_count: value.process.deduplicated_count,
            skipped_overlap_count: value.process.skipped_overlap_count,
        }),
    })
}

fn map_scheduler_queue_item(
    value: AppSchedulerQueueItemSnapshot,
) -> Result<ProtoSchedulerQueueItemSnapshot, tonic::Status> {
    Ok(ProtoSchedulerQueueItemSnapshot {
        work: Some(map_scheduler_work_ref(&value.work)),
        execution_state: Some(map_scheduler_execution_state(value.execution_state)),
        business_state_code: value.business_state_code,
        action_state_code: value.action_state_code,
        effective_due_at: value
            .effective_due_at
            .map(format_scheduler_time)
            .transpose()?,
        attempt_count: value.attempt_count,
        max_attempts: value.max_attempts,
        lease_state: Some(map_scheduler_lease_state(value.lease_state)),
        lease_expires_at: value
            .lease_expires_at
            .map(format_scheduler_time)
            .transpose()?,
        last_heartbeat_at: value
            .last_heartbeat_at
            .map(format_scheduler_time)
            .transpose()?,
        last_error_code: value.last_error_code,
        failure_class_code: value
            .failure_class
            .map(|failure| failure.as_str().to_owned()),
        recovery_note_code: value.recovery_note_code,
        updated_at: format_scheduler_time(value.updated_at)?,
    })
}

fn map_scheduler_work_detail(
    value: zen_agent_app::SchedulerWorkDetailSnapshot,
) -> Result<ProtoSchedulerWorkDetailSnapshot, tonic::Status> {
    Ok(ProtoSchedulerWorkDetailSnapshot {
        item: Some(map_scheduler_queue_item(value.item)?),
        safe_summary: value.safe_summary,
    })
}

fn map_scheduler_recovery_preview(
    value: AppSchedulerRecoveryPreviewSnapshot,
) -> Result<ProtoSchedulerRecoveryPreviewSnapshot, tonic::Status> {
    Ok(ProtoSchedulerRecoveryPreviewSnapshot {
        preview_token: value.preview_token,
        work: Some(map_scheduler_work_ref(&value.work)),
        expected_state: Some(map_scheduler_execution_state(value.expected_state)),
        expected_updated_at: format_scheduler_time(value.expected_updated_at)?,
        recovery_reason_code: value.recovery_reason.as_str().to_owned(),
        proposed_disposition: Some(map_scheduler_retry_disposition(value.proposed_disposition)),
        expires_at: format_scheduler_time(value.expires_at)?,
    })
}

fn map_applied_scheduler_operation(
    value: AppSchedulerOperationSnapshot,
) -> Result<ProtoSchedulerOperationSnapshot, tonic::Status> {
    match value.code {
        DomainSchedulerOperationResultCode::Applied => Ok(ProtoSchedulerOperationSnapshot {
            result: Some(ProtoSchedulerOperationResultValue {
                value: ProtoSchedulerOperationResult::Applied as i32,
                code: value.code.as_str().to_owned(),
            }),
            work: value.work.map(map_scheduler_work_detail).transpose()?,
        }),
        DomainSchedulerOperationResultCode::NotFound => {
            Err(tonic::Status::not_found("scheduler work not found"))
        }
        DomainSchedulerOperationResultCode::StaleExpectation => Err(tonic::Status::aborted(
            "scheduler work expectation is stale",
        )),
        DomainSchedulerOperationResultCode::InvalidState
        | DomainSchedulerOperationResultCode::PreviewExpired
        | DomainSchedulerOperationResultCode::UnsupportedKind => {
            Err(tonic::Status::failed_precondition(value.code.as_str()))
        }
    }
}

fn parse_scheduler_work_ref(
    value: Option<ProtoSchedulerWorkRef>,
) -> Result<DomainSchedulerWorkRef, tonic::Status> {
    let value =
        value.ok_or_else(|| tonic::Status::invalid_argument("scheduler work is required"))?;
    DomainSchedulerWorkRef::new(parse_scheduler_kind(&value.kind_code)?, value.work_id)
        .map_err(map_scheduler_input_error)
}

fn parse_scheduler_kind(value: &str) -> Result<DomainSchedulerWorkKind, tonic::Status> {
    DomainSchedulerWorkKind::parse(value.trim()).map_err(map_scheduler_input_error)
}

fn parse_required_scheduler_execution_state(
    value: Option<ProtoSchedulerExecutionStateValue>,
) -> Result<DomainSchedulerExecutionState, tonic::Status> {
    value
        .as_ref()
        .ok_or_else(|| tonic::Status::invalid_argument("scheduler execution state is required"))
        .and_then(parse_scheduler_execution_state)
}

fn parse_scheduler_execution_state(
    value: &ProtoSchedulerExecutionStateValue,
) -> Result<DomainSchedulerExecutionState, tonic::Status> {
    DomainSchedulerExecutionState::parse(value.code.trim()).map_err(map_scheduler_input_error)
}

fn parse_scheduler_time(value: &str) -> Result<OffsetDateTime, tonic::Status> {
    OffsetDateTime::parse(value.trim(), &time::format_description::well_known::Rfc3339)
        .map_err(|_| tonic::Status::invalid_argument("invalid scheduler timestamp"))
}

fn format_scheduler_time(value: OffsetDateTime) -> Result<String, tonic::Status> {
    value
        .format(&time::format_description::well_known::Rfc3339)
        .map_err(|_| tonic::Status::internal("scheduler timestamp formatting failed"))
}

fn map_scheduler_work_ref(value: &DomainSchedulerWorkRef) -> ProtoSchedulerWorkRef {
    ProtoSchedulerWorkRef {
        kind_code: value.kind.as_str().to_owned(),
        work_id: value.work_id.clone(),
    }
}

fn map_scheduler_execution_state(
    value: DomainSchedulerExecutionState,
) -> ProtoSchedulerExecutionStateValue {
    let proto = match value {
        DomainSchedulerExecutionState::Ready => ProtoSchedulerExecutionState::Ready,
        DomainSchedulerExecutionState::Claimed => ProtoSchedulerExecutionState::Claimed,
        DomainSchedulerExecutionState::Executing => ProtoSchedulerExecutionState::Executing,
        DomainSchedulerExecutionState::Succeeded => ProtoSchedulerExecutionState::Succeeded,
        DomainSchedulerExecutionState::RetryScheduled => {
            ProtoSchedulerExecutionState::RetryScheduled
        }
        DomainSchedulerExecutionState::DeadLettered => ProtoSchedulerExecutionState::DeadLettered,
        DomainSchedulerExecutionState::RecoveryRequired => {
            ProtoSchedulerExecutionState::RecoveryRequired
        }
        DomainSchedulerExecutionState::Canceled => ProtoSchedulerExecutionState::Canceled,
    };
    ProtoSchedulerExecutionStateValue {
        value: proto as i32,
        code: value.as_str().to_owned(),
    }
}

fn map_scheduler_lease_state(value: AppSchedulerLeaseState) -> ProtoSchedulerLeaseStateValue {
    let (proto, code) = match value {
        AppSchedulerLeaseState::None => (ProtoSchedulerLeaseState::None, "NONE"),
        AppSchedulerLeaseState::Active => (ProtoSchedulerLeaseState::Active, "ACTIVE"),
        AppSchedulerLeaseState::Expired => (ProtoSchedulerLeaseState::Expired, "EXPIRED"),
    };
    ProtoSchedulerLeaseStateValue {
        value: proto as i32,
        code: code.to_owned(),
    }
}

fn map_scheduler_retry_disposition(
    value: DomainSchedulerRetryDisposition,
) -> ProtoSchedulerRetryDispositionValue {
    let proto = match value {
        DomainSchedulerRetryDisposition::NoRetry => ProtoSchedulerRetryDisposition::NoRetry,
        DomainSchedulerRetryDisposition::RetryScheduled => {
            ProtoSchedulerRetryDisposition::RetryScheduled
        }
        DomainSchedulerRetryDisposition::DeadLettered => {
            ProtoSchedulerRetryDisposition::DeadLettered
        }
        DomainSchedulerRetryDisposition::RecoveryRequired => {
            ProtoSchedulerRetryDisposition::RecoveryRequired
        }
    };
    ProtoSchedulerRetryDispositionValue {
        value: proto as i32,
        code: value.as_str().to_owned(),
    }
}

fn map_scheduler_health(
    value: AppSchedulerHealthState,
) -> (ProtoSchedulerHealthState, &'static str) {
    match value {
        AppSchedulerHealthState::Disabled => (ProtoSchedulerHealthState::Disabled, "DISABLED"),
        AppSchedulerHealthState::Healthy => (ProtoSchedulerHealthState::Healthy, "HEALTHY"),
        AppSchedulerHealthState::Degraded => (ProtoSchedulerHealthState::Degraded, "DEGRADED"),
        AppSchedulerHealthState::Stalled => (ProtoSchedulerHealthState::Stalled, "STALLED"),
        AppSchedulerHealthState::RecoveryRequired => (
            ProtoSchedulerHealthState::RecoveryRequired,
            "RECOVERY_REQUIRED",
        ),
    }
}

fn map_scheduler_worker_state(
    value: AppSchedulerWorkerState,
) -> (ProtoSchedulerWorkerState, &'static str) {
    match value {
        AppSchedulerWorkerState::Disabled => (ProtoSchedulerWorkerState::Disabled, "DISABLED"),
        AppSchedulerWorkerState::Starting => (ProtoSchedulerWorkerState::Starting, "STARTING"),
        AppSchedulerWorkerState::Idle => (ProtoSchedulerWorkerState::Idle, "IDLE"),
        AppSchedulerWorkerState::Running => (ProtoSchedulerWorkerState::Running, "RUNNING"),
        AppSchedulerWorkerState::Throttled => (ProtoSchedulerWorkerState::Throttled, "THROTTLED"),
        AppSchedulerWorkerState::Stopping => (ProtoSchedulerWorkerState::Stopping, "STOPPING"),
        AppSchedulerWorkerState::Stopped => (ProtoSchedulerWorkerState::Stopped, "STOPPED"),
    }
}

fn map_scheduler_input_error(_error: anyhow::Error) -> tonic::Status {
    tonic::Status::invalid_argument("invalid scheduler operation input")
}

fn map_scheduler_app_error(error: anyhow::Error) -> tonic::Status {
    let message = error.to_string();
    if message.starts_with("scheduler queue limit")
        || message.starts_with("scheduler operator reason")
    {
        return tonic::Status::invalid_argument("invalid scheduler operation input");
    }
    tracing::warn!(
        reason_code = "scheduler.operations.failed",
        "scheduler operation failed"
    );
    tonic::Status::internal("scheduler operation failed")
}

pub async fn serve_with_listener_shutdown_and_config<F>(
    listener: TcpListener,
    config: ResolvedServiceConfig,
    shutdown: F,
) -> Result<()>
where
    F: std::future::Future<Output = ()> + Send + 'static,
{
    serve_with_listener_shutdown_config_and_test_overrides(listener, config, None, None, shutdown)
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
        None,
        shutdown,
    )
    .await
}

#[doc(hidden)]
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
    constrained_descriptor: Option<ConstrainedProcessDescriptorRegistrationForTest>,
    shutdown: F,
) -> Result<()>
where
    F: std::future::Future<Output = ()> + Send + 'static,
{
    let profile_owner = crate::mobile::ProfileOwner::acquire(&config.profile_dir)?;
    let prepared_access = crate::mobile::ServiceComposition::prepare_access_store(&config).await?;
    let mut grpc = ControlPlaneGrpc::new_with_test_overrides(
        &config,
        feishu_transport_override,
        constrained_descriptor,
        None,
    )
    .await?;
    grpc.control_plane_listener = listener.local_addr()?;
    grpc.team_ingress = grpc
        .team_ingress
        .clone()
        .with_grpc_authority(listener.local_addr()?.to_string());
    let mut composition = crate::mobile::ServiceComposition::from_grpc(
        &config,
        grpc.clone(),
        profile_owner,
        prepared_access,
    )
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
    let grpc = grpc.with_scheduler_operations(scheduler_operations);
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
    let stopping = tokio_util::sync::CancellationToken::new();
    let mut http_task = if grpc.team_ingress.team_enforced()
        && config.feishu.as_ref().is_some_and(|f| f.login.is_some())
    {
        let auth = config.auth.as_ref().expect("team authentication config");
        let http_listener = TcpListener::bind(&auth.listen_address).await?;
        let router = crate::team_auth::router(grpc.team_ingress.clone());
        let stop = stopping.clone();
        Some(tokio::spawn(async move {
            axum::serve(http_listener, router)
                .with_graceful_shutdown(stop.cancelled_owned())
                .await
        }))
    } else if let (Some(c), Some(state)) = (&config.mobile_http, composition.state()) {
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
    composition.ready();
    let grpc_stopping = stopping.clone();

    let server = Server::builder()
        .layer(crate::team_auth::TeamGrpcLayer(grpc.team_ingress.clone()))
        .add_service(
            zen_agent_proto::control::team_auth_control_server::TeamAuthControlServer::new(
                grpc.team_ingress.clone(),
            ),
        )
        .add_service(HealthControlServer::new(grpc.clone()))
        .add_service(RuntimeControlServer::new(grpc.clone()))
        .add_service(ExtensionControlServer::new(grpc.clone()))
        .add_service(ChannelControlServer::new(grpc.clone()))
        .add_service(CompatibilityControlServer::new(grpc.clone()))
        .add_service(StewardshipControlServer::new(grpc.clone()))
        .add_service(AutonomyControlServer::new(grpc.clone()))
        .add_service(ProviderControlServer::new(grpc.clone()))
        .add_service(ApprovalControlServer::new(grpc.clone()))
        .add_service(ProfileControlServer::new(grpc.clone()))
        .add_service(SkillCandidateControlServer::new(grpc.clone()))
        .add_service(LearningIntentControlServer::new(grpc.clone()))
        .add_service(SkillLifecycleControlServer::new(grpc.clone()))
        .add_service(MemoryEvidenceControlServer::new(grpc.clone()))
        .add_service(KnowledgeControlServer::new(grpc.clone()))
        .add_service(TaskControlServer::new(grpc.clone()))
        .add_service(DiagnosticsControlServer::new(grpc.clone()))
        .add_service(SchedulerControlServer::new(grpc.clone()))
        .add_service(SessionControlServer::new(grpc))
        .serve_with_incoming_shutdown(
            TcpListenerStream::new(listener),
            grpc_stopping.cancelled_owned(),
        );
    tokio::pin!(server);
    tokio::pin!(shutdown);
    let (server_result, drain_result) = tokio::select! {
        result=&mut server => {
            if let Some(semantic)=&semantic_for_shutdown {semantic.stop();}
            if let Some(history)=&history_for_shutdown {history.stop();}
            if let Some(feedback)=&feedback_for_shutdown {feedback.stop();}
            composition.stop_ingress(); stopping.cancel();
            (result, composition.drain_mobile().await)
        }
        _=&mut shutdown => {
            if let Some(semantic)=&semantic_for_shutdown {semantic.stop();}
            if let Some(history)=&history_for_shutdown {history.stop();}
            if let Some(feedback)=&feedback_for_shutdown {feedback.stop();}
            composition.stop_ingress(); stopping.cancel();
            let deadline=composition.shutdown_deadline();
            let (drain, result)=tokio::join!(composition.drain_mobile(),tokio::time::timeout_at(deadline,&mut server));
            (match result {Ok(r)=>r,Err(_)=>Ok(())},drain)
        }
    };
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
    if let Some(mut task) = http_task.take() {
        if tokio::time::timeout(std::time::Duration::from_secs(1), &mut task)
            .await
            .is_err()
        {
            task.abort();
            let _ = task.await;
        }
    }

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
    let (scheduler_result, _, delivery_drained, cleanup_result) = tokio::join!(
        scheduler.shutdown(),
        approval_expiry.shutdown(),
        join_worker(delivery_ticker_task),
        cleanup_worker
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

fn provider_status_route(
    route_id: impl Into<String>,
    status: &ResolvedProviderStatus,
) -> ModelRouteDescriptor {
    ModelRouteDescriptor::from_provider_status(
        route_id,
        status.provider.clone(),
        status.active_model.clone(),
        status.tool_calls,
        status.streaming,
        status.max_context_units,
        StdDuration::from_secs(status.timeout_secs),
        StdDuration::from_secs(status.stream_idle_timeout_secs),
    )
}

fn apply_service_reliability_timeouts(
    status: &mut ResolvedProviderStatus,
    reliability: &ResolvedModelReliabilityConfig,
) {
    status.timeout_secs = reliability.request_timeout_secs;
    status.stream_idle_timeout_secs = reliability.stream_idle_timeout_secs;
}

#[allow(dead_code)]
fn default_configured_route() -> ModelRouteDescriptor {
    ModelRouteDescriptor::from_provider_status(
        "primary",
        "configured",
        "configured",
        true,
        false,
        None,
        StdDuration::from_secs(30),
        StdDuration::from_secs(30),
    )
}

fn build_chat_model(config: &ResolvedChatModelConfig) -> Result<ConfiguredChatModel> {
    let status = config.provider_status();
    if should_use_taiyi_provider_impl()? && status.api_format.as_str() != "stub" {
        return build_taiyi_chat_model_from_provider_status(&status);
    }

    match config {
        ResolvedChatModelConfig::Stub { .. } => Ok(ConfiguredChatModel::Stub(StubChatModel)),
        ResolvedChatModelConfig::OpenAiCompatible {
            base_url,
            model,
            api_key_env,
            timeout_secs,
            ..
        } => {
            let api_key = std::env::var(api_key_env)
                .ok()
                .map(|value| value.trim().to_owned())
                .filter(|value| !value.is_empty())
                .ok_or_else(|| anyhow::anyhow!("missing api key env value for {api_key_env}"))?;
            Ok(ConfiguredChatModel::OpenAiCompatible(
                OpenAiCompatibleChatModel::new(
                    base_url.clone(),
                    model.clone(),
                    api_key,
                    std::time::Duration::from_secs(*timeout_secs),
                )?,
            ))
        }
    }
}

fn build_chat_model_from_provider_status(
    status: &ResolvedProviderStatus,
) -> Result<ConfiguredChatModel> {
    if should_use_taiyi_provider_impl()? && status.api_format.as_str() != "stub" {
        return build_taiyi_chat_model_from_provider_status(status);
    }

    match status.api_format.as_str() {
        "stub" => Ok(ConfiguredChatModel::Stub(StubChatModel)),
        "openai_compatible" => {
            let base_url = status
                .base_url
                .clone()
                .ok_or_else(|| anyhow::anyhow!("provider status missing base_url"))?;
            let api_key_env = status
                .api_key_env
                .clone()
                .ok_or_else(|| anyhow::anyhow!("provider status missing api_key_env"))?;
            let api_key = std::env::var(&api_key_env)
                .ok()
                .map(|value| value.trim().to_owned())
                .filter(|value| !value.is_empty())
                .ok_or_else(|| anyhow::anyhow!("missing api key env value for {api_key_env}"))?;
            Ok(ConfiguredChatModel::OpenAiCompatible(
                OpenAiCompatibleChatModel::new(
                    base_url,
                    status.active_model.clone(),
                    api_key,
                    std::time::Duration::from_secs(status.timeout_secs),
                )?,
            ))
        }
        "anthropic_compatible" => {
            let base_url = status
                .base_url
                .clone()
                .ok_or_else(|| anyhow::anyhow!("provider status missing base_url"))?;
            let api_key_env = status
                .api_key_env
                .clone()
                .ok_or_else(|| anyhow::anyhow!("provider status missing api_key_env"))?;
            let api_key = std::env::var(&api_key_env)
                .ok()
                .map(|value| value.trim().to_owned())
                .filter(|value| !value.is_empty())
                .ok_or_else(|| NormalizedProviderError::auth_missing(&api_key_env))?;
            let api_version = status
                .api_version
                .clone()
                .ok_or_else(|| anyhow::anyhow!("provider status missing api_version"))?;
            Ok(ConfiguredChatModel::AnthropicCompatible(
                AnthropicCompatibleChatModel::new(
                    base_url,
                    status.active_model.clone(),
                    api_key,
                    api_version,
                    std::time::Duration::from_secs(status.timeout_secs),
                )?,
            ))
        }
        provider => Err(anyhow::anyhow!(
            "unsupported provider api format in runtime status `{provider}`"
        )),
    }
}

fn should_use_taiyi_provider_impl() -> Result<bool> {
    match std::env::var("ZEN_AGENT_LLM_PROVIDER_IMPL")
        .unwrap_or_else(|_| "taiyi".to_owned())
        .to_ascii_lowercase()
        .as_str()
    {
        "taiyi" => Ok(true),
        "legacy" | "" => Ok(false),
        other => Err(anyhow::anyhow!(
            "unsupported ZEN_AGENT_LLM_PROVIDER_IMPL `{other}`"
        )),
    }
}

fn build_taiyi_chat_model_from_provider_status(
    status: &ResolvedProviderStatus,
) -> Result<ConfiguredChatModel> {
    let api_format = parse_provider_api_format(&status.api_format)?;
    let credential_env_names = status.api_key_env.clone().into_iter().collect::<Vec<_>>();
    for api_key_env in &credential_env_names {
        let _ = std::env::var(api_key_env)
            .ok()
            .map(|value| value.trim().to_owned())
            .filter(|value| !value.is_empty())
            .ok_or_else(|| NormalizedProviderError::auth_missing(api_key_env))?;
    }
    let projection = provider_status_to_runtime_config(&ZenAgentProviderStatusInput {
        profile_id: status.provider.clone(),
        provider_id: status.provider.clone(),
        api_format,
        base_url: status.base_url.clone(),
        api_version: status.api_version.clone(),
        credential_ref: status.api_key_env.clone(),
        credential_env_names,
        active_model: status.active_model.clone(),
        supports_tools: status.tool_calls,
        supports_streaming: status.streaming,
        max_context_units: status.max_context_units,
        readiness_state: "ready".to_owned(),
        trust_state: "trusted".to_owned(),
        fallback_routes: Vec::new(),
    })?;
    let metadata =
        TaiyiChatModelMetadata::new(status.provider.clone(), status.active_model.clone())
            .with_tools(
                status.tool_calls,
                status.tool_calls_unsupported_reason.clone(),
            )
            .with_streaming(
                status.streaming,
                status.streaming_unsupported_reason.clone(),
            )
            .with_max_context_units(status.max_context_units)
            .with_provider_profile(Some(status.provider.clone()));

    let limits = crate::config::single_request_output_tokens()?
        .map(SingleRequestLimits::new)
        .transpose()?;
    Ok(ConfiguredChatModel::Taiyi(
        TaiyiChatModel::from_runtime_projection_with_limits(
            projection,
            metadata,
            status.timeout_secs.saturating_mul(1_000).max(1),
            limits,
        )?,
    ))
}

async fn seed_default_provider_profile(
    store: &SqliteRuntimeStateStore,
    status: &ResolvedProviderStatus,
) -> Result<()> {
    let default_name = ProviderProfileName::new("default")?;
    if let Some(existing) = store.get_provider_profile_by_name(&default_name).await? {
        // Bootstrap profile stays aligned with service.json chat_model on every start so
        // operator surfaces (GetProviderStatus/ListModels) cannot drift from the
        // configuration used to construct the in-memory chat model.
        let profile =
            build_default_provider_profile_from_status_with_id(status, existing.profile_id)?;
        store.upsert_provider_profile(profile).await?;
        return Ok(());
    }

    if store.get_active_provider_profile().await?.is_some() {
        // A non-default active profile owns provider runtime; leave it alone.
        return Ok(());
    }

    let profile = build_default_provider_profile_from_status_with_id(
        status,
        ProviderProfileId(uuid::Uuid::new_v4()),
    )?;
    store.upsert_provider_profile(profile).await?;
    Ok(())
}

fn build_default_provider_profile_from_status_with_id(
    status: &ResolvedProviderStatus,
    profile_id: ProviderProfileId,
) -> Result<ProviderProfile> {
    let max_context_units = status.max_context_units.unwrap_or(8_000);
    let credential_ref = status
        .api_key_env
        .as_ref()
        .map(|_| CredentialReference::new("provider.openai-compatible.default"))
        .transpose()?;
    ProviderProfile::new(
        profile_id,
        ProviderProfileName::new("default")?,
        status.provider.clone(),
        api_format_from_provider(&status.provider)?,
        if credential_ref.is_some() {
            ProviderAuthSource::CredentialRef
        } else {
            ProviderAuthSource::None
        },
        credential_ref,
        status.base_url.clone(),
        status.api_version.clone(),
        status.active_model.clone(),
        status.active_model.clone(),
        status
            .models
            .iter()
            .map(provider_model_descriptor_from_resolved)
            .collect(),
        status.tool_calls_state.clone(),
        status.tool_calls_unsupported_reason.clone(),
        status.streaming_state.clone(),
        status.streaming_unsupported_reason.clone(),
        max_context_units,
        auto_compact_threshold(max_context_units),
        ProviderProfileReadinessState::Ready,
        Some("provider.default".to_owned()),
    )
}

async fn seed_default_provider_trust_policy(store: &SqliteRuntimeStateStore) -> Result<()> {
    let source_id = ExternalSourceId::new("provider.default")?;
    if store
        .get_trust_policy_for_source(ExternalSourceKind::Provider, &source_id)
        .await?
        .is_some()
    {
        return Ok(());
    }
    let policy = ExternalSourceTrustPolicy::new(
        ExternalSourceTrustPolicyId(uuid::Uuid::new_v4()),
        ExternalSourceKind::Provider,
        source_id,
        vec![CredentialScope::Provider],
        vec![ToolPermissionLevel::Read],
        vec![SourceTransport::Local],
        false,
        false,
        SecretInjectionMode::EnvReferenceOnly,
        SourceDiagnosticsVisibility::RedactedSummary,
        None,
        Some("default-redaction".to_owned()),
        ExternalSourceTrustReadinessState::Trusted,
    )?;
    store.upsert_trust_policy(policy).await?;
    Ok(())
}

fn resolved_status_from_provider_profile(profile: &ProviderProfile) -> ResolvedProviderStatus {
    let active = profile.active_model_descriptor();
    ResolvedProviderStatus {
        provider: profile.provider.clone(),
        api_format: profile.api_format.as_str().to_owned(),
        configured_tool_name_policy: ToolNamePolicy::Auto,
        effective_tool_name_policy: ToolNamePolicy::Auto.resolve(profile.api_format),
        provider_family: Some(profile.provider_family().as_str().to_owned()),
        api_version: profile.api_version.clone(),
        active_model: profile.active_model.clone(),
        base_url: profile.base_url.clone(),
        api_key_env: profile
            .credential_ref
            .as_ref()
            .map(|credential_ref| credential_ref.as_str().to_owned()),
        timeout_secs: 30,
        stream_idle_timeout_secs: 30,
        streaming: active
            .map(|model| model.supports_streaming)
            .unwrap_or(profile.streaming_state == "supported"),
        tool_calls: active
            .map(|model| model.supports_tools)
            .unwrap_or(profile.tool_calls_state == "supported"),
        streaming_state: active
            .map(|model| model.streaming_state.clone())
            .unwrap_or_else(|| profile.streaming_state.clone()),
        streaming_unsupported_reason: active
            .and_then(|model| model.streaming_unsupported_reason.clone())
            .or_else(|| profile.streaming_unsupported_reason.clone()),
        tool_calls_state: active
            .map(|model| model.tool_calls_state.clone())
            .unwrap_or_else(|| profile.tool_calls_state.clone()),
        tool_calls_unsupported_reason: active
            .and_then(|model| model.tool_calls_unsupported_reason.clone())
            .or_else(|| profile.tool_calls_unsupported_reason.clone()),
        max_context_units: active
            .and_then(|model| model.max_context_units)
            .or(Some(profile.max_context_units)),
        unsupported_feature_reason: None,
        models: profile
            .allowed_models
            .iter()
            .map(resolved_model_entry_from_provider_descriptor)
            .collect(),
    }
}

fn provider_profile_from_json(value: &str) -> Result<ProviderProfile> {
    let value: serde_json::Value = serde_json::from_str(value)?;
    let profile_name = string_field(&value, "profile_name")?;
    let provider = string_field(&value, "provider")?;
    let api_format = string_field(&value, "api_format")?;
    let auth_source = string_field(&value, "auth_source")?;
    let credential_ref = value
        .get("credential_ref")
        .and_then(|value| value.as_str())
        .map(CredentialReference::new)
        .transpose()?;
    let allowed_models = value
        .get("allowed_models")
        .and_then(|value| value.as_array())
        .ok_or_else(|| anyhow::anyhow!("allowed_models must be an array"))?
        .iter()
        .map(provider_model_descriptor_from_json)
        .collect::<Result<Vec<_>>>()?;
    let max_context_units = u32_field(&value, "max_context_units")?;
    let api_version = value
        .get("api_version")
        .and_then(|value| value.as_str())
        .map(str::to_owned);
    ProviderProfile::new(
        ProviderProfileId(uuid::Uuid::new_v4()),
        ProviderProfileName::new(profile_name)?,
        provider,
        parse_provider_api_format(&api_format)?,
        parse_provider_auth_source(&auth_source)?,
        credential_ref,
        value
            .get("base_url")
            .and_then(|value| value.as_str())
            .map(str::to_owned),
        api_version,
        string_field(&value, "default_model")?,
        string_field(&value, "active_model")?,
        allowed_models,
        value
            .get("tool_calls_state")
            .and_then(|value| value.as_str())
            .unwrap_or("supported")
            .to_owned(),
        value
            .get("tool_calls_unsupported_reason")
            .and_then(|value| value.as_str())
            .map(str::to_owned),
        value
            .get("streaming_state")
            .and_then(|value| value.as_str())
            .unwrap_or("supported")
            .to_owned(),
        value
            .get("streaming_unsupported_reason")
            .and_then(|value| value.as_str())
            .map(str::to_owned),
        max_context_units,
        u32_field(&value, "auto_compact_threshold")?,
        ProviderProfileReadinessState::Ready,
        value
            .get("trust_policy_ref")
            .and_then(|value| value.as_str())
            .map(str::to_owned),
    )
}

fn resolve_switched_provider_status(
    current: &ResolvedProviderStatus,
    selected: &ResolvedModelEntry,
) -> ResolvedProviderStatus {
    let mut next = current.clone();
    next.active_model = selected.model.clone();
    next.streaming = selected.supports_streaming;
    next.tool_calls = selected.supports_tools;
    next.streaming_state = selected.streaming_state.clone();
    next.streaming_unsupported_reason = selected.streaming_unsupported_reason.clone();
    next.tool_calls_state = selected.tool_calls_state.clone();
    next.tool_calls_unsupported_reason = selected.tool_calls_unsupported_reason.clone();
    next.max_context_units = selected.max_context_units;
    next
}

fn provider_model_descriptor_from_resolved(entry: &ResolvedModelEntry) -> ProviderModelDescriptor {
    let mut descriptor = ProviderModelDescriptor::new(
        entry.model.clone(),
        entry.display_name.clone(),
        entry.max_context_units,
        entry.supports_tools,
        entry.supports_streaming,
    );
    descriptor.tool_calls_state = entry.tool_calls_state.clone();
    descriptor.tool_calls_unsupported_reason = entry.tool_calls_unsupported_reason.clone();
    descriptor.streaming_state = entry.streaming_state.clone();
    descriptor.streaming_unsupported_reason = entry.streaming_unsupported_reason.clone();
    descriptor
}

fn resolved_model_entry_from_provider_descriptor(
    entry: &ProviderModelDescriptor,
) -> ResolvedModelEntry {
    ResolvedModelEntry {
        model: entry.model.clone(),
        display_name: entry.display_name.clone(),
        max_context_units: entry.max_context_units,
        supports_tools: entry.supports_tools,
        supports_streaming: entry.supports_streaming,
        timeout_secs: None,
        stream_idle_timeout_secs: None,
        tool_calls_state: entry.tool_calls_state.clone(),
        tool_calls_unsupported_reason: entry.tool_calls_unsupported_reason.clone(),
        streaming_state: entry.streaming_state.clone(),
        streaming_unsupported_reason: entry.streaming_unsupported_reason.clone(),
    }
}

fn provider_model_descriptor_from_json(
    value: &serde_json::Value,
) -> Result<ProviderModelDescriptor> {
    let supports_tools = bool_field(value, "supports_tools")?;
    let supports_streaming = bool_field(value, "supports_streaming")?;
    let mut descriptor = ProviderModelDescriptor::new(
        string_field(value, "model")?,
        string_field(value, "display_name")?,
        value
            .get("max_context_units")
            .and_then(|value| value.as_u64())
            .map(u64_to_u32)
            .transpose()?,
        supports_tools,
        supports_streaming,
    );
    if let Some(reason) = value
        .get("tool_calls_unsupported_reason")
        .and_then(|value| value.as_str())
    {
        descriptor.tool_calls_unsupported_reason = Some(reason.to_owned());
    }
    if let Some(reason) = value
        .get("streaming_unsupported_reason")
        .and_then(|value| value.as_str())
    {
        descriptor.streaming_unsupported_reason = Some(reason.to_owned());
    }
    Ok(descriptor)
}

fn api_format_from_provider(provider: &str) -> Result<ProviderApiFormat> {
    match provider {
        "stub" => Ok(ProviderApiFormat::Stub),
        "openai-compatible" | "openai_compatible" => Ok(ProviderApiFormat::OpenAiCompatible),
        "anthropic" => Ok(ProviderApiFormat::AnthropicCompatible),
        _ => Err(anyhow::anyhow!("unsupported provider profile api format")),
    }
}

fn parse_provider_api_format(value: &str) -> Result<ProviderApiFormat> {
    match value {
        "stub" => Ok(ProviderApiFormat::Stub),
        "openai_compatible" | "openai-compatible" => Ok(ProviderApiFormat::OpenAiCompatible),
        "anthropic_compatible" | "anthropic-compatible" => {
            Ok(ProviderApiFormat::AnthropicCompatible)
        }
        _ => Err(anyhow::anyhow!("unknown provider api_format: {value}")),
    }
}

fn parse_provider_auth_source(value: &str) -> Result<ProviderAuthSource> {
    match value {
        "none" => Ok(ProviderAuthSource::None),
        "credential_ref" => Ok(ProviderAuthSource::CredentialRef),
        _ => Err(anyhow::anyhow!("unknown provider auth_source: {value}")),
    }
}

fn auto_compact_threshold(max_context_units: u32) -> u32 {
    let threshold = max_context_units.saturating_mul(3) / 4;
    threshold.clamp(1, max_context_units.saturating_sub(1).max(1))
}

fn string_field(value: &serde_json::Value, field: &str) -> Result<String> {
    value
        .get(field)
        .and_then(|value| value.as_str())
        .map(str::to_owned)
        .ok_or_else(|| anyhow::anyhow!("{field} must be a string"))
}

fn bool_field(value: &serde_json::Value, field: &str) -> Result<bool> {
    value
        .get(field)
        .and_then(|value| value.as_bool())
        .ok_or_else(|| anyhow::anyhow!("{field} must be a bool"))
}

fn u32_field(value: &serde_json::Value, field: &str) -> Result<u32> {
    value
        .get(field)
        .and_then(|value| value.as_u64())
        .map(u64_to_u32)
        .transpose()?
        .ok_or_else(|| anyhow::anyhow!("{field} must be a u32"))
}

fn u64_to_u32(value: u64) -> Result<u32> {
    u32::try_from(value).map_err(|_| anyhow::anyhow!("u32 value out of range: {value}"))
}

fn internal_error(error: anyhow::Error) -> tonic::Status {
    tonic::Status::internal(error.to_string())
}

fn map_normalized_provider_status(
    error: &zen_agent_domain::NormalizedProviderError,
) -> tonic::Status {
    match error.category.as_str() {
        "auth_missing" | "auth_rejected" => tonic::Status::unauthenticated(error.message.clone()),
        "timeout" => tonic::Status::deadline_exceeded(error.message.clone()),
        "http_error" => tonic::Status::unavailable(error.message.clone()),
        "unsupported_capability" => tonic::Status::failed_precondition(error.message.clone()),
        "schema_mismatch" => tonic::Status::data_loss(error.message.clone()),
        _ => tonic::Status::internal(error.message.clone()),
    }
}

fn provider_check_output_from_error(error: anyhow::Error) -> ProviderCheckRunOutput {
    if let Some(normalized) = error.downcast_ref::<NormalizedProviderError>() {
        let reason_code = match normalized.category.as_str() {
            "auth_missing" | "auth_rejected" => "provider.anthropic.check.auth_rejected",
            "rate_limited" => "provider.anthropic.check.rate_limited",
            "timeout" => "provider.anthropic.check.timeout",
            "schema_mismatch" => "provider.anthropic.check.schema_mismatch",
            "prompt_too_long" => "provider.anthropic.check.prompt_too_long",
            _ => "provider.anthropic.check.failed",
        };
        return ProviderCheckRunOutput {
            status: "failed".to_owned(),
            reason_code: reason_code.to_owned(),
            message: normalized.operator_note.clone(),
        };
    }

    ProviderCheckRunOutput {
        status: "failed".to_owned(),
        reason_code: "provider.anthropic.check.failed".to_owned(),
        message: "Provider check failed".to_owned(),
    }
}

fn map_provider_status_snapshot(
    status: ResolvedProviderStatus,
    runtime_implementation: String,
    latest_check: Option<&zen_agent_domain::ProviderCheckEvidence>,
) -> ProviderStatusSnapshot {
    let active_route_summary = format!("{}/{}", status.provider, status.active_model);
    let streaming_mode = if status.streaming {
        "stream"
    } else {
        "complete_fallback"
    }
    .to_owned();
    let latest_provider_check_status = latest_check
        .map(|check| check.status.as_str().to_owned())
        .unwrap_or_default();
    let latest_provider_check_reason = latest_check
        .map(|check| check.reason_code.as_str().to_owned())
        .unwrap_or_default();
    ProviderStatusSnapshot {
        provider: status.provider,
        active_model: status.active_model,
        base_url: status.base_url,
        api_key_env: status.api_key_env,
        timeout_secs: status.timeout_secs,
        streaming: status.streaming,
        tool_calls: status.tool_calls,
        max_context_units: status.max_context_units,
        unsupported_feature_reason: status.unsupported_feature_reason,
        streaming_state: status.streaming_state,
        streaming_unsupported_reason: status.streaming_unsupported_reason,
        tool_calls_state: status.tool_calls_state,
        tool_calls_unsupported_reason: status.tool_calls_unsupported_reason,
        api_format: status.api_format,
        configured_tool_name_policy: status.configured_tool_name_policy.as_str().to_owned(),
        effective_tool_name_policy: status.effective_tool_name_policy.as_str().to_owned(),
        provider_family: status.provider_family.unwrap_or_default(),
        api_version: status.api_version,
        runtime_implementation,
        active_route_summary,
        fallback_routes: Vec::<ProviderRouteSummary>::new(),
        streaming_mode,
        catalog_validation_state: "not_enforced".to_owned(),
        rollback_hint: "set ZEN_AGENT_LLM_PROVIDER_IMPL=legacy".to_owned(),
        latest_provider_check_status,
        latest_provider_check_reason,
        latest_provider_fallback_summary: "none".to_owned(),
        latest_provider_error_category: String::new(),
        latest_provider_error_message: String::new(),
    }
}

async fn map_provider_profile_snapshots_with_latest(
    store: &SqliteRuntimeStateStore,
    profiles: &[ProviderProfile],
) -> Result<Vec<ProtoProviderProfileSnapshot>> {
    let mut snapshots = Vec::with_capacity(profiles.len());
    for profile in profiles {
        snapshots.push(map_provider_profile_snapshot_with_latest(store, profile).await?);
    }
    Ok(snapshots)
}

async fn map_provider_profile_snapshot_with_latest(
    store: &SqliteRuntimeStateStore,
    profile: &ProviderProfile,
) -> Result<ProtoProviderProfileSnapshot> {
    let latest_check = store
        .latest_provider_check_evidence(profile.profile_name.as_str())
        .await?
        .map(zen_agent_app::snapshot_from_evidence)
        .map(map_provider_check_evidence_snapshot);
    Ok(map_provider_profile_snapshot(profile, latest_check))
}

fn map_provider_profile_snapshot(
    profile: &ProviderProfile,
    latest_check: Option<ProviderCheckEvidenceSnapshot>,
) -> ProtoProviderProfileSnapshot {
    let snapshot = zen_agent_app::build_provider_profile_snapshot(profile);
    ProtoProviderProfileSnapshot {
        profile_id: snapshot.profile_id,
        profile_name: snapshot.profile_name,
        provider: snapshot.provider,
        api_format: snapshot.api_format,
        auth_source: snapshot.auth_source,
        credential_ref: snapshot.credential_ref,
        base_url_host_summary: snapshot.base_url_host_summary,
        default_model: snapshot.default_model,
        active_model: snapshot.active_model,
        allowed_model_count: snapshot.allowed_model_count,
        tool_calls_state: snapshot.tool_calls_state,
        tool_calls_unsupported_reason: snapshot.tool_calls_unsupported_reason,
        streaming_state: snapshot.streaming_state,
        streaming_unsupported_reason: snapshot.streaming_unsupported_reason,
        max_context_units: snapshot.max_context_units,
        auto_compact_threshold: snapshot.auto_compact_threshold,
        readiness_state: snapshot.readiness_state,
        trust_policy_ref: snapshot.trust_policy_ref,
        provider_family: snapshot.provider_family,
        api_version: snapshot.api_version,
        endpoint_posture: snapshot.endpoint_posture,
        latest_check,
    }
}

fn map_provider_check_evidence_snapshot(
    snapshot: AppProviderCheckSnapshot,
) -> ProviderCheckEvidenceSnapshot {
    ProviderCheckEvidenceSnapshot {
        provider: snapshot.provider,
        provider_family: snapshot.provider_family,
        profile_name: snapshot.profile_name,
        profile_id: snapshot.profile_id,
        active_model: snapshot.active_model,
        api_format: snapshot.api_format,
        api_version: snapshot.api_version,
        base_url_host_summary: snapshot.base_url_host_summary,
        transport: snapshot.transport,
        credential_ref: snapshot.credential_ref,
        trust_state: snapshot.trust_state,
        endpoint_posture: snapshot.endpoint_posture,
        redaction_marker: snapshot.redaction_marker,
        checked_at: snapshot.checked_at,
        status: snapshot.status,
        reason_code: snapshot.reason_code,
        message: snapshot.message,
    }
}

fn provider_profile_readiness_input(
    profile: &ProviderProfile,
) -> zen_agent_app::ProviderProfileReadinessInput {
    zen_agent_app::ProviderProfileReadinessInput {
        active_profile_name: Some(profile.profile_name.as_str().to_owned()),
        provider: Some(profile.provider.clone()),
        provider_family: Some(profile.provider_family().as_str().to_owned()),
        api_format: Some(profile.api_format.as_str().to_owned()),
        api_version: profile.api_version.clone(),
        endpoint_posture: Some(profile.endpoint_posture(true).as_str().to_owned()),
        base_url_host_summary: profile.base_url_host_summary.clone(),
        credential_ref: profile
            .credential_ref
            .as_ref()
            .map(|credential_ref| credential_ref.as_str().to_owned()),
        credential_state: None,
        default_model: Some(profile.default_model.clone()),
        active_model: Some(profile.active_model.clone()),
        allowed_model_count: profile.allowed_models.len(),
        tool_calls_state: profile.tool_calls_state.clone(),
        streaming_state: profile.streaming_state.clone(),
        max_context_units: Some(profile.max_context_units),
        auto_compact_threshold: Some(profile.auto_compact_threshold),
        readiness_state: profile.readiness_state.as_str().to_owned(),
        trust_policy_ref: profile.trust_policy_ref.clone(),
        trust_policy_state: profile
            .trust_policy_ref
            .as_ref()
            .map(|_| "trusted".to_owned()),
        reason_codes: vec![],
    }
}

fn map_model_descriptor(model: ResolvedModelEntry) -> ModelDescriptor {
    ModelDescriptor {
        model: model.model,
        display_name: model.display_name,
        max_context_units: model.max_context_units,
        supports_tools: model.supports_tools,
        supports_streaming: model.supports_streaming,
        streaming_state: model.streaming_state,
        streaming_unsupported_reason: model.streaming_unsupported_reason,
        tool_calls_state: model.tool_calls_state,
        tool_calls_unsupported_reason: model.tool_calls_unsupported_reason,
    }
}

fn map_gateway_submit_reply(
    result: zen_agent_app::GatewaySubmitPromptResult,
) -> SubmitGatewayPromptReply {
    SubmitGatewayPromptReply {
        session_id: result.session_id,
        task_id: result.task_id,
        task_lifecycle_state: result.task_lifecycle_state,
        created_session: result.created_session,
        applied_skills: result.applied_skills,
    }
}

fn map_channel_ingress_reply(
    result: zen_agent_app::ChannelIngressResult,
) -> SubmitChannelIngressReply {
    SubmitChannelIngressReply {
        session_id: result.session_id,
        task_id: result.task_id,
        task_lifecycle_state: result.task_lifecycle_state,
        created_session: result.created_session,
        duplicate_ingress: result.duplicate_ingress,
        binding_state: result.binding_state,
        binding_decision_id: result.binding_decision_id.unwrap_or_default(),
        ingress_diagnostic_id: result.ingress_diagnostic_id.unwrap_or_default(),
        duplicate_reason: result.duplicate_reason.unwrap_or_default(),
    }
}

fn map_submit_ingress_error(error: zen_agent_app::SubmitIngressError) -> tonic::Status {
    match error {
        zen_agent_app::SubmitIngressError::Validation(error) => {
            tonic::Status::invalid_argument(error.to_string())
        }
        zen_agent_app::SubmitIngressError::Delegated(error) => {
            let message = error.to_string();
            if message == "gateway not found" || message.starts_with("channel not found:") {
                tonic::Status::not_found(message)
            } else if message == "session interrupted" || message.starts_with("channel disabled:") {
                tonic::Status::failed_precondition(message)
            } else {
                internal_error(error)
            }
        }
    }
}

#[cfg(test)]
mod unified_ingress_status_tests {
    use super::*;

    #[test]
    fn unified_ingress_error_mapping_preserves_status_classes() {
        let validation = map_submit_ingress_error(zen_agent_app::SubmitIngressError::Validation(
            zen_agent_app::SubmitIngressValidationError::UnsupportedIngressKind,
        ));
        assert_eq!(validation.code(), tonic::Code::InvalidArgument);

        let not_found = map_submit_ingress_error(zen_agent_app::SubmitIngressError::Delegated(
            anyhow::anyhow!("channel not found: missing.default"),
        ));
        assert_eq!(not_found.code(), tonic::Code::NotFound);

        let precondition = map_submit_ingress_error(zen_agent_app::SubmitIngressError::Delegated(
            anyhow::anyhow!("session interrupted"),
        ));
        assert_eq!(precondition.code(), tonic::Code::FailedPrecondition);

        let internal = map_submit_ingress_error(zen_agent_app::SubmitIngressError::Delegated(
            anyhow::anyhow!("store unavailable"),
        ));
        assert_eq!(internal.code(), tonic::Code::Internal);
    }
}
fn map_submit_prompt_error(error: anyhow::Error) -> tonic::Status {
    if let Some(normalized) = error.downcast_ref::<zen_agent_domain::NormalizedProviderError>() {
        return map_normalized_provider_status(normalized);
    }

    match error.to_string().as_str() {
        "session not found" => tonic::Status::not_found("session not found"),
        "session interrupted" => tonic::Status::failed_precondition("session interrupted"),
        "prompt.turn_id.invalid" => tonic::Status::invalid_argument("prompt.turn_id.invalid"),
        "prompt.turn_id.conflict" => tonic::Status::already_exists("prompt.turn_id.conflict"),
        _ => internal_error(error),
    }
}

async fn submit_prompt_with_ingress(
    service: &ControlPlaneGrpc,
    request: SubmitPromptRequest,
    ingress: zen_agent_app::TrustedIngressContext,
) -> Result<tonic::Response<SubmitPromptReply>, tonic::Status> {
    let turn_id = (!request.turn_id.is_empty()).then_some(request.turn_id);
    let applied_skills = request.skill_names.clone();
    let app = service.app.clone();
    // Initial execution has the same lifetime requirement as an approved
    // continuation: accepting a prompt must not bind its task to an RPC waiter.
    let reply = tokio::spawn(async move {
        let session_id = request.session_id;
        let result = app
            .session()
            .submit_prompt_from_ingress(
                zen_agent_app::SubmitPromptInput {
                    session_id: session_id.clone(),
                    turn_id,
                    prompt_text: request.prompt_text,
                    skill_names: request.skill_names,
                },
                ingress,
            )
            .await;
        if result.is_err() {
            tracing::warn!(
                %session_id,
                reason_code = "prompt.execution_failed",
                "prompt operation ended with an error"
            );
        }
        result
    })
    .await
    .map_err(|_| tonic::Status::internal("prompt.execution_worker_failed"))?
    .map_err(map_submit_prompt_error)?;

    Ok(tonic::Response::new(SubmitPromptReply {
        session_id: reply.session_id,
        lifecycle_state: reply.lifecycle_state,
        workspace_id: reply.workspace_id,
        assistant_text: reply.assistant_text,
        runtime_event_count: reply.runtime_event_count as u64,
        last_event_type: reply.last_event_type.unwrap_or_default(),
        task_id: reply.task_id,
        task_lifecycle_state: reply.task_lifecycle_state,
        approval_request_id: reply.approval_request_id.unwrap_or_default(),
        approval_request_state: reply.approval_request_state.unwrap_or_default(),
        background_job_id: reply.background_job_id.unwrap_or_default(),
        background_job_state: reply.background_job_state.unwrap_or_default(),
        applied_skills,
        turn_id: reply.turn_id,
    }))
}

fn parse_requested_approval_scope(
    value: i32,
) -> Result<Option<zen_agent_domain::ApprovalScope>, tonic::Status> {
    match ApprovalScopeValue::try_from(value) {
        Ok(ApprovalScopeValue::Unspecified) => Ok(None),
        Ok(ApprovalScopeValue::Once) => Ok(Some(zen_agent_domain::ApprovalScope::Once)),
        Ok(ApprovalScopeValue::Session) => Ok(Some(zen_agent_domain::ApprovalScope::Session)),
        Ok(ApprovalScopeValue::ExactRule) => Ok(Some(zen_agent_domain::ApprovalScope::ExactRule)),
        Err(_) => Err(tonic::Status::invalid_argument(
            "unknown approval_scope is not allowed",
        )),
    }
}

fn approval_scope_to_proto(scope: zen_agent_domain::ApprovalScope) -> i32 {
    match scope {
        zen_agent_domain::ApprovalScope::Once => ApprovalScopeValue::Once as i32,
        zen_agent_domain::ApprovalScope::Session => ApprovalScopeValue::Session as i32,
        zen_agent_domain::ApprovalScope::ExactRule => ApprovalScopeValue::ExactRule as i32,
    }
}

fn map_cancel_turn_error(error: anyhow::Error) -> tonic::Status {
    let reason = error.to_string();
    match reason.as_str() {
        "session.cancel_turn.invalid_session_id"
        | "session.cancel_turn.invalid_turn_id"
        | "session.cancel_turn.request_id_required"
        | "session.cancel_turn.request_id_too_long"
        | "session.cancel_turn.session_turn_mismatch" => tonic::Status::invalid_argument(reason),
        "prompt.session_quarantined" => tonic::Status::failed_precondition(reason),
        "turn.cancellation.quiescence_deadline_exceeded" => {
            tonic::Status::deadline_exceeded(reason)
        }
        _ => tonic::Status::internal("session.cancel_turn.internal"),
    }
}

fn map_app_service_error(error: anyhow::Error) -> tonic::Status {
    let message = error.to_string();
    if message == "session not found" {
        return tonic::Status::not_found("session not found");
    }
    if message.starts_with("unsupported session status_filter:") {
        return tonic::Status::invalid_argument(message);
    }

    internal_error(error)
}

fn map_start_session_error(error: anyhow::Error) -> tonic::Status {
    let message = error.to_string();
    if message.starts_with("session.working_directory.") {
        tonic::Status::invalid_argument(message)
    } else {
        internal_error(error)
    }
}

fn map_mcp_authorization_error(error: anyhow::Error) -> tonic::Status {
    let message = error.to_string();
    if message.contains("unknown MCP server") {
        return tonic::Status::not_found("mcp.authorization.server_not_found");
    }
    if message.starts_with("mcp.trust.") || message == "mcp.authorization.metadata_invalid" {
        return tonic::Status::invalid_argument(message);
    }
    if message.starts_with("mcp.authorization.")
        || message == "credential.setup_needed"
        || message == "credential.missing"
    {
        return tonic::Status::failed_precondition(message);
    }
    internal_error(anyhow::anyhow!("mcp.authorization.failed"))
}

fn map_skill_catalog_projection(
    projection: zen_agent_app::SkillCatalogProjection,
) -> Result<zen_agent_proto::control::SkillCatalogProjectionSnapshot, tonic::Status> {
    let scope = projection.scope().to_metadata();
    Ok(zen_agent_proto::control::SkillCatalogProjectionSnapshot {
        scope: Some(map_skill_catalog_scope_metadata(&scope)),
        generated_at: projection
            .generated_at()
            .format(&time::format_description::well_known::Rfc3339)
            .map_err(|error| {
                tonic::Status::internal(format!("skill catalog timestamp format failed: {error}"))
            })?,
        entries: projection
            .entries()
            .iter()
            .map(map_skill_catalog_entry)
            .collect(),
    })
}

fn map_skill_catalog_scope_metadata(
    scope: &zen_agent_app::SkillCatalogScopeMetadata,
) -> zen_agent_proto::control::SkillCatalogScopeMetadata {
    zen_agent_proto::control::SkillCatalogScopeMetadata {
        workspace_id: scope.workspace_id().to_owned(),
        source_roots: scope
            .source_roots()
            .iter()
            .map(
                |root| zen_agent_proto::control::SkillCatalogSourceRootMetadata {
                    source_kind: skill_source_kind_wire(root.source_kind()).to_owned(),
                    root_label: root.root_label().to_owned(),
                },
            )
            .collect(),
        readiness_revision: scope.readiness_revision().to_owned(),
    }
}

fn map_skill_authoring_issue(
    issue: &zen_agent_app::SkillAuthoringIssueSnapshot,
) -> zen_agent_proto::control::SkillAuthoringIssueSnapshot {
    zen_agent_proto::control::SkillAuthoringIssueSnapshot {
        severity: issue.severity().as_str().to_owned(),
        code: issue.code().as_str().to_owned(),
        source_kind: issue.source_kind().as_str().to_owned(),
        relative_source_path: issue.relative_source_path().map(str::to_owned),
        line: issue.line(),
        column: issue.column(),
        message: issue.message().to_owned(),
        next_action: issue.next_action().as_str().to_owned(),
    }
}
fn map_skill_authoring_check_snapshot(
    snapshot: &zen_agent_app::SkillAuthoringCheckSnapshot,
) -> zen_agent_proto::control::SkillAuthoringCheckSnapshot {
    zen_agent_proto::control::SkillAuthoringCheckSnapshot {
        workspace_id: snapshot.workspace_id().to_owned(),
        stable_name: snapshot.stable_name().to_owned(),
        catalog_fingerprint: snapshot.catalog_fingerprint().to_owned(),
        posture: snapshot.posture().as_str().to_owned(),
        issues: snapshot
            .issues()
            .iter()
            .map(map_skill_authoring_issue)
            .collect(),
        counts: Some(zen_agent_proto::control::SkillAuthoringIssueCounts {
            errors: snapshot.counts().errors(),
            warnings: snapshot.counts().warnings(),
            infos: snapshot.counts().infos(),
        }),
        next_action: snapshot.next_action().as_str().to_owned(),
    }
}
fn map_skill_authoring_create_snapshot(
    snapshot: &zen_agent_app::SkillAuthoringCreateSnapshot,
) -> zen_agent_proto::control::SkillAuthoringCreateSnapshot {
    zen_agent_proto::control::SkillAuthoringCreateSnapshot {
        workspace_id: snapshot.workspace_id().to_owned(),
        stable_name: snapshot.stable_name().to_owned(),
        relative_package_path: snapshot.relative_package_path().to_owned(),
        posture: snapshot.posture().as_str().to_owned(),
        check: snapshot.check().map(map_skill_authoring_check_snapshot),
        failure_reason: snapshot
            .failure_reason()
            .map(|reason| reason.as_str().to_owned()),
        next_action: snapshot.next_action().as_str().to_owned(),
    }
}
fn map_skill_authoring_dry_run_snapshot(
    snapshot: &zen_agent_app::SkillAuthoringDryRunSnapshot,
) -> zen_agent_proto::control::SkillAuthoringDryRunSnapshot {
    zen_agent_proto::control::SkillAuthoringDryRunSnapshot {
        check: Some(map_skill_authoring_check_snapshot(snapshot.check())),
        simulation_posture: snapshot.simulation_posture().as_str().to_owned(),
        attachment_reasons: snapshot
            .attachment_reasons()
            .iter()
            .map(|x| x.as_str().to_owned())
            .collect(),
        blocks: snapshot
            .blocks()
            .iter()
            .map(
                |x| zen_agent_proto::control::SkillAuthoringBlockSummarySnapshot {
                    title: x.title().to_owned(),
                    estimated_bytes: x.estimated_bytes(),
                    included: x.included(),
                    reason: x.reason().map(|reason| reason.as_str().to_owned()),
                },
            )
            .collect(),
        rendered_preview: snapshot.rendered_preview().to_owned(),
        rendered_digest: snapshot.rendered_digest().to_owned(),
        estimated_bytes: snapshot.estimated_bytes(),
        estimated_tokens: snapshot.estimated_tokens(),
        limit_bytes: snapshot.limit_bytes(),
        budget_posture: snapshot.budget_posture().as_str().to_owned(),
        requirements: snapshot
            .requirements()
            .iter()
            .map(
                |x| zen_agent_proto::control::SkillAuthoringRequirementSnapshot {
                    kind: x.kind().as_str().to_owned(),
                    name: x.name().to_owned(),
                    available: x.available(),
                },
            )
            .collect(),
        would_require: snapshot
            .would_require()
            .iter()
            .map(
                |x| zen_agent_proto::control::SkillAuthoringWouldRequireSnapshot {
                    kind: x.kind().as_str().to_owned(),
                    reason: x.reason().as_str().to_owned(),
                },
            )
            .collect(),
        side_effects: snapshot.side_effects().as_str().to_owned(),
    }
}
fn map_skill_daily_plan_snapshot(
    snapshot: &zen_agent_app::SkillDailyPlanSnapshot,
) -> Result<zen_agent_proto::control::SkillDailyPlanSnapshot, tonic::Status> {
    Ok(zen_agent_proto::control::SkillDailyPlanSnapshot {
        mode: snapshot.mode().as_str().to_owned(),
        catalog_generated_at: snapshot
            .catalog_generated_at()
            .format(&time::format_description::well_known::Rfc3339)
            .map_err(|error| {
                tonic::Status::internal(format!(
                    "skill daily plan timestamp format failed: {error}"
                ))
            })?,
        generated_at: snapshot
            .generated_at()
            .format(&time::format_description::well_known::Rfc3339)
            .map_err(|error| {
                tonic::Status::internal(format!(
                    "skill daily plan timestamp format failed: {error}"
                ))
            })?,
        active_skill_names: snapshot.active_skill_names().to_vec(),
        items: snapshot
            .items()
            .iter()
            .map(map_skill_daily_action_item)
            .collect(),
        unknown_active_skill_names: snapshot.unknown_active_skill_names().to_vec(),
        next_action: snapshot
            .next_action()
            .map(|action| action.as_str().to_owned()),
        human_summary: snapshot.human_summary().to_owned(),
    })
}

fn map_skill_daily_action_item(
    item: &zen_agent_app::SkillDailyActionItem,
) -> zen_agent_proto::control::SkillDailyActionItem {
    zen_agent_proto::control::SkillDailyActionItem {
        stable_name: item.stable_name().to_owned(),
        display_name: item.display_name().to_owned(),
        availability: item.availability().as_str().to_owned(),
        recommendation_posture: item
            .recommendation_posture()
            .map(|posture| posture.as_str().to_owned()),
        recommendation_score: item.recommendation_score(),
        reason_codes: item
            .reason_codes()
            .iter()
            .map(|reason| reason.as_str().to_owned())
            .collect(),
        next_action: item.next_action().as_str().to_owned(),
        command_hint: item.command_hint().map(str::to_owned),
        requires_confirmation: item.requires_confirmation(),
        is_directly_usable: item.is_directly_usable(),
        human_summary: item.human_summary().to_owned(),
        effectiveness: item
            .effectiveness()
            .map(map_skill_effectiveness_feedback_snapshot),
    }
}
fn map_skill_recommendation_snapshot(
    snapshot: &zen_agent_app::SkillRecommendationSnapshot,
) -> Result<zen_agent_proto::control::SkillRecommendationSnapshot, tonic::Status> {
    Ok(zen_agent_proto::control::SkillRecommendationSnapshot {
        catalog_scope: Some(map_skill_catalog_scope_metadata(snapshot.catalog_scope())),
        catalog_generated_at: snapshot
            .catalog_generated_at()
            .format(&time::format_description::well_known::Rfc3339)
            .map_err(|error| {
                tonic::Status::internal(format!(
                    "skill recommendation timestamp format failed: {error}"
                ))
            })?,
        entries: snapshot
            .entries()
            .iter()
            .map(map_skill_recommendation_entry)
            .collect(),
        matched_count: snapshot.matched_count(),
        returned_count: snapshot.returned_count(),
        omitted_counts: Some(zen_agent_proto::control::SkillRecommendationOmittedCounts {
            recommended: snapshot.omitted_counts().recommended(),
            already_active: snapshot.omitted_counts().already_active(),
            setup_needed: snapshot.omitted_counts().setup_needed(),
            blocked: snapshot.omitted_counts().blocked(),
        }),
        reason_codes: snapshot
            .reason_codes()
            .iter()
            .map(|reason| reason.as_str().to_owned())
            .collect(),
        human_summary: snapshot.human_summary().to_owned(),
        next_action: snapshot
            .next_action()
            .map(|action| action.as_str().to_owned()),
        unknown_active_skill_names: snapshot.unknown_active_skill_names().to_vec(),
        omitted_unknown_active_skill_count: snapshot.omitted_unknown_active_skill_count(),
    })
}

fn map_skill_preview_snapshot(
    snapshot: &zen_agent_app::SkillPreviewSnapshot,
) -> Result<zen_agent_proto::control::SkillPreviewSnapshot, tonic::Status> {
    let identity = snapshot.content_identity();
    let metadata = snapshot.metadata();
    let diagnostics = snapshot.diagnostics();
    let budget = snapshot.budget();
    let executable = snapshot.executable();
    let omitted = snapshot.omitted_counts();
    let format_time = |value: time::OffsetDateTime| {
        value
            .format(&time::format_description::well_known::Rfc3339)
            .map_err(|_| tonic::Status::internal("skill preview timestamp format failed"))
    };

    Ok(zen_agent_proto::control::SkillPreviewSnapshot {
        contract_kind: snapshot.contract_kind().to_owned(),
        content_identity: Some(zen_agent_proto::control::SkillPreviewContentIdentity {
            identity_version: identity.identity_version(),
            stable_skill_name: identity.stable_skill_name().to_owned(),
            source_kind: identity.source_kind().to_owned(),
            source_root_identity: identity.source_root_identity().to_owned(),
            package_version: identity.package_version().map(str::to_owned),
            lifecycle_version_id: identity.lifecycle_version_id().map(str::to_owned),
            content_hash: identity.content_hash().to_owned(),
            catalog_scope_fingerprint: identity.catalog_scope_fingerprint().to_owned(),
            attachment_decision_digest: identity.attachment_decision_digest().to_owned(),
        }),
        metadata: Some(zen_agent_proto::control::SkillPreviewMetadata {
            display_name: metadata.display_name().to_owned(),
            description: metadata.description().to_owned(),
            category: metadata.category().to_owned(),
            tags: metadata.tags().to_vec(),
        }),
        catalog_generated_at: format_time(snapshot.catalog_generated_at())?,
        posture: snapshot.posture().as_str().to_owned(),
        match_reason_codes: snapshot.match_reason_codes().to_vec(),
        diagnostics: Some(zen_agent_proto::control::SkillPreviewDiagnostics {
            scan_verdict: diagnostics.scan_verdict().to_owned(),
            reason_codes: diagnostics.reason_codes().to_vec(),
            issue_count: diagnostics.issue_count(),
            missing_requirement_names: diagnostics.missing_requirement_names().to_vec(),
            required_tools: diagnostics.required_tools().to_vec(),
            required_toolsets: diagnostics.required_toolsets().to_vec(),
            required_runtimes: diagnostics.required_runtimes().to_vec(),
        }),
        linked_files: snapshot
            .linked_files()
            .iter()
            .map(|file| zen_agent_proto::control::SkillPreviewLinkedFile {
                kind: file.kind().to_owned(),
                relative_path: file.relative_path().to_owned(),
                size_bytes: file.size_bytes(),
                content_digest: file.content_digest().to_owned(),
                scan_state: file.scan_state().to_owned(),
            })
            .collect(),
        budget: Some(zen_agent_proto::control::SkillPreviewBudget {
            estimated_context_bytes: budget.estimated_context_bytes,
            estimated_context_tokens: budget.estimated_context_tokens,
            context_limit_tokens: budget.context_limit_tokens,
            posture: budget.posture.as_str().to_owned(),
        }),
        executable: Some(zen_agent_proto::control::SkillPreviewExecutableSummary {
            declaration_count: executable.declaration_count(),
            state: executable.state().to_owned(),
            enabled: executable.enabled(),
            approval_required_count: executable.approval_required_count(),
            required_sandbox_capabilities: executable.required_sandbox_capabilities().to_vec(),
            reason_codes: executable.reason_codes().to_vec(),
        }),
        proposal: snapshot
            .proposal()
            .map(|proposal| -> Result<_, tonic::Status> {
                Ok(zen_agent_proto::control::SkillPreviewProposalSummary {
                    proposal_id: proposal.proposal_id().0.to_string(),
                    status: proposal.status().as_str().to_owned(),
                    created_at: format_time(proposal.created_at())?,
                    expires_at: format_time(proposal.expires_at())?,
                })
            })
            .transpose()?,
        reason_codes: snapshot
            .reason_codes()
            .iter()
            .map(|reason| reason.as_str().to_owned())
            .collect(),
        next_action: snapshot.next_action().as_str().to_owned(),
        omitted_counts: Some(zen_agent_proto::control::SkillPreviewOmittedCounts {
            diagnostics: omitted.diagnostics(),
            requirements: omitted.requirements(),
            linked_files: omitted.linked_files(),
        }),
        human_summary: snapshot.human_summary().to_owned(),
    })
}

fn map_skill_recommendation_entry(
    entry: &zen_agent_app::SkillRecommendationEntrySnapshot,
) -> zen_agent_proto::control::SkillRecommendationEntry {
    zen_agent_proto::control::SkillRecommendationEntry {
        identity: Some(map_skill_catalog_entry_identity(entry.identity())),
        display_name: entry.display_name().to_owned(),
        description: entry.description().to_owned(),
        category: entry.category().to_owned(),
        tags: entry.tags().to_vec(),
        relevance_score: entry.relevance_score(),
        effectiveness_adjustment: entry.effectiveness_adjustment(),
        final_score: entry.final_score(),
        posture: entry.posture().as_str().to_owned(),
        reason_codes: entry
            .reason_codes()
            .iter()
            .map(|reason| reason.as_str().to_owned())
            .collect(),
        human_summary: entry.human_summary().to_owned(),
        availability: entry.availability().as_str().to_owned(),
        next_action: entry.next_action().as_str().to_owned(),
        effectiveness: entry
            .effectiveness()
            .map(map_skill_effectiveness_feedback_snapshot),
    }
}
fn map_skill_catalog_entry(
    entry: &zen_agent_app::SkillCatalogEntrySnapshot,
) -> zen_agent_proto::control::SkillCatalogEntry {
    zen_agent_proto::control::SkillCatalogEntry {
        identity: Some(map_skill_catalog_entry_identity(entry.identity())),
        display_name: entry.display_name().to_owned(),
        description: entry.description().to_owned(),
        category: entry.category().to_owned(),
        tags: entry.tags().to_vec(),
        format: skill_format_wire(entry.format()).to_owned(),
        runtime_state: entry.runtime_state().to_owned(),
        scan_verdict: skill_scan_verdict_wire(entry.scan_verdict()).to_owned(),
        is_attachable: entry.is_attachable(),
        diagnostics: Some(map_skill_catalog_diagnostics(entry.diagnostics())),
        readiness: Some(map_skill_catalog_readiness(entry.readiness())),
        effectiveness: Some(map_skill_catalog_effectiveness(entry.effectiveness())),
        lifecycle: Some(map_skill_catalog_lifecycle(entry.lifecycle())),
        availability: entry.availability().as_str().to_owned(),
        reason_codes: entry
            .reason_codes()
            .iter()
            .map(|reason| reason.as_str().to_owned())
            .collect(),
        next_action: entry.next_action().as_str().to_owned(),
        shadowed_sources: entry
            .shadowed_sources()
            .iter()
            .map(map_skill_catalog_source_identity)
            .collect(),
        human_summary: entry.human_summary().to_owned(),
    }
}

fn map_skill_catalog_entry_identity(
    identity: &zen_agent_app::SkillCatalogEntryIdentitySnapshot,
) -> zen_agent_proto::control::SkillCatalogEntryIdentity {
    zen_agent_proto::control::SkillCatalogEntryIdentity {
        source_kind: skill_source_kind_wire(identity.source_kind()).to_owned(),
        root_label: identity.root_label().to_owned(),
        relative_package_path: identity
            .relative_package_path()
            .unwrap_or_default()
            .to_owned(),
        stable_name: identity.stable_name().to_owned(),
    }
}

fn map_skill_catalog_source_identity(
    identity: &zen_agent_app::SkillCatalogSourceIdentitySnapshot,
) -> zen_agent_proto::control::SkillCatalogSourceIdentity {
    zen_agent_proto::control::SkillCatalogSourceIdentity {
        source_kind: skill_source_kind_wire(identity.source_kind()).to_owned(),
        root_label: identity.root_label().to_owned(),
        relative_package_path: identity
            .relative_package_path()
            .unwrap_or_default()
            .to_owned(),
    }
}

fn map_skill_catalog_diagnostics(
    diagnostics: &zen_agent_app::SkillCatalogDiagnosticsSummarySnapshot,
) -> zen_agent_proto::control::SkillCatalogDiagnosticsSummary {
    zen_agent_proto::control::SkillCatalogDiagnosticsSummary {
        posture: diagnostics.posture().to_owned(),
        highest_severity: diagnostics
            .highest_severity()
            .unwrap_or_default()
            .to_owned(),
        reason_codes: diagnostics
            .reason_codes()
            .iter()
            .map(|reason| reason.as_str().to_owned())
            .collect(),
        issue_count: diagnostics.issue_count(),
        source_categories: diagnostics.source_categories().to_vec(),
    }
}

fn map_skill_catalog_readiness(
    readiness: &zen_agent_app::SkillCatalogReadinessSummarySnapshot,
) -> zen_agent_proto::control::SkillCatalogReadinessSummary {
    zen_agent_proto::control::SkillCatalogReadinessSummary {
        posture: readiness.posture().to_owned(),
        missing_requirement_kinds: readiness.missing_requirement_kinds().to_vec(),
        missing_requirement_names: readiness.missing_requirement_names().to_vec(),
        reason_codes: readiness
            .reason_codes()
            .iter()
            .map(|reason| reason.as_str().to_owned())
            .collect(),
    }
}

fn map_skill_catalog_effectiveness(
    effectiveness: &zen_agent_app::SkillCatalogEffectivenessSummarySnapshot,
) -> zen_agent_proto::control::SkillCatalogEffectivenessSummary {
    zen_agent_proto::control::SkillCatalogEffectivenessSummary {
        posture: effectiveness.posture().to_owned(),
        usage_count: effectiveness.usage_count(),
        success_count: effectiveness.success_count(),
        failure_count: effectiveness.failure_count(),
        reason_codes: effectiveness
            .reason_codes()
            .iter()
            .map(|reason| reason.as_str().to_owned())
            .collect(),
        feedback: effectiveness
            .feedback()
            .map(map_skill_effectiveness_feedback_snapshot),
    }
}

fn map_skill_effectiveness_feedback_snapshot(
    snapshot: &zen_agent_domain::SkillEffectivenessFeedbackSnapshot,
) -> zen_agent_proto::control::SkillEffectivenessFeedbackSnapshot {
    zen_agent_proto::control::SkillEffectivenessFeedbackSnapshot {
        stable_skill_name: snapshot.stable_skill_name.clone(),
        lifecycle_version_id: snapshot.lifecycle_version_id.clone(),
        generated_at: snapshot
            .generated_at
            .format(&time::format_description::well_known::Rfc3339)
            .unwrap_or_default(),
        sample_count: snapshot.sample_count,
        recommended_count: snapshot.recommended_count,
        selected_count: snapshot.selected_count,
        attached_count: snapshot.attached_count,
        skipped_reason_histogram: snapshot
            .skipped_reason_histogram
            .iter()
            .map(|entry| zen_agent_proto::control::SkillFeedbackReasonCount {
                reason_code: entry.reason_code.as_str().to_owned(),
                count: entry.count,
            })
            .collect(),
        succeeded_outcome_count: snapshot.succeeded_outcome_count,
        failed_outcome_count: snapshot.failed_outcome_count,
        helpful_count: snapshot.helpful_count,
        unhelpful_count: snapshot.unhelpful_count,
        needs_review_count: snapshot.needs_review_count,
        posture: snapshot.posture.as_str().to_owned(),
        reason_codes: snapshot
            .reason_codes
            .iter()
            .map(|reason| reason.as_str().to_owned())
            .collect(),
        next_action: snapshot.next_action.as_str().to_owned(),
        latest_positive_evidence: snapshot
            .latest_positive_evidence
            .iter()
            .map(map_skill_feedback_evidence)
            .collect(),
        latest_negative_evidence: snapshot
            .latest_negative_evidence
            .iter()
            .map(map_skill_feedback_evidence)
            .collect(),
    }
}

fn map_skill_feedback_evidence(
    evidence: &zen_agent_domain::SkillFeedbackEvidence,
) -> zen_agent_proto::control::SkillFeedbackEvidence {
    zen_agent_proto::control::SkillFeedbackEvidence {
        occurred_at: evidence
            .occurred_at
            .format(&time::format_description::well_known::Rfc3339)
            .unwrap_or_default(),
        signal_kind: evidence.signal_kind.as_str().to_owned(),
        reason_code: evidence
            .reason_code
            .as_ref()
            .map(|reason| reason.as_str().to_owned()),
        session_id: evidence.session_id.clone(),
        task_id: evidence.task_id.clone(),
    }
}

fn map_skill_catalog_lifecycle(
    lifecycle: &zen_agent_app::SkillCatalogLifecycleSummarySnapshot,
) -> zen_agent_proto::control::SkillCatalogLifecycleSummary {
    zen_agent_proto::control::SkillCatalogLifecycleSummary {
        has_registry_entry: lifecycle.has_registry_entry(),
        has_active_version: lifecycle.has_active_version(),
        rollback_available: lifecycle.rollback_available(),
        readiness_posture: lifecycle.readiness_posture().to_owned(),
    }
}

fn skill_source_kind_wire(kind: &zen_agent_domain::SkillPackageSourceKind) -> &'static str {
    match kind {
        zen_agent_domain::SkillPackageSourceKind::Workspace => "workspace",
        zen_agent_domain::SkillPackageSourceKind::Profile => "profile",
        zen_agent_domain::SkillPackageSourceKind::Static => "static",
    }
}

fn skill_format_wire(format: &zen_agent_domain::SkillPackageFormat) -> &'static str {
    match format {
        zen_agent_domain::SkillPackageFormat::DirectorySkillPackage => "directory_skill_package",
        zen_agent_domain::SkillPackageFormat::LegacyJsonDescriptor => "legacy_json_descriptor",
        zen_agent_domain::SkillPackageFormat::StaticCompatibility => "static_compatibility",
    }
}

fn skill_scan_verdict_wire(verdict: &zen_agent_domain::SkillPackageScanVerdict) -> &'static str {
    match verdict {
        zen_agent_domain::SkillPackageScanVerdict::Allow => "allow",
        zen_agent_domain::SkillPackageScanVerdict::Warn => "warn",
        zen_agent_domain::SkillPackageScanVerdict::Block => "block",
    }
}

fn map_explicit_skill_feedback_error(
    error: zen_agent_app::ExplicitSkillFeedbackError,
) -> tonic::Status {
    match error {
        zen_agent_app::ExplicitSkillFeedbackError::Validation(_) => {
            tonic::Status::invalid_argument("invalid explicit skill feedback request")
        }
        zen_agent_app::ExplicitSkillFeedbackError::NotFound { stable_skill_name } => {
            tonic::Status::not_found(format!("skill not found: {stable_skill_name}"))
        }
        zen_agent_app::ExplicitSkillFeedbackError::Storage(_) => {
            tonic::Status::unavailable("skill feedback storage unavailable")
        }
    }
}

fn map_skill_effectiveness_read_error(
    error: zen_agent_app::SkillEffectivenessFeedbackReadError,
) -> tonic::Status {
    match error {
        zen_agent_app::SkillEffectivenessFeedbackReadError::Validation(_) => {
            tonic::Status::invalid_argument("invalid skill effectiveness query")
        }
        zen_agent_app::SkillEffectivenessFeedbackReadError::NotFound { stable_skill_name } => {
            tonic::Status::not_found(format!(
                "skill effectiveness feedback not found: {stable_skill_name}"
            ))
        }
        zen_agent_app::SkillEffectivenessFeedbackReadError::Storage(_) => {
            tonic::Status::unavailable("skill feedback storage unavailable")
        }
    }
}

fn map_skill_catalog_error(error: anyhow::Error) -> tonic::Status {
    let message = error.to_string();
    if message.starts_with("skill catalog entry not found:") {
        return tonic::Status::not_found(message);
    }
    internal_error(error)
}

fn map_skill_authoring_error(error: anyhow::Error) -> tonic::Status {
    if let Some(error) = error.downcast_ref::<zen_agent_app::SkillAuthoringCreateError>() {
        return match error {
            zen_agent_app::SkillAuthoringCreateError::Validation(error) => {
                tonic::Status::invalid_argument(error.to_string())
            }
            zen_agent_app::SkillAuthoringCreateError::InvalidTarget { stable_name } => {
                tonic::Status::invalid_argument(format!(
                    "invalid skill package target: {stable_name}"
                ))
            }
            zen_agent_app::SkillAuthoringCreateError::AlreadyExists { stable_name } => {
                tonic::Status::already_exists(format!(
                    "skill package already exists: {stable_name}"
                ))
            }
            _ => tonic::Status::internal("skill authoring operation failed"),
        };
    }
    if let Some(error) = error.downcast_ref::<zen_agent_app::SkillAuthoringCheckError>() {
        return match error {
            zen_agent_app::SkillAuthoringCheckError::Validation(error) => {
                tonic::Status::invalid_argument(error.to_string())
            }
            zen_agent_app::SkillAuthoringCheckError::NotFound { stable_name, .. } => {
                tonic::Status::not_found(format!("skill package not found: {stable_name}"))
            }
            _ => tonic::Status::internal("skill authoring operation failed"),
        };
    }
    if let Some(error) = error.downcast_ref::<zen_agent_app::SkillAuthoringDryRunError>() {
        return match error {
            zen_agent_app::SkillAuthoringDryRunError::Validation(error) => {
                tonic::Status::invalid_argument(error.to_string())
            }
            zen_agent_app::SkillAuthoringDryRunError::NotFound { stable_name } => {
                tonic::Status::not_found(format!("skill package not found: {stable_name}"))
            }
            _ => tonic::Status::internal("skill authoring operation failed"),
        };
    }
    tonic::Status::internal("skill authoring operation failed")
}
fn map_skill_daily_plan_error(error: anyhow::Error) -> tonic::Status {
    if let Some(daily_plan_error) = error.downcast_ref::<zen_agent_app::SkillDailyPlanError>() {
        match daily_plan_error {
            zen_agent_app::SkillDailyPlanError::Validation(validation) => {
                return tonic::Status::invalid_argument(validation.to_string());
            }
            zen_agent_app::SkillDailyPlanError::SkillNotFound { stable_name } => {
                return tonic::Status::not_found(format!(
                    "skill daily plan target not found: {stable_name}"
                ));
            }
            zen_agent_app::SkillDailyPlanError::UnsafeSnapshot { .. } => {}
        }
    }
    internal_error(error)
}
fn map_skill_recommendation_error(error: anyhow::Error) -> tonic::Status {
    if let Some(validation) =
        error.downcast_ref::<zen_agent_app::SkillRecommendationValidationError>()
    {
        return tonic::Status::invalid_argument(validation.to_string());
    }
    internal_error(error)
}
fn map_skill_preview_error(error: zen_agent_app::SkillPreviewServiceError) -> tonic::Status {
    use zen_agent_app::SkillPreviewServiceErrorKind;

    match error.kind() {
        SkillPreviewServiceErrorKind::InvalidArgument => {
            tonic::Status::invalid_argument("invalid skill preview request")
        }
        SkillPreviewServiceErrorKind::NotFound => tonic::Status::not_found("skill not found"),
        SkillPreviewServiceErrorKind::ScopeMismatch => {
            tonic::Status::permission_denied("skill is outside the session catalog scope")
        }
        SkillPreviewServiceErrorKind::Unavailable => {
            tonic::Status::unavailable("skill preview is unavailable")
        }
        SkillPreviewServiceErrorKind::Internal => {
            tonic::Status::internal("skill preview operation failed")
        }
    }
}

fn parse_session_skill_decision(
    value: &str,
) -> Result<zen_agent_app::ResolveSkillAttachmentProposalDecision, tonic::Status> {
    match value {
        "accept" => Ok(zen_agent_app::ResolveSkillAttachmentProposalDecision::Accept),
        "reject" => Ok(zen_agent_app::ResolveSkillAttachmentProposalDecision::Reject),
        _ => Err(tonic::Status::invalid_argument(
            "invalid session skill decision",
        )),
    }
}

fn parse_session_skill_operator_source(
    value: &str,
) -> Result<zen_agent_app::SessionSkillOperatorSource, tonic::Status> {
    match value {
        "operator_cli" => Ok(zen_agent_app::SessionSkillOperatorSource::Cli),
        "operator_tui" => Ok(zen_agent_app::SessionSkillOperatorSource::Tui),
        "operator_api" => Ok(zen_agent_app::SessionSkillOperatorSource::Api),
        _ => Err(tonic::Status::invalid_argument(
            "invalid session skill operator source",
        )),
    }
}

fn map_session_skill_attachment_error(
    error: zen_agent_app::SessionSkillAttachmentServiceError,
) -> tonic::Status {
    use zen_agent_app::SessionSkillAttachmentServiceErrorKind;
    match error.kind() {
        SessionSkillAttachmentServiceErrorKind::InvalidArgument => {
            tonic::Status::invalid_argument("invalid session skill request")
        }
        SessionSkillAttachmentServiceErrorKind::NotFound => {
            tonic::Status::not_found("session skill resource not found")
        }
        SessionSkillAttachmentServiceErrorKind::Conflict => {
            tonic::Status::aborted("session skill state conflict")
        }
        SessionSkillAttachmentServiceErrorKind::Unavailable => {
            tonic::Status::unavailable("session skill state unavailable")
        }
        SessionSkillAttachmentServiceErrorKind::Internal => {
            tonic::Status::internal("session skill operation failed")
        }
    }
}

fn map_session_skill_state_snapshot(
    snapshot: &zen_agent_app::SessionSkillStateSnapshot,
) -> zen_agent_proto::control::SessionSkillStateSnapshot {
    zen_agent_proto::control::SessionSkillStateSnapshot {
        session_id: snapshot.session_id().to_owned(),
        revision: snapshot.revision(),
        active: snapshot
            .active()
            .iter()
            .map(
                |attachment| zen_agent_proto::control::SessionSkillAttachmentSnapshot {
                    stable_skill_name: attachment.stable_skill_name().to_owned(),
                    content_identity_digest: attachment.content_identity_digest().to_owned(),
                    proposal_id: attachment.proposal_id().map(str::to_owned),
                    attached_by: attachment.attached_by().to_owned(),
                    attached_at_unix_secs: attachment.attached_at_unix_secs(),
                },
            )
            .collect(),
        pending: snapshot
            .pending()
            .iter()
            .map(map_session_skill_pending_proposal_snapshot)
            .collect(),
        updated_at_unix_secs: snapshot.updated_at_unix_secs(),
    }
}

fn map_session_skill_pending_proposal_snapshot(
    proposal: &zen_agent_app::SessionSkillPendingProposalSnapshot,
) -> zen_agent_proto::control::SessionSkillPendingProposalSnapshot {
    zen_agent_proto::control::SessionSkillPendingProposalSnapshot {
        proposal_id: proposal.proposal_id().to_owned(),
        stable_skill_name: proposal.stable_skill_name().to_owned(),
        status: proposal.status().to_owned(),
        content_identity_digest: proposal.content_identity_digest().to_owned(),
        created_at_unix_secs: proposal.created_at_unix_secs(),
        expires_at_unix_secs: proposal.expires_at_unix_secs(),
        reason_codes: proposal.reason_codes().to_vec(),
    }
}

fn map_session_skill_mutation_snapshot(
    snapshot: &zen_agent_app::SessionSkillMutationSnapshot,
) -> zen_agent_proto::control::SessionSkillMutationSnapshot {
    zen_agent_proto::control::SessionSkillMutationSnapshot {
        posture: snapshot.posture().to_owned(),
        reason_code: snapshot.reason_code().to_owned(),
        next_action: snapshot.next_action().to_owned(),
        human_summary: snapshot.human_summary().to_owned(),
        state: Some(map_session_skill_state_snapshot(snapshot.state())),
        proposal: snapshot
            .proposal()
            .map(map_session_skill_pending_proposal_snapshot),
    }
}
fn map_skill_package_error(error: anyhow::Error) -> tonic::Status {
    let message = error.to_string();
    if message.starts_with("skill package not found") || message == "skill package file not found" {
        return tonic::Status::not_found(message);
    }
    if message.contains("skill package file path")
        || message.contains("escapes package root")
        || message.contains("not a file")
    {
        return tonic::Status::invalid_argument(message);
    }
    internal_error(error)
}

fn map_remote_registry_error(error: anyhow::Error) -> tonic::Status {
    let message = error.to_string();
    if message.contains("not found") {
        return tonic::Status::invalid_argument(message);
    }
    if message.contains("no cached remote registry refresh evidence")
        || message.contains("adapter not configured")
        || message.contains("store not configured")
        || message.contains("not pending")
        || message.contains("staging is deferred")
    {
        return tonic::Status::failed_precondition(message);
    }
    internal_error(error)
}

fn map_skill_lifecycle_error(error: anyhow::Error) -> tonic::Status {
    let message = error.to_string();
    if message.contains("not found") || message.contains("not viewable") {
        return tonic::Status::not_found("skill lifecycle target not found");
    }
    if message.contains("already exists") {
        return tonic::Status::already_exists("skill package export target already exists");
    }
    if message.contains("no active version")
        || message.contains("is not ACTIVE")
        || message.contains("only ACCEPTED")
    {
        return tonic::Status::failed_precondition(message);
    }
    if message.contains("blocked")
        || message.contains("export directory")
        || message.contains("escapes skills root")
    {
        return tonic::Status::invalid_argument(message);
    }
    internal_error(error)
}

fn map_stewardship_error(error: anyhow::Error) -> tonic::Status {
    match error.to_string().as_str() {
        "stewardship goal not found" => tonic::Status::not_found("stewardship goal not found"),
        "follow-up task not found" => tonic::Status::not_found("follow-up task not found"),
        "session not found" => tonic::Status::not_found("session not found"),
        "task not found" => tonic::Status::not_found("task not found"),
        "stewardship goal is not active" => {
            tonic::Status::failed_precondition("stewardship goal is not active")
        }
        "follow-up does not belong to stewardship goal" => {
            tonic::Status::invalid_argument("follow-up does not belong to stewardship goal")
        }
        _ => internal_error(error),
    }
}

fn limit_or_default(limit: u32, default: usize) -> usize {
    if limit == 0 {
        default
    } else {
        limit as usize
    }
}

fn optional_non_empty(value: String) -> Option<String> {
    (!value.is_empty()).then_some(value)
}

fn optional_non_blank(value: String) -> Option<String> {
    (!value.trim().is_empty()).then_some(value)
}

fn parse_managed_runtime_kind(value: &str) -> anyhow::Result<ManagedRuntimeKind> {
    match value {
        "node" => Ok(ManagedRuntimeKind::Node),
        "python" => Ok(ManagedRuntimeKind::Python),
        _ => Err(anyhow::anyhow!(
            "unsupported managed runtime kind `{value}`"
        )),
    }
}

fn managed_runtime_bootstrap_evidence_json(
    evidence: &RuntimeBootstrapEvidence,
) -> serde_json::Result<String> {
    serde_json::to_string(&serde_json::json!({
        "runtime_kind": evidence.runtime_kind.as_str(),
        "required_version": evidence.required_version,
        "resolved_version": evidence.resolved_version,
        "state": evidence.state.as_str(),
        "source": evidence.source.as_str(),
        "cache_key": evidence.cache_key,
        "checksum_state": evidence.checksum_state,
        "download_source_label": evidence.download_source_label,
        "path_label": evidence.path_label,
        "reason_code": evidence.reason_code.as_str(),
        "operator_hint": evidence.operator_hint,
        "side_effects": evidence.side_effects.as_str(),
    }))
}

fn managed_runtime_resolution_evidence_json(
    evidence: &RuntimeResolutionEvidence,
) -> serde_json::Result<String> {
    serde_json::to_string(&serde_json::json!({
        "runtime_kind": evidence.runtime_kind.as_str(),
        "required_version": evidence.required_version,
        "resolved_version": evidence.resolved_version,
        "state": evidence.state.as_str(),
        "source": evidence.source.as_str(),
        "cache_key": evidence.cache_key,
        "checksum_state": evidence.checksum_state,
        "download_source_label": evidence.download_source_label,
        "path_label": evidence.path_label,
        "reason_code": evidence.reason_code.as_str(),
        "operator_hint": evidence.operator_hint,
        "side_effects": evidence.side_effects.as_str(),
    }))
}

fn map_managed_runtime_status_snapshot(
    snapshot: zen_agent_app::ManagedRuntimeStatusSnapshot,
) -> ProtoManagedRuntimeStatusSnapshot {
    let latest = snapshot.latest_bootstrap;
    ProtoManagedRuntimeStatusSnapshot {
        runtime_kind: snapshot.runtime_kind,
        enabled: snapshot.enabled,
        required_version: snapshot.required_version,
        resolution_state: snapshot.resolution_state,
        resolution_source: snapshot.resolution_source,
        reason_code: snapshot.reason_code,
        resolved_version: snapshot.resolved_version,
        path_label: snapshot.path_label,
        cache_key: snapshot.cache_key,
        checksum_state: snapshot.checksum_state,
        download_source_label: snapshot.download_source_label,
        operator_hint: snapshot.operator_hint,
        side_effects: snapshot.side_effects,
        latest_bootstrap_state: latest.as_ref().map(|bootstrap| bootstrap.state.clone()),
        latest_bootstrap_reason_code: latest
            .as_ref()
            .map(|bootstrap| bootstrap.reason_code.clone()),
        latest_bootstrap_source: latest.as_ref().map(|bootstrap| bootstrap.source.clone()),
        latest_bootstrap_cache_key: latest
            .as_ref()
            .and_then(|bootstrap| bootstrap.cache_key.clone()),
        latest_bootstrap_checksum_state: latest
            .as_ref()
            .and_then(|bootstrap| bootstrap.checksum_state.clone()),
        latest_bootstrap_download_source_label: latest
            .as_ref()
            .and_then(|bootstrap| bootstrap.download_source_label.clone()),
        latest_bootstrap_path_label: latest.and_then(|bootstrap| bootstrap.path_label),
    }
}

fn map_runtime_source_policy_snapshot(
    policy_id: &str,
    policy: RuntimeSourcePolicy,
) -> RuntimeSourcePolicySnapshot {
    RuntimeSourcePolicySnapshot {
        policy_id: policy_id.to_owned(),
        enabled: policy.enabled,
        offline_mode: policy.offline_mode,
        rules: policy
            .allowlist
            .into_iter()
            .map(|rule| RuntimeSourcePolicyRuleSnapshot {
                source_label: rule.source_label,
                url_prefix: rule.url_prefix,
                required_checksum: rule.required_checksum,
                supported_platforms: rule.supported_platforms,
            })
            .collect(),
    }
}

fn map_runtime_cache_entry_snapshot(
    entry: RuntimeCacheEntrySnapshot,
) -> ProtoRuntimeCacheEntrySnapshot {
    ProtoRuntimeCacheEntrySnapshot {
        runtime_kind: entry.runtime_kind.as_str().to_owned(),
        cache_key: entry.cache_key,
        required_version: entry.required_version,
        resolved_version: entry.resolved_version,
        manifest_status: entry.manifest_status.as_str().to_owned(),
        verification_state: entry
            .verification_state
            .map(|state| state.as_str().to_owned()),
        checksum_state: entry.checksum_state,
        source_label: entry.source_label,
        path_label: entry.path_label,
        reason_code: entry.reason_code.as_str().to_owned(),
        operator_hint: entry.operator_hint,
    }
}

fn map_runtime_cache_prune_proposal(
    proposal: RuntimeCachePruneProposal,
) -> RuntimeCachePruneProposalSnapshot {
    RuntimeCachePruneProposalSnapshot {
        proposal_id: proposal.proposal_id,
        dry_run: proposal.dry_run,
        entries: proposal
            .entries
            .into_iter()
            .map(map_runtime_cache_entry_snapshot)
            .collect(),
        reason_code: proposal.reason_code.as_str().to_owned(),
        requires_operator_intent: proposal.requires_operator_intent,
    }
}

fn map_runtime_cache_cleanup_evidence(
    evidence: RuntimeCacheCleanupEvidence,
) -> RuntimeCacheCleanupEvidenceSnapshot {
    RuntimeCacheCleanupEvidenceSnapshot {
        proposal_id: evidence.proposal_id,
        applied: evidence.applied,
        deleted_cache_keys: evidence.deleted_cache_keys,
        skipped_cache_keys: evidence.skipped_cache_keys,
        reason_code: evidence.reason_code.as_str().to_owned(),
        operator_hint: evidence.operator_hint,
    }
}

fn runtime_cache_prune_proposal_from_proto(
    proposal: RuntimeCachePruneProposalSnapshot,
) -> Result<RuntimeCachePruneProposal, tonic::Status> {
    Ok(RuntimeCachePruneProposal {
        proposal_id: proposal.proposal_id,
        dry_run: proposal.dry_run,
        entries: proposal
            .entries
            .into_iter()
            .map(runtime_cache_entry_from_proto)
            .collect::<Result<Vec<_>, _>>()?,
        reason_code: parse_runtime_cache_reason_code(&proposal.reason_code)?,
        requires_operator_intent: proposal.requires_operator_intent,
    })
}

fn runtime_cache_entry_from_proto(
    entry: ProtoRuntimeCacheEntrySnapshot,
) -> Result<RuntimeCacheEntrySnapshot, tonic::Status> {
    Ok(RuntimeCacheEntrySnapshot {
        runtime_kind: parse_managed_runtime_kind(&entry.runtime_kind).map_err(internal_error)?,
        cache_key: entry.cache_key,
        required_version: entry.required_version,
        resolved_version: entry.resolved_version,
        manifest_status: parse_runtime_cache_manifest_status(&entry.manifest_status)?,
        verification_state: entry
            .verification_state
            .as_deref()
            .map(parse_runtime_cache_verification_state)
            .transpose()?,
        checksum_state: entry.checksum_state,
        source_label: entry.source_label,
        path_label: entry.path_label,
        reason_code: parse_runtime_cache_reason_code(&entry.reason_code)?,
        operator_hint: entry.operator_hint,
    })
}

fn parse_runtime_cache_manifest_status(
    value: &str,
) -> Result<RuntimeCacheManifestStatus, tonic::Status> {
    match value {
        "present" => Ok(RuntimeCacheManifestStatus::Present),
        "missing" => Ok(RuntimeCacheManifestStatus::Missing),
        "corrupt" => Ok(RuntimeCacheManifestStatus::Corrupt),
        "incompatible" => Ok(RuntimeCacheManifestStatus::Incompatible),
        _ => Err(tonic::Status::invalid_argument(
            "unsupported runtime cache manifest status",
        )),
    }
}

fn parse_runtime_cache_verification_state(
    value: &str,
) -> Result<RuntimeCacheVerificationState, tonic::Status> {
    match value {
        "verified" => Ok(RuntimeCacheVerificationState::Verified),
        "checksum_missing" => Ok(RuntimeCacheVerificationState::ChecksumMissing),
        "checksum_mismatch" => Ok(RuntimeCacheVerificationState::ChecksumMismatch),
        "version_mismatch" => Ok(RuntimeCacheVerificationState::VersionMismatch),
        "executable_missing" => Ok(RuntimeCacheVerificationState::ExecutableMissing),
        "manifest_corrupt" => Ok(RuntimeCacheVerificationState::ManifestCorrupt),
        _ => Err(tonic::Status::invalid_argument(
            "unsupported runtime cache verification state",
        )),
    }
}

fn parse_runtime_cache_reason_code(
    value: &str,
) -> Result<RuntimeCacheLifecycleReasonCode, tonic::Status> {
    match value {
        "runtime.cache.present" => Ok(RuntimeCacheLifecycleReasonCode::Present),
        "runtime.cache.missing" => Ok(RuntimeCacheLifecycleReasonCode::Missing),
        "runtime.cache.corrupt_manifest" => Ok(RuntimeCacheLifecycleReasonCode::CorruptManifest),
        "runtime.cache.orphan" => Ok(RuntimeCacheLifecycleReasonCode::Orphan),
        "runtime.cache.stale" => Ok(RuntimeCacheLifecycleReasonCode::Stale),
        "runtime.cache.checksum_verified" => Ok(RuntimeCacheLifecycleReasonCode::ChecksumVerified),
        "runtime.cache.checksum_mismatch" => Ok(RuntimeCacheLifecycleReasonCode::ChecksumMismatch),
        "runtime.cache.cleanup_proposed" => Ok(RuntimeCacheLifecycleReasonCode::CleanupProposed),
        "runtime.cache.cleanup_applied" => Ok(RuntimeCacheLifecycleReasonCode::CleanupApplied),
        "runtime.cache.cleanup_rejected" => Ok(RuntimeCacheLifecycleReasonCode::CleanupRejected),
        "runtime.cache.cleanup_noop" => Ok(RuntimeCacheLifecycleReasonCode::CleanupNoop),
        _ => Err(tonic::Status::invalid_argument(
            "unsupported runtime cache reason code",
        )),
    }
}

fn dependency_declaration_from_request(
    request: InspectDependencyPreparationRequest,
) -> Result<DependencyPreparationDeclaration, tonic::Status> {
    dependency_declaration_from_values(
        &request.manager,
        request.manifest_path_label,
        request.lockfile_path_label,
        request.dependency_root_label,
    )
}

fn dependency_declaration_from_values(
    manager: &str,
    manifest_path_label: String,
    lockfile_path_label: Option<String>,
    dependency_root_label: Option<String>,
) -> Result<DependencyPreparationDeclaration, tonic::Status> {
    let manager = match manager.trim().to_ascii_lowercase().as_str() {
        "npm" => DependencyManagerKind::Npm,
        "pip" => DependencyManagerKind::Pip,
        _ => {
            return Err(tonic::Status::invalid_argument(
                "unsupported dependency manager",
            ));
        }
    };
    Ok(DependencyPreparationDeclaration {
        manager,
        manifest_path_label,
        lockfile_path_label,
        dependency_root_label,
    })
}

fn parse_dependency_review_decision(
    decision: &str,
) -> Result<DependencyPreparationReviewDecision, tonic::Status> {
    match decision.trim().to_ascii_lowercase().as_str() {
        "approve" | "approved" => Ok(DependencyPreparationReviewDecision::Approved),
        "reject" | "rejected" => Ok(DependencyPreparationReviewDecision::Rejected),
        _ => Err(tonic::Status::invalid_argument(
            "dependency review decision must be approve or reject",
        )),
    }
}

fn map_dependency_preparation_snapshot(
    snapshot: zen_agent_domain::DependencyPreparationSnapshot,
) -> ProtoDependencyPreparationSnapshot {
    ProtoDependencyPreparationSnapshot {
        manager: snapshot.manager.as_str().to_owned(),
        state: snapshot.state.as_str().to_owned(),
        reason_code: snapshot.reason_code.as_str().to_owned(),
        manifest_path_label: snapshot.manifest_path_label,
        lockfile_path_label: snapshot.lockfile_path_label,
        dependency_root_label: snapshot.dependency_root_label,
        operator_hint: snapshot.operator_hint,
    }
}

fn map_dependency_preparation_proposal(
    proposal: DependencyPreparationProposal,
) -> DependencyPreparationProposalSnapshot {
    DependencyPreparationProposalSnapshot {
        proposal_id: proposal.proposal_id,
        manager: proposal.manager.as_str().to_owned(),
        state: proposal.state.as_str().to_owned(),
        reason_code: proposal.reason_code.as_str().to_owned(),
        command: Some(DependencyPreparationCommandPreviewSnapshot {
            executable: proposal.command_preview.executable,
            args: proposal.command_preview.args,
            working_dir_label: proposal.command_preview.working_dir_label,
        }),
        workspace_impact_summary: proposal.workspace_impact_summary,
        required_sandbox_capabilities: proposal.required_sandbox_capabilities,
        requires_approval: proposal.requires_approval,
        run_policy: proposal.run_policy.as_str().to_owned(),
        review_decision: proposal
            .review_decision
            .map(|decision| decision.as_str().to_owned()),
    }
}

fn parse_rfc3339(value: &str) -> anyhow::Result<OffsetDateTime> {
    Ok(OffsetDateTime::parse(
        value,
        &time::format_description::well_known::Rfc3339,
    )?)
}

fn map_approval_error(error: anyhow::Error) -> tonic::Status {
    match error.to_string().as_str() {
        "team.approval.denied" | "team.approval.self_forbidden"
        | "team.approval.maintainer_required" | "team.approval.actor_required"
        | "team.execution.denied" => tonic::Status::permission_denied("approval decision denied"),
        "approval request not found" => tonic::Status::not_found("approval request not found"),
        "approval request already resolved" => {
            tonic::Status::failed_precondition("approval request already resolved")
        }
        "approval.request.conflict" => {
            tonic::Status::failed_precondition("approval.request.conflict")
        }
        "approval.correlation.partial" => {
            tonic::Status::invalid_argument("approval.correlation.partial")
        }
        "approval.correlation.mismatch" => {
            tonic::Status::failed_precondition("approval.correlation.mismatch")
        }
        "unsupported approval decision" => {
            tonic::Status::invalid_argument("unsupported approval decision")
        }
        "approval.scope.explicit_with_legacy_remember" | "approval.scope.unavailable" => {
            tonic::Status::invalid_argument(error.to_string())
        }
        _ => internal_error(error),
    }
}

fn map_task_snapshot(task: zen_agent_app::TaskRuntimeSnapshot) -> TaskSnapshot {
    TaskSnapshot {
        task_id: task.task_id,
        session_id: task.session_id,
        lifecycle_state: task.lifecycle_state,
        workspace_id: task.workspace_id,
        input_text: task.input_text,
        task_event_count: task.task_event_count as u64,
        last_event_type: task.last_event_type.unwrap_or_default(),
        latest_approval_request_id: task.latest_approval_request_id.unwrap_or_default(),
        latest_approval_request_state: task.latest_approval_request_state.unwrap_or_default(),
        latest_background_job_id: task.latest_background_job_id.unwrap_or_default(),
        latest_background_job_state: task.latest_background_job_state.unwrap_or_default(),
    }
}

fn map_task_graph_child_diagnostics_snapshot(
    child: zen_agent_app::TaskGraphChildDiagnosticsSnapshot,
) -> TaskGraphChildDiagnosticsSnapshot {
    TaskGraphChildDiagnosticsSnapshot {
        task_id: child.task_id,
        lifecycle_state: child.lifecycle_state,
        relationship_kind: child.relationship_kind,
        propagation_policy: child.propagation_policy,
        operator_reason: child.operator_reason,
        progress_state: child.progress_state,
    }
}

fn map_task_graph_diagnostics_snapshot(
    graph: zen_agent_app::TaskGraphDiagnosticsSnapshot,
) -> TaskGraphDiagnosticsSnapshot {
    TaskGraphDiagnosticsSnapshot {
        root_task_id: graph.root_task_id,
        inspected_task_id: graph.inspected_task_id,
        parent_task_id: graph.parent_task_id.unwrap_or_default(),
        graph_depth: graph.graph_depth,
        child_count: graph.child_count as u64,
        running_child_count: graph.running_child_count as u64,
        completed_child_count: graph.completed_child_count as u64,
        failed_child_count: graph.failed_child_count as u64,
        canceled_child_count: graph.canceled_child_count as u64,
        waiting_approval_child_count: graph.waiting_approval_child_count as u64,
        progress_state: graph.progress_state,
        parent_propagation_state: graph.parent_propagation_state,
        resume_readiness: graph.resume_readiness,
        latest_child_failure: graph.latest_child_failure.unwrap_or_default(),
        latest_child_approval: graph.latest_child_approval.unwrap_or_default(),
        children: graph
            .children
            .into_iter()
            .map(map_task_graph_child_diagnostics_snapshot)
            .collect(),
        redaction_marker: graph.redaction_marker,
    }
}

fn map_task_graph_resume_projection_snapshot(
    projection: zen_agent_app::TaskGraphResumeProjectionSnapshot,
) -> TaskGraphResumeProjectionSnapshot {
    TaskGraphResumeProjectionSnapshot {
        parent_task_id: projection.parent_task_id,
        progress_state: projection.progress_state,
        completed_child_count: projection.completed_child_count as u64,
        failed_child_count: projection.failed_child_count as u64,
        canceled_child_count: projection.canceled_child_count as u64,
        child_completion_summary: projection.child_completion_summary,
        child_failure_summary: projection.child_failure_summary,
        bounded_output_summary: projection.bounded_output_summary,
        redaction_marker: projection.redaction_marker,
    }
}

fn map_delegated_task_scope_snapshot(
    scope: zen_agent_domain::DelegatedTaskScope,
) -> ProtoDelegatedTaskScopeSnapshot {
    ProtoDelegatedTaskScopeSnapshot {
        workspace_id: scope.workspace_id,
        session_id: scope.session_id.0.to_string(),
        goal: scope.goal,
        input_summary: scope.input_summary,
        allowed_toolsets: scope.allowed_toolsets,
        denied_toolsets: scope.denied_toolsets,
        allowed_tools: scope.allowed_tools,
        sandbox_capabilities: scope.sandbox_capabilities,
        budget_cap_units: scope.budget_cap_units,
        approval_posture: scope.approval_posture,
        skill_attachment_policy: scope.skill_attachment_policy,
        memory_context_policy: scope.memory_context_policy,
        operator_reason: scope.operator_reason,
        redaction_marker: scope.redaction_marker,
    }
}

fn map_delegated_task_plan_snapshot(
    plan: zen_agent_app::DelegatedTaskPlanSnapshot,
) -> ProtoDelegatedTaskPlanSnapshot {
    ProtoDelegatedTaskPlanSnapshot {
        plan_id: plan.plan_id,
        parent_task_id: plan.parent_task_id,
        state: plan.state,
        scope: Some(map_delegated_task_scope_snapshot(plan.scope)),
        propagation_policy: plan.propagation_policy,
        review_reason: plan.review_reason,
        child_task_id: plan.child_task_id.unwrap_or_default(),
        redaction_marker: plan.redaction_marker,
    }
}

fn map_session_snapshot(session: zen_agent_app::SessionRuntimeSnapshot) -> GetSessionReply {
    GetSessionReply {
        session_id: session.session_id,
        lifecycle_state: session.lifecycle_state,
        workspace_id: session.workspace_id,
        runtime_event_count: session.runtime_event_count as u64,
        last_event_type: session.last_event_type.unwrap_or_default(),
        latest_task_id: session.latest_task_id.unwrap_or_default(),
        latest_task_lifecycle_state: session.latest_task_lifecycle_state.unwrap_or_default(),
        latest_approval_request_id: session.latest_approval_request_id.unwrap_or_default(),
        latest_approval_request_state: session.latest_approval_request_state.unwrap_or_default(),
        latest_background_job_id: session.latest_background_job_id.unwrap_or_default(),
        latest_background_job_state: session.latest_background_job_state.unwrap_or_default(),
        authorization_root: session.authorization_root.to_string_lossy().to_string(),
        working_directory: session.working_directory.to_string_lossy().to_string(),
    }
}

fn map_channel_identity_binding_snapshot(
    binding: zen_agent_app::ChannelIdentityBindingSnapshot,
) -> zen_agent_proto::control::ChannelIdentityBindingSnapshot {
    zen_agent_proto::control::ChannelIdentityBindingSnapshot {
        identity_binding_id: binding.identity_binding_id,
        adapter_id: binding.adapter_id,
        external_user_id: binding.external_user_id,
        state: binding.state,
        workspace_id: binding.workspace_id,
    }
}

fn map_channel_thread_binding_snapshot(
    binding: zen_agent_app::ChannelThreadBindingSnapshot,
) -> zen_agent_proto::control::ChannelThreadBindingSnapshot {
    zen_agent_proto::control::ChannelThreadBindingSnapshot {
        thread_binding_id: binding.thread_binding_id,
        adapter_id: binding.adapter_id,
        external_thread_id: binding.external_thread_id,
        session_id: binding.session_id,
        state: binding.state,
    }
}
fn map_channel_pairing_snapshot(
    snapshot: zen_agent_app::ChannelPairingSnapshot,
) -> zen_agent_proto::control::ChannelPairingChallengeSnapshot {
    zen_agent_proto::control::ChannelPairingChallengeSnapshot {
        pairing_challenge_id: snapshot.pairing_challenge_id,
        channel_trace_id: snapshot.channel_trace_id,
        adapter_id: snapshot.adapter_id,
        external_user_summary: snapshot.external_user_summary,
        external_thread_summary: snapshot.external_thread_summary,
        state: snapshot.state,
        attempt_count: snapshot.attempt_count,
        max_attempts: snapshot.max_attempts,
        expires_at: snapshot.expires_at,
        created_at: snapshot.created_at,
        consumed_at: snapshot.consumed_at,
        binding_decision_id: snapshot.binding_decision_id,
        egress_event_id: snapshot.egress_event_id,
        delivery_attempt_id: snapshot.delivery_attempt_id,
        disposition: snapshot.disposition,
        reason_code: snapshot.reason_code,
        response_queue_failed: snapshot.response_queue_failed,
    }
}

fn map_channel_trace_snapshot(
    snapshot: zen_agent_app::ChannelTraceSnapshot,
) -> zen_agent_proto::control::ChannelTraceSnapshot {
    zen_agent_proto::control::ChannelTraceSnapshot {
        trace_state: snapshot.trace_state,
        channel_trace_id: snapshot.channel_trace_id,
        adapter_id: snapshot.adapter_id,
        channel_kind: snapshot.channel_kind,
        ingress_disposition: snapshot.ingress_disposition,
        binding_decision_kind: snapshot.binding_decision_kind,
        binding_reason_summary: snapshot.binding_reason_summary,
        session_id_summary: snapshot.session_id_summary,
        task_id_summary: snapshot.task_id_summary,
        command_outcome: snapshot.command_outcome,
        pairing_outcome: snapshot.pairing_outcome,
        egress_event_id: snapshot.egress_event_id,
        delivery_attempt_id: snapshot.delivery_attempt_id,
        delivery_state: snapshot.delivery_state,
        governance_reason_code: snapshot.governance_reason_code,
        provider_message_id_summary: snapshot.provider_message_id_summary,
        adapter_payload_hash: snapshot.adapter_payload_hash,
        created_at: snapshot.created_at,
        ingress_recorded_at: snapshot.ingress_recorded_at,
        binding_decided_at: snapshot.binding_decided_at,
        egress_created_at: snapshot.egress_created_at,
        delivery_updated_at: snapshot.delivery_updated_at,
    }
}

fn map_channel_trace_list_item_snapshot(
    snapshot: zen_agent_app::ChannelTraceListItemSnapshot,
) -> zen_agent_proto::control::ChannelTraceListItemSnapshot {
    zen_agent_proto::control::ChannelTraceListItemSnapshot {
        channel_trace_id: snapshot.channel_trace_id,
        adapter_id: snapshot.adapter_id,
        channel_kind: snapshot.channel_kind,
        ingress_disposition: snapshot.ingress_disposition,
        delivery_state: snapshot.delivery_state,
        created_at: snapshot.created_at,
        updated_at: snapshot.updated_at,
    }
}
fn map_channel_snapshot(channel: zen_agent_app::ChannelSnapshot) -> ProtoChannelSnapshot {
    ProtoChannelSnapshot {
        adapter_id: channel.adapter_id,
        kind: channel.kind,
        state: channel.state,
        risk_class: channel.risk_class,
        capabilities: channel.capabilities,
        channel_trace_id: None,
        governance_decision: None,
        governance_reason_code: None,
        next_eligible_at: None,
    }
}

fn map_channel_binding_decision_snapshot(
    decision: zen_agent_app::ChannelBindingDecisionSnapshot,
) -> ChannelBindingDecisionSnapshot {
    ChannelBindingDecisionSnapshot {
        binding_decision_id: decision.binding_decision_id,
        adapter_id: decision.adapter_id,
        external_user_id: decision.external_user_id,
        external_thread_id: decision.external_thread_id,
        decision_kind: decision.decision_kind,
        reason: decision.reason,
        operator_id: decision.operator_id,
        created_at: decision.created_at,
        channel_trace_id: None,
    }
}

fn map_channel_ingress_diagnostic_snapshot(
    diagnostic: zen_agent_app::ChannelIngressDiagnosticSnapshot,
) -> ChannelIngressDiagnosticSnapshot {
    ChannelIngressDiagnosticSnapshot {
        ingress_diagnostic_id: diagnostic.ingress_diagnostic_id,
        adapter_id: diagnostic.adapter_id,
        external_message_id: diagnostic.external_message_id,
        external_thread_id: diagnostic.external_thread_id,
        external_user_id: diagnostic.external_user_id,
        binding_state: diagnostic.binding_state,
        duplicate_reason: diagnostic.duplicate_reason.unwrap_or_default(),
        out_of_order_reason: diagnostic.out_of_order_reason.unwrap_or_default(),
        attachment_skipped_reason: diagnostic.attachment_skipped_reason.unwrap_or_default(),
        payload_hash: diagnostic.payload_hash,
        cursor: diagnostic.cursor,
        received_at: diagnostic.received_at,
        normalized_at: diagnostic.normalized_at,
        binding_decision_id: diagnostic.binding_decision_id.unwrap_or_default(),
        channel_trace_id: diagnostic.channel_trace_id,
    }
}

fn map_channel_prompt_evidence_snapshot(
    snapshot: zen_agent_app::ChannelPromptEvidenceSnapshot,
) -> ChannelPromptEvidenceSnapshot {
    ChannelPromptEvidenceSnapshot {
        task_id: snapshot.task_id,
        adapter_id: snapshot.adapter_id,
        channel_kind: snapshot.channel_kind,
        risk_class: snapshot.risk_class,
        external_message_id: snapshot.external_message_id,
        external_thread_id: snapshot.external_thread_id,
        external_user_id: snapshot.external_user_id,
        identity_binding_id: snapshot.identity_binding_id.unwrap_or_default(),
        thread_binding_id: snapshot.thread_binding_id.unwrap_or_default(),
        binding_state: snapshot.binding_state,
        attachment_skipped_reason: snapshot.attachment_skipped_reason.unwrap_or_default(),
        ingress_diagnostic_id: snapshot.ingress_diagnostic_id.unwrap_or_default(),
        source_ingress_event_id: snapshot.source_ingress_event_id.unwrap_or_default(),
        delivery_target: snapshot.delivery_target.unwrap_or_default(),
    }
}

fn map_draft_follow_up_resume_snapshot(
    snapshot: zen_agent_app::DraftFollowUpResumeSnapshot,
) -> DraftFollowUpResumeSnapshot {
    DraftFollowUpResumeSnapshot {
        follow_up_task_id: snapshot.follow_up_task_id,
        goal_id: snapshot.goal_id,
        source_session_id: snapshot.source_session_id,
        draft_task_id: snapshot.draft_task_id,
        status: snapshot.status,
        autonomy_decision_kind: snapshot.autonomy_decision_kind,
        blocked_reason: snapshot.blocked_reason,
        delegation_scope_id: snapshot.delegation_scope_id,
        channel_adapter_id: snapshot.channel_adapter_id,
        external_thread_id: snapshot.external_thread_id,
        source_channel_message_id: snapshot.source_channel_message_id,
        trigger_evidence: snapshot.trigger_evidence,
    }
}

fn map_stewardship_goal_snapshot(
    goal: zen_agent_app::StewardshipGoalSnapshot,
) -> ProtoStewardshipGoalSnapshot {
    ProtoStewardshipGoalSnapshot {
        goal_id: goal.goal_id,
        workspace_id: goal.workspace_id,
        title: goal.title,
        success_criteria: goal.success_criteria,
        stewardship_scope: goal.stewardship_scope,
        state: goal.state,
        close_reason: goal.close_reason,
        created_at: goal.created_at,
        updated_at: goal.updated_at,
    }
}

fn map_follow_up_snapshot(
    follow_up: zen_agent_app::FollowUpTaskSnapshot,
) -> ProtoFollowUpTaskSnapshot {
    ProtoFollowUpTaskSnapshot {
        follow_up_task_id: follow_up.follow_up_task_id,
        goal_id: follow_up.goal_id,
        session_id: follow_up.session_id,
        action_summary: follow_up.action_summary,
        state: follow_up.state,
        ready_reason: follow_up.ready_reason,
        cancel_reason: follow_up.cancel_reason,
        created_at: follow_up.created_at,
        updated_at: follow_up.updated_at,
    }
}

fn map_watch_trigger_snapshot(
    trigger: zen_agent_app::WatchTriggerSnapshot,
) -> ProtoWatchTriggerSnapshot {
    ProtoWatchTriggerSnapshot {
        watch_trigger_id: trigger.watch_trigger_id,
        goal_id: trigger.goal_id,
        follow_up_task_id: trigger.follow_up_task_id,
        kind: trigger.kind,
        state: trigger.state,
        due_at: trigger.due_at.unwrap_or_default(),
        channel_adapter_id: trigger.channel_adapter_id,
        external_thread_id: trigger.external_thread_id,
        task_id: trigger.task_id.unwrap_or_default(),
        fire_reason: trigger.fire_reason,
        cancel_reason: trigger.cancel_reason,
        created_at: trigger.created_at,
        updated_at: trigger.updated_at,
        origin_schedule_intent_id: trigger.origin_schedule_intent_id.unwrap_or_default(),
        recurrence_summary: trigger.recurrence_summary,
        timezone: trigger.timezone,
        next_due_at: trigger.next_due_at.unwrap_or_default(),
        last_fired_at: trigger.last_fired_at.unwrap_or_default(),
        run_count: trigger.run_count,
        failure_count: trigger.failure_count,
        scheduler_gate_policy: trigger.scheduler_gate_policy,
        scheduler_gate_reason: trigger.scheduler_gate_reason.unwrap_or_default(),
        pause_reason: trigger.pause_reason,
        degraded_reason: trigger.degraded_reason,
    }
}

fn map_schedule_intent_snapshot(
    intent: zen_agent_app::ScheduleIntentSnapshot,
) -> ProtoScheduleIntentSnapshot {
    ProtoScheduleIntentSnapshot {
        schedule_intent_id: intent.schedule_intent_id,
        workspace_id: intent.workspace_id,
        goal_id: intent.goal_id,
        goal_proposal: intent.goal_proposal,
        action_summary: intent.action_summary,
        recurrence_kind: intent.recurrence_kind,
        recurrence_summary: intent.recurrence_summary,
        timezone: intent.timezone,
        next_due_at: intent.next_due_at,
        target_action: intent.target_action,
        target_channel_id: intent.target_channel_id,
        allowed_tools: intent.allowed_tools,
        required_autonomy_level: intent.required_autonomy_level,
        source_text: intent.source_text,
        prompt_guard_verdict: intent.prompt_guard_verdict,
        state: intent.state,
        review_state: intent.review_state,
        review_note: intent.review_note,
        blocked_reason: intent.blocked_reason,
        cancel_reason: intent.cancel_reason,
        watch_trigger_created: intent.watch_trigger_created,
        created_at: intent.created_at,
        updated_at: intent.updated_at,
    }
}

fn map_schedule_run_preview_snapshot(
    preview: zen_agent_app::ScheduleRunPreviewSnapshot,
) -> ProtoScheduleRunPreviewSnapshot {
    ProtoScheduleRunPreviewSnapshot {
        schedule_intent_id: preview.schedule_intent_id,
        watch_trigger_id: preview.watch_trigger_id.unwrap_or_default(),
        workspace_id: preview.workspace_id,
        goal_id: preview.goal_id,
        action_summary: preview.action_summary,
        recurrence_summary: preview.recurrence_summary,
        timezone: preview.timezone,
        next_due_at: preview.next_due_at,
        upcoming_due_at: preview.upcoming_due_at,
        scheduler_gate_policy: preview.scheduler_gate_policy,
        scheduler_gate_reason: preview.scheduler_gate_reason.unwrap_or_default(),
        missed_run_policy: preview.missed_run_policy,
        missed_run_outcome: preview.missed_run_outcome,
        retry_policy: preview.retry_policy,
        retry_posture: preview.retry_posture,
        reason_code: preview.reason_code,
        blocked_reason: preview.blocked_reason,
        degraded_reason: preview.degraded_reason,
        side_effects: preview.side_effects,
        redaction_marker: preview.redaction_marker,
    }
}

fn map_scheduled_automation_run_snapshot(
    run: zen_agent_app::ScheduledAutomationRunSnapshot,
) -> ProtoScheduledAutomationRunSnapshot {
    ProtoScheduledAutomationRunSnapshot {
        scheduled_automation_run_id: run.scheduled_automation_run_id,
        workspace_id: run.workspace_id,
        goal_id: run.goal_id,
        follow_up_task_id: run.follow_up_task_id,
        watch_trigger_id: run.watch_trigger_id,
        origin_schedule_intent_id: run.origin_schedule_intent_id,
        trigger_run_count: run.trigger_run_count,
        kind: run.kind,
        state: run.state,
        dedupe_key: run.dedupe_key,
        action_summary: run.action_summary,
        autonomy_level: run.autonomy_level,
        autonomy_decision_kind: run.autonomy_decision_kind,
        scheduler_gate_policy: run.scheduler_gate_policy,
        scheduler_gate_reason: run.scheduler_gate_reason,
        prompt_guard_verdict: run.prompt_guard_verdict,
        approval_request_id: run.approval_request_id,
        delivery_attempt_id: run.delivery_attempt_id,
        tool_call_id: run.tool_call_id,
        draft_task_id: run.draft_task_id,
        audit_event_id: run.audit_event_id,
        blocked_reason: run.blocked_reason,
        degraded_reason: run.degraded_reason,
        created_at: run.created_at,
        updated_at: run.updated_at,
        graph_evidence_pointer: run.graph_evidence_pointer,
    }
}

fn map_goal_memory_link_snapshot(
    link: zen_agent_app::GoalMemoryLinkSnapshot,
) -> ProtoGoalMemoryLinkSnapshot {
    ProtoGoalMemoryLinkSnapshot {
        goal_memory_link_id: link.goal_memory_link_id,
        goal_id: link.goal_id,
        kind: link.kind,
        source_id: link.source_id,
        source_description: link.source_description,
        created_at: link.created_at,
    }
}

fn map_aggregated_diagnostics_snapshot(
    snapshot: zen_agent_app::AggregatedDiagnosticsSnapshot,
) -> ProtoAggregatedDiagnosticsSnapshot {
    ProtoAggregatedDiagnosticsSnapshot {
        scope_kind: snapshot.scope_kind,
        session_id: snapshot.session_id.unwrap_or_default(),
        goal_id: snapshot.goal_id.unwrap_or_default(),
        channel_adapter_id: snapshot.channel_adapter_id.unwrap_or_default(),
        active_goal_id: snapshot.active_goal_id.unwrap_or_default(),
        latest_task_id: snapshot.latest_task_id.unwrap_or_default(),
        latest_channel_adapter_id: snapshot.latest_channel_adapter_id.unwrap_or_default(),
        latest_channel_thread_id: snapshot.latest_channel_thread_id.unwrap_or_default(),
        latest_channel_message_id: snapshot.latest_channel_message_id.unwrap_or_default(),
        latest_channel_delivery_state: snapshot.latest_channel_delivery_state.unwrap_or_default(),
        latest_autonomy_decision_kind: snapshot.latest_autonomy_decision_kind.unwrap_or_default(),
        latest_draft_status: snapshot.latest_draft_status.unwrap_or_default(),
        latest_draft_task_id: snapshot.latest_draft_task_id.unwrap_or_default(),
        follow_up_count: snapshot.follow_up_count,
        ready_follow_up_count: snapshot.ready_follow_up_count,
        watch_trigger_count: snapshot.watch_trigger_count,
        goal_memory_link_count: snapshot.goal_memory_link_count,
        memory_evidence_chunk_count: snapshot.memory_evidence_chunk_count,
        memory_evidence_pending_review_count: snapshot.memory_evidence_pending_review_count,
        latest_memory_evidence_chunk_id: snapshot
            .latest_memory_evidence_chunk_id
            .unwrap_or_default(),
        latest_memory_evidence_source_kind: snapshot
            .latest_memory_evidence_source_kind
            .unwrap_or_default(),
        latest_memory_evidence_lifecycle_state: snapshot
            .latest_memory_evidence_lifecycle_state
            .unwrap_or_default(),
        memory_evidence_degraded_reason: snapshot
            .memory_evidence_degraded_reason
            .unwrap_or_default(),
        learning_intent_count: snapshot.learning_intent_count,
        pending_learning_intent_count: snapshot.pending_learning_intent_count,
        latest_learning_intent_kind: snapshot.latest_learning_intent_kind.unwrap_or_default(),
        latest_learning_intent_state: snapshot.latest_learning_intent_state.unwrap_or_default(),
        latest_learning_route_target: snapshot.latest_learning_route_target.unwrap_or_default(),
        learning_degraded_reason: snapshot.learning_degraded_reason.unwrap_or_default(),
        latest_prompt_guard_verdict: snapshot.latest_prompt_guard_verdict.unwrap_or_default(),
        latest_prompt_guard_reason_code: snapshot
            .latest_prompt_guard_reason_code
            .unwrap_or_default(),
        latest_tool_compaction_rule_id: snapshot.latest_tool_compaction_rule_id.unwrap_or_default(),
        latest_tool_compaction_original_bytes: snapshot
            .latest_tool_compaction_original_bytes
            .unwrap_or_default(),
        latest_tool_compaction_compacted_bytes: snapshot
            .latest_tool_compaction_compacted_bytes
            .unwrap_or_default(),
        latest_tool_compaction_reason: snapshot.latest_tool_compaction_reason.unwrap_or_default(),
        tool_compaction_degraded_reason: snapshot
            .tool_compaction_degraded_reason
            .unwrap_or_default(),
        tool_registered_count: snapshot.tool_registered_count,
        tool_visible_count: snapshot.tool_visible_count,
        tool_conflict_count: snapshot.tool_conflict_count,
        toolsets: snapshot.toolsets,
        schedule_intent_count: snapshot.schedule_intent_count,
        pending_schedule_intent_count: snapshot.pending_schedule_intent_count,
        latest_schedule_intent_id: snapshot.latest_schedule_intent_id.unwrap_or_default(),
        latest_schedule_intent_state: snapshot.latest_schedule_intent_state.unwrap_or_default(),
        latest_schedule_next_due_at: snapshot.latest_schedule_next_due_at.unwrap_or_default(),
        schedule_intent_degraded_reason: snapshot
            .schedule_intent_degraded_reason
            .unwrap_or_default(),
        recurring_trigger_count: snapshot.recurring_trigger_count,
        due_recurring_trigger_count: snapshot.due_recurring_trigger_count,
        latest_recurring_trigger_id: snapshot.latest_recurring_trigger_id.unwrap_or_default(),
        latest_recurring_next_due_at: snapshot.latest_recurring_next_due_at.unwrap_or_default(),
        latest_recurring_last_fired_at: snapshot.latest_recurring_last_fired_at.unwrap_or_default(),
        latest_scheduler_gate_policy: snapshot.latest_scheduler_gate_policy.unwrap_or_default(),
        latest_scheduler_gate_reason: snapshot.latest_scheduler_gate_reason.unwrap_or_default(),
        recurring_trigger_degraded_reason: snapshot
            .recurring_trigger_degraded_reason
            .unwrap_or_default(),
        scheduled_automation_run_count: snapshot.scheduled_automation_run_count,
        latest_scheduled_automation_run_id: snapshot
            .latest_scheduled_automation_run_id
            .unwrap_or_default(),
        latest_scheduled_automation_state: snapshot
            .latest_scheduled_automation_state
            .unwrap_or_default(),
        latest_scheduled_automation_kind: snapshot
            .latest_scheduled_automation_kind
            .unwrap_or_default(),
        latest_scheduled_automation_autonomy_decision_kind: snapshot
            .latest_scheduled_automation_autonomy_decision_kind
            .unwrap_or_default(),
        latest_scheduled_automation_delivery_attempt_id: snapshot
            .latest_scheduled_automation_delivery_attempt_id
            .unwrap_or_default(),
        latest_scheduled_automation_tool_call_id: snapshot
            .latest_scheduled_automation_tool_call_id
            .unwrap_or_default(),
        latest_scheduled_automation_approval_request_id: snapshot
            .latest_scheduled_automation_approval_request_id
            .unwrap_or_default(),
        scheduled_automation_degraded_reason: snapshot
            .scheduled_automation_degraded_reason
            .unwrap_or_default(),
        degraded_sections: snapshot.degraded_sections,
        goal_memory_links: snapshot
            .goal_memory_links
            .into_iter()
            .map(map_goal_memory_link_snapshot)
            .collect(),
    }
}

fn map_reduction_metrics_rollup(
    rollup: DomainReductionMetricsRollup,
) -> ProtoReductionMetricsRollup {
    let key = rollup.comparability_key;
    ProtoReductionMetricsRollup {
        workspace_id: key.workspace_id,
        policy_digest: key.policy_digest,
        policy_source: map_context_policy_source(key.policy_source).to_owned(),
        provider: key.provider,
        model: key.model,
        effective_max_context_units: key.effective_max_context_units,
        invocation_kind: key.invocation_kind.as_str().to_owned(),
        sample_schema_revision: key.sample_schema_revision,
        window_start_unix_secs: rollup.window.start_unix_secs,
        window_end_unix_secs: rollup.window.end_unix_secs,
        eligible_invocation_count: rollup.eligible_invocation_count,
        apply_success_count: rollup.apply_success_count,
        noop_count: rollup.noop_count,
        context_exhausted_count: rollup.context_exhausted_count,
        compaction_disabled_count: rollup.compaction_disabled_count,
        replay_baseline_skip_count: rollup.replay_baseline_skip_count,
        degraded_reason_nonzero_count: rollup.degraded_reason_nonzero_count,
        effective_units_ratio_p95_x100: rollup.effective_units_ratio_p95_x100,
        insufficient_data: rollup.insufficient_data,
        insufficient_data_reason: rollup.insufficient_data_reason,
        llm_attempt_count: rollup.llm_attempt_count,
        llm_breaker_open_count: rollup.llm_breaker_open_count,
        llm_validation_failure_count: rollup.llm_validation_failure_count,
        llm_provider_timeout_count: rollup.llm_provider_timeout_count,
    }
}

fn proto_reduction_metrics_rollup_key_to_domain(
    key: ReductionMetricsRollupKey,
) -> Result<zen_agent_domain::ReductionMetricsComparabilityKey, tonic::Status> {
    if key.workspace_id.trim().is_empty() {
        return Err(tonic::Status::invalid_argument(
            "key workspace_id is required",
        ));
    }
    if key.provider.trim().is_empty() {
        return Err(tonic::Status::invalid_argument("provider is required"));
    }
    if key.model.trim().is_empty() {
        return Err(tonic::Status::invalid_argument("model is required"));
    }
    if key.effective_max_context_units == 0 {
        return Err(tonic::Status::invalid_argument(
            "effective_max_context_units is required",
        ));
    }
    Ok(zen_agent_domain::ReductionMetricsComparabilityKey {
        workspace_id: key.workspace_id,
        policy_digest: key.policy_digest,
        policy_source: parse_context_policy_source(&key.policy_source)?,
        provider: key.provider,
        model: key.model,
        effective_max_context_units: key.effective_max_context_units,
        invocation_kind: parse_reduction_invocation_kind(&key.invocation_kind)?,
        sample_schema_revision: key.sample_schema_revision,
    })
}

fn map_canary_promotion_record(
    record: zen_agent_domain::CanaryPromotionRecord,
) -> CanaryPromotionRecordSnapshot {
    CanaryPromotionRecordSnapshot {
        record_id: record.record_id,
        workspace_id: record.workspace_id,
        baseline_policy_digest: record.baseline_policy_digest,
        canary_policy_digest: record.canary_policy_digest,
        baseline_policy_source: map_context_policy_source(record.baseline_policy_source).to_owned(),
        canary_policy_source: map_context_policy_source(record.canary_policy_source).to_owned(),
        provider: record.provider,
        model: record.model,
        effective_max_context_units: record.effective_max_context_units,
        invocation_kind: record.invocation_kind.as_str().to_owned(),
        sample_schema_revision: record.sample_schema_revision,
        baseline_window_start_unix_secs: record.baseline_window.start_unix_secs,
        baseline_window_end_unix_secs: record.baseline_window.end_unix_secs,
        canary_window_start_unix_secs: record.canary_window.start_unix_secs,
        canary_window_end_unix_secs: record.canary_window.end_unix_secs,
        baseline_eligible_invocation_count: record.baseline_eligible_invocation_count,
        canary_eligible_invocation_count: record.canary_eligible_invocation_count,
        baseline_context_exhausted_rate_bps: record.baseline_context_exhausted_rate_bps,
        canary_context_exhausted_rate_bps: record.canary_context_exhausted_rate_bps,
        baseline_compaction_disabled_rate_bps: record.baseline_compaction_disabled_rate_bps,
        canary_compaction_disabled_rate_bps: record.canary_compaction_disabled_rate_bps,
        baseline_replay_baseline_skip_rate_bps: record.baseline_replay_baseline_skip_rate_bps,
        canary_replay_baseline_skip_rate_bps: record.canary_replay_baseline_skip_rate_bps,
        baseline_llm_attempt_count: record.baseline_llm_attempt_count,
        canary_llm_attempt_count: record.canary_llm_attempt_count,
        baseline_llm_breaker_open_count: record.baseline_llm_breaker_open_count,
        canary_llm_breaker_open_count: record.canary_llm_breaker_open_count,
        baseline_llm_validation_failure_count: record.baseline_llm_validation_failure_count,
        canary_llm_validation_failure_count: record.canary_llm_validation_failure_count,
        baseline_llm_provider_timeout_count: record.baseline_llm_provider_timeout_count,
        canary_llm_provider_timeout_count: record.canary_llm_provider_timeout_count,
        baseline_pressure_p95_x100: record.baseline_pressure_p95_x100,
        canary_pressure_p95_x100: record.canary_pressure_p95_x100,
        pressure_improvement_x100: record.pressure_improvement_x100,
        degraded_reason_nonzero: record.degraded_reason_nonzero,
        slo_verdict: map_canary_slo_verdict(record.slo_verdict).to_owned(),
        insufficient_data_reason: record.insufficient_data_reason,
        rollback_owner: record.rollback_owner,
        operator_note: record.operator_note,
        recorded_at_unix_secs: record.recorded_at_unix_secs,
    }
}

fn parse_canary_promotion_intent(
    value: &str,
) -> Result<zen_agent_domain::CanaryPromotionAssessmentIntent, tonic::Status> {
    match value {
        "ASSESS" | "assess" => Ok(zen_agent_domain::CanaryPromotionAssessmentIntent::Assess),
        "STOPPED" | "stopped" => Ok(zen_agent_domain::CanaryPromotionAssessmentIntent::Stopped),
        _ => Err(tonic::Status::invalid_argument(
            "intent must be ASSESS or STOPPED",
        )),
    }
}

fn map_canary_slo_verdict(verdict: zen_agent_domain::CanarySloVerdict) -> &'static str {
    match verdict {
        zen_agent_domain::CanarySloVerdict::InsufficientData => "insufficient_data",
        zen_agent_domain::CanarySloVerdict::Pass => "pass",
        zen_agent_domain::CanarySloVerdict::Fail => "fail",
        zen_agent_domain::CanarySloVerdict::Stopped => "stopped",
    }
}

fn map_context_policy_source(source: ContextPolicySource) -> &'static str {
    match source {
        ContextPolicySource::WorkspaceOverride => "workspace_override",
        ContextPolicySource::ProviderMetadata => "provider_metadata",
        ContextPolicySource::ReleaseDefault => "release_default",
        ContextPolicySource::Degraded => "degraded",
    }
}

fn parse_context_policy_source(value: &str) -> Result<ContextPolicySource, tonic::Status> {
    match value {
        "workspace_override" => Ok(ContextPolicySource::WorkspaceOverride),
        "provider_metadata" => Ok(ContextPolicySource::ProviderMetadata),
        "release_default" => Ok(ContextPolicySource::ReleaseDefault),
        "degraded" => Ok(ContextPolicySource::Degraded),
        _ => Err(tonic::Status::invalid_argument("unsupported policy_source")),
    }
}

fn parse_reduction_invocation_kind(
    value: &str,
) -> Result<zen_agent_domain::ReductionInvocationKind, tonic::Status> {
    match value {
        "submit_prompt" => Ok(zen_agent_domain::ReductionInvocationKind::SubmitPrompt),
        "tool_loop_recheck" => Ok(zen_agent_domain::ReductionInvocationKind::ToolLoopRecheck),
        _ => Err(tonic::Status::invalid_argument(
            "unsupported invocation_kind",
        )),
    }
}

fn map_readiness_snapshot(snapshot: zen_agent_app::ReadinessSnapshot) -> ProtoReadinessSnapshot {
    ProtoReadinessSnapshot {
        snapshot_id: snapshot.snapshot_id,
        generated_at: snapshot.generated_at,
        workspace_id: snapshot.workspace_id,
        session_id: snapshot.session_id,
        overall_state: snapshot.overall_state,
        checks: snapshot
            .checks
            .into_iter()
            .map(map_readiness_check_snapshot)
            .collect(),
        summary: Some(map_readiness_summary_snapshot(snapshot.summary)),
        next_actions: snapshot.next_actions,
        side_effects: snapshot.side_effects,
    }
}

fn map_readiness_check_snapshot(
    check: zen_agent_app::ReadinessCheckSnapshot,
) -> ProtoReadinessCheckSnapshot {
    ProtoReadinessCheckSnapshot {
        check_id: check.check_id,
        category: check.category,
        state: check.state,
        reason_code: check.reason_code,
        message: check.message,
        evidence_json: check.evidence_json,
        next_action: check.next_action,
    }
}

fn map_readiness_summary_snapshot(
    summary: zen_agent_app::ReadinessSummarySnapshot,
) -> ProtoReadinessSummarySnapshot {
    ProtoReadinessSummarySnapshot {
        ready_count: summary.ready_count,
        warning_count: summary.warning_count,
        blocked_count: summary.blocked_count,
    }
}

fn mcp_trust_invalid(reason_code: &'static str) -> tonic::Status {
    tonic::Status::invalid_argument(reason_code)
}

fn map_external_source_trust_policy_snapshot(
    policy: &ExternalSourceTrustPolicy,
) -> ProtoExternalSourceTrustPolicySnapshot {
    let snapshot = zen_agent_app::build_external_source_trust_policy_snapshot(policy);
    ProtoExternalSourceTrustPolicySnapshot {
        source_kind: snapshot.source_kind,
        source_id: snapshot.source_id,
        allowed_credential_scopes: snapshot.allowed_credential_scopes,
        allowed_tool_permission_levels: snapshot.allowed_tool_permission_levels,
        allowed_transports: snapshot.allowed_transports,
        allow_network_egress: snapshot.allow_network_egress,
        allow_local_process: snapshot.allow_local_process,
        secret_injection_mode: snapshot.secret_injection_mode,
        diagnostics_visibility: snapshot.diagnostics_visibility,
        approval_requirement_override: snapshot.approval_requirement_override,
        redaction_policy_ref: snapshot.redaction_policy_ref,
        readiness_state: snapshot.readiness_state,
    }
}

fn map_autonomy_level_snapshot(
    level: zen_agent_app::AutonomyLevelSnapshot,
) -> ProtoAutonomyLevelSnapshot {
    ProtoAutonomyLevelSnapshot {
        workspace_id: level.workspace_id,
        level: level.level,
    }
}

fn map_delegation_scope_snapshot(
    scope: zen_agent_app::DelegationScopeSnapshot,
) -> ProtoDelegationScopeSnapshot {
    ProtoDelegationScopeSnapshot {
        delegation_scope_id: scope.delegation_scope_id,
        workspace_id: scope.workspace_id,
        goal_id: scope.goal_id,
        autonomy_level: scope.autonomy_level,
        allowed_actions: scope.allowed_actions,
        allowed_tools: scope.allowed_tools,
        allowed_channels: scope.allowed_channels,
        state: scope.state,
        grant_reason: scope.grant_reason,
        revoke_reason: scope.revoke_reason,
    }
}

fn map_autonomy_decision_snapshot(
    decision: zen_agent_app::AutonomyDecisionSnapshot,
) -> ProtoAutonomyDecisionSnapshot {
    ProtoAutonomyDecisionSnapshot {
        decision_kind: decision.decision_kind,
        action_kind: decision.action_kind,
        reason: decision.reason,
    }
}

fn map_autonomy_audit_event_snapshot(
    event: zen_agent_app::AutonomyAuditEventSnapshot,
) -> ProtoAutonomyAuditEventSnapshot {
    ProtoAutonomyAuditEventSnapshot {
        autonomy_audit_event_id: event.autonomy_audit_event_id,
        event_kind: event.event_kind,
        decision_kind: event.decision_kind,
        action_kind: event.action_kind,
        reason: event.reason,
        evidence: event.evidence,
        workspace_id: event.workspace_id,
        delegation_scope_id: event.delegation_scope_id,
    }
}

pub fn map_context_control_evidence_v2(
    evidence: &zen_agent_domain::ContextControlEvidenceWireV2,
) -> ContextControlEvidenceV2Snapshot {
    ContextControlEvidenceV2Snapshot {
        schema_revision: u32::from(evidence.schema_revision),
        budget: evidence
            .budget
            .as_ref()
            .map(|section| BudgetEvidenceV2Snapshot {
                section_schema_revision: u32::from(
                    section.section_schema_revision.unwrap_or_default(),
                ),
                estimator_revision: u32::from(section.estimator_revision.unwrap_or_default()),
                provider_window_units: section.provider_window_units.unwrap_or_default(),
                output_reserve_units: section.output_reserve_units.unwrap_or_default(),
                protocol_overhead_units: section.protocol_overhead_units.unwrap_or_default(),
                hard_input_limit_units: section.hard_input_limit_units.unwrap_or_default(),
                raw_estimated_input_units: section.raw_estimated_input_units.unwrap_or_default(),
                effective_estimated_input_units: section
                    .effective_estimated_input_units
                    .unwrap_or_default(),
                pressure_state: section.pressure_state.clone().unwrap_or_default(),
                degraded_reason: map_context_reason(
                    section.degraded_reason.as_deref(),
                    zen_agent_domain::ContextEvidenceReasonCategory::ContextBudgetDegraded,
                ),
                final_guard_evaluation: section.final_guard_evaluation.clone().unwrap_or_default(),
                final_guard_state: section.final_guard_state.clone().unwrap_or_default(),
                final_guard_reason: map_context_reason(
                    section.final_guard_reason.as_deref(),
                    zen_agent_domain::ContextEvidenceReasonCategory::FinalGuard,
                ),
                provider_call_allowed: section.provider_call_allowed,
            }),
        assembly: evidence
            .assembly
            .as_ref()
            .map(|section| AssemblyEvidenceV2Snapshot {
                section_schema_revision: u32::from(
                    section.section_schema_revision.unwrap_or_default(),
                ),
                request_source: section.request_source.clone().unwrap_or_default(),
                policy_source: section.policy_source.clone().unwrap_or_default(),
                normalization_reason: map_context_reason(
                    section.normalization_reason.as_deref(),
                    zen_agent_domain::ContextEvidenceReasonCategory::ContextPlanningNormalization,
                ),
                candidate_count: section.candidate_count.unwrap_or_default(),
                decision_count: section.decision_count.unwrap_or_default(),
                selected_candidate_count: section.selected_candidate_count.unwrap_or_default(),
                dropped_candidate_count: section.dropped_candidate_count.unwrap_or_default(),
                estimated_input_units: section.estimated_input_units.unwrap_or_default(),
                rendered_input_units: section.rendered_input_units.unwrap_or_default(),
                estimate_drift_units: section.estimate_drift_units.unwrap_or_default(),
                requires_reduction: section.requires_reduction.unwrap_or_default(),
                planning_latency_micros: section.planning_latency_micros.unwrap_or_default(),
                decision_reason_counts: section
                    .decision_reason_counts
                    .iter()
                    .map(|value| ContextEvidenceReasonCountSnapshot {
                        reason: map_context_reason(
                            value.reason.as_deref(),
                            zen_agent_domain::ContextEvidenceReasonCategory::ContextDecision,
                        ),
                        count: value.count.unwrap_or_default(),
                    })
                    .collect(),
            }),
        reduction: evidence
            .reduction
            .as_ref()
            .map(|section| ReductionEvidenceV2Snapshot {
                section_schema_revision: u32::from(
                    section.section_schema_revision.unwrap_or_default(),
                ),
                invocation: section.invocation.clone().unwrap_or_default(),
                apply_mode: section.apply_mode.clone().unwrap_or_default(),
                effective_units_before: section.effective_units_before.unwrap_or_default(),
                effective_units_after: section.effective_units_after.unwrap_or_default(),
                applied_stages: section.applied_stages.clone(),
                skipped_reasons: map_context_reason_values(
                    &section.skipped_reasons,
                    zen_agent_domain::ContextEvidenceReasonCategory::ReductionSkip,
                ),
                degraded_reasons: map_context_reason_values(
                    &section.degraded_reasons,
                    zen_agent_domain::ContextEvidenceReasonCategory::ReductionDegraded,
                ),
                stage_remeasure_count: section.stage_remeasure_count.unwrap_or_default(),
                final_estimated_input_units: section
                    .final_estimated_input_units
                    .unwrap_or_default(),
                final_guard_evaluation: section.final_guard_evaluation.clone().unwrap_or_default(),
                final_guard_state: section.final_guard_state.clone().unwrap_or_default(),
                final_guard_reason: map_context_reason(
                    section.final_guard_reason.as_deref(),
                    zen_agent_domain::ContextEvidenceReasonCategory::FinalGuard,
                ),
                provider_call_allowed: section.provider_call_allowed,
            }),
        frontier: evidence
            .frontier
            .as_ref()
            .map(|section| FrontierEvidenceV2Snapshot {
                section_schema_revision: u32::from(
                    section.section_schema_revision.unwrap_or_default(),
                ),
                configured_mode: section.configured_mode.clone().unwrap_or_default(),
                effective_mode: section.effective_mode.clone().unwrap_or_default(),
                policy_source: section.policy_source.clone().unwrap_or_default(),
                resolution_reason: map_context_reason(
                    section.resolution_reason.as_deref(),
                    zen_agent_domain::ContextEvidenceReasonCategory::FrontierRuntime,
                ),
                selection: section.selection.clone().unwrap_or_default(),
                skip_reason: map_context_reason(
                    section.skip_reason.as_deref(),
                    zen_agent_domain::ContextEvidenceReasonCategory::FrontierSkip,
                ),
                terminal_reason: map_context_reason(
                    section.terminal_reason.as_deref(),
                    zen_agent_domain::ContextEvidenceReasonCategory::FrontierTerminal,
                ),
                source_sequence_start: section.source_sequence_start,
                source_sequence_end: section.source_sequence_end,
                checkpoint_id: section.checkpoint_id.clone().unwrap_or_default(),
                projection_through_sequence_no: section.projection_through_sequence_no,
                cas_count: u32::from(section.cas_count.unwrap_or_default()),
                cas_outcome: section.cas_outcome.clone().unwrap_or_default(),
                final_guard_required: section.final_guard_required.unwrap_or_default(),
                semantic_fold: section.semantic_fold.as_ref().map(|semantic| {
                    SemanticFoldEvidenceV2Snapshot {
                        evaluation: semantic_enum_label(
                            semantic.evaluation.as_deref(),
                            &["evaluated", "not_evaluated"],
                        ),
                        mode: semantic_enum_label(
                            semantic.mode.as_deref(),
                            &["disabled", "canary"],
                        ),
                        attempt_state: map_context_reason(
                            semantic.attempt_state.as_deref(),
                            zen_agent_domain::ContextEvidenceReasonCategory::SemanticAttempt,
                        ),
                        fallback_reason: map_context_reason(
                            semantic.fallback_reason.as_deref(),
                            zen_agent_domain::ContextEvidenceReasonCategory::SemanticFallback,
                        ),
                        outbound_digest_sha256: semantic
                            .outbound_digest_sha256
                            .as_deref()
                            .filter(|digest| {
                                digest.len() == 64
                                    && digest.bytes().all(|byte| byte.is_ascii_hexdigit())
                            })
                            .map(str::to_ascii_lowercase)
                            .unwrap_or_default(),
                        outbound_policy_decision: semantic_enum_label(
                            semantic.outbound_policy_decision.as_deref(),
                            &["allow", "deny"],
                        ),
                        outbound_policy_revision: u32::from(
                            semantic.outbound_policy_revision.unwrap_or_default(),
                        ),
                        outbound_data_classes: semantic
                            .outbound_data_classes
                            .iter()
                            .map(|value| {
                                semantic_enum_label(
                                    Some(value),
                                    &["shareable_fact", "durable_reference"],
                                )
                            })
                            .collect(),
                        summary_bytes: semantic.summary_bytes,
                        summary_units: semantic.summary_units,
                        input_tokens: semantic.input_tokens,
                        output_tokens: semantic.output_tokens,
                        total_tokens: semantic.total_tokens,
                        estimated_cost_micros: semantic.estimated_cost_micros,
                        cost_state: map_context_reason(
                            semantic.cost_state.as_deref(),
                            zen_agent_domain::ContextEvidenceReasonCategory::SemanticCost,
                        ),
                        latency_micros: semantic.latency_micros,
                    }
                }),
            }),
        recall: evidence
            .recall
            .as_ref()
            .map(|section| RecallEvidenceV2Snapshot {
                section_schema_revision: u32::from(
                    section.section_schema_revision.unwrap_or_default(),
                ),
                score_revision: u32::from(section.score_revision.unwrap_or_default()),
                configured_mode: section.configured_mode.clone().unwrap_or_default(),
                production_path: section.production_path.clone().unwrap_or_default(),
                runtime_reason: map_context_reason(
                    section.runtime_reason.as_deref(),
                    zen_agent_domain::ContextEvidenceReasonCategory::RecallRuntime,
                ),
                channel_count: section.channel_count.unwrap_or_default(),
                raw_hit_count: section.raw_hit_count.unwrap_or_default(),
                unique_identity_count: section.unique_identity_count.unwrap_or_default(),
                merged_candidate_count: section.merged_candidate_count.unwrap_or_default(),
                scored_count: section.scored_count.unwrap_or_default(),
                post_gate_count: section.post_gate_count.unwrap_or_default(),
                selected_count: section.selected_count.unwrap_or_default(),
                reason_counts: section
                    .reason_counts
                    .iter()
                    .map(|value| ContextEvidenceReasonCountSnapshot {
                        reason: map_context_reason(
                            value.reason.as_deref(),
                            zen_agent_domain::ContextEvidenceReasonCategory::RecallDecision,
                        ),
                        count: value.count.unwrap_or_default(),
                    })
                    .collect(),
            }),
        calibration: evidence
            .calibration
            .as_ref()
            .map(|section| CalibrationEvidenceV2Snapshot {
                section_schema_revision: u32::from(
                    section.section_schema_revision.unwrap_or_default(),
                ),
                evaluation: section.evaluation.clone().unwrap_or_default(),
                state: section.state.clone().unwrap_or_default(),
                provider_id: section.provider_id.clone().unwrap_or_default(),
                model_id: section.model_id.clone().unwrap_or_default(),
                estimator_revision: u32::from(section.estimator_revision.unwrap_or_default()),
                policy_revision: u32::from(section.policy_revision.unwrap_or_default()),
                configured_mode: section.configured_mode.clone().unwrap_or_default(),
                production_path: section.production_path.clone().unwrap_or_default(),
                runtime_reason: map_context_reason(
                    section.runtime_reason.as_deref(),
                    zen_agent_domain::ContextEvidenceReasonCategory::CalibrationRuntime,
                ),
                estimate_reason: map_context_reason(
                    section.estimate_reason.as_deref(),
                    zen_agent_domain::ContextEvidenceReasonCategory::CalibrationEstimate,
                ),
                invalid_reason: map_context_reason(
                    section.invalid_reason.as_deref(),
                    zen_agent_domain::ContextEvidenceReasonCategory::CalibrationInvalid,
                ),
                raw_estimated_input_units: section.raw_estimated_input_units.unwrap_or_default(),
                effective_estimated_input_units: section
                    .effective_estimated_input_units
                    .unwrap_or_default(),
                effective_ratio_millis: section.effective_ratio_millis,
                canary_bucket: section.canary_bucket.map(u32::from),
            }),
    }
}

fn semantic_enum_label(value: Option<&str>, allowed: &[&str]) -> String {
    value
        .filter(|value| allowed.contains(value))
        .unwrap_or("unknown")
        .to_owned()
}

fn map_context_reason(
    value: Option<&str>,
    category: zen_agent_domain::ContextEvidenceReasonCategory,
) -> String {
    value
        .map(|value| {
            zen_agent_domain::WireReason::parse(category, value)
                .canonical_name()
                .to_owned()
        })
        .unwrap_or_default()
}

fn map_context_reason_values(
    values: &[String],
    category: zen_agent_domain::ContextEvidenceReasonCategory,
) -> Vec<String> {
    values
        .iter()
        .map(|value| map_context_reason(Some(value), category))
        .collect()
}

fn map_budget_usage_snapshot(budget: zen_agent_app::BudgetUsageAppSnapshot) -> BudgetUsageSnapshot {
    BudgetUsageSnapshot {
        session_id: budget.session_id,
        consumed_tool_units: budget.consumed_tool_units,
        max_tool_units: budget.max_tool_units,
    }
}

fn map_memory_recall_citation_snapshot(
    citation: MemoryRecallCitationPayload,
) -> MemoryRecallCitationSnapshot {
    MemoryRecallCitationSnapshot {
        memory_id: citation.memory_id,
        scope: citation.scope,
        score: citation.score,
        reason: citation.reason,
        matched_terms: citation.matched_terms,
        title: citation.title,
        updated_at: citation.updated_at,
        degraded_reason: citation.degraded_reason,
    }
}

fn map_memory_importance_snapshot(record: MemoryImportanceRecord) -> ProtoMemoryImportanceSnapshot {
    ProtoMemoryImportanceSnapshot {
        workspace_id: record.workspace_id,
        memory_id: record.memory_id.0.to_string(),
        tag: record.tag.as_str().to_owned(),
        signal: record.signal.as_str().to_owned(),
        source: record.source.as_str().to_owned(),
        review_state: record.review_state.as_str().to_owned(),
        operator_note: record.operator_note.unwrap_or_default(),
        updated_at: record.updated_at.to_string(),
    }
}

fn parse_memory_importance_tag(value: &str) -> Result<MemoryImportanceTag, tonic::Status> {
    match value.trim().to_ascii_lowercase().as_str() {
        "high" => Ok(MemoryImportanceTag::High),
        "medium" => Ok(MemoryImportanceTag::Medium),
        "low" => Ok(MemoryImportanceTag::Low),
        _ => Err(tonic::Status::invalid_argument(
            "tag must be one of high, medium, low",
        )),
    }
}

fn memory_importance_signal_for_tag(tag: MemoryImportanceTag) -> MemoryImportanceSignal {
    match tag {
        MemoryImportanceTag::High => MemoryImportanceSignal::ExplicitUserEdict,
        MemoryImportanceTag::Medium => MemoryImportanceSignal::RepeatedToolFailure,
        MemoryImportanceTag::Low => MemoryImportanceSignal::StableWorkspaceDecision,
    }
}

fn map_memory_deposition_diagnostics_snapshot(
    snapshot: zen_agent_app::MemoryDepositionDiagnosticsSnapshot,
) -> ProtoMemoryDepositionDiagnosticsSnapshot {
    ProtoMemoryDepositionDiagnosticsSnapshot {
        policy_enabled: snapshot.policy_enabled,
        archivist_mode: snapshot.archivist_mode,
        archivist_trigger: snapshot.archivist_trigger,
        archivist_preset: snapshot.archivist_preset,
        threshold_opt_in_effective: snapshot.threshold_opt_in_effective,
        threshold_turn_count: snapshot.threshold_turn_count,
        threshold_tool_call_count: snapshot.threshold_tool_call_count,
        threshold_context_pressure_basis_points: snapshot.threshold_context_pressure_basis_points,
        latest_threshold_outcome: snapshot.latest_threshold_outcome,
        latest_run_trigger: snapshot.latest_run_trigger,
        latest_run_source_sequence_start: snapshot.latest_run_source_sequence_start,
        latest_run_source_sequence_end: snapshot.latest_run_source_sequence_end,
        proposed_count: snapshot.proposed_count,
        skipped_count: snapshot.skipped_count,
        accepted_count: snapshot.accepted_count,
        degraded_count: snapshot.degraded_count,
        duplicate_count: snapshot.duplicate_count,
        latest_candidate_kind: snapshot.latest_candidate_kind,
        latest_candidate_state: snapshot.latest_candidate_state,
        latest_skip_reason: snapshot.latest_skip_reason,
        latest_degraded_reason: snapshot.latest_degraded_reason,
        latest_confidence_label: snapshot.latest_confidence_label,
        accepted_write_count: snapshot.accepted_write_count,
        accepted_write_sanitization_posture: snapshot.accepted_write_sanitization_posture,
        confidence_vs_recall_score_note: snapshot.confidence_vs_recall_score_note,
        hygiene: Some(ProtoMemoryDepositionHygieneSnapshot {
            run_retention_limit: snapshot.hygiene.run_retention_limit,
            candidate_retention_limit: snapshot.hygiene.candidate_retention_limit,
            duplicate_window: snapshot.hygiene.duplicate_window,
            observed_run_count: snapshot.hygiene.observed_run_count,
            observed_candidate_count: snapshot.hygiene.observed_candidate_count,
            duplicate_count: snapshot.hygiene.duplicate_count,
            latest_duplicate_reason: snapshot.hygiene.latest_duplicate_reason,
            accepted_count: snapshot.hygiene.accepted_count,
            accepted_sanitized_count: snapshot.hygiene.accepted_sanitized_count,
            zero_accepted_run_streak: snapshot.hygiene.zero_accepted_run_streak,
            misconfiguration_hints: snapshot.hygiene.misconfiguration_hints,
            degraded_reason: snapshot.hygiene.degraded_reason,
        }),
        diagnostics_degraded_reason: snapshot.diagnostics_degraded_reason,
    }
}

fn map_memory_recall_tool_diagnostics_snapshot(
    snapshot: zen_agent_app::MemoryRecallToolDiagnosticsSnapshot,
) -> ProtoMemoryRecallToolDiagnosticsSnapshot {
    ProtoMemoryRecallToolDiagnosticsSnapshot {
        state: snapshot.state,
        reason: snapshot.reason,
        citation_count: snapshot.citation_count,
        summary: snapshot.summary,
        rendered_chars: snapshot.rendered_chars as u64,
        diagnostics_degraded_reason: snapshot.diagnostics_degraded_reason,
        adapter_path: snapshot.adapter_path,
        candidate_count: snapshot.candidate_count,
        scored_count: snapshot.scored_count,
        post_min_score_count: snapshot.post_min_score_count,
        selected_count: snapshot.selected_count,
        zero_match_bucket: snapshot.zero_match_bucket,
        degraded_reason: snapshot.degraded_reason,
        top_result_breakdown: snapshot.top_result_breakdown,
    }
}

fn map_profile_fact_snapshot(fact: zen_agent_app::ProfileFactSnapshot) -> ProtoProfileFactSnapshot {
    ProtoProfileFactSnapshot {
        profile_fact_id: fact.profile_fact_id,
        profile_key: fact.profile_key,
        workspace_id: fact.workspace_id.unwrap_or_default(),
        kind: fact.kind,
        scope: fact.scope,
        state: fact.state,
        value: fact.value,
        explanation: fact.explanation,
        confidence: fact.confidence as u32,
        stable_evidence_count: fact.stable_evidence_count,
        source_experience_ids: fact.source_experience_ids,
        disabled_reason: fact.disabled_reason.unwrap_or_default(),
    }
}

fn map_skill_candidate_snapshot(
    candidate: zen_agent_app::SkillCandidateSnapshot,
) -> ProtoSkillCandidateSnapshot {
    ProtoSkillCandidateSnapshot {
        skill_candidate_id: candidate.skill_candidate_id,
        dedupe_key: candidate.dedupe_key,
        title: candidate.title,
        rationale: candidate.rationale,
        proposed_blocks: candidate
            .proposed_blocks
            .into_iter()
            .map(|block| SkillCandidateContentBlock {
                title: block.title,
                content: block.content,
            })
            .collect(),
        source_links: candidate
            .source_links
            .into_iter()
            .map(|source| ProtoSkillCandidateSource {
                source_kind: source.source_kind,
                source_id: source.source_id,
            })
            .collect(),
        risk_label: candidate.risk_label,
        state: candidate.state,
        confidence: candidate.confidence as u32,
        review_decision: candidate.review_decision.unwrap_or_default(),
    }
}

fn map_learning_intent_snapshot(
    intent: zen_agent_app::LearningIntentSnapshot,
) -> ProtoLearningIntentSnapshot {
    ProtoLearningIntentSnapshot {
        learning_intent_id: intent.learning_intent_id,
        workspace_id: intent.workspace_id,
        kind: intent.kind,
        proposed_content: intent.proposed_content,
        confidence: intent.confidence as u32,
        risk_label: intent.risk_label,
        dedupe_key: intent.dedupe_key,
        review_state: intent.review_state,
        source_session_id: intent.source_session_id.unwrap_or_default(),
        source_task_id: intent.source_task_id.unwrap_or_default(),
        source_goal_id: intent.source_goal_id.unwrap_or_default(),
        source_links: intent
            .source_links
            .into_iter()
            .map(|source| ProtoLearningIntentSourceSnapshot {
                source_kind: source.source_kind,
                source_id: source.source_id,
            })
            .collect(),
        route_result: intent
            .route_result
            .map(|route| ProtoLearningIntentRouteResultSnapshot {
                target: route.target,
                target_id: route.target_id.unwrap_or_default(),
                status: route.status,
                degraded_reason: route.degraded_reason.unwrap_or_default(),
            }),
    }
}

fn map_skill_registry_entry_snapshot(
    entry: zen_agent_app::SkillRegistryEntrySnapshot,
) -> ProtoSkillRegistryEntrySnapshot {
    ProtoSkillRegistryEntrySnapshot {
        skill_registry_entry_id: entry.skill_registry_entry_id,
        stable_name: entry.stable_name,
        display_name: entry.display_name,
        description: entry.description,
        state: entry.state,
        active_version_id: entry.active_version_id.unwrap_or_default(),
        source_candidate_id: entry.source_candidate_id.unwrap_or_default(),
        versions: entry
            .versions
            .into_iter()
            .map(map_skill_version_snapshot)
            .collect(),
    }
}

fn map_skill_version_snapshot(
    version: zen_agent_app::SkillVersionSnapshot,
) -> ProtoSkillVersionSnapshot {
    ProtoSkillVersionSnapshot {
        skill_version_id: version.skill_version_id,
        version: version.version,
        rollout_state: version.rollout_state,
        content_hash: version.content_hash,
        context_titles: version.context_titles,
        usage_count: version.usage_count,
        successful_usage_count: version.successful_usage_count,
        failed_usage_count: version.failed_usage_count,
        operator_correction_count: version.operator_correction_count,
        latest_outcome: version.latest_outcome.unwrap_or_default(),
        source_candidate_id: version.source_candidate_id.unwrap_or_default(),
        filesystem_provenance_kind: version.filesystem_provenance_kind.unwrap_or_default(),
        filesystem_package_name: version.filesystem_package_name.unwrap_or_default(),
        filesystem_package_version: version.filesystem_package_version.unwrap_or_default(),
        filesystem_package_path: version.filesystem_package_path.unwrap_or_default(),
        filesystem_operator_note: version.filesystem_operator_note.unwrap_or_default(),
    }
}

fn map_skill_package_export_snapshot(
    export: zen_agent_app::SkillPackageExportSnapshot,
) -> ProtoSkillPackageExportSnapshot {
    ProtoSkillPackageExportSnapshot {
        skill_registry_entry_id: export.skill_registry_entry_id,
        skill_version_id: export.skill_version_id,
        stable_name: export.stable_name,
        package_dir: export.package_dir,
        skill_md_relative_path: export.skill_md_relative_path,
        content_hash: export.content_hash,
        operator_note: export.operator_note,
        overwritten: export.overwritten,
    }
}

fn map_approval_snapshot(
    approval: zen_agent_app::ApprovalRequestSnapshot,
) -> ApprovalRequestSnapshot {
    let protocol = approval.sandbox_approval.as_ref();
    ApprovalRequestSnapshot {
        approval_request_id: approval.approval_request_id,
        task_id: approval.task_id,
        approval_state: approval.approval_state,
        requested_action: approval.requested_action,
        reason: approval.reason,
        resolution_note: approval.resolution_note.unwrap_or_default(),
        command: approval
            .safety_context
            .as_ref()
            .and_then(|context| context.command.clone()),
        path: approval
            .safety_context
            .as_ref()
            .and_then(|context| context.path.clone()),
        workspace_root: approval
            .safety_context
            .as_ref()
            .and_then(|context| context.workspace_root.clone()),
        authorization_root: approval
            .safety_context
            .as_ref()
            .and_then(|context| context.authorization_root.clone()),
        working_directory: approval
            .safety_context
            .as_ref()
            .and_then(|context| context.working_directory.clone()),
        sandbox_profile_name: approval
            .safety_context
            .as_ref()
            .map(|context| context.sandbox_profile_name.clone())
            .unwrap_or_default(),
        estimated_tool_units: approval
            .safety_context
            .as_ref()
            .map(|context| context.estimated_tool_units)
            .unwrap_or_default(),
        risk_reason: approval
            .safety_context
            .as_ref()
            .map(|context| context.risk_reason.clone())
            .unwrap_or_default(),
        pattern_key: approval.approval_pattern_key.unwrap_or_default(),
        operator_explanation: approval.operator_explanation.unwrap_or_default(),
        remembered_decision_state: approval.remembered_decision_state,
        execution_summary: protocol
            .map(|value| map_typed_approval_summary(&value.execution_summary, value)),
        reusable_scope_summary: protocol.and_then(|value| {
            value
                .reusable_scope_summary
                .as_ref()
                .map(|summary| map_typed_approval_summary(summary, value))
        }),
        legal_scopes: protocol
            .map(|value| {
                value
                    .legal_scopes
                    .iter()
                    .copied()
                    .map(approval_scope_to_proto)
                    .collect()
            })
            .unwrap_or_default(),
        requested_scope: protocol
            .map(|value| approval_scope_to_proto(value.requested_scope))
            .unwrap_or(ApprovalScopeValue::Unspecified as i32),
        effective_scope: protocol
            .and_then(|value| value.effective_scope)
            .map(approval_scope_to_proto)
            .unwrap_or(ApprovalScopeValue::Unspecified as i32),
        origin: protocol
            .map(|value| value.origin.as_str().to_owned())
            .unwrap_or_default(),
        sandbox_readiness: None,
    }
}

fn map_typed_approval_summary(
    summary: &zen_agent_domain::RedactedApprovalSummary,
    protocol: &zen_agent_app::SandboxApprovalProtocolSnapshot,
) -> zen_agent_proto::control::TypedApprovalSummarySnapshot {
    let arguments = serde_json::from_str::<serde_json::Value>(&summary.argument_shape_json)
        .unwrap_or(serde_json::Value::Null);
    let workspace_id = arguments
        .get("workspace_id")
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default()
        .to_owned();
    let mounts = serde_json::from_str::<serde_json::Value>(&summary.mount_summary_json)
        .ok()
        .and_then(|value| value.as_array().cloned())
        .unwrap_or_default()
        .into_iter()
        .filter_map(|mount| {
            Some(zen_agent_proto::control::ApprovalMountSnapshot {
                target: mount.get("target")?.as_str()?.to_owned(),
                access: mount.get("access")?.as_str()?.to_owned(),
            })
        })
        .collect();
    let network_mode = serde_json::from_str::<serde_json::Value>(&summary.network_summary_json)
        .ok()
        .and_then(|value| {
            value
                .get("mode")
                .and_then(serde_json::Value::as_str)
                .map(str::to_owned)
        })
        .unwrap_or_else(|| "unknown".to_owned());
    let resources = serde_json::from_str::<serde_json::Value>(&summary.resource_summary_json)
        .unwrap_or(serde_json::Value::Null);
    let resource_ceilings =
        resources.is_object().then(
            || zen_agent_proto::control::ApprovalResourceCeilingsSnapshot {
                memory_bytes: resources
                    .get("memory_bytes")
                    .and_then(serde_json::Value::as_u64)
                    .unwrap_or_default(),
                cpu_millis: resources
                    .get("cpu_millis")
                    .and_then(serde_json::Value::as_u64)
                    .unwrap_or_default()
                    .min(u64::from(u32::MAX)) as u32,
                process_count: resources
                    .get("pids")
                    .and_then(serde_json::Value::as_u64)
                    .unwrap_or_default()
                    .min(u64::from(u32::MAX)) as u32,
                timeout_millis: resources
                    .get("wall_clock_ms")
                    .and_then(serde_json::Value::as_u64)
                    .unwrap_or_default(),
            },
        );
    let environment_policy =
        serde_json::from_str::<serde_json::Value>(&summary.environment_names_json)
            .ok()
            .and_then(|value| {
                let variables = value.get("variable_names")?.as_array()?;
                let secrets = value.get("secret_references")?.as_array()?;
                if !variables
                    .iter()
                    .chain(secrets)
                    .all(serde_json::Value::is_string)
                {
                    return None;
                }
                use sha2::Digest;
                Some(
                    zen_agent_proto::control::ApprovalEnvironmentPolicySnapshot {
                        name: if variables.is_empty() && secrets.is_empty() {
                            "empty"
                        } else {
                            "names_only"
                        }
                        .to_owned(),
                        digest: format!(
                            "sha256:{:x}",
                            sha2::Sha256::digest(summary.environment_names_json.as_bytes())
                        ),
                    },
                )
            });
    let operation_family = if arguments.get("process_operation").and_then(serde_json::Value::as_str)
        == Some("session_container_program") {
        "session_container_program"
    } else if summary.safe_action.contains("output")
        || protocol.risks.iter().any(|risk| risk.contains("write"))
    {
        "write"
    } else {
        "process"
    };

    zen_agent_proto::control::TypedApprovalSummarySnapshot {
        safe_action: summary.safe_action.clone(),
        target: "bound sandbox operation".to_owned(),
        workspace_id,
        operation_family: operation_family.to_owned(),
        risks: protocol.risks.clone(),
        policy_revision: protocol.policy_revision.clone(),
        backend: protocol.backend.as_str().to_owned(),
        bounded_attestation: protocol.bounded_attestation.clone(),
        resource_identity_changed: false,
        mounts,
        network_mode,
        environment_policy,
        resource_ceilings,
        expires_at: arguments.get("grant_expires_at").and_then(serde_json::Value::as_str)
            .unwrap_or(&protocol.expires_at).to_owned(),
        execution_state: protocol.execution_state.clone(),
        breaker_state: "unknown".to_owned(),
    }
}

#[cfg(test)]
mod approval_protocol_projection_tests {
    use super::*;
    use std::collections::BTreeSet;

    #[test]
    fn scoped_snapshot_maps_dual_summaries_without_raw_environment_or_host_paths() {
        let execution = zen_agent_domain::RedactedApprovalSummary::new(
            "native.shell.run",
            r#"{"execution_plan_digest":"sha256:bounded","workspace_id":"workspace-1"}"#,
            r#"[{"access":"read_write","source":{"path":"C:\\secret"},"target":"/workspace"}]"#,
            r#"{"mode":"none"}"#,
            r#"{"cpu_millis":100,"memory_bytes":1024,"pids":1,"wall_clock_ms":1000}"#,
            r#"{"secret_references":["TOKEN"],"variable_names":["SECRET_VALUE"]}"#,
        )
        .unwrap();
        let reusable = execution.clone();
        let mapped = map_approval_snapshot(zen_agent_app::ApprovalRequestSnapshot {
            approval_request_id: "approval-1".to_owned(),
            task_id: "task-1".to_owned(),
            approval_state: "PENDING".to_owned(),
            requested_action: String::new(),
            reason: "approval.required".to_owned(),
            resolution_note: None,
            safety_context: None,
            approval_pattern_key: None,
            operator_explanation: None,
            remembered_decision_state: "SCOPED_AUTHORITY".to_owned(),
            sandbox_approval: Some(zen_agent_app::SandboxApprovalProtocolSnapshot {
                execution_summary: execution,
                reusable_scope_summary: Some(reusable),
                legal_scopes: BTreeSet::from([
                    zen_agent_domain::ApprovalScope::Once,
                    zen_agent_domain::ApprovalScope::Session,
                ]),
                requested_scope: zen_agent_domain::ApprovalScope::Once,
                effective_scope: None,
                origin: zen_agent_domain::ExecutionOrigin::LocalInteractive,
                risks: vec!["process_execute".to_owned()],
                policy_revision: "policy-v1".to_owned(),
                backend: zen_agent_domain::BackendKind::Docker,
                bounded_attestation: "sha256:bounded".to_owned(),
                expires_at: "2030-01-01T00:00:00Z".to_owned(),
                execution_state: "pending".to_owned(),
            }),
        });

        assert!(mapped.execution_summary.is_some());
        assert!(mapped.reusable_scope_summary.is_some());
        assert_eq!(mapped.requested_action, "");
        assert_eq!(mapped.legal_scopes.len(), 2);
        let environment = mapped
            .execution_summary
            .as_ref()
            .and_then(|summary| summary.environment_policy.as_ref())
            .expect("bounded environment policy");
        assert_eq!(environment.name, "names_only");
        assert!(environment.digest.starts_with("sha256:"));
        let rendered = format!("{mapped:?}");
        assert!(!rendered.contains("SECRET_VALUE"));
        assert!(!rendered.contains("C:\\secret"));
    }

    #[test]
    fn legacy_approval_event_projection_discards_raw_action_note_and_paths() {
        let payload = serde_json::json!({
            "approval_request_id": "approval-1",
            "task_id": "task-1",
            "session_id": "session-1",
            "turn_id": "turn-1",
            "tool_call_id": "call-1",
            "approval_state": "PENDING",
            "requested_action": {"input_json": {"token": "secret="}},
            "command": "echo secret",
            "workspace_root": "C:\\private",
        })
        .to_string();
        let projected = redact_approval_event_payload("ApprovalRequired", &payload);
        assert!(projected.contains("legacy approval"));
        assert!(!projected.contains("input_json"));
        assert!(!projected.contains("secret="));
        assert!(!projected.contains("C:\\private"));
    }
}

fn map_background_job_snapshot(job: zen_agent_app::BackgroundJobSnapshot) -> BackgroundJobSnapshot {
    BackgroundJobSnapshot {
        background_job_id: job.background_job_id,
        task_id: job.task_id,
        lifecycle_state: job.lifecycle_state,
        job_type: job.job_type,
        due_at: job.due_at,
        output_json: job.output_json.unwrap_or_default(),
    }
}

fn map_memory_evidence_snapshot(
    chunk: zen_agent_app::MemoryEvidenceSnapshot,
) -> MemoryEvidenceChunkSnapshot {
    MemoryEvidenceChunkSnapshot {
        chunk_id: chunk.chunk_id,
        workspace_id: chunk.workspace_id,
        normalized_content: chunk.normalized_content,
        chunk_index: chunk.chunk_index,
        score: u32::from(chunk.score),
        lifecycle_state: chunk.lifecycle_state,
        review_state: chunk.review_state,
        provenance: Some(MemoryEvidenceProvenanceSnapshot {
            source_kind: chunk.source_kind,
            source_identity: chunk.source_identity,
            source_session_id: chunk.source_session_id.unwrap_or_default(),
            source_task_id: chunk.source_task_id.unwrap_or_default(),
            source_goal_id: chunk.source_goal_id.unwrap_or_default(),
        }),
    }
}

fn map_memory_quality_snapshot(
    snapshot: zen_agent_domain::MemoryQualitySnapshot,
) -> ProtoMemoryQualitySnapshot {
    let recall_denominator = snapshot.turn_sample_count;
    let deposition_skipped_count = snapshot
        .deposition_proposed_count
        .saturating_sub(snapshot.deposition_accepted_write_count);

    ProtoMemoryQualitySnapshot {
        workspace_id: snapshot.workspace_id,
        active_memory_count: snapshot.committed_memory_count,
        archived_memory_count: 0,
        deposition_pending_count: snapshot
            .deposition_proposed_count
            .saturating_sub(snapshot.deposition_accepted_write_count),
        deposition_accepted_count: snapshot.deposition_accepted_write_count,
        deposition_skipped_count,
        deposition_rejected_count: 0,
        committed_importance_count: snapshot.committed_importance_tag_count,
        skipped_deposition_rate: Some(memory_quality_rate(
            deposition_skipped_count,
            snapshot.deposition_proposed_count,
        )),
        recall_zero_match_rate: Some(memory_quality_rate_from_fraction(
            snapshot.zero_match_bucket_rate.store_empty
                + snapshot.zero_match_bucket_rate.no_terms
                + snapshot.zero_match_bucket_rate.below_min_score
                + snapshot.zero_match_bucket_rate.budget_exhausted,
            recall_denominator,
        )),
        recall_degraded_rate: Some(memory_quality_rate_from_fraction(
            snapshot.recall_state_rate.degraded,
            recall_denominator,
        )),
        recall_keyword_fallback_rate: Some(memory_quality_rate_from_fraction(
            snapshot.adapter_path_rate.keyword_fallback,
            recall_denominator,
        )),
        recall_high_confidence_rate: Some(memory_quality_rate_from_fraction(
            snapshot.importance_coverage_rate,
            snapshot.committed_memory_count,
        )),
        zero_match_bucket_rates: vec![
            memory_quality_zero_match_bucket_rate(
                "store_empty",
                snapshot.zero_match_bucket_rate.store_empty,
                recall_denominator,
            ),
            memory_quality_zero_match_bucket_rate(
                "no_terms",
                snapshot.zero_match_bucket_rate.no_terms,
                recall_denominator,
            ),
            memory_quality_zero_match_bucket_rate(
                "below_min_score",
                snapshot.zero_match_bucket_rate.below_min_score,
                recall_denominator,
            ),
            memory_quality_zero_match_bucket_rate(
                "budget_exhausted",
                snapshot.zero_match_bucket_rate.budget_exhausted,
                recall_denominator,
            ),
        ],
        adapter_path_rates: vec![
            memory_quality_adapter_path_rate(
                "fts",
                snapshot.adapter_path_rate.fts,
                recall_denominator,
            ),
            memory_quality_adapter_path_rate(
                "keyword_fallback",
                snapshot.adapter_path_rate.keyword_fallback,
                recall_denominator,
            ),
        ],
        vector_candidate_readiness: snapshot.vector_candidate_readiness.as_str().to_owned(),
        advisory_notes: snapshot.advisory_notes,
        degraded_reason: snapshot.degraded_reason,
    }
}

fn memory_quality_rate(numerator: u32, denominator: u32) -> MemoryQualityRateSnapshot {
    MemoryQualityRateSnapshot {
        numerator,
        denominator,
        basis_points: basis_points(numerator, denominator),
    }
}

fn memory_quality_rate_from_fraction(value: f64, denominator: u32) -> MemoryQualityRateSnapshot {
    let numerator = ((value.clamp(0.0, 1.0) * denominator as f64).round() as u32).min(denominator);
    memory_quality_rate(numerator, denominator)
}

fn memory_quality_zero_match_bucket_rate(
    bucket: &str,
    value: f64,
    denominator: u32,
) -> MemoryQualityZeroMatchBucketRateSnapshot {
    MemoryQualityZeroMatchBucketRateSnapshot {
        bucket: bucket.to_owned(),
        rate: Some(memory_quality_rate_from_fraction(value, denominator)),
    }
}

fn memory_quality_adapter_path_rate(
    adapter_path: &str,
    value: f64,
    denominator: u32,
) -> MemoryQualityAdapterPathRateSnapshot {
    MemoryQualityAdapterPathRateSnapshot {
        adapter_path: adapter_path.to_owned(),
        rate: Some(memory_quality_rate_from_fraction(value, denominator)),
    }
}

fn basis_points(numerator: u32, denominator: u32) -> u32 {
    if denominator == 0 {
        return 0;
    }
    (((numerator as u64) * 10_000) / denominator as u64) as u32
}

fn map_tool_call_snapshot(call: zen_agent_app::ToolCallSnapshot) -> ToolCallSnapshot {
    ToolCallSnapshot {
        tool_call_id: call.tool_call_id,
        task_id: call.task_id,
        tool_name: call.tool_name,
        lifecycle_state: call.lifecycle_state,
        output_json: call.output_json.unwrap_or_default(),
    }
}

fn map_tool_diagnostics_snapshot(
    snapshot: zen_agent_app::ToolDiagnosticsSnapshot,
) -> ToolDiagnosticsSnapshot {
    ToolDiagnosticsSnapshot {
        registered_tool_count: snapshot.registered_tool_count,
        visible_tool_count: snapshot.visible_tool_count,
        conflict_count: snapshot.conflict_count,
        toolsets: snapshot.toolsets,
        tools: snapshot
            .tools
            .into_iter()
            .map(|tool| ToolDiagnosticsEntrySnapshot {
                name: tool.name,
                description: tool.description,
                source: tool.source,
                category: tool.category,
                scope: tool.scope,
                permission_level: tool.permission_level,
                toolset: tool.toolset,
                required_sandbox_capabilities: tool.required_sandbox_capabilities,
                requires_approval_hint: tool.requires_approval_hint,
                availability: tool.availability,
                is_high_frequency: tool.is_high_frequency,
                max_result_bytes: tool.max_result_bytes.unwrap_or_default(),
                default_compaction_rule: tool.default_compaction_rule,
                concurrency_safe: tool.concurrency_safe,
                model_visible: tool.model_visible,
                visibility_reason_code: tool.visibility_reason_code,
                visibility_reason: tool.visibility_reason,
            })
            .collect(),
        conflicts: snapshot
            .conflicts
            .into_iter()
            .map(|conflict| ToolRegistryConflictSnapshot {
                tool_name: conflict.tool_name,
                source_names: conflict.source_names,
                reason: conflict.reason,
            })
            .collect(),
        executable_sources: snapshot
            .executable_sources
            .into_iter()
            .map(|source| ExecutableSourceDiagnosticsSnapshot {
                source_kind: source.source_kind,
                source_id: source.source_id,
                source_version: source.source_version,
                display_name: source.display_name,
                enabled: source.enabled,
                state: source.state,
                reason_code: source.reason_code,
                trust_policy_ref: source.trust_policy_ref,
                required_sandbox_capabilities: source.required_sandbox_capabilities,
                requires_approval_count: source.requires_approval_count,
                tool_count: source.tool_count,
                normalized_tool_names: source.normalized_tool_names,
                required_env_names: source.required_env_names,
                required_config_keys: source.required_config_keys,
                conflict_tool_names: source.conflict_tool_names,
                conflict_source_names: source.conflict_source_names,
                next_action: source.next_action,
                lifecycle_state: source.lifecycle_state.unwrap_or_default(),
                latest_lifecycle_reason_code: source
                    .latest_lifecycle_reason_code
                    .unwrap_or_default(),
                latest_lifecycle_reason: source.latest_lifecycle_reason.unwrap_or_default(),
                recoverable: source.recoverable,
                rollback_posture: source.rollback_posture,
                latest_runtime_kind: source.latest_runtime_kind.unwrap_or_default(),
                latest_runtime_source: source.latest_runtime_source.unwrap_or_default(),
                latest_runtime_state: source.latest_runtime_state.unwrap_or_default(),
                latest_runtime_version: source.latest_runtime_version.unwrap_or_default(),
                latest_runtime_path_label: source.latest_runtime_path_label.unwrap_or_default(),
                latest_runtime_reason_code: source.latest_runtime_reason_code.unwrap_or_default(),
            })
            .collect(),
        mcp_runtime: snapshot
            .mcp_runtime
            .map(map_mcp_runtime_diagnostics_snapshot),
    }
}

fn map_remote_registry_refresh_snapshot(
    snapshot: zen_agent_app::RemoteRegistryRefreshSnapshot,
) -> RemoteRegistryRefreshSnapshot {
    RemoteRegistryRefreshSnapshot {
        evidence_id: snapshot.evidence_id,
        registry_id: snapshot.registry_id,
        transport: snapshot.transport,
        reason_code: snapshot.reason_code,
        index_url_summary: snapshot.index_url_summary,
        entry_count: snapshot.entry_count as u64,
        blocked_entry_count: snapshot.blocked_entry_count as u64,
        degraded_entry_count: snapshot.degraded_entry_count as u64,
        redaction_marker: snapshot.redaction_marker,
        refreshed_at: snapshot.refreshed_at,
    }
}

fn map_feishu_check_snapshot(
    snapshot: zen_agent_app::FeishuTransportCheckSnapshot,
) -> zen_agent_proto::control::FeishuChannelCheckEvidenceSnapshot {
    zen_agent_proto::control::FeishuChannelCheckEvidenceSnapshot {
        adapter_id: snapshot.adapter_id,
        state: snapshot.state,
        reason_code: snapshot.reason_code,
        transport: snapshot.transport,
        endpoint_host_summary: snapshot.endpoint_host_summary,
        credential_ref_summary: snapshot.credential_ref_summary,
        trust_posture: snapshot.trust_posture,
        network_egress_posture: snapshot.network_egress_posture,
        redaction_marker: snapshot.redaction_marker,
        message: snapshot.message,
        checked_at: snapshot.checked_at,
    }
}

fn map_remote_registry_source_operator_snapshot(
    snapshot: zen_agent_app::RemoteRegistrySourceOperatorSnapshot,
) -> RemoteRegistrySourceOperatorSnapshot {
    RemoteRegistrySourceOperatorSnapshot {
        registry_id: snapshot.registry_id,
        display_name: snapshot.display_name,
        enabled: snapshot.enabled,
        transport: snapshot.transport,
        index_url_summary: snapshot.index_url_summary,
        trust_policy_ref: snapshot.trust_policy_ref,
        credential_ref: snapshot.credential_ref,
        latest_refresh_reason_code: snapshot.latest_refresh_reason_code,
        latest_refresh_entry_count: snapshot.latest_refresh_entry_count as u64,
        latest_refresh_blocked_entry_count: snapshot.latest_refresh_blocked_entry_count as u64,
        redaction_marker: snapshot.redaction_marker,
        next_action: snapshot.next_action,
    }
}

fn map_remote_catalog_entry_operator_snapshot(
    snapshot: zen_agent_app::RemoteCatalogEntryOperatorSnapshot,
) -> RemoteCatalogEntryOperatorSnapshot {
    RemoteCatalogEntryOperatorSnapshot {
        registry_id: snapshot.registry_id,
        entry_id: snapshot.entry_id,
        kind: snapshot.kind,
        state: snapshot.state,
        name: snapshot.name,
        summary: snapshot.summary,
        publisher: snapshot.publisher,
        version: snapshot.version,
        digest_algorithm: snapshot.digest_algorithm,
        digest: snapshot.digest,
        license: snapshot.license,
        capability_declarations: snapshot.capability_declarations,
        required_credentials: snapshot.required_credentials,
        required_transports: snapshot.required_transports,
        declared_tools: snapshot.declared_tools,
        declared_resources: snapshot.declared_resources,
        sandbox_projection: snapshot.sandbox_projection,
        approval_projection: snapshot.approval_projection,
        budget_projection: snapshot.budget_projection,
        compatibility_warnings: snapshot.compatibility_warnings,
        reason_code: snapshot.reason_code,
        redaction_marker: snapshot.redaction_marker,
    }
}

fn map_remote_registry_install_review_snapshot(
    snapshot: zen_agent_app::RemoteRegistryInstallReviewSnapshot,
) -> RemoteRegistryInstallReviewSnapshot {
    RemoteRegistryInstallReviewSnapshot {
        review_id: snapshot.review_id,
        registry_id: snapshot.registry_id,
        entry_id: snapshot.entry_id,
        entry_kind: snapshot.entry_kind,
        entry_name: snapshot.entry_name,
        entry_version: snapshot.entry_version,
        publisher: snapshot.publisher,
        digest_algorithm: snapshot.digest_algorithm,
        digest: snapshot.digest,
        license: snapshot.license,
        capability_declarations: snapshot.capability_declarations,
        required_credentials: snapshot.required_credentials,
        required_transports: snapshot.required_transports,
        sandbox_projection: snapshot.sandbox_projection,
        approval_projection: snapshot.approval_projection,
        budget_projection: snapshot.budget_projection,
        compatibility_warnings: snapshot.compatibility_warnings,
        target_kind: snapshot.target_kind,
        target_summary: snapshot.target_summary,
        stageable: snapshot.stageable,
        decision: snapshot.decision,
        reason_code: snapshot.reason_code,
        reviewed_by: snapshot.reviewed_by,
        review_note: snapshot.review_note,
        created_at: snapshot.created_at,
        decided_at: snapshot.decided_at,
        redaction_marker: snapshot.redaction_marker,
    }
}

fn map_remote_registry_staged_proposal_snapshot(
    snapshot: zen_agent_app::RemoteRegistryStagedProposalSnapshot,
) -> RemoteRegistryStagedProposalSnapshot {
    RemoteRegistryStagedProposalSnapshot {
        proposal_id: snapshot.proposal_id,
        review_id: snapshot.review_id,
        registry_id: snapshot.registry_id,
        entry_id: snapshot.entry_id,
        source_digest_algorithm: snapshot.source_digest_algorithm,
        source_digest: snapshot.source_digest,
        target_kind: snapshot.target_kind,
        target_summary: snapshot.target_summary,
        state: snapshot.state,
        next_action: snapshot.next_action,
        created_at: snapshot.created_at,
        redaction_marker: snapshot.redaction_marker,
    }
}

fn map_mcp_server_check_evidence(
    evidence: zen_agent_domain::McpServerCheckEvidence,
) -> McpServerCheckEvidence {
    let runtime_resolution = evidence.runtime_resolution.as_ref();
    McpServerCheckEvidence {
        evidence_id: evidence.evidence_id,
        workspace_id: evidence.workspace_id,
        server_id: evidence.server_id,
        config_digest: evidence.config_digest,
        runtime_state: evidence.runtime_state,
        reason_code: evidence.reason_code,
        message: evidence.message,
        credential_refs: evidence.credential_refs,
        trust_state: evidence.trust_state.unwrap_or_default(),
        startup_result: evidence.startup_result,
        timeout_ms: evidence.timeout_ms,
        tool_count: evidence.tool_count,
        resource_count: evidence.resource_count,
        degraded_resource_count: evidence.degraded_resource_count,
        degraded_tool_count: evidence.degraded_tool_count,
        redaction_marker: evidence.redaction_marker,
        checked_at: evidence.checked_at,
        transport: evidence.transport,
        endpoint_summary: evidence.endpoint_summary.unwrap_or_default(),
        network_egress_posture: evidence.network_egress_posture,
        tls_policy: evidence.tls_policy,
        response_byte_bound: evidence.response_byte_bound,
        transport_error_category: evidence.transport_error_category.unwrap_or_default(),
        runtime_kind: runtime_resolution
            .map(|runtime| runtime.runtime_kind.as_str().to_owned())
            .unwrap_or_default(),
        runtime_source: runtime_resolution
            .map(|runtime| runtime.source.as_str().to_owned())
            .unwrap_or_default(),
        runtime_resolution_state: runtime_resolution
            .map(|runtime| runtime.state.as_str().to_owned())
            .unwrap_or_default(),
        runtime_version: runtime_resolution
            .and_then(|runtime| runtime.resolved_version.clone())
            .unwrap_or_default(),
        runtime_path_label: runtime_resolution
            .and_then(|runtime| runtime.path_label.clone())
            .unwrap_or_default(),
        runtime_reason_code: runtime_resolution
            .map(|runtime| runtime.reason_code.as_str().to_owned())
            .unwrap_or_default(),
    }
}

fn map_mcp_server_operator_snapshot(
    snapshot: zen_agent_domain::McpServerOperatorSnapshot,
) -> McpServerOperatorSnapshot {
    let runtime_resolution = snapshot.runtime_resolution.as_ref();
    McpServerOperatorSnapshot {
        server_id: snapshot.server_id,
        display_name: snapshot.display_name,
        enabled: snapshot.enabled,
        transport: snapshot.transport,
        endpoint_summary: snapshot.endpoint_summary.unwrap_or_default(),
        network_egress_posture: snapshot.network_egress_posture,
        tls_policy: snapshot.tls_policy,
        runtime_state: snapshot.runtime_state,
        reason_code: snapshot.reason_code,
        config_digest: snapshot.config_digest,
        startup_policy: snapshot.startup_policy,
        read_only: snapshot.read_only,
        operator_attest_read_only: snapshot.operator_attest_read_only,
        read_only_source: snapshot.read_only_source.unwrap_or_default(),
        credential_refs: snapshot.credential_refs,
        trust_state: snapshot.trust_state.unwrap_or_default(),
        allowed_tool_name_prefixes: snapshot.allowed_tool_name_prefixes,
        allowed_resource_uri_prefixes: snapshot.allowed_resource_uri_prefixes,
        latest_check: snapshot.latest_check.map(map_mcp_server_check_evidence),
        next_action: snapshot.next_action.unwrap_or_default(),
        runtime_kind: runtime_resolution
            .map(|runtime| runtime.runtime_kind.as_str().to_owned())
            .unwrap_or_default(),
        runtime_source: runtime_resolution
            .map(|runtime| runtime.source.as_str().to_owned())
            .unwrap_or_default(),
        runtime_resolution_state: runtime_resolution
            .map(|runtime| runtime.state.as_str().to_owned())
            .unwrap_or_default(),
        runtime_version: runtime_resolution
            .and_then(|runtime| runtime.resolved_version.clone())
            .unwrap_or_default(),
        runtime_path_label: runtime_resolution
            .and_then(|runtime| runtime.path_label.clone())
            .unwrap_or_default(),
        runtime_reason_code: runtime_resolution
            .map(|runtime| runtime.reason_code.as_str().to_owned())
            .unwrap_or_default(),
        authorization_state: snapshot.authorization_state,
        authorization_reason_code: snapshot.authorization_reason_code,
        authorization_expiry: snapshot.authorization_expiry,
        authorization_redaction_marker: snapshot.authorization_redaction_marker,
    }
}

fn map_mcp_authorization_start(
    started: zen_agent_app::McpAuthorizationStartOperatorResult,
) -> Result<McpServerAuthorizationStartSnapshot, tonic::Status> {
    Ok(McpServerAuthorizationStartSnapshot {
        server_id: started.server_id,
        job_id: started.job_id.as_str().to_owned(),
        verification_uri: started.verification_uri,
        user_code: started.user_code.unwrap_or_default(),
        expires_at: started
            .expires_at
            .format(&time::format_description::well_known::Rfc3339)
            .map_err(|error| internal_error(anyhow::anyhow!(error)))?,
        poll_interval_secs: started.poll_interval_secs,
        state: mcp_device_authorization_job_state(started.state).to_owned(),
        reason_code: started.reason_code,
        redaction_marker: "REDACTED".to_owned(),
        grant_type: "device_authorization".to_owned(),
        authorization_url: String::new(),
        redirect_uri: String::new(),
        callback_address: String::new(),
        binding_digest: String::new(),
    })
}

fn map_mcp_pkce_authorization_start(
    started: zen_agent_app::McpPkceAuthorizationStartOperatorResult,
) -> Result<McpServerAuthorizationStartSnapshot, tonic::Status> {
    Ok(McpServerAuthorizationStartSnapshot {
        server_id: started.server_id,
        job_id: started.job_id.as_str().to_owned(),
        verification_uri: String::new(),
        user_code: String::new(),
        expires_at: started
            .expires_at
            .format(&time::format_description::well_known::Rfc3339)
            .map_err(|error| internal_error(anyhow::anyhow!(error)))?,
        poll_interval_secs: 0,
        state: mcp_pkce_authorization_job_state(started.state).to_owned(),
        reason_code: started.reason_code,
        redaction_marker: started.redaction_marker,
        grant_type: started.grant_type.as_str().to_owned(),
        authorization_url: started.authorization_url,
        redirect_uri: started.redirect_uri,
        callback_address: started.callback_address,
        binding_digest: started.binding_digest,
    })
}

fn map_mcp_authorization_status(
    status: zen_agent_app::McpAuthorizationStatusSnapshot,
) -> McpAuthorizationSnapshot {
    let state = status
        .authorization_state
        .map(|state| state.as_str().to_owned())
        .unwrap_or_default();
    let job_id = status
        .job
        .as_ref()
        .map(|job| job.job_id.as_str().to_owned())
        .or_else(|| {
            status
                .pkce_job
                .as_ref()
                .map(|job| job.job_id.as_str().to_owned())
        })
        .unwrap_or_default();
    let job_state = status
        .job
        .as_ref()
        .map(|job| mcp_device_authorization_job_state(job.state).to_owned())
        .or_else(|| {
            status
                .pkce_job
                .as_ref()
                .map(|job| mcp_pkce_authorization_job_state(job.state).to_owned())
        })
        .unwrap_or_default();
    let grant_type = status.grant_type.unwrap_or_default();
    let next_action = mcp_authorization_next_action(&status.server_id, &state, &grant_type);
    McpAuthorizationSnapshot {
        server_id: status.server_id,
        state,
        reason_code: status.reason_code,
        job_id,
        job_state,
        next_action,
        redaction_marker: status.redaction_marker,
        grant_type,
        binding_digest: status.binding_digest.unwrap_or_default(),
    }
}

fn map_mcp_authorization_revoke(
    revoked: zen_agent_app::McpAuthorizationRevokeOperatorResult,
) -> McpAuthorizationSnapshot {
    let state = revoked.state.as_str().to_owned();
    let next_action = mcp_authorization_next_action(&revoked.server_id, &state, "");
    McpAuthorizationSnapshot {
        server_id: revoked.server_id,
        state,
        reason_code: revoked.reason_code,
        job_id: String::new(),
        job_state: String::new(),
        next_action,
        redaction_marker: revoked.redaction_marker,
        grant_type: String::new(),
        binding_digest: String::new(),
    }
}

fn mcp_authorization_next_action(server_id: &str, state: &str, grant_type: &str) -> String {
    match state {
        "authorized" => format!("mcp check {server_id}"),
        "device_pending" => format!("mcp authorization-status {server_id}"),
        "authorization_required" | "expired" | "denied" | "revoked" | "stale" | "failed" => {
            if grant_type == "authorization_code_pkce" {
                format!("mcp authorize --pkce {server_id}")
            } else {
                format!("mcp authorize {server_id}")
            }
        }
        _ => String::new(),
    }
}

fn mcp_device_authorization_job_state(
    state: zen_agent_domain::McpOAuthDeviceAuthorizationJobState,
) -> &'static str {
    match state {
        zen_agent_domain::McpOAuthDeviceAuthorizationJobState::Pending => "pending",
        zen_agent_domain::McpOAuthDeviceAuthorizationJobState::SlowDown => "slow_down",
        zen_agent_domain::McpOAuthDeviceAuthorizationJobState::Authorized => "authorized",
        zen_agent_domain::McpOAuthDeviceAuthorizationJobState::Denied => "denied",
        zen_agent_domain::McpOAuthDeviceAuthorizationJobState::Expired => "expired",
    }
}

fn mcp_pkce_authorization_job_state(
    state: zen_agent_domain::McpOAuthPkceAuthorizationJobState,
) -> &'static str {
    match state {
        zen_agent_domain::McpOAuthPkceAuthorizationJobState::Pending => "pending",
        zen_agent_domain::McpOAuthPkceAuthorizationJobState::Authorized => "authorized",
        zen_agent_domain::McpOAuthPkceAuthorizationJobState::Denied => "denied",
        zen_agent_domain::McpOAuthPkceAuthorizationJobState::Expired => "expired",
        zen_agent_domain::McpOAuthPkceAuthorizationJobState::Failed => "failed",
    }
}

fn map_executable_source_lifecycle_evidence(
    evidence: zen_agent_domain::ExecutableSourceLifecycleEvidence,
) -> ExecutableSourceLifecycleEvidence {
    ExecutableSourceLifecycleEvidence {
        evidence_id: evidence.evidence_id,
        workspace_id: evidence.workspace_id,
        source_kind: evidence.source_kind,
        source_id: evidence.source_id,
        tool_names: evidence.tool_names,
        action: evidence.action,
        previous_state: evidence.previous_state,
        next_state: evidence.next_state,
        reason_code: evidence.reason_code,
        reason: evidence.reason,
        operator_intent_id: evidence.operator_intent_id.unwrap_or_default(),
        trust_state: evidence.trust_state.unwrap_or_default(),
        credential_refs: evidence.credential_refs,
        manifest_digest: evidence.manifest_digest,
        tool_metadata_digest: evidence.tool_metadata_digest,
        rollback_posture: evidence.rollback_posture,
        next_action: evidence.next_action.unwrap_or_default(),
        recorded_at: evidence.recorded_at,
    }
}

fn map_executable_source_lifecycle_snapshot(
    snapshot: zen_agent_domain::ExecutableSourceLifecycleSnapshot,
) -> ExecutableSourceLifecycleSnapshot {
    ExecutableSourceLifecycleSnapshot {
        source_kind: snapshot.source_kind,
        source_id: snapshot.source_id,
        state: snapshot.state,
        recoverable: snapshot.recoverable,
        rollback_posture: snapshot.rollback_posture,
        latest_transition: snapshot
            .latest_transition
            .map(map_executable_source_lifecycle_evidence),
        next_action: snapshot.next_action.unwrap_or_default(),
    }
}

fn map_local_ecosystem_snapshot(
    snapshot: zen_agent_domain::LocalEcosystemSnapshot,
) -> LocalEcosystemSnapshot {
    LocalEcosystemSnapshot {
        ecosystem_ready: snapshot.ecosystem_ready,
        source_count: snapshot.source_count,
        visible_tool_count: snapshot.visible_tool_count,
        hidden_tool_count: snapshot.hidden_tool_count,
        mcp_server_count: snapshot.mcp_server_count,
        skill_package_count: snapshot.skill_package_count,
        plugin_source_count: snapshot.plugin_source_count,
        invalid_count: snapshot.invalid_count,
        trust_blocked_count: snapshot.trust_blocked_count,
        credential_missing_count: snapshot.credential_missing_count,
        degraded_count: snapshot.degraded_count,
        conflicted_count: snapshot.conflicted_count,
        side_effects: snapshot.side_effects,
        next_actions: snapshot.next_actions,
        sources: snapshot
            .sources
            .into_iter()
            .map(|source| EcosystemSourceSnapshot {
                source_id: source.source_id,
                display_name: source.display_name,
                source_kind: source.source_kind,
                state: source.state,
                reason_code: source.reason_code,
                original_reason_code: source.original_reason_code.unwrap_or_default(),
                trust_state: source.trust_state.unwrap_or_default(),
                credential_refs: source.credential_refs,
                lifecycle_state: source.lifecycle_state.unwrap_or_default(),
                rollback_posture: source.rollback_posture,
                latest_evidence: source.latest_evidence.unwrap_or_default(),
                next_actions: source.next_actions,
                recoverable: source.recoverable,
            })
            .collect(),
        tools: snapshot
            .tools
            .into_iter()
            .map(|tool| EcosystemToolSnapshot {
                tool_name: tool.tool_name,
                source_id: tool.source_id,
                visibility: tool.visibility,
                reason_code: tool.reason_code,
                original_reason_code: tool.original_reason_code.unwrap_or_default(),
                requires_approval: tool.requires_approval,
                required_sandbox_capabilities: tool.required_sandbox_capabilities,
                next_actions: tool.next_actions,
            })
            .collect(),
    }
}

pub fn map_local_ecosystem_snapshot_for_test(
    snapshot: zen_agent_domain::LocalEcosystemSnapshot,
) -> LocalEcosystemSnapshot {
    map_local_ecosystem_snapshot(snapshot)
}

#[cfg(test)]
#[path = "web_credential_tests.rs"]
mod v0221_web_credentials;

#[cfg(test)]
#[path = "zenkb_credential_tests.rs"]
mod m4_zenkb_credentials;

fn credential_pool_from_config(
    config: &ResolvedServiceConfig,
    mcp_configs: &[McpServerConfig],
) -> Result<LocalCredentialPool> {
    let mut definitions = Vec::new();
    if let ResolvedChatModelConfig::OpenAiCompatible { api_key_env, .. } = &config.chat_model {
        definitions.push(CredentialDefinition::env(
            CredentialReference::new("provider.openai-compatible.default")?,
            CredentialScope::Provider,
            CredentialKind::ApiKey,
            api_key_env.clone(),
        ));
    }
    let mut mcp_env_keys = BTreeMap::new();
    for mcp in mcp_configs {
        for definition in &mcp.credential_definitions {
            match mcp_env_keys.insert(
                definition.credential_ref.clone(),
                definition.env_key.clone(),
            ) {
                Some(existing) if existing != definition.env_key => {
                    anyhow::bail!(
                        "MCP credential reference {} has conflicting env_key definitions",
                        definition.credential_ref
                    );
                }
                _ => {}
            }
        }
    }
    for (credential_ref, env_key) in mcp_env_keys {
        definitions.push(CredentialDefinition::env(
            CredentialReference::new(credential_ref)?,
            CredentialScope::Mcp,
            CredentialKind::ApiKey,
            env_key,
        ));
    }
    if let Some(web) = config.web_retrieval.as_ref().filter(|web| web.enabled) {
        let reference = CredentialReference::new(web.credential_ref.clone())?;
        if definitions
            .iter()
            .any(|definition| definition.credential_ref == reference)
            || mcp_configs.iter().any(|mcp| {
                mcp.oauth_registration.is_some()
                    && reference.as_str() == format!("mcp.oauth.{}", mcp.server_id)
            })
        {
            anyhow::bail!("web.credential_reference_conflict");
        }
        definitions.push(CredentialDefinition::env(
            reference,
            CredentialScope::Provider,
            CredentialKind::ApiKey,
            "TAVILY_API_KEY",
        ));
    }
    let knowledge_definitions =
        zen_agent_adapters::load_knowledge_credential_definitions(&config.profile_dir)?;
    let knowledge_refs = knowledge_definitions
        .iter()
        .map(|d| d.credential_ref.clone())
        .collect::<Vec<_>>();
    for definition in knowledge_definitions {
        if definitions
            .iter()
            .any(|d| d.credential_ref == definition.credential_ref)
            || mcp_configs.iter().any(|mcp| {
                mcp.oauth_registration.is_some()
                    && definition.credential_ref.as_str() == format!("mcp.oauth.{}", mcp.server_id)
            })
        {
            anyhow::bail!("knowledge.credential_reference_conflict");
        }
        definitions.push(definition);
    }
    // Cross-source collisions must not select whichever definition happened to be first.
    let mut unique_refs = std::collections::BTreeSet::new();
    for definition in &definitions {
        if !unique_refs.insert(definition.credential_ref.as_str()) {
            anyhow::bail!("credential.reference_conflict");
        }
    }
    let mut pool = LocalCredentialPool::new(definitions);
    for reference in knowledge_refs {
        pool = pool.with_knowledge_env_bearer_token(reference)?;
    }
    if let Some(web) = config.web_retrieval.as_ref().filter(|web| web.enabled) {
        pool =
            pool.with_provider_env_api_key(CredentialReference::new(web.credential_ref.clone())?)?;
    }
    Ok(pool)
}

fn map_mcp_runtime_diagnostics_snapshot(
    snapshot: zen_agent_app::McpRuntimeDiagnosticsSnapshot,
) -> McpRuntimeDiagnosticsSnapshot {
    McpRuntimeDiagnosticsSnapshot {
        configured_server_count: snapshot.configured_server_count,
        active_connection_count: snapshot.active_connection_count,
        degraded_connection_count: snapshot.degraded_connection_count,
        conflict_count: snapshot.conflict_count,
        servers: snapshot
            .servers
            .into_iter()
            .map(|server| McpServerDiagnosticsSnapshot {
                server_id: server.server_id,
                transport: server.transport.unwrap_or_default(),
                endpoint_summary: server.endpoint_summary.unwrap_or_default(),
                network_egress_posture: server.network_egress_posture.unwrap_or_default(),
                tls_policy: server.tls_policy.unwrap_or_default(),
                connection_state: server.connection_state,
                tool_count: server.tool_count,
                resource_count: server.resource_count,
                catalog_state: server.catalog_state,
                trust_state: server.trust_state.unwrap_or_default(),
                read_only: server.read_only,
                conflict_owners: server.conflict_owners,
                reason_code: server.reason_code.unwrap_or_default(),
                degraded_reason: server.degraded_reason.unwrap_or_default(),
                latest_check_reason_code: server.latest_check_reason_code.unwrap_or_default(),
                latest_check_message: server.latest_check_message.unwrap_or_default(),
                latest_check_checked_at: server.latest_check_checked_at.unwrap_or_default(),
                latest_check_transport: server.latest_check_transport.unwrap_or_default(),
                latest_check_network_egress_posture: server
                    .latest_check_network_egress_posture
                    .unwrap_or_default(),
                latest_check_tls_policy: server.latest_check_tls_policy.unwrap_or_default(),
                latest_runtime_kind: server.latest_runtime_kind.unwrap_or_default(),
                latest_runtime_source: server.latest_runtime_source.unwrap_or_default(),
                latest_runtime_state: server.latest_runtime_state.unwrap_or_default(),
                latest_runtime_version: server.latest_runtime_version.unwrap_or_default(),
                latest_runtime_path_label: server.latest_runtime_path_label.unwrap_or_default(),
                latest_runtime_reason_code: server.latest_runtime_reason_code.unwrap_or_default(),
            })
            .collect(),
        latest_resource_read: snapshot.latest_resource_read.map(|read| {
            McpResourceReadOutcomeSnapshot {
                server_id: read.server_id,
                transport: read.transport.unwrap_or_default(),
                normalized_resource_uri: read.normalized_resource_uri,
                outcome: read.outcome,
                returned_bytes: read.returned_bytes,
                truncated: read.truncated,
                reason_code: read.reason_code,
                original_bytes: read.original_bytes,
                truncation_reason_code: read.truncation_reason_code.unwrap_or_default(),
            }
        }),
        latest_tool_invoke: snapshot.latest_tool_invoke.map(|invoke| {
            McpToolInvokeOutcomeSnapshot {
                server_id: invoke.server_id,
                transport: invoke.transport.unwrap_or_default(),
                normalized_tool_name: invoke.normalized_tool_name,
                raw_tool_name: invoke.raw_tool_name,
                outcome: invoke.outcome,
                returned_bytes: invoke.returned_bytes,
                truncated: invoke.truncated,
                reason_code: invoke.reason_code,
                original_bytes: invoke.original_bytes,
                truncation_reason_code: invoke.truncation_reason_code.unwrap_or_default(),
            }
        }),
    }
}

fn map_runtime_event_snapshot(
    event: zen_agent_app::RuntimeEventDeltaSnapshot,
) -> RuntimeEventSnapshot {
    let payload_json = redact_approval_event_payload(&event.event_kind, &event.payload_json);
    RuntimeEventSnapshot {
        sequence_no: event.sequence_no as u64,
        event_type: event.event_kind,
        payload_json,
        recorded_at: event.recorded_at,
    }
}

fn redact_approval_event_payload(event_kind: &str, payload_json: &str) -> String {
    let Ok(value) = serde_json::from_str::<serde_json::Value>(payload_json) else {
        return if matches!(event_kind, "ApprovalRequired" | "ApprovalResolved") {
            "{}".to_owned()
        } else {
            payload_json.to_owned()
        };
    };
    let string = |key: &str| {
        value
            .get(key)
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default()
            .to_owned()
    };
    match event_kind {
        "ApprovalRequired" => serde_json::json!({
            "approval_request_id": string("approval_request_id"),
            "task_id": string("task_id"),
            "session_id": string("session_id"),
            "turn_id": string("turn_id"),
            "tool_call_id": string("tool_call_id"),
            "approval_state": string("approval_state"),
            "expires_at": value.get("expires_at").cloned().unwrap_or(serde_json::Value::Null),
            "requested_action": if string("requested_action").is_empty() { "" } else { "legacy approval" },
            "reason": "legacy approval details unavailable",
            "command": null,
            "path": null,
            "workspace_root": null,
            "sandbox_profile_name": "",
            "estimated_tool_units": 0,
            "risk_reason": "legacy approval details unavailable",
            "pattern_key": "",
            "operator_explanation": "Legacy approval; raw details are storage-only.",
        })
        .to_string(),
        "ApprovalResolved" => serde_json::json!({
            "approval_request_id": string("approval_request_id"),
            "task_id": string("task_id"),
            "session_id": string("session_id"),
            "turn_id": string("turn_id"),
            "tool_call_id": string("tool_call_id"),
            "approval_state": string("approval_state"),
            "expires_at": value.get("expires_at").cloned().unwrap_or(serde_json::Value::Null),
            "decision": string("decision"),
            "note": "",
        })
        .to_string(),
        _ => payload_json.to_owned(),
    }
}

fn project_model_reliability_snapshots(
    policy: &ModelReliabilityPolicy,
    events: &[zen_agent_app::RuntimeEventDeltaSnapshot],
) -> (ModelReliabilitySnapshot, Option<AssistantTerminalSnapshot>) {
    let mut reliability = ModelReliabilitySnapshot {
        transient_recovery_enabled: policy.transient_recovery_enabled,
        max_attempts_per_provider: policy.max_attempts_per_provider,
        max_total_attempts: policy.max_total_attempts,
        base_delay_ms: policy.base_delay_ms,
        max_delay_ms: policy.max_delay_ms,
        client_rebuild_after_failures: policy.client_rebuild_after_failures,
        fallback_enabled: policy.fallback_enabled,
        active_attempt_id: String::new(),
        provider_generation: 0,
        recovery_path: String::new(),
    };
    let mut terminal = None;

    for event in events {
        match event.event_kind.as_str() {
            "ModelCallStarted" => {
                if let Ok(payload) =
                    serde_json::from_str::<ModelCallStartedPayload>(&event.payload_json)
                {
                    reliability.active_attempt_id = payload.attempt_id;
                    reliability.provider_generation = payload.provider_generation;
                    reliability.recovery_path.clear();
                    terminal = None;
                }
            }
            "ModelRetryScheduled" => {
                if serde_json::from_str::<ModelRetryScheduledPayload>(&event.payload_json).is_ok() {
                    reliability.recovery_path = "retry_scheduled".to_owned();
                }
            }
            "ProviderClientRebuilt" => {
                if let Ok(payload) =
                    serde_json::from_str::<ProviderClientRebuiltPayload>(&event.payload_json)
                {
                    reliability.provider_generation = payload.new_generation;
                    reliability.recovery_path = "client_rebuilt".to_owned();
                }
            }
            "ModelFallbackSelected" => {
                if serde_json::from_str::<ModelFallbackSelectedPayload>(&event.payload_json).is_ok()
                {
                    reliability.recovery_path = "fallback_selected".to_owned();
                }
            }
            "AssistantTurnCompleted" => {
                if serde_json::from_str::<AssistantTurnCompletedPayload>(&event.payload_json)
                    .is_ok()
                {
                    reliability.active_attempt_id.clear();
                    reliability.recovery_path = "completed".to_owned();
                    terminal = Some(AssistantTerminalSnapshot {
                        category: "completed".to_owned(),
                        display_message: String::new(),
                        partial_output_preserved: false,
                    });
                }
            }
            "AssistantTurnInterrupted" => {
                if let Ok(payload) =
                    serde_json::from_str::<AssistantTurnInterruptedPayload>(&event.payload_json)
                {
                    reliability.active_attempt_id.clear();
                    reliability.recovery_path = payload.recovery_path;
                    terminal = Some(AssistantTerminalSnapshot {
                        category: payload.category,
                        display_message: payload.display_message,
                        partial_output_preserved: payload.partial_output_preserved,
                    });
                }
            }
            "AssistantTurnFailed" => {
                if let Ok(payload) =
                    serde_json::from_str::<AssistantTurnFailedPayload>(&event.payload_json)
                {
                    reliability.active_attempt_id.clear();
                    reliability.recovery_path = payload.recovery_path;
                    terminal = Some(AssistantTerminalSnapshot {
                        category: payload.category,
                        display_message: payload.display_message,
                        partial_output_preserved: false,
                    });
                }
            }
            "TurnCancelled" => {
                if let Ok(payload) =
                    serde_json::from_str::<TurnCancelledPayload>(&event.payload_json)
                {
                    reliability.active_attempt_id.clear();
                    reliability.recovery_path = "cancelled".to_owned();
                    terminal = Some(AssistantTerminalSnapshot {
                        category: "cancelled".to_owned(),
                        display_message: payload.reason,
                        partial_output_preserved: false,
                    });
                }
            }
            _ => {}
        }
    }

    (reliability, terminal)
}

#[cfg(test)]
mod model_reliability_projection_tests {
    use super::*;

    macro_rules! event {
        ($sequence_no:expr, $event_kind:expr, $payload:expr $(,)?) => {
            zen_agent_app::RuntimeEventDeltaSnapshot {
                sequence_no: $sequence_no,
                event_kind: $event_kind.to_owned(),
                payload_json: serde_json::to_string(&$payload).expect("serialize event payload"),
                recorded_at: String::new(),
            }
        };
    }

    #[test]
    fn switchable_primary_route_uses_reliability_timeouts_not_status_hardcode() {
        let status = ResolvedProviderStatus {
            provider: "openai-compatible".to_owned(),
            api_format: "openai_compatible".to_owned(),
            configured_tool_name_policy: ToolNamePolicy::Auto,
            effective_tool_name_policy: EffectiveToolNamePolicy::ProviderSafeV1,
            provider_family: Some("openai".to_owned()),
            api_version: None,
            active_model: "deepseek-ai/DeepSeek-V4-Flash".to_owned(),
            base_url: Some("https://api.siliconflow.cn/v1".to_owned()),
            api_key_env: Some("SILICONFLOW_API_KEY".to_owned()),
            // Profile projection historically hardcoded 30s; reliability is the SSOT.
            timeout_secs: 30,
            stream_idle_timeout_secs: 30,
            streaming: true,
            tool_calls: true,
            streaming_state: "supported".to_owned(),
            streaming_unsupported_reason: None,
            tool_calls_state: "supported".to_owned(),
            tool_calls_unsupported_reason: None,
            max_context_units: Some(8_000),
            unsupported_feature_reason: None,
            models: Vec::new(),
        };
        let reliability = ResolvedModelReliabilityConfig {
            policy: ModelReliabilityPolicy::default(),
            request_timeout_secs: 120,
            stream_idle_timeout_secs: 90,
            fallback_routes: Vec::new(),
        };
        let model = SwitchableChatModel::new(
            ConfiguredChatModel::Stub(StubChatModel),
            status,
            reliability,
        );
        let route = ChatModelPort::primary_route(&model);
        assert_eq!(
            route.request_timeout,
            StdDuration::from_secs(120),
            "request_timeout must follow service reliability, not profile default 30s"
        );
        assert_eq!(
            route.stream_idle_timeout,
            StdDuration::from_secs(90),
            "stream_idle_timeout must follow service reliability, not profile default 30s"
        );
    }

    #[test]
    fn model_reliability_projection_respects_retry_rebuild_retry_failed_order() {
        let events = vec![
            event!(
                1,
                "ModelCallStarted",
                ModelCallStartedPayload {
                    task_id: "task-1".to_owned(),
                    provider: "provider-a".to_owned(),
                    model: "model-a".to_owned(),
                    streaming_state: String::new(),
                    model_call_id: "call-1".to_owned(),
                    attempt_id: "attempt-1".to_owned(),
                    attempt_no: 1,
                    provider_generation: 0,
                    is_fallback: false,
                    streaming_unsupported_reason: None,
                    tool_calls_state: String::new(),
                    tool_calls_unsupported_reason: None,
                    max_context_units: None,
                    global_planner_shadow_state: String::new(),
                    global_planner_shadow_reason: None,
                    global_planner_candidate_count: 0,
                    global_planner_decision_count: 0,
                    global_planner_estimated_input_units: None,
                    global_planner_rendered_input_units: None,
                    global_planner_estimate_drift_units: None,
                    global_planner_requires_reduction: false,
                    context_request_source: String::new(),
                    context_policy_source: String::new(),
                    context_policy_normalization_reason: None,
                    global_planner_selected_candidate_count: 0,
                    global_planner_dropped_candidate_count: 0,
                    global_planner_planning_latency_micros: None,
                    calibration_configured_mode: None,
                    calibration_production_path: None,
                    calibration_reason: None,
                    calibration_canary_bucket: None,
                    calibration_raw_estimated_input_units: None,
                    calibration_effective_estimated_input_units: None,
                    context_control_evidence_v2: None,
                    context_evidence_projection_degraded_reason: None,
                },
            ),
            event!(
                2,
                "ModelRetryScheduled",
                ModelRetryScheduledPayload {
                    task_id: "task-1".to_owned(),
                    turn_id: "turn-1".to_owned(),
                    model_call_id: "call-1".to_owned(),
                    next_attempt_no: 2,
                    delay_ms: 500,
                    category: "timeout".to_owned(),
                    remaining_total_attempts: 3,
                },
            ),
            event!(
                3,
                "ProviderClientRebuilt",
                ProviderClientRebuiltPayload {
                    task_id: "task-1".to_owned(),
                    model_call_id: "call-1".to_owned(),
                    old_generation: 0,
                    new_generation: 1,
                    reason: "timeout".to_owned(),
                },
            ),
            event!(
                4,
                "ModelRetryScheduled",
                ModelRetryScheduledPayload {
                    task_id: "task-1".to_owned(),
                    turn_id: "turn-1".to_owned(),
                    model_call_id: "call-1".to_owned(),
                    next_attempt_no: 3,
                    delay_ms: 1_000,
                    category: "unavailable".to_owned(),
                    remaining_total_attempts: 2,
                },
            ),
            event!(
                5,
                "AssistantTurnFailed",
                AssistantTurnFailedPayload {
                    task_id: "task-1".to_owned(),
                    turn_id: "turn-1".to_owned(),
                    category: "unavailable".to_owned(),
                    exhausted: true,
                    recovery_path: "retry_exhausted".to_owned(),
                    provider: "provider-a".to_owned(),
                    model: "model-a".to_owned(),
                    display_message: "The model is temporarily unavailable.".to_owned(),
                },
            ),
        ];

        let (reliability, terminal) =
            project_model_reliability_snapshots(&ModelReliabilityPolicy::default(), &events);

        assert_eq!(reliability.provider_generation, 1);
        assert!(reliability.active_attempt_id.is_empty());
        assert_eq!(reliability.recovery_path, "retry_exhausted");
        let terminal = terminal.expect("failed terminal snapshot");
        assert_eq!(terminal.category, "unavailable");
        assert_eq!(
            terminal.display_message,
            "The model is temporarily unavailable."
        );
        assert!(!terminal.partial_output_preserved);
    }
}

fn map_task_event_snapshot(event: zen_agent_app::TaskEventDeltaSnapshot) -> TaskEventSnapshot {
    TaskEventSnapshot {
        sequence_no: event.sequence_no as u64,
        event_type: event.event_kind,
        payload_json: event.payload_json,
        recorded_at: event.recorded_at,
    }
}

fn map_task_control_error(error: anyhow::Error) -> tonic::Status {
    let message = error.to_string();
    match message.as_str() {
        "task not found" => tonic::Status::not_found("task not found"),
        "task already terminal" => tonic::Status::failed_precondition("task already terminal"),
        "task cannot be canceled while executing" => {
            tonic::Status::failed_precondition("task cannot be canceled while executing")
        }
        _ if message.contains("task not found")
            || message.contains("task graph edge not found")
            || message.contains("delegated task plan not found") =>
        {
            tonic::Status::not_found(message)
        }
        _ if message.contains("cannot widen")
            || message.contains("already reviewed")
            || message.contains("operator reason is required") =>
        {
            tonic::Status::failed_precondition(message)
        }
        _ => internal_error(anyhow::anyhow!(message)),
    }
}

#[cfg(test)]
mod taiyi_bridge_wiring_tests {
    use super::*;
    use std::sync::{LazyLock, Mutex};

    static ENV_LOCK: LazyLock<Mutex<()>> = LazyLock::new(|| Mutex::new(()));

    #[test]
    fn taiyi_flag_builds_taiyi_model_and_legacy_flag_keeps_existing_adapter() {
        let _guard = ENV_LOCK.lock().expect("env lock poisoned");
        std::env::set_var("ZEN_AGENT_TEST_OPENAI_API_KEY", "sk-test-service");

        let status = ResolvedProviderStatus {
            provider: "openai-compatible".to_owned(),
            api_format: "openai_compatible".to_owned(),
            configured_tool_name_policy: ToolNamePolicy::Auto,
            effective_tool_name_policy: EffectiveToolNamePolicy::ProviderSafeV1,
            provider_family: Some("openai".to_owned()),
            api_version: None,
            active_model: "gpt-test".to_owned(),
            base_url: Some("https://api.example.test/v1".to_owned()),
            api_key_env: Some("ZEN_AGENT_TEST_OPENAI_API_KEY".to_owned()),
            stream_idle_timeout_secs: 30,
            timeout_secs: 30,
            streaming: false,
            tool_calls: true,
            streaming_state: "unsupported".to_owned(),
            streaming_unsupported_reason: Some("provider_runtime.streaming_not_enabled".to_owned()),
            tool_calls_state: "supported".to_owned(),
            tool_calls_unsupported_reason: None,
            max_context_units: Some(128_000),
            unsupported_feature_reason: None,
            models: vec![ResolvedModelEntry {
                model: "gpt-test".to_owned(),
                display_name: "GPT Test".to_owned(),
                max_context_units: Some(128_000),
                supports_tools: true,
                timeout_secs: None,
                stream_idle_timeout_secs: None,
                supports_streaming: false,
                tool_calls_state: "supported".to_owned(),
                tool_calls_unsupported_reason: None,
                streaming_state: "unsupported".to_owned(),
                streaming_unsupported_reason: Some(
                    "provider_runtime.streaming_not_enabled".to_owned(),
                ),
            }],
        };

        std::env::set_var("ZEN_AGENT_LLM_PROVIDER_IMPL", "taiyi");
        assert_eq!(
            build_chat_model_from_provider_status(&status)
                .expect("taiyi model")
                .implementation_label(),
            "taiyi"
        );

        std::env::set_var("ZEN_AGENT_LLM_PROVIDER_IMPL", "legacy");
        assert_eq!(
            build_chat_model_from_provider_status(&status)
                .expect("legacy model")
                .implementation_label(),
            "openai_compatible"
        );

        std::env::remove_var("ZEN_AGENT_LLM_PROVIDER_IMPL");
        assert_eq!(
            build_chat_model_from_provider_status(&status)
                .expect("unset defaults taiyi for Task 11")
                .implementation_label(),
            "taiyi"
        );

        std::env::remove_var("ZEN_AGENT_TEST_OPENAI_API_KEY");
    }

    #[test]
    fn taiyi_model_receives_status_timeout_secs_as_request_timeout_ms() {
        let _guard = ENV_LOCK.lock().expect("env lock poisoned");
        std::env::set_var("ZEN_AGENT_TEST_OPENAI_TIMEOUT_KEY", "sk-test-timeout");
        std::env::set_var("ZEN_AGENT_LLM_PROVIDER_IMPL", "taiyi");

        let status = ResolvedProviderStatus {
            provider: "openai-compatible".to_owned(),
            api_format: "openai_compatible".to_owned(),
            configured_tool_name_policy: ToolNamePolicy::Auto,
            effective_tool_name_policy: EffectiveToolNamePolicy::ProviderSafeV1,
            provider_family: Some("openai".to_owned()),
            api_version: None,
            active_model: "gpt-test".to_owned(),
            base_url: Some("https://api.example.test/v1".to_owned()),
            api_key_env: Some("ZEN_AGENT_TEST_OPENAI_TIMEOUT_KEY".to_owned()),
            stream_idle_timeout_secs: 90,
            timeout_secs: 120,
            streaming: true,
            tool_calls: true,
            streaming_state: "supported".to_owned(),
            streaming_unsupported_reason: None,
            tool_calls_state: "supported".to_owned(),
            tool_calls_unsupported_reason: None,
            max_context_units: Some(8_000),
            unsupported_feature_reason: None,
            models: Vec::new(),
        };

        let model = build_chat_model_from_provider_status(&status).expect("taiyi model");
        match model {
            ConfiguredChatModel::Taiyi(taiyi) => {
                assert_eq!(
                    taiyi.request_timeout_ms(),
                    120_000,
                    "taiyi driver must honor status.timeout_secs, not the 30s factory default"
                );
            }
            other => panic!("expected taiyi model, got {}", other.implementation_label()),
        }

        std::env::remove_var("ZEN_AGENT_TEST_OPENAI_TIMEOUT_KEY");
        std::env::remove_var("ZEN_AGENT_LLM_PROVIDER_IMPL");
    }
}

fn team_resource_error(error: anyhow::Error) -> tonic::Status {
    match error.to_string().as_str() {
        "team.resource.not_found" => tonic::Status::not_found("resource not found"),
        "team.admin.required" | "team.resource.denied" => {
            tonic::Status::permission_denied("resource not permitted")
        }
        _ => tonic::Status::internal("resource unavailable"),
    }
}
