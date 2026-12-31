mod session_container;
mod turn_interaction_store;
pub use turn_interaction_store::*;
mod web_research_grant_store;
mod web_retrieval;
pub use web_research_grant_store::*;
mod research_run_store;
pub use research_run_store::*;
pub use session_container::*;
pub use web_retrieval::{WebDispatchAuthorization, WebRetrievalPort};
mod approval_authority_store;
mod approval_request_store;
mod autonomy_store;
mod background_job_store;
mod budget;
mod calibration_store;
mod canary_promotion_store;
mod channel_adapter;
mod channel_delivery_governance;
mod channel_pairing_store;
mod channel_store;
mod channel_stream_delivery;
mod channel_trace_store;
mod channel_transport_registry;
mod channel_worker_lease;
mod chat_model;
mod coder_tools;
mod compatibility;
mod context_guard_store;
mod context_projection_store;
mod credential_pool;
mod ecosystem;
mod executable_lifecycle_store;
mod extension_catalog;
mod external_source_trust_store;
mod feishu_callback;
mod feishu_delivery;
mod frontier_runtime_policy_store;
mod gateway_binding_store;
mod hook_registry;
mod knowledge;
mod knowledge_check_store;
mod learning_store;
mod maintenance_job_store;
mod mcp_authorization;
mod mcp_client;
mod mcp_config_store;
mod mcp_operator_store;
mod mcp_registry;
mod mcp_tool_grant_store;
mod memory_store;
mod policy;
mod profile_store;
mod program;
mod provider_check_store;
mod provider_profile_store;
mod reduction_metrics_store;
mod remote_registry;
mod runtime_event_store;
mod runtime_resolver;
mod sandbox_profile;
mod sandbox_runtime;
mod scheduler_operations;
mod semantic_renderer;
mod session_skill_store;
mod session_store;
mod skill_candidate_store;
mod skill_effectiveness_feedback_store;
mod skill_package_state_store;
mod skill_package_writer;
mod skill_registry_store;
mod stewardship_store;
mod task_delegation_plan_store;
mod subagent_run_store;
mod task_event_store;
mod task_graph_store;
mod task_store;
mod team_iam;
mod tool_call_store;
mod tool_executor;
mod tool_registry;
mod workspace_file_store;
mod workspace_output_apply;
mod workspace_reduction_policy_store;
mod workspace_store;

use zen_agent_domain::WorkspaceId;

pub use knowledge::{
    KnowledgeBackendRegistryPort, KnowledgeDescriptorLookup, KnowledgeFetchRequest,
    KnowledgeRetrieverLookup, KnowledgeRetrieverPort,
};
pub use knowledge_check_store::{
    KnowledgeBackendCheckPort, KnowledgeCheckEvidence, KnowledgeCheckLatencyBucket,
    KnowledgeCheckProbe, KnowledgeCheckState, KnowledgeCheckStorePort,
};

pub use approval_authority_store::{
    validate_recovery_candidate_limit, AdvanceExecutionCommand, AdvanceExecutionOutcome,
    ApprovalAuthorityStorePort, ApprovalDecision, BeginExecutionIntentCommand,
    BeginExecutionIntentOutcome, BreakerMutationOutcome, ConsumePolicyToolOutcome,
    ConsumePromptOutcome, CreateScopedApprovalOutcome, DecideScopedApprovalCommand,
    DecideScopedApprovalOutcome, EffectAdmissionOutcome, EffectAdmissionSnapshot,
    ExecutionAuthority, GrantRevocationOutcome, OpenAuditBreakerCommand,
    PendingBrokeredOutputBinding, RepairAuditBreakerCommand, ReusableGrantOutcome,
    ReusableGrantQuery, RevokeGrantCommand, TransitionScopedRequestCommand,
    TransitionScopedRequestOutcome, MAX_RECOVERY_CANDIDATE_LIMIT,
};
pub use approval_request_store::{
    ApprovalRequestStorePort, ApprovalResolutionAttempt, LegacyApprovalHistoryReader,
    RememberedApprovalRevokerPort,
};
pub use autonomy_store::AutonomyStorePort;
pub use background_job_store::{
    BackgroundJobClaimRequest, BackgroundJobCompletionRequest, BackgroundJobFailureRequest,
    BackgroundJobLeaseRenewRequest, BackgroundJobPublication, BackgroundJobRecoveryRequest,
    BackgroundJobRecoverySummary, BackgroundJobStorePort, ClaimedBackgroundJob,
};
pub use budget::{BudgetLedgerPort, BudgetUsageQuery};
pub use calibration_store::{
    CalibrationObservationDisposition, CalibrationStoreError, CalibrationStorePort,
    ObserveCalibrationSampleOutcome, ObserveCalibrationSampleRequest,
};
pub use canary_promotion_store::CanaryPromotionStorePort;
pub use channel_adapter::{
    ChannelAdapterPort, ChannelAdapterTestResult, ChannelTransportPort, NormalizedChannelInbound,
    OutboundChannelMessage, TransportPollBatch, TransportSendOutcome, TransportTestResult,
};
pub use channel_delivery_governance::{
    ChannelDeliveryAdmissionOutcome, ChannelDeliveryAdmissionRequest,
    ChannelDeliveryGovernanceStatePort, RecordChannelDeliveryQuotaChargeRequest,
};
pub use channel_pairing_store::{
    ChannelPairingAttemptOutcome, ChannelPairingAttemptRequest, ChannelPairingCompletionOutcome,
    ChannelPairingCompletionRequest, ChannelPairingDeliveryEnqueueOutcome,
    ChannelPairingDeliveryEnqueueRequest, ChannelPairingStorePort,
};
pub use channel_store::{
    ChannelControlDeliveryEnqueueOutcome, ChannelControlDeliveryEnqueueRequest, ChannelStorePort,
    LatestChannelDeliveryRecord,
};
pub use channel_stream_delivery::{
    ChannelStreamAbandonRequest, ChannelStreamCapability, ChannelStreamDeliveryPort,
    ChannelStreamDraftRequest, ChannelStreamDraftResult, ChannelStreamFinalizeRequest,
    ChannelStreamUpdateRequest, DraftHandle, CHANNEL_STREAM_DELIVERY_REDACTION_MARKER,
};
pub use channel_trace_store::{
    ChannelTraceProjectionRecord, ChannelTraceQuery, ChannelTraceStorePort,
};
pub use channel_transport_registry::{
    ChannelCheckHandle, ChannelInboundHandle, ChannelOutboundHandle, ChannelStreamHandle,
    ChannelTransportRegistryDiagnostic, ChannelTransportRegistryPort,
    CHANNEL_TRANSPORT_REGISTRY_REDACTION_MARKER,
};
pub use channel_worker_lease::{
    ChannelWorkerLeaseAcquireRequest, ChannelWorkerLeaseAcquireResult, ChannelWorkerLeasePort,
    ChannelWorkerLeaseTickRecordRequest,
};
pub use chat_model::{
    current_model_route_scope, with_model_route_scope, ChatModelCapabilityMetadata, ChatModelPort,
    ChatModelStream, ExecutionCancellationSafety, ModelAttemptContext, ModelRouteDescriptor,
    ModelRouteScope,
};
pub use chat_model::{
    ChatCompletionWithUsage, ModelDispatch, ModelDispatchAuthorization, NormalizedProviderUsage,
};
pub use coder_tools::{
    ApplyApprovedMutationRequest, CoderMutationPort, ParsePatchRequest, PatchParserPort,
    PreviewEditRequest, PreviewPatchRequest, ReadonlyGitPort, ReadonlyGitRequest,
};
pub use compatibility::CompatibilityCatalogPort;
pub use context_guard_store::ContextGuardStorePort;
pub use context_projection_store::{
    ContextProjectionStorePort, ExpectedFrontier, FrontierCommitCommand, FrontierCommitOutcome,
    FrontierCommitRejectionReason, ProjectionRepairCommand, ProjectionRepairOutcome,
    ProjectionRepairRejectionReason, SessionProjectionPayloadEncoding,
    SessionProjectionRowEnvelope, SessionProjectionRowToken, UnreadableSessionProjection,
};
pub use credential_pool::{
    CredentialLookupRequest, CredentialMetadataSnapshot, CredentialPoolPort,
    CredentialReadinessQuery, CredentialReadinessSnapshot, ResolvedCredentialSecret,
};
pub use ecosystem::{EcosystemCatalogPort, EcosystemSnapshotQuery};
pub use executable_lifecycle_store::{
    ExecutableSourceLifecycleQuery, ExecutableSourceLifecycleStorePort,
};
pub use extension_catalog::{
    ExtensionCatalogPort, SkillPackageCatalogSourceRevision, SkillPackageEvaluationSnapshot,
    SkillPackageExportDescriptor, SkillPackageExportRequest, SkillSemanticRetrieverPort,
};
pub use external_source_trust_store::{
    ExternalSourceTrustPolicyQuery, ExternalSourceTrustPolicyStorePort,
};
pub use feishu_callback::{
    FeishuCallbackHeaders, FeishuCallbackVerificationRequest, FeishuCallbackVerificationResult,
    FeishuCallbackVerifierPort,
};
pub use feishu_delivery::{
    FeishuOutboundTransportPort, FeishuSendTextRequest, FeishuSendTextResult,
    FeishuTransportCheckRequest, FeishuTransportCheckResult,
};
pub use frontier_runtime_policy_store::{
    WorkspaceFrontierRuntimePolicyEnvelope, WorkspaceFrontierRuntimePolicyOverrideRecord,
    WorkspaceFrontierRuntimePolicyStorePort,
};
pub use gateway_binding_store::GatewayBindingStorePort;
pub use hook_registry::{
    HookAuditEventQuery, HookAuditEventSnapshot, HookAuditPort, HookDryRunProjectionSnapshot,
    HookEligibilityRequest, HookEligibilitySnapshot, HookLifecycleObservationRequest,
    HookLifecycleObservationSnapshot, HookLifecycleObserverPort, HookLifecycleReadinessQuery,
    HookLifecycleReadinessSnapshot, HookRegistryPort, SetHookStateRequest,
    HOOK_AUDIT_QUERY_LIMIT_MAX,
};
pub use learning_store::{ExperienceRecordStorePort, LearningIntentStorePort};
pub use maintenance_job_store::MaintenanceJobStorePort;
pub use mcp_authorization::{
    McpAuthorizationStorePort, McpOAuthAccessToken, McpOAuthAuthorizationWorkflowPort,
    McpOAuthDeviceAuthorizationStart, McpOAuthDeviceAuthorizationStartRequest,
    McpOAuthDeviceAuthorizationStorePort, McpOAuthDevicePollOutcome, McpOAuthDevicePollRequest,
    McpOAuthMetadataDiscoveryRequest, McpOAuthMetadataQuery, McpOAuthMetadataRecord,
    McpOAuthPkceAuthorizationStorePort, McpOAuthPkceAuthorizationUrlRequest,
    McpOAuthPkceAuthorizationUrlStart, McpOAuthPkceCallback,
    McpOAuthPkceCallbackListenerFactoryPort, McpOAuthPkceCallbackSessionPort,
    McpOAuthPkceTokenExchangeOutcome, McpOAuthPkceTokenExchangeRequest, McpOAuthRefreshOutcome,
    McpOAuthRefreshRequest, McpOAuthRefreshToken, McpOAuthRevokeOutcome, McpOAuthRevokeRequest,
    McpOAuthTokenStorePort,
};
pub use mcp_client::{
    current_mcp_session_scope, with_mcp_session_scope, McpClientPort, McpConnectionStatus,
    McpInitializeRequest, McpInvokeToolRequest, McpInvokeToolResult, McpListResourcesRequest,
    McpListToolsRequest, McpReadResourceRequest, McpReadResourceResult, McpResourceDescriptor,
    McpSessionScope, McpToolDescriptor, MCP_STDIO_SESSION_CONTEXT_REQUIRED,
};
pub use mcp_config_store::{
    McpCompareAndSwapDraftOutcome, McpCompareAndSwapDraftRequest, McpConfigStorePort,
    McpWorkspaceConfigRevision,
};
pub use mcp_operator_store::McpOperatorStorePort;
pub use mcp_registry::McpRegistryStorePort;
pub use mcp_tool_grant_store::McpToolGrantStorePort;
pub use memory_store::{
    AcceptedMemoryImportance, CommittedMemoryImportance, MemoryDepositionStateCounts,
    MemoryDepositionStorePort, MemoryEvidenceStorePort, MemoryFtsMaintenancePort,
    MemoryQualityRecallEvent, MemoryStorePort, MemoryVectorIndexPort,
};
pub use policy::{PolicyEvaluatorPort, PromptGuardPort, PromptGuardRequest};
pub use profile_store::ProfileFactStorePort;
pub use program::{
    MarkProgramRunFinished, MarkProgramRunRunning, NoopProgramSessionTrustPort,
    ProgramOutputArtifactPort, ProgramRegistryPort, ProgramRunListFilter, ProgramRunStorePort,
    ProgramSessionTrustPort, ReadProgramOutputSliceQuery, SecretResolutionPort,
    StoreProgramOutputCommand,
};
pub use provider_check_store::ProviderCheckStorePort;
pub use provider_profile_store::{
    ProviderProfileStorePort, SwitchActiveModelRequest, SwitchActiveProfileRequest,
};
pub use reduction_metrics_store::ReductionMetricsStorePort;
pub use remote_registry::{
    RemoteRegistryCatalogPort, RemoteRegistryEvidenceQuery, RemoteRegistryEvidenceStorePort,
    RemoteRegistryRefreshOutcome, RemoteRegistryRefreshRequest, RemoteRegistryRefreshStatus,
    RemoteRegistryReviewQuery, RemoteRegistryReviewStorePort, RemoteRegistryStagedProposalQuery,
};
pub use runtime_event_store::{
    LatestSubmittedSkillTurn, RuntimeEventReplayMetadata, RuntimeEventStorePort,
    SessionRuntimeEventSummary, SkillTurnEvidencePage, SkillTurnEvidenceQuery,
};
pub use runtime_resolver::{
    RuntimeBootstrapPort, RuntimeBootstrapRequest, RuntimeCacheCleanupApplyRequest,
    RuntimeCacheLifecycleInspectRequest, RuntimeCacheLifecycleListRequest,
    RuntimeCacheLifecyclePort, RuntimeCacheLifecycleVerifyRequest,
    RuntimeCachePruneProposalRequest, RuntimeResolveRequest, RuntimeResolverPort,
};
pub use sandbox_profile::SandboxProfileCatalogPort;
pub use sandbox_runtime::SandboxRuntimePort;
pub use scheduler_operations::{
    validate_scheduler_operator_reason, validate_scheduler_queue_limit, SchedulerMutationRequest,
    SchedulerMutationResult, SchedulerOperationalRecord, SchedulerOperationsStorePort,
    SchedulerQueueMetricsRecord, SchedulerQueueQuery, SchedulerRecoveryPreviewCandidate,
    SchedulerRecoveryPreviewRequest, SCHEDULER_OPERATOR_REASON_MAX_CHARS,
    SCHEDULER_QUEUE_LIMIT_MAX,
};
pub use semantic_renderer::{
    SemanticRenderPortOutcome, SemanticRenderPortResult, SemanticRendererPort,
};
pub use session_skill_store::{
    CleanupSessionSkillProposalEvent, CleanupSessionSkillProposalsOutcome,
    CleanupSessionSkillProposalsRequest, CompareAndSwapSessionSkillStateOutcome,
    CompareAndSwapSessionSkillStateRequest, ConfirmSessionSkillAttachmentOutcome,
    ConfirmSessionSkillAttachmentRequest, InsertPendingSkillProposalOutcome,
    InsertPendingSkillProposalRequest, ResolveSkillProposalOutcome, ResolveSkillProposalRequest,
    SessionSkillConfirmationStorePort, SessionSkillMetricReasonCount, SessionSkillMetricsQuery,
    SessionSkillMetricsRollup, SessionSkillOperationsStorePort, SessionSkillStateStorePort,
    SessionSkillStoreCounts, SessionSkillStorePort, SkillAttachmentProposalStorePort,
    MAX_SESSION_SKILL_METRIC_EVENTS, MAX_SESSION_SKILL_REASON_BUCKETS,
};
pub use session_store::{SessionListQuery, SessionStorePort, SESSION_LIST_LIMIT_MAX};
pub use skill_candidate_store::SkillCandidateStorePort;
pub use skill_effectiveness_feedback_store::{
    ApplySkillFeedbackSignalResult, SkillEffectivenessFeedbackQuery,
    SkillEffectivenessFeedbackStorePort, SkillFeedbackApplyStatus,
    SKILL_FEEDBACK_IDEMPOTENCY_WINDOW,
};
pub use skill_package_state_store::SkillPackageStateStorePort;
pub use skill_package_writer::{
    SkillPackageWriteError, SkillPackageWriteReceipt, SkillPackageWriteRequest,
    SkillPackageWriterPort,
};
pub use skill_registry_store::SkillRegistryStorePort;
pub use stewardship_store::{
    ClaimedScheduledAutomationRun, RecurringTriggerOccurrenceReservationOutcome,
    RecurringTriggerOccurrenceReservationRequest, ScheduledAutomationClaimRequest,
    ScheduledAutomationCompletionRequest, ScheduledAutomationFailureRequest,
    ScheduledAutomationLeaseRenewRequest, ScheduledAutomationRecoveryRequest,
    ScheduledAutomationRecoverySummary, StewardshipStorePort,
};
pub use task_delegation_plan_store::{
    CreateDelegatedPlan, DelegatedExecutionLimits, DelegatedPlanReceipt, DelegationParent,
    ReviewDelegatedPlan, TaskDelegationPlanStorePort,
};
pub use subagent_run_store::{
    ResearchResultEvidence, ResearchResultEvidencePage, ResearchResultEvidenceRequest,
    ClaimResearchResume, ResearchResumeLease,
    SubagentChange, SubagentList, SubagentResultPage, SubagentSnapshot,
    ChildLease, ChildTerminal, ClaimChild, DispatchCommit, DispatchIntent, NewResearchRoot, ResearchCredentialCheck, SubagentRunStorePort,
};
pub use task_event_store::TaskEventStorePort;
pub use task_graph_store::TaskGraphStorePort;
pub use task_store::TaskStorePort;
pub mod im_approval_card;
pub use im_approval_card::*;
pub use team_iam::{
    IdentityProviderPort, LoginRequestSummary, NewTeamPairingCode, RedeemedTeamPairing,
    StoredLoginPoll, TeamApiToken, TeamGovernanceChange, TeamIdentityStorePort, TeamLoginRequest,
    TeamLoginStorePort, TeamPairingCodeSummary, TeamProviderIdentity, TeamStopRequest,
};
pub use tool_call_store::ToolCallStorePort;
pub use tool_executor::{
    ToolExecutionContext, ToolExecutionRequest, ToolExecutionResult, ToolExecutionStatus,
    ToolExecutorPort, ToolOutputCompactionRequest, ToolOutputCompactionResult,
    ToolOutputCompactorPort,
};
pub use tool_registry::{ToolRegistryConflict, ToolRegistryPort, ToolSpecQuery};
pub use workspace_file_store::WorkspaceFileStorePort;
pub use workspace_output_apply::WorkspaceOutputApplyPort;
pub use workspace_reduction_policy_store::{
    WorkspaceReductionPolicyOverrideRecord, WorkspaceReductionPolicyStorePort,
};
pub use workspace_store::WorkspaceStorePort;

pub trait WorkspacePort {
    fn current_workspace(&self) -> WorkspaceId;
}
mod repository;
pub use repository::*;

pub mod mobile_access;

pub mod document_delivery;
mod history;
mod semantic_memory;
pub use history::HistoryStorePort;
pub use semantic_memory::{EmbeddingPort, SemanticMemoryStorePort};
mod knowledge_feedback;
pub use knowledge_feedback::KnowledgeFeedbackStorePort;
mod team_audit;
pub use team_audit::*;
pub mod team_workspace;
pub use team_workspace::*;
pub mod mobile_outputs;
