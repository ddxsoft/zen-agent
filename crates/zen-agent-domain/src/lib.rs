#[macro_use]
mod macros;
mod web_retrieval;
pub use web_retrieval::*;
mod web_source_class;
pub use web_source_class::*;
mod web_research_grant;
pub use web_research_grant::*;
mod turn_interaction;
pub use turn_interaction::*;
mod execution_todo;
pub use execution_todo::*;
mod approval;
mod approval_authority;
mod approval_lifecycle;
mod autonomy;
mod background_job;
mod brokered_output;
mod budget;
mod calibration;
mod canonical;
mod channel;
mod coder_tools;
mod compatibility;
mod context;
mod context_attempt;
pub use context_attempt::*;
mod context_evidence;
mod context_evidence_wire;
mod context_frontier;
mod context_frontier_runtime;
mod context_frontier_store;
mod context_projection;
mod context_replay;
mod credential;
pub mod document_delivery;
mod ecosystem;
mod extensions;
mod external_source_trust;
mod gateway;
mod hook;
mod identity;
pub use identity::*;
mod team_management;
pub use team_management::*;
mod knowledge;
mod learning;
mod llm;
mod local_workbench;
mod maintenance_job;
mod managed_runtime;
mod mcp;
mod memory;
mod memory_recall;
mod model_reliability;
mod ops_metrics;
mod policy;
mod policy_tool_approval;
mod policy_tool_workspace;
mod profile;
pub mod program;
mod program_run;
mod provider_error;
mod provider_profile;
mod readiness;
mod retrieval_owner;
mod retrieval_query;
mod retrieval_text;
pub use retrieval_owner::RetrievalOwner;
pub use retrieval_query::*;
pub use retrieval_text::*;
pub mod execpolicy;
mod readonly_git_protocol;
mod runtime_event;
mod sandbox;
mod sandbox_plan;
mod sandbox_runtime;
pub use execpolicy::*;
pub mod shell_cwd;
pub use shell_cwd::*;
mod scheduler;
mod security;
mod semantic_fold;
mod semantic_memory;
pub use semantic_memory::*;
mod session;
mod session_skill;
mod skill_candidate;
mod skill_catalog;
mod skill_effectiveness;
mod skill_eval;
mod skill_lifecycle;
mod skill_name;
pub mod skill_render;
pub mod skill_safety;
pub use skill_name::{SkillName, SkillNameError, MAX_SKILL_NAME_BYTES};
mod delegation;
mod stewardship;
mod subagent;
mod task;
mod task_event;
mod tool_call;
mod tool_name_projection;
mod tool_registry;
mod transcript;

pub use knowledge::{
    KnowledgeAdapterKind, KnowledgeBackendAccessPolicy, KnowledgeBackendCapabilities,
    KnowledgeBackendDescriptor, KnowledgeBackendFailure, KnowledgeBackendFailureKind,
    KnowledgeBackendId, KnowledgeBackendLocation, KnowledgeBackendPolicy,
    KnowledgeBackendSourceScope, KnowledgeCandidateIdentity, KnowledgeChunkId, KnowledgeCitation,
    KnowledgeContentDigest, KnowledgeContentType, KnowledgeDedupKey, KnowledgeDocument,
    KnowledgeDocumentContent, KnowledgeDocumentId, KnowledgeExcerpt, KnowledgeFetchError,
    KnowledgeFreshness, KnowledgeHit, KnowledgeMetadata, KnowledgePromptRetrievalPolicy,
    KnowledgeQuery, KnowledgeQueryText, KnowledgeReasonCode, KnowledgeReasonMessage,
    KnowledgeReference, KnowledgeRelevance, KnowledgeRequestOrigin, KnowledgeRequestScope,
    KnowledgeSearchDiagnostics, KnowledgeSearchResult, KnowledgeSearchState, KnowledgeSourceId,
    KnowledgeStaticValidationError, KnowledgeTitle, KnowledgeUri, MAX_KNOWLEDGE_ALLOWED_BACKENDS,
    MAX_KNOWLEDGE_BACKEND_FILTERS, MAX_KNOWLEDGE_CONTENT_TYPE_BYTES, MAX_KNOWLEDGE_CREDENTIAL_REFS,
    MAX_KNOWLEDGE_DOCUMENT_BYTES, MAX_KNOWLEDGE_EXCERPT_BYTES, MAX_KNOWLEDGE_ID_BYTES,
    MAX_KNOWLEDGE_METADATA_ENTRIES, MAX_KNOWLEDGE_METADATA_KEY_BYTES,
    MAX_KNOWLEDGE_METADATA_VALUE_BYTES, MAX_KNOWLEDGE_QUERY_BYTES,
    MAX_KNOWLEDGE_REASON_MESSAGE_BYTES, MAX_KNOWLEDGE_RESULT_BYTES, MAX_KNOWLEDGE_SOURCE_FILTERS,
    MAX_KNOWLEDGE_TITLE_BYTES, MAX_KNOWLEDGE_TOKEN_BUDGET, MAX_KNOWLEDGE_TOP_K,
    MAX_KNOWLEDGE_URI_BYTES,
};
pub use session_skill::{
    is_valid_session_skill_stage, SessionSkillAttachedBy, SessionSkillAttachment,
    SessionSkillIdentityValue, SessionSkillName, SessionSkillReasonCode, SessionSkillSourceKind,
    SessionSkillState, SkillAttachmentBudgetPosture, SkillAttachmentBudgetProjection,
    SkillAttachmentContentIdentity, SkillAttachmentProposal, SkillAttachmentProposalId,
    SkillAttachmentProposalStatus, SkillAttachmentResolutionSource,
    DEFAULT_SKILL_ATTACHMENT_PROPOSAL_TTL_SECONDS, MAX_ACTIVE_SESSION_SKILLS,
    MAX_PENDING_SKILL_PROPOSALS_PER_SESSION, MAX_SESSION_SKILL_IDENTITY_BYTES,
    MAX_SESSION_SKILL_NAME_BYTES, MAX_SESSION_SKILL_REASON_CODES,
    MAX_SESSION_SKILL_REASON_CODE_BYTES, MAX_SESSION_SKILL_REVISION, MAX_SESSION_SKILL_STAGE_BYTES,
};

pub use approval::{
    ApprovalRequestId, ApprovalRequestRecord, ApprovalRequestState, ApprovalSafetyContext,
    ApprovalSource, McpApprovalBinding, McpApprovalBindingDigest, McpApprovalBindingInput,
    McpApprovalConsumeOutcome, RememberedApprovalDecision,
};
pub use approval_authority::{
    ApprovalTtlPolicy, GrantCoverage, GrantCoverageRequest, GrantScope, GrantScopeInput,
    DEFAULT_APPROVAL_REQUEST_TTL_SECONDS, MAX_EXACT_RULE_GRANT_TTL_SECONDS,
    MAX_SESSION_GRANT_TTL_SECONDS,
};
pub use approval_lifecycle::{
    ApprovalAuditEventId, ApprovalGrantId, ApprovalGrantRecord, ApprovalGrantState,
    ApprovalPresentationV1, ApprovalRequestLifecycle, ApproverRoute, AuditBreakerHealth,
    AuditBreakerIncidentId, AuditBreakerIncidentRecord, AuditIncidentState, ExecutionAuditEventId,
    ExecutionAuditState, ExecutionEffectKind, ExecutionIntentRecord, RedactedApprovalSummary,
    ScopedApprovalRequestId, ScopedApprovalRequestRecord, TrustedSessionApprovalBinding,
    APPROVAL_AUTHORITY_RUNTIME_EPOCH, APPROVAL_AUTHORITY_SCHEMA_REVISION, MAX_APPROVAL_ACTOR_BYTES,
    MAX_APPROVAL_IDENTITY_BYTES, MAX_APPROVAL_NOTE_BYTES, MAX_APPROVAL_PRESENTATION_BYTES,
    MAX_APPROVAL_REASON_CODES, MAX_APPROVAL_REASON_CODE_BYTES, MAX_APPROVAL_SUMMARY_FIELD_BYTES,
    MAX_APPROVAL_TOOL_NAME_BYTES,
};
pub use autonomy::{
    AutonomyActionKind, AutonomyAuditEvent, AutonomyAuditEventId, AutonomyAuditEventKind,
    AutonomyDecision, AutonomyDecisionKind, AutonomyLevel, DelegationScope, DelegationScopeId,
    DelegationScopeState,
};
pub use background_job::{
    BackgroundJobExecutionClass, BackgroundJobExecutionIdentity, BackgroundJobId,
    BackgroundJobLifecycleState, BackgroundJobRecord,
};
pub use brokered_output::{
    BrokeredOutputApplyPlan, BrokeredOutputApplyPlanInput, BrokeredOutputCandidateEvidence,
    BrokeredOutputMutation, BrokeredOutputPreview, BrokeredOutputPreviewEntry,
    BrokeredOutputStartupCandidate, BrokeredOutputStartupReconcileReport,
    BrokeredOutputStartupReconcileRequest, WorkspaceOutputApplyResult,
    WorkspaceOutputApplyRuntimeRequest,
};
pub use budget::{
    BudgetChargeId, BudgetChargeRecord, BudgetScope, BudgetUsageSnapshot, PersonalBudgetLimit,
    ReserveUserTokensCommand, ReserveUserTokensOutcome, SettleUserTokensCommand,
    SettleUserTokensOutcome, UserDailyTokenUsage,
};
pub use calibration::{
    absolute_error, advance_calibration_state, relative_error, resolve_calibrated_input_units,
    signed_error, underestimation_ratio, validate_calibration_record, CalibrationEstimateDecision,
    CalibrationEstimateDecisionReason, CalibrationInvalidReason, CalibrationKey,
    CalibrationObservation, CalibrationPolicyV1, CalibrationProductionPath, CalibrationRatio,
    CalibrationRolloutMode, CalibrationRolloutPolicy, CalibrationRuntimeDecisionReason,
    CalibrationState,
};
pub use canonical::{
    canonical_bytes, canonical_set, domain_digest, CanonicalInteger, CanonicalJsonValue,
    SecurityDigest, BACKEND_ATTESTATION_DOMAIN_V1, EXECUTION_PLAN_DOMAIN_V1,
    EXECUTION_REQUEST_DOMAIN_V1, GRANT_SCOPE_DOMAIN_V1,
};
pub use channel::{
    build_delivery_target, build_external_thread_key, evaluate_channel_delivery_governance,
    parse_channel_control_intent, summarize_channel_delivery_tick_result,
    summarize_channel_delivery_worker_holder, ApprovalCardActionValue, ApprovalCardRecord, Channel,
    ChannelBindingDecision, ChannelBindingDecisionId, ChannelBindingDecisionKind,
    ChannelCapability, ChannelControlDisposition, ChannelControlIntent, ChannelControlKind,
    ChannelControlOutcome, ChannelDeliveryGovernanceDecision, ChannelDeliveryGovernanceDisposition,
    ChannelDeliveryGovernanceInput, ChannelDeliveryGovernancePolicy,
    ChannelDeliveryGovernanceReason, ChannelDeliveryLimitEvidence, ChannelDeliveryPurpose,
    ChannelDeliveryQuotaCharge, ChannelDeliveryQuotaChargeId, ChannelDeliveryQuotaUsage,
    ChannelDeliveryRateWindow, ChannelDeliverySource, ChannelDeliverySourceEvidence,
    ChannelDeliveryWorkerLeaseRecord, ChannelDeliveryWorkerLeaseStatus, ChannelId,
    ChannelIdentityBinding, ChannelIdentityBindingId, ChannelIdentityBindingState,
    ChannelIngressDiagnostic, ChannelIngressDiagnosticId, ChannelKind, ChannelPairingChallenge,
    ChannelPairingChallengeId, ChannelPairingCode, ChannelPairingPolicy, ChannelPairingState,
    ChannelRiskClass, ChannelState, ChannelTaskDeliveryLink, ChannelTaskDeliveryLinkId,
    ChannelThreadBinding, ChannelThreadBindingId, ChannelThreadBindingState, ChannelTraceId,
    ChannelTraceRecord, DeliveryAttempt, DeliveryAttemptId, DeliveryAttemptState, EgressEvent,
    EgressEventId, EgressEventKind, FeishuCallbackEventMode, FeishuCallbackEvidence,
    FeishuCallbackHandlerDisposition, FeishuCallbackNormalizedCardAction,
    FeishuCallbackNormalizedTextEvent, FeishuCallbackReceipt, FeishuCallbackReceiptId,
    FeishuChannelCheckEvidence, FeishuChannelConfig, FeishuChannelConfigId,
    FeishuChannelReadinessState, FeishuChannelReasonCode, IngressEvent, IngressEventId,
    IngressEventKind, CHANNEL_DELIVERY_PURPOSE_TASK_COMPLETION_REPLY,
    CHANNEL_DELIVERY_WORKER_LEASE_NAME,
};
pub use coder_tools::{
    CoderBudgetDecision, CoderChangedFileSummary, CoderDiffPreview, CoderMutationOutcome,
    CoderMutationPreview, CoderMutationReasonCode, CoderMutationStatus, CoderRollbackHint,
    CoderRollbackHintKind, CoderToolKind, ReadonlyGitOutputState, ReadonlyGitOutputSummary,
    ReadonlyGitQueryKind, WorkspacePathSafetyDecision, WorkspacePathSafetyState,
};
pub use compatibility::{CompatibilityEntry, CompatibilityStatus};
pub use context::{
    resolve_context_budget_envelope, utilization_percent, CanaryPromotionAssessmentInput,
    CanaryPromotionAssessmentIntent, CanaryPromotionRecord, CanarySloVerdict, ContextAssemblyPlan,
    ContextBudgetDegradedReason, ContextBudgetEnvelope, ContextBudgetEnvelopeError,
    ContextBudgetEnvelopeInput, ContextBudgetPolicy, ContextBudgetPolicyOverride, ContextCandidate,
    ContextCandidateDecision, ContextCandidateId, ContextCandidateIdError, ContextDecisionKind,
    ContextDecisionReason, ContextDropReason, ContextGuardState, ContextOrigin,
    ContextPlanningError, ContextPlanningPolicyNormalizationReason, ContextPlanningRolloutOverride,
    ContextPlanningRuntimeMode, ContextPolicyResolutionInput, ContextPolicySource,
    ContextPressureSource, ContextReductionLlmCanaryOverride, ContextReductionPolicy,
    ContextReductionPolicyOverride, ContextReductionPolicyResolutionInput, ContextReductionStats,
    ContextSectionBudget, ContextSectionBudgetSource, ContextSectionPlan, ContextSectionPlanState,
    ContextSectionPriority, ContextSourceKind, ContextTrimStrategy, FinalGuardReason,
    FinalGuardState, GlobalBudgetPlanInput, PlannedContextItem, PromptAssemblyPlan,
    ProviderCalibrationMode, ProviderUsageActualEvidence, ProviderUsageCalibrationInvalidReason,
    ProviderUsageCalibrationRecord, ProviderUsageEstimateEvidence, ReductionApplyMetadata,
    ReductionApplyMode, ReductionApplyTarget, ReductionDegradedReason, ReductionInvocation,
    ReductionInvocationKind, ReductionInvocationMetricSample, ReductionMetricsComparabilityKey,
    ReductionMetricsRollup, ReductionMetricsWindow, ReductionOutcome, ReductionSkipReason,
    ReductionStageId, ResolvedContextBudgetPolicy, ResolvedContextReductionPolicy,
    CONTEXT_REDUCTION_DEGRADED_LLM_BREAKER_OPEN, CONTEXT_REDUCTION_DEGRADED_LLM_PROVIDER_TIMEOUT,
    CONTEXT_REDUCTION_DEGRADED_LLM_VALIDATION_FAILED,
    CONTEXT_REDUCTION_DEGRADED_PROJECTION_MISSING, CONTEXT_REDUCTION_DEGRADED_PROJECTION_STALE,
    CONTEXT_REDUCTION_STAGE_TOOL_LLM_SUMMARIZER, CONTEXT_REDUCTION_STAGE_TOOL_PROJECTION_RELOAD,
    CONTEXT_REDUCTION_STAGE_TRANSCRIPT_LLM_AUTOCOMPACT, LEGACY_CRITICAL_CONTEXT_PERCENT,
    LEGACY_DEFAULT_MAX_CONTEXT_UNITS, LEGACY_MEMORY_EVIDENCE_LIMIT,
    LEGACY_MEMORY_RECALL_CHAR_BUDGET, LEGACY_MEMORY_RECALL_LIMIT, LEGACY_MEMORY_RECALL_MIN_SCORE,
    LEGACY_PROFILE_FACT_LIMIT, LEGACY_SKILL_BLOCK_LIMIT, LEGACY_TOOL_RULE_PROMPT_CHAR_CAP,
    LEGACY_WARN_CONTEXT_PERCENT,
};
pub use context_evidence::{
    AssemblyEvidence, BudgetEvidence, CalibrationAttemptState, CalibrationEvaluation,
    CalibrationEvidence, ContextControlEvidenceV2, ContextDecisionReasonCount,
    EvidencePressureState, FinalGuardEvaluation, FrontierCasOutcome, FrontierEvidence,
    RecallEvidence, RecallEvidenceOrigin, RecallShadowComparison, ReductionEvidence,
    SemanticFoldEvaluation, CONTEXT_CONTROL_EVIDENCE_SCHEMA_REVISION,
    CONTEXT_CONTROL_EVIDENCE_SECTION_REVISION, CONTEXT_EVIDENCE_DETAIL_MAX_BYTES,
    CONTEXT_EVIDENCE_IDENTIFIER_MAX_BYTES, CONTEXT_EVIDENCE_REASON_MAX_BYTES,
    CONTEXT_EVIDENCE_ROOT_MAX_BYTES, CONTEXT_EVIDENCE_SECTION_MAX_BYTES,
};
pub use context_evidence_wire::{
    parse_persisted_wire_v2, project_context_evidence_outcome, reconcile_context_evidence,
    sanitize_and_validate_wire_v2, sanitize_context_evidence_detail,
    sanitize_context_evidence_identifier, sanitize_context_evidence_reason,
    try_project_context_evidence, AssemblyEvidenceWire, BudgetEvidenceWire,
    CalibrationEvidenceWire, ContextControlEvidenceWireV2, ContextDecisionReasonCountWire,
    ContextEvidenceProjectionError, ContextEvidenceProjectionErrorKind,
    ContextEvidenceProjectionOutcome, ContextEvidenceReasonCategory, ContextEvidenceSection,
    EvidenceAuthoritySource, EvidenceContractConflict, EvidenceProjectionDegradedReason,
    FrontierEvidenceWire, LegacyContextEvidenceFlat, PersistedWireEvidenceV2, RecallEvidenceWire,
    RecallFusionReasonCountWire, ReductionEvidenceWire, ResolvedContextControlEvidence,
    SanitizedEvidenceText, SemanticFoldEvidenceWire, WireReason,
};
pub use context_frontier::{
    DeterministicFoldSummaryV1, FrontierBaseIdentity, FrontierCandidateDraft,
    FrontierCheckpointDelta, FrontierContractError, FrontierDecisionEvidence, FrontierFact,
    FrontierFactSection, FrontierFactSeed, FrontierFactSourceKind, FrontierMaterializationIdentity,
    FrontierPlanDecision, FrontierPlanningPolicy, FrontierProjectionInput,
    FrontierProjectionPayloadV1, FrontierSkipReason, FrontierTerminalReason,
    FRONTIER_SUMMARY_SCHEMA_VERSION,
};
pub use context_frontier_runtime::{
    resolve_frontier_runtime_policy, BoundedFrontierEvidence, FrontierCatchUpProgress,
    FrontierDevelopmentPromotionBlockReason, FrontierDevelopmentPromotionInput,
    FrontierDevelopmentPromotionVerdict, FrontierMessageSelection, FrontierProductError,
    FrontierRuntimeMode, FrontierRuntimePolicy, FrontierRuntimePolicyOverride,
    FrontierRuntimePolicySource, FrontierRuntimeResolutionInput, FrontierRuntimeResolutionReason,
    ResolvedFrontierRuntimePolicy, BOUNDED_FRONTIER_EVIDENCE_SCHEMA_REVISION,
};
pub use context_frontier_store::{
    FrontierStoreAttemptId, FrontierStoreBreakerPolicy, FrontierStoreBreakerRecord,
    FrontierStoreBreakerState, FrontierStoreFailureEvidence, FrontierStoreFailureKind,
    FrontierStoreOperation, ProjectionRepairEvidenceId, ProjectionRepairEvidenceRecord,
    ProjectionRepairReason,
};
pub use context_projection::{
    CompactionCheckpointEvidence, CompactionCheckpointId, CompactionCheckpointRecord,
    CompressionLayer, CompressionTriggerReason, LlmCompactionAttemptId, LlmCompactionAttemptRecord,
    LlmCompactionAttemptState, LlmCompactionBreakerPolicy, LlmCompactionBreakerReason,
    LlmCompactionBreakerRecord, LlmCompactionBreakerState, LlmCompactionFallbackPolicy,
    LlmCompactionMode, LlmCompactionPolicy, LlmCompactionValidationFailure,
    ProjectionLifecycleSource, SessionContextProjectionId, SessionContextProjectionRecord,
    ToolOutputContextProjectionId, ToolOutputContextProjectionRecord,
};
pub use context_replay::{
    InvocationMessageSpan, MessageIndexSpan, MessageOrigin, ReplayFrame, ReplayFrameCoverage,
    ReplayFrameKind, ReplayFrameRejectionReason, ReplayInvocationLoadContext, ReplayLoadBudget,
    ReplayLoadChargeError, ReplayLoadLedger, ReplayLoadSnapshot, ReplayLoadState, ReplayLoadTarget,
    ReplayProtection, ReplayProtectionReason, SourceSequenceRange,
};
pub use credential::{
    CredentialAuditEvent, CredentialId, CredentialKind, CredentialRedactionPolicy,
    CredentialReference, CredentialScope, CredentialSource, CredentialState,
};
pub use delegation::{
    DelegatedCredentialState, DelegatedResearchScope, DelegationRootState, ResearchBudget,
    ResumeRequestState,
};
pub use ecosystem::{
    EcosystemReasonCode, EcosystemReasonMapping, EcosystemRollbackPosture, EcosystemSourceKind,
    EcosystemSourceSnapshot, EcosystemSourceState, EcosystemToolSnapshot, EcosystemToolVisibility,
    LocalEcosystemSnapshot,
};
pub use extensions::{
    is_valid_skill_reference_path, ExecutableSourceLifecycleAction,
    ExecutableSourceLifecycleEvidence, ExecutableSourceLifecycleReasonCode,
    ExecutableSourceLifecycleSnapshot, ExtensionAccessMode, GatewayDescriptor,
    InstallReviewDecision, LocalExecutableEntrypointRef, LocalExecutableSourceSnapshot,
    LocalExecutableToolManifestSnapshot, PluginDescriptor, RemoteCatalogEntryKind,
    RemoteCatalogEntryManifestSnapshot, RemoteCatalogEntryState, RemoteRegistryInstallReviewRecord,
    RemoteRegistryReasonCode, RemoteRegistryRefreshEvidence, RemoteRegistrySourceConfig,
    RemoteRegistrySourceSpec, RemoteRegistryStagedInstallProposal, RemoteRegistryTransport,
    SkillAuthoringDiagnosticIssue, SkillAuthoringDiagnosticReasonCode,
    SkillAuthoringDiagnosticSeverity, SkillAuthoringDiagnosticStatus, SkillAuthoringDiagnostics,
    SkillContextBlock, SkillDescriptor, SkillLinkedFileDescriptor, SkillLinkedFileKind,
    SkillLinkedFileScanState, SkillPackageConditionSummary, SkillPackageDescriptor,
    SkillPackageFileViewDescriptor, SkillPackageFormat, SkillPackageMetadata,
    SkillPackageReadiness, SkillPackageReadinessReasonCode, SkillPackageRuntimeState,
    SkillPackageScanReport, SkillPackageScanVerdict, SkillPackageSource, SkillPackageSourceKind,
    SkillPackageStateRecord, MAX_SKILL_REFERENCE_PATH_BYTES,
};
pub use external_source_trust::{
    ExternalSourceId, ExternalSourceKind, ExternalSourceTrustPolicy, ExternalSourceTrustPolicyId,
    ExternalSourceTrustReadinessState, SecretInjectionMode, SourceDiagnosticsVisibility,
    SourceTransport, TrustApprovalRequirement,
};
pub use gateway::{GatewayBindingId, GatewaySessionBindingRecord};
pub use hook::{
    HookActionKind, HookAuditEvent, HookAuditEventId, HookDefinition, HookDryRunMode, HookId,
    HookLifecycleEvent, HookName, HookSourceKind, HookState, HookTrustState,
    HOOK_AUDIT_EVIDENCE_BYTES_LIMIT,
};
pub use learning::{
    ExperienceExtractionStatus, ExperienceOutcome, ExperienceRecord, ExperienceRecordId,
    LearningIntent, LearningIntentId, LearningIntentKind, LearningIntentReviewState,
    LearningIntentRiskLabel, LearningIntentRouteResult, LearningIntentRouteTarget,
    LearningIntentSourceKind, LearningIntentSourceLink, LearningSignal, LearningSignalKind,
};
pub use llm::{
    ChatCompletionOutcome, ChatCompletionRequest, ChatCompletionResult, ChatModelStreamEvent,
    ModelMessage, ModelMessageRole, ModelToolCall,
};
pub use local_workbench::{
    path_contains_sensitive_static_component, validate_local_workbench_origin,
    validate_local_workbench_profile_syntax, validate_local_workbench_static_dir_syntax, AuthMode,
    LocalWorkbenchProfileConfig,
};
pub use maintenance_job::{
    MaintenanceClaim, MaintenanceFailure, MaintenanceFailureCode, MaintenanceJobId,
    MaintenanceJobLifecycleState, MaintenanceJobRecord, MaintenanceRecoverySummary,
    MaintenanceSuccess,
};
pub use managed_runtime::{
    evaluate_runtime_source_policy, DependencyManagerKind, DependencyPreparationCommandPreview,
    DependencyPreparationDeclaration, DependencyPreparationProposal,
    DependencyPreparationReasonCode, DependencyPreparationReviewDecision,
    DependencyPreparationRunPolicy, DependencyPreparationSnapshot, DependencyReadinessState,
    ManagedRuntimeConfig, ManagedRuntimeKind, ManagedRuntimeKindConfig, ManagedRuntimeReasonCode,
    RuntimeBootstrapEvidence, RuntimeCacheCleanupEvidence, RuntimeCacheEntrySnapshot,
    RuntimeCacheLifecycleReasonCode, RuntimeCacheManifestStatus, RuntimeCachePruneProposal,
    RuntimeCacheVerificationState, RuntimeResolutionEvidence, RuntimeResolutionSource,
    RuntimeResolutionState, RuntimeSideEffectMode, RuntimeSourcePolicy,
    RuntimeSourcePolicyDecision, RuntimeSourcePolicyReasonCode, RuntimeSourcePolicyRule,
    RuntimeSourcePolicyState, RuntimeVersionRequirement,
};
pub use mcp::{
    McpAuthorizationExpiry, McpAuthorizationLifecycleSnapshot, McpAuthorizationState,
    McpCatalogSanitizedResourceDescriptor, McpCatalogSanitizedToolDescriptor, McpCatalogSnapshot,
    McpCatalogSnapshotQuery, McpConnectionState, McpOAuthAuthorizationRecord,
    McpOAuthDeviceAuthorizationJob, McpOAuthDeviceAuthorizationJobId,
    McpOAuthDeviceAuthorizationJobState, McpOAuthGrantPolicy, McpOAuthGrantType, McpOAuthMetadata,
    McpOAuthMetadataInput, McpOAuthPkceAuthorizationJob, McpOAuthPkceAuthorizationJobId,
    McpOAuthPkceAuthorizationJobInput, McpOAuthPkceAuthorizationJobState, McpOAuthRegistration,
    McpOAuthRegistrationInput, McpOAuthTokenBinding, McpOAuthTokenBindingInput,
    McpOAuthTokenMaterial, McpOperatorAction, McpOperatorOAuthRegistrationSummary,
    McpOperatorReasonCode, McpOperatorServerRuntimeState, McpPkceAuthorizationReasonCode,
    McpReadOnlyMode, McpReadinessReasonCode, McpRegistryCandidate, McpRegistryCandidateId,
    McpRegistryCandidateInput, McpRegistryCandidateState, McpRegistryDraft, McpRegistryDraftInput,
    McpRegistryReasonCode, McpServerCheckEvidence, McpServerEnabledOverride, McpServerId,
    McpServerOperatorSnapshot, McpServerReadinessState, McpSseReasonCode, McpSseSessionState,
    McpTransport,
};
pub use memory::{
    derive_memory_deposition_duplicate_key, derive_memory_deposition_duplicate_key_v2,
    derive_memory_deposition_duplicate_key_v3, evaluate_memory_archivist_threshold,
    external_scope_matches, memory_vector_source_digest, validate_external_scope,
    MemoryArchivistMode, MemoryArchivistPageCommit, MemoryArchivistPageCommitOutcome,
    MemoryArchivistPageItem, MemoryArchivistPreset, MemoryArchivistProgress,
    MemoryArchivistThresholdEvaluation, MemoryArchivistThresholdInput,
    MemoryArchivistThresholdOutcome, MemoryArchivistThresholds, MemoryArchivistTrigger,
    MemoryArchivistWindowMetrics, MemoryAuthorityLevel, MemoryDepositionAdmission,
    MemoryDepositionAdmissionReceipt, MemoryDepositionCandidate, MemoryDepositionCandidateId,
    MemoryDepositionDecision, MemoryDepositionDegradedReason, MemoryDepositionKind,
    MemoryDepositionPolicy, MemoryDepositionRunId, MemoryDepositionRunSummary,
    MemoryDepositionSkipReason, MemoryDepositionSource, MemoryDepositionState, MemoryEvidenceChunk,
    MemoryEvidenceChunkId, MemoryEvidenceIngestBatch, MemoryEvidenceIngestReceipt,
    MemoryEvidenceLifecycleState, MemoryEvidenceProvenance, MemoryEvidenceQuery,
    MemoryEvidenceRetrievalScope, MemoryEvidenceReviewState, MemoryEvidenceSourceKind,
    MemoryEvidenceSourceLink, MemoryFailureCategory, MemoryFtsBackfillStatus, MemoryId,
    MemoryImportanceRecord, MemoryImportanceReviewState, MemoryImportanceSignal,
    MemoryImportanceSource, MemoryImportanceTag, MemoryQualityMetrics, MemoryQualitySnapshot,
    MemoryRecallAdapterPath, MemoryRecallDegradedReason, MemoryRecallDiagnostics,
    MemoryRecallExecutionStatus, MemoryRecallOutcome, MemoryRecallQuery, MemoryRecallReason,
    MemoryRecallResult, MemoryRecallScoreBreakdown, MemoryRecallStateRate,
    MemoryRecallZeroMatchBucket, MemoryRecord, MemoryRuntimeState, MemoryScope,
    MemoryVectorCandidate, MemoryVectorIndexScope, MemoryVectorIndexState,
    MemoryVectorQueryContext, MemoryZeroMatchBucketRate, VectorCandidateReadiness,
    MAX_EXTERNAL_SCOPE_BYTES,
};
pub use memory_recall::{
    MemoryIdentity, RecallCandidate, RecallCandidateBoosts, RecallChannel, RecallChannelBatch,
    RecallChannelDegradedReason, RecallChannelHit, RecallChannelRequest, RecallChannelScore,
    RecallDecisionReason, RecallFusionReasonCount, RecallFusionShadowReport, RecallGateOutput,
    RecallGatedCandidate, RecallProductionPath, RecallRolloutMode, RecallRolloutPolicy,
    RecallRuntimeDecisionReason, RecallScoringPolicyV1, RecallSelectionOutput,
    RecallSelectionPolicy, RAW_RECALL_CHANNEL_COUNT_MAX, RAW_RECALL_HIT_LIMIT_MAX,
    RAW_RECALL_HIT_LIMIT_MIN, RAW_RECALL_IDENTITY_LIMIT_MAX, RAW_RECALL_MATCHED_TERM_BYTE_LIMIT,
    RAW_RECALL_MATCHED_TERM_LIMIT, RECALL_FUSION_SHADOW_SCHEMA_REVISION,
    RECALL_NATIVE_SCORE_REVISION_V1, RECALL_RELEVANCE_MAX_MILLIS, RECALL_SCOPE_BOOST_MAX_MILLIS,
    RECALL_SCORING_REVISION_V1,
};
pub use model_reliability::{
    classify_recovery, deterministic_retry_delay_ms, ModelAttemptIdentity, ModelOutputEvidence,
    ModelReliabilityPolicy, RecoveryDisposition,
};
pub use ops_metrics::{
    AutonomyMetrics, HumanInteractionMetrics, LlmUsageMetrics, ManagedProgramMetrics,
    OpsMetricsFilter, OpsMetricsReport, PauseReasonBreakdown, ProviderModelUsageSummary,
    SkillVersionAttributionSummary, OPS_METRICS_SCHEMA_VERSION,
};
pub use policy::{
    ApprovalSemantics, PolicyDecision, PolicyDecisionOutcome, PromptGuardReasonCode,
    PromptGuardSourceKind, PromptGuardVerdict, PromptGuardVerdictOutcome, ToolApprovalMode,
    ToolPolicyRequest,
};
pub use policy_tool_approval::{
    canonical_json_digest, reject_reserved_approval_input_keys, session_program_family,
    validate_session_program_request, ConsumePolicyToolCommand, ContinuationFencingState,
    EphemeralStagingSpec, PersistedScopedContinuation, PolicyToolReplayInput, SealedToolBinding,
    StructuredApprovalContinuation, MAX_POLICY_TOOL_BINDING_BYTES, MAX_POLICY_TOOL_INPUT_BYTES,
    MAX_SCOPED_CONTINUATION_BYTES, POLICY_TOOL_ONCE_REASON_CODE, POLICY_TOOL_SESSION_REASON_CODE,
    RESERVED_APPROVAL_INPUT_KEYS,
};
pub use policy_tool_workspace::{
    POLICY_TOOL_WORKSPACE_SESSION_POLICY_REVISION, POLICY_TOOL_WORKSPACE_SESSION_REASON_CODE,
};
pub use profile::{
    ProfileFact, ProfileFactId, ProfileFactKind, ProfileFactScope, ProfileFactState,
};
pub use program::{
    PreConfirmLinkSpec, ProgramAsyncWakeupMode, ProgramContractSpec, ProgramEnvelopeMode,
    ProgramOutcome, ProgramRegistration, ProgramRegistryDiagnostic, ProgramRegistrySnapshot,
    ProgramSubcommandClass, ProgramTraceEnvSpec, ProgramWriteLockScope, DEFAULT_ACTION_ID_DOMAIN,
    DEFAULT_ACTIVE_LINK_DIR, DEFAULT_MAX_AUTO_RESUME_PER_SESSION, DEFAULT_MAX_CONCURRENT_WRITES,
    DEFAULT_PENDING_LINK_DIR, DEFAULT_PROGRAM_OUTPUT_INLINE_BUDGET_BYTES,
    DEFAULT_PROGRAM_OUTPUT_OFFLOAD_MAX_BYTES, MAX_AUTO_RESUME_PER_SESSION, MAX_CONCURRENT_WRITES,
    SHELL_OFFLOAD_OUTPUT_MAX_BYTES,
};
pub use program_run::*;
pub use provider_error::NormalizedProviderError;
pub use provider_profile::{
    ProviderApiFormat, ProviderAuthSource, ProviderCheckEvidence, ProviderCheckEvidenceInput,
    ProviderCheckStatus, ProviderEndpointPosture, ProviderFamily, ProviderModelDescriptor,
    ProviderProfile, ProviderProfileId, ProviderProfileName, ProviderProfileReadinessState,
    ProviderProfileReasonCode,
};
pub use readiness::{ReadinessCheckCategory, ReadinessSideEffectMode, ReadinessState};
pub use readonly_git_protocol::{
    decode_readonly_git_query, is_sensitive_workspace_path, validate_readonly_git_path,
    validate_readonly_git_ref, ReadonlyGitDiffScope, ReadonlyGitQueryOutput, ReadonlyGitQueryWire,
    READONLY_GIT_QUERY_REVISION, READONLY_GIT_WIRE_LIMIT,
};
pub use runtime_event::{
    ApprovalRememberedDecisionAppliedPayload, ApprovalRememberedDecisionRejectedPayload,
    ApprovalRequiredPayload, ApprovalResolvedPayload, AssistantDeltaPayload,
    AssistantThinkingDeltaPayload, AssistantTurnCompletedPayload, AssistantTurnFailedPayload,
    AssistantTurnInterruptedPayload, BackgroundJobCompletedPayload, BackgroundJobScheduledPayload,
    BackgroundJobStartedPayload, BudgetChargedPayload, CalibrationObservationDegradedPayload,
    ChannelPromptEvidenceRecordedPayload, ContextFinalGuardEvaluatedPayload,
    ContextSignalEmittedPayload, DraftFollowUpResumeApprovalEscalatedPayload,
    DraftFollowUpResumeBlockedPayload, DraftFollowUpResumeCreatedPayload,
    GatewayIngressReceivedPayload, KnowledgeRetrievalBackendEvidence,
    KnowledgeRetrievalCompletedPayload, MemoryRecallCitationPayload, ModelCallCompletedPayload,
    ModelCallStartedPayload, ModelFallbackSelectedPayload, ModelRetryScheduledPayload,
    PolicyDecisionRecordedPayload, PromptGuardVerdictRecordedPayload, ProviderClientRebuiltPayload,
    ProviderCostEstimatedPayload, ProviderErrorClassifiedPayload, ProviderUsageRecordedPayload,
    ReactiveRetryAttemptRecordedPayload, RuntimeEventId, RuntimeEventKind, RuntimeEventRecord,
    SandboxProfileSelectedPayload, SessionInterruptedPayload, SessionResumedPayload,
    SessionSkillMutationEventPayload, SessionSkillStateRestoredPayload, ShellRunFinishedPayload,
    ShellRunProgressPayload, ShellRunStartedPayload, SkillContextAttachedPayload,
    SkillContextSkippedPayload, SkillDiscoveryEventPayload, SkillPromptIndexMeasuredPayload,
    SkillProposalEventPayload, TaskStateChangedPayload, ToolCallCompletedPayload,
    ToolCallRequestedPayload, ToolCallStartedPayload, TurnCancelledPayload,
    UserPromptSubmittedPayload,
};
pub use sandbox::{SandboxCapability, SandboxProfile};
pub use sandbox_plan::{
    CapabilitySet, EnvironmentPolicy, ExecutionIdentity, MountAccess, MountRule, NetworkMode,
    PlatformResourceIdentity, ProcessPolicy, ResourceBinding, ResourceIdentity, ResourceLimits,
    SandboxControl, SandboxExecutionPlan, SandboxExecutionPlanInput, SandboxRequestIdentity,
    DEFAULT_SHELL_CANCEL_WAIT_SECS, MAX_PROCESS_SESSION_TTL_SECONDS, MAX_SHELL_CANCEL_WAIT_SECS,
    SHELL_DEFAULT_TIMEOUT_SECS, SHELL_MAX_TIMEOUT_SECS,
};
pub use sandbox_runtime::{
    ActivationBinding, BackendFinding, BackendGeneration, BackendHealth, BoundedStdioExchange,
    BoundedStdioReply, LeaseNonce, LeaseOwnerToken, PreparedEvidenceRecord,
    PreparedResourceBinding, PreparedSandboxEvidence, ProcessSessionHandle, ProcessSessionId,
    ReconcileOutcome, ReconcileRequest, SandboxArtifactIdentity, SandboxAttestation,
    SandboxErrorCode, SandboxExecRequest, SandboxExecResult, SandboxLease, SandboxLeaseId,
    SandboxLeaseState, SandboxPrepareRequest, SandboxProbeRequest, SandboxRuntimeError,
    SandboxStartupReconcileReport, SandboxStartupReconcileRequest, SandboxTermination,
    StartupClaimDisposition, StartupClaimOutcome, StartupRecoveryEntry,
    MAX_STARTUP_RECONCILE_ENTRIES,
};
pub use scheduler::{
    classify_scheduler_fence_miss, evaluate_expired_lease_recovery,
    evaluate_expired_maintenance_recovery, normalize_schedule_timezone, validate_five_field_cron,
    validate_schedule_timezone, validate_scheduler_claim_bounds, BackgroundJobExecutionRecord,
    ExpiredLeaseRecoveryDecision, ExpiredLeaseRecoveryInput, MaintenanceExpiredRecoveryDecision,
    SchedulerClaim, SchedulerClaimOutcome, SchedulerEffectIdempotency, SchedulerExecutionState,
    SchedulerFailureClass, SchedulerMutationOutcome, SchedulerOperationResultCode,
    SchedulerOperatorAction, SchedulerRecoveryReasonCode, SchedulerRetryDisposition,
    SchedulerWorkKind, SchedulerWorkRef,
};
pub use security::{
    evaluate_role_risk_scope_matrix, ApprovalMatrixVerdict, ApprovalMode, ApprovalScope,
    ApprovalSubjectRole, ApproverAuthorityLevel, BackendKind, ElevatedOperationKind, ExecutionMode,
    ExecutionOrigin, ProcessOperationKind, RiskAssessment, RiskClass,
};
pub use semantic_fold::{
    resolve_semantic_fold_runtime, SanitizedFactSeed, SanitizedReferenceSeed, SemanticCostState,
    SemanticDataClass, SemanticFactClassification, SemanticFoldAttemptState,
    SemanticFoldBreakerReason, SemanticFoldBreakerRecord, SemanticFoldBreakerState,
    SemanticFoldContractError, SemanticFoldFallbackReason, SemanticFoldPolicy,
    SemanticFoldRuntimeConfig, SemanticFoldRuntimeDecision, SemanticFoldRuntimeInput,
    SemanticFoldRuntimeMode, SemanticOutboundEvidence, SemanticPolicyDecision, SemanticRenderInput,
    SemanticRenderOutput, SemanticRouteAllowlistEntry, SemanticRouteIdentity,
    SEMANTIC_RENDER_SCHEMA_REVISION,
};
pub use session::{SessionAuthorityRestriction, SessionId, SessionLifecycleState, SessionRecord};
pub use skill_candidate::{
    SkillCandidate, SkillCandidateContentBlock, SkillCandidateId, SkillCandidateReviewDecision,
    SkillCandidateRiskLabel, SkillCandidateSourceKind, SkillCandidateSourceLink,
    SkillCandidateState,
};
pub use skill_catalog::{
    catalog_reason_from_lifecycle, catalog_reason_from_package_readiness,
    evaluate_skill_availability, SkillActionReasonCode, SkillAuthoringBudgetPosture,
    SkillAuthoringIssueCode, SkillAuthoringPosture, SkillAuthoringRequirementKind,
    SkillAuthoringSeverity, SkillAuthoringSimulationPosture, SkillAuthoringSourceKind,
    SkillAuthoringWouldRequireKind, SkillAvailability, SkillAvailabilityEvaluation,
    SkillAvailabilityEvaluationInput, SkillCatalogEntryIdentity, SkillDailyPlanMode,
    SkillReasonCode, SkillRecommendationPosture,
};
pub use skill_effectiveness::{
    attribute_skill_terminal_outcome, evaluate_skill_effectiveness, validate_skill_feedback_signal,
    RecordSkillFeedbackSignalRequest, SkillEffectivenessContractError,
    SkillEffectivenessEvaluation, SkillEffectivenessEvaluationInput,
    SkillEffectivenessFeedbackSnapshot, SkillEffectivenessPosture, SkillEffectivenessSnapshotInput,
    SkillFeedbackEvidence, SkillFeedbackReasonCount, SkillFeedbackSignalKind,
    SkillOutcomeAttribution, SkillTerminalOutcome, ValidatedSkillFeedbackSignal,
    MAX_SKILL_FEEDBACK_IDEMPOTENCY_KEY_BYTES, MAX_SKILL_FEEDBACK_IDENTIFIER_BYTES,
    MAX_SKILL_FEEDBACK_NEGATIVE_EVIDENCE, MAX_SKILL_FEEDBACK_POSITIVE_EVIDENCE,
    MAX_SKILL_FEEDBACK_REASON_HISTOGRAM,
};
pub use skill_eval::{
    compare_eval_baseline, evaluate_case_assertions, extract_strict_json_object,
    sanitize_failure_reason, SkillEvalAssertion, SkillEvalAssertionOutcome, SkillEvalBaselineDiff,
    SkillEvalCaseInput, SkillEvalCaseResult, SkillEvalMode, SkillEvalModelIdentity,
    SkillEvalReport, SkillEvalSkillSummary, SkillEvalSummary, MAX_SKILL_EVAL_FAILURE_REASON_BYTES,
    SKILL_EVAL_SCHEMA_VERSION,
};
pub use skill_lifecycle::{
    SkillFilesystemProvenance, SkillFilesystemProvenanceKind, SkillLifecycleReadinessReasonCode,
    SkillRegistryEntry, SkillRegistryEntryId, SkillRegistryEntryState, SkillVersion,
    SkillVersionEffectiveness, SkillVersionId, SkillVersionRolloutState,
};
pub use stewardship::{
    scheduled_action_identity, scheduled_action_uuid, FollowUpTask, FollowUpTaskId,
    FollowUpTaskState, GoalMemoryLink, GoalMemoryLinkId, GoalMemoryLinkKind,
    ScheduleAuthorizationSnapshot, ScheduleIntent, ScheduleIntentId, ScheduleIntentRecurrence,
    ScheduleIntentReviewState, ScheduleIntentState, ScheduleIntentTargetAction,
    ScheduleMissedRunPolicy, ScheduleRetryPolicy, ScheduleRunPreview, ScheduleRunReasonCode,
    ScheduledActionState, ScheduledAutomationExecutionRecord, ScheduledAutomationRun,
    ScheduledAutomationRunId, ScheduledAutomationRunKind, ScheduledAutomationRunState,
    SchedulerGatePolicy, SchedulerGateReason, StewardshipGoal, StewardshipGoalId,
    StewardshipGoalState, WatchTrigger, WatchTriggerId, WatchTriggerKind, WatchTriggerState,
};
pub use subagent::{
    SubagentPreset, SubagentResourceLimit, SubagentResult, SubagentState,
    SUBAGENT_PARENT_TOOL_PREFIX, SUBAGENT_READONLY_TOOLS, SUBAGENT_WEB_RESEARCH_TOOLS,
};
pub use task::{
    DelegatedTaskPlanDecision, DelegatedTaskPlanId, DelegatedTaskPlanRecord,
    DelegatedTaskPlanState, DelegatedTaskScope, TaskGraphEdge, TaskGraphEdgeId,
    TaskGraphPropagationPolicy, TaskGraphReasonCode, TaskId, TaskLifecycleState, TaskRecord,
    TaskRelationshipKind,
};
pub use task_event::{
    TaskCreatedPayload, TaskEventId, TaskEventKind, TaskEventRecord, TaskTransitionedPayload,
};
pub use tool_call::{
    suggested_exact_tool_names, ToolCallId, ToolCallLifecycleState, ToolCallRecord,
    ToolOutputCompactionEvidence, ToolOutputCompactionRule, ToolOutputReductionTier,
    ToolRuntimeContractKind, ToolRuntimeMatrixRow, ToolRuntimeOutcome,
    SUGGESTED_EXACT_NAME_LIST_CAP, UNKNOWN_OR_INVISIBLE_TOOL_RETRY_BUDGET,
    VISIBLE_TOOL_NAME_LIST_CAP,
};
pub use tool_name_projection::{
    EffectiveToolNamePolicy, ToolNameMapping, ToolNamePolicy, ToolNameProjectionSnapshot,
    ToolNameResolution, ToolNameResolutionDisposition, PROVIDER_SAFE_TOOL_NAME_ALGORITHM_VERSION,
};
pub use tool_registry::{
    normalize_mcp_mutation_scope, normalize_mcp_network_scope, ExecutableSourceKind,
    ExecutableSourceReasonCode, ExecutableSourceState, McpToolGrant, McpToolRiskClass,
    ToolAvailability, ToolBackend, ToolCategory, ToolExecutionMode, ToolInputField,
    ToolInputSchema, ToolPermissionLevel, ToolRiskClass, ToolScope, ToolSource, ToolSpec,
};
pub use transcript::{TranscriptItem, TranscriptItemRole};

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct WorkspaceId(pub String);

mod workspace;
pub use workspace::*;
mod workspace_file;
pub use workspace_file::*;
mod repository;
pub use repository::*;
mod session_workspace;
pub use session_workspace::*;

mod history;
pub mod mobile_access;
pub use history::*;
mod knowledge_feedback;
pub use knowledge_feedback::*;
mod team_audit;
pub use team_audit::*;
mod team_quotas;
pub use team_quotas::*;

mod credential_redaction;
pub use credential_redaction::{
    redact_credential_text, redact_metadata_text, redact_presigned_urls,
    redact_presigned_urls_bytes,
};
