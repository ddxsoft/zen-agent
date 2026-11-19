mod app;
mod autonomy;
mod channel;
mod compatibility;
pub mod document_delivery;
pub mod ecosystem;
mod extensions;
mod external_source_trust;
mod history;
mod hook;
mod knowledge;
pub mod team_auth;
pub mod team_execution;
pub mod team_tokens;
pub mod team_iam;
mod team_audit;
mod team_approval_cards;
pub mod team_resources;
pub mod team_retrieval;
pub mod workspace;
pub use knowledge::KnowledgeFeedbackService;
pub use knowledge::RuntimeKnowledgeFeedbackDeps;
pub use knowledge::{KnowledgeTrackingDiagnostics, KnowledgeUseTracker};
mod learning;
mod mcp;
mod memory;
pub use memory::semantic::{
    calibrate_semantic_score, semantic_scoring_policy, SemanticMemoryIndex, SemanticRecallPolicy,
};
pub use memory::semantic::{frozen_semantic_calibration, RuntimeSemanticMemoryDeps};
pub use memory::semantic::{SemanticBuildStatus, SemanticIndexBuilder};
mod provider_check;
mod provider_profile;
pub mod readiness;
mod retrieval;
#[doc(hidden)]
pub mod retrieval_test_support;
pub mod sandbox_execution;
mod scheduler;
mod maintenance;
pub use maintenance::service::RuntimeMaintenanceDeps;
mod service_shell;
mod session;
mod shared;
mod stewardship;
mod task;

use std::path::PathBuf;
use zen_agent_adapters::StaticCompatibilityCatalog;
use zen_agent_core::bootstrap_workspace;
pub use zen_agent_domain::KnowledgeRetrievalCompletedPayload;
use zen_agent_domain::WorkspaceId;

#[doc(hidden)]
pub fn resolve_context_evidence_for_test(
    events: &[zen_agent_domain::RuntimeEventRecord],
) -> Option<zen_agent_domain::ResolvedContextControlEvidence> {
    session::snapshot::resolve_latest_context_control_evidence(events)
}

#[doc(hidden)]
pub use app::calibration_rollout::{
    resolve_calibration_runtime, AttemptCalibration, CalibrationBucketStatus,
    CalibrationRuntimeDecision, ResolvedAttemptCalibration,
};

pub use session::workflow::replay::project_transcript;
#[doc(hidden)]
pub use session::workflow::calibration::{
    observe_prepared_calibration, prepare_calibration_usage, CalibrationObservationOutcome,
    CalibrationUsagePreparation,
};

#[doc(hidden)]
pub use session::workflow::frontier_commit::{
    commit_frontier_with_recompute as commit_frontier_with_recompute_for_test,
    FrontierCommitAttempt, FrontierCommitCoordinatorDecision, FrontierCommitCoordinatorEvidence,
    FrontierCommitCoordinatorInput, FrontierConflictRecomputeStep,
};
#[doc(hidden)]
pub use session::workflow::frontier_store_breaker::{
    apply_frontier_store_observation as apply_frontier_store_observation_for_test,
    plan_frontier_store_attempt as plan_frontier_store_attempt_for_test, FrontierStoreAttemptPlan,
    FrontierStoreObservation,
};

#[doc(hidden)]
pub use crate::session::context_planning::candidate::{
    context_candidates_from_messages_for_test, context_candidates_from_sections_for_test,
    context_candidates_from_tools_for_test,
    context_candidates_from_tools_with_active_names_for_test, context_source_render_rank_for_test,
    ContextCandidateSectionTestInput,
};
pub use crate::session::context_planning::estimator::ContextUnitEstimate;
#[doc(hidden)]
pub use crate::session::context_planning::estimator::{
    calibrate_optional_candidate_units, CalibratedContextUnitEstimator, ContextUnitEstimator,
};
pub use crate::session::context_planning::planner::plan_context;
pub use crate::session::context_planning::renderer::{
    remeasure_context_plan_for_test, render_context_plan, ContextPlanRemeasurementTestSnapshot,
};

#[doc(hidden)]
pub struct ProviderAttemptPreparationTestInput {
    pub messages: Vec<zen_agent_domain::ModelMessage>,
    pub tools: Vec<zen_agent_domain::ToolSpec>,
    pub route: zen_agent_ports::ModelRouteDescriptor,
    pub tool_name_policy: zen_agent_domain::EffectiveToolNamePolicy,
    pub mode: zen_agent_domain::ContextPlanningRuntimeMode,
    pub pipeline_enabled: bool,
    pub policy_max_context_units: Option<u32>,
}

#[doc(hidden)]
pub struct ProviderAttemptPreparationTestSnapshot {
    pub request: zen_agent_domain::ChatCompletionRequest,
    pub canonical_tools: Vec<zen_agent_domain::ToolSpec>,
    pub tool_name_projection: zen_agent_domain::ToolNameProjectionSnapshot,
    pub request_source: zen_agent_domain::ContextPlanningRuntimeMode,
    pub shadow_state: &'static str,
    pub estimated_input_units: u32,
    pub hard_input_limit_units: u32,
    pub guard_state: &'static str,
}

impl std::fmt::Debug for ProviderAttemptPreparationTestSnapshot {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("ProviderAttemptPreparationTestSnapshot")
            .field("request_source", &self.request_source.canonical_name())
            .field("shadow_state", &self.shadow_state)
            .field("estimated_input_units", &self.estimated_input_units)
            .field("hard_input_limit_units", &self.hard_input_limit_units)
            .field("guard_state", &self.guard_state)
            .finish()
    }
}

#[doc(hidden)]
pub struct ProviderAttemptPreparationTestError {
    pub kind: String,
    pub message: String,
}

impl std::fmt::Debug for ProviderAttemptPreparationTestError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("ProviderAttemptPreparationTestError")
            .field("kind", &self.kind)
            .finish()
    }
}

#[doc(hidden)]
pub struct ProjectedProviderToolRequestTestSnapshot {
    pub request: zen_agent_domain::ChatCompletionRequest,
    pub canonical_tools: Vec<zen_agent_domain::ToolSpec>,
    pub projection: zen_agent_domain::ToolNameProjectionSnapshot,
}

#[doc(hidden)]
pub fn project_legacy_provider_request_for_test(
    messages: &[zen_agent_domain::ModelMessage],
    tools: &[zen_agent_domain::ToolSpec],
    policy: zen_agent_domain::EffectiveToolNamePolicy,
) -> anyhow::Result<ProjectedProviderToolRequestTestSnapshot> {
    let request =
        crate::session::context_planning::preparation::build_legacy_model_request(messages, tools);
    let projected =
        crate::app::services::provider_tool_names::prepare_provider_tool_request(request, policy)?;
    Ok(ProjectedProviderToolRequestTestSnapshot {
        request: projected.request,
        canonical_tools: projected.canonical_tools,
        projection: projected.projection,
    })
}

struct NoopProviderAttemptReduction;

#[async_trait::async_trait]
impl crate::session::context_planning::preparation::ProviderAttemptReductionPort
    for NoopProviderAttemptReduction
{
    async fn reduce_planned_attempt(
        &self,
        _plan: &zen_agent_domain::PromptAssemblyPlan,
        request: zen_agent_domain::ChatCompletionRequest,
        _envelope: &zen_agent_domain::ContextBudgetEnvelope,
    ) -> anyhow::Result<crate::session::context_planning::preparation::ProviderAttemptReductionResult>
    {
        Ok(
            crate::session::context_planning::preparation::ProviderAttemptReductionResult {
                request,
                remaining_reducible_stage_count: 0,
                degraded_stage_count: 0,
            },
        )
    }
}

#[doc(hidden)]
pub async fn prepare_provider_attempt_for_test(
    input: ProviderAttemptPreparationTestInput,
) -> std::result::Result<ProviderAttemptPreparationTestSnapshot, ProviderAttemptPreparationTestError>
{
    let mut policy = zen_agent_domain::ContextBudgetPolicy::legacy_default();
    policy.max_context_units = input.policy_max_context_units;
    policy.global_context_planner_shadow_enabled =
        input.mode == zen_agent_domain::ContextPlanningRuntimeMode::Shadow;
    let mut seed =
        crate::session::context_planning::candidate::seed_from_prompt_sections_and_messages(
            &[],
            &input.messages,
            &policy,
            &crate::session::context_planning::estimator::CharFallbackContextUnitEstimator,
        );
    seed.mode = input.mode;
    seed.pipeline_enabled = input.pipeline_enabled;
    let result = crate::session::context_planning::preparation::prepare_provider_attempt(
        crate::session::context_planning::preparation::ProviderAttemptPreparationInput {
            seed: &seed,
            legacy_messages: &input.messages,
            canonical_tools: &input.tools,
            route: &input.route,
            tool_name_policy: input.tool_name_policy,
            mode: input.mode,
            pipeline_enabled: input.pipeline_enabled,
            calibration: crate::AttemptCalibration::Cold {
                reason: zen_agent_domain::CalibrationRuntimeDecisionReason::DiagnosticsOnly,
            },
        },
        &NoopProviderAttemptReduction,
    )
    .await
    .map_err(|error| {
        let kind = error
            .downcast_ref::<
                crate::session::context_planning::preparation::ProviderAttemptPreparationError,
            >()
            .map(|error| error.kind())
            .unwrap_or("preparation_failed")
            .to_owned();
        ProviderAttemptPreparationTestError {
            kind,
            message: error.to_string(),
        }
    })?;
    Ok(ProviderAttemptPreparationTestSnapshot {
        request: result.request,
        canonical_tools: result.canonical_tools,
        tool_name_projection: result.tool_name_projection,
        request_source: result.request_source,
        shadow_state: result.shadow_trace.state.canonical_name(),
        estimated_input_units: result.estimate.total_input_units,
        hard_input_limit_units: result.envelope.hard_input_limit_units,
        guard_state: result.guard_decision.state.canonical_name(),
    })
}

pub fn estimate_request_units_for_test(
    request: &zen_agent_domain::ChatCompletionRequest,
    protocol_overhead_units: u32,
) -> ContextUnitEstimate {
    use crate::session::context_planning::estimator::ContextUnitEstimator;
    crate::session::context_planning::estimator::CharFallbackContextUnitEstimator
        .estimate_request(request, protocol_overhead_units)
}

pub fn estimate_text_units_for_test(text: &str) -> u32 {
    use crate::session::context_planning::estimator::ContextUnitEstimator;
    crate::session::context_planning::estimator::CharFallbackContextUnitEstimator
        .estimate_text(text)
}

pub fn upper_bound_units_for_bytes_for_test(utf8_bytes: usize) -> u32 {
    use crate::session::context_planning::estimator::ContextUnitEstimator;
    crate::session::context_planning::estimator::CharFallbackContextUnitEstimator
        .upper_bound_for_bytes(utf8_bytes)
}

pub fn estimate_messages_units_for_test(messages: &[zen_agent_domain::ModelMessage]) -> u32 {
    use crate::session::context_planning::estimator::ContextUnitEstimator;
    let request = zen_agent_domain::ChatCompletionRequest {
        messages: messages.to_vec(),
        tools: Vec::new(),
    };
    crate::session::context_planning::estimator::CharFallbackContextUnitEstimator
        .estimate_request(&request, 0)
        .message_units
}

pub use app::composition::boundaries::model::load_model_loop_events_from_store_for_test;
pub use app::composition::{RuntimeArchitectureSnapshot, RuntimeOptionsSnapshot};
#[doc(hidden)]
pub use app::constrained_process_descriptor::{
    constrained_process_tool_spec_for_test,
    ConstrainedProcessBuildContext as ConstrainedProcessBuildContextForTest,
    ConstrainedProcessDescriptor as ConstrainedProcessDescriptorForTest,
    ConstrainedProcessDescriptorRegistration as ConstrainedProcessDescriptorRegistrationForTest,
    PreparedConstrainedProcess as PreparedConstrainedProcessForTest,
};
pub use app::core_types::{ProviderCostEstimate, ProviderCostEstimateRequest};
#[doc(hidden)]
pub use app::core_types::{
    ProviderCostEstimate as ProviderCostEstimateForTest,
    ProviderCostEstimator as ProviderCostEstimatorForTest,
};
pub use app::recall_rollout::{
    resolve_recall_runtime_decision, RecallProductionPath, RecallRuntimeDecision,
    RecallRuntimeDecisionReason, RECALL_PROMOTION_CORPUS_DIGEST, RECALL_PROMOTION_POLICY_DIGEST,
    RECALL_PROMOTION_RESULT_DIGEST,
};
pub use app::runtime::ZenAgentApp;
pub use app::runtime_builder::{
    KnowledgeOperatorCatalogInput, KnowledgeOperatorSourceInput, RuntimeBuilder,
    RuntimeDependencyConfig, RuntimeKnowledgeDeps, RuntimeKnowledgeOperatorDeps,
    RuntimeSessionSkillDeps, RuntimeWebRetrievalDeps, SandboxRuntimeBootstrapConfig,
};
pub use app::services::knowledge::{
    KnowledgeBackendDescriptorSnapshot, KnowledgeBackendOperatorSnapshot, KnowledgeCheckSnapshot,
    KnowledgeListSnapshot, KnowledgeOperatorSearchRequest, KnowledgeReadinessSnapshot,
    KnowledgeSearchResponse, KnowledgeServiceError, KnowledgeServiceErrorKind,
};
pub use app::services::memory::{
    build_hybrid_recall_gate_decision as build_hybrid_recall_gate_decision_for_test,
    HybridRecallGateDecision, HybridRecallGateInput, HybridRecallTriageEvidenceInput,
    MemoryQualityStoreCounts,
};
pub use app::services::model_loop_context::{
    ensure_tool_loop_active_chain as ensure_tool_loop_active_chain_for_test,
    run_bounded_frontier as run_tool_loop_bounded_frontier_for_test,
};
pub use app::test_support::{
    build_http_mcp_operator_service_for_test, build_runtime_mcp_operator_service_for_test,
    build_skill_package_catalog_service_for_test, build_sse_mcp_operator_service_for_test,
    combined_system_message_content, http_mcp_trust_policy_for_test, sse_mcp_trust_policy_for_test,
    stdio_mcp_trust_policy_for_test, submit_prompt_and_wait_for_terminal,
    AutonomyAuditWriteFailingTestAppService, FaultInjectingAutonomyStore,
    FaultInjectingMemoryStore, FaultInjectingProfileFactStore, FullHistorySpyMode,
    MemoryAwareRecordingApp, MemoryAwareZenAgentApp, ProfileRecallFailingTestAppService,
    ProjectionReadSpyRuntimeEventStore, ProjectionReadTestAppService, RecallFailingTestAppService,
    ReplayReadSpySnapshot, RuntimeTestBuilder, RuntimeTestContext, SkillPackageCatalogService,
    WriteFailingTestAppService,
};
pub use app::wiring::{
    build_sqlite_zen_agent_app, build_sqlite_zen_agent_app_with_database_url,
    build_sqlite_zen_agent_app_with_database_url_and_chat_model,
    build_sqlite_zen_agent_app_with_database_url_workspace_root_and_chat_model,
    build_sqlite_zen_agent_app_with_database_url_workspace_root_chat_model_and_extension_catalog,
    build_sqlite_zen_agent_app_with_session_tool_budget,
    build_sqlite_zen_agent_app_with_workspace_root, ConfiguredSqliteZenAgentApp,
    ConfiguredSqliteZenAgentAppWithCatalog, SqliteZenAgentApp,
};
pub use autonomy::api::{AutonomyDecisionRequest, GrantDelegationScopeRequest};
pub use autonomy::snapshot::{
    AutonomyAuditEventSnapshot, AutonomyDecisionSnapshot, AutonomyLevelSnapshot,
    DelegationScopeSnapshot,
};
pub use channel::api::{
    ChannelBindingReviewRequest, ChannelIngressRequest, ChannelIngressResult, ChannelPairingAction,
    ConfigureChannelImControlsRequest, ConfigureChannelPairingRequest,
    FeishuCallbackIngressRequest, FeishuCallbackIngressResult, FeishuTransportCheckRequest,
    GatewaySubmitPromptResult, SubmitChannelPairingRequest,
};
pub use channel::ingress_facade::{
    validate_submit_ingress_request, GatewayIngressRequest, IngressField, IngressKind,
    SubmitIngressRequest, SubmitIngressResult, SubmitIngressValidationError,
    ValidatedSubmitIngressRequest,
};
pub use channel::service::SubmitIngressError;
pub use channel::snapshot::build_channel_pairing_snapshot;
pub use channel::snapshot::{
    ChannelBindingDecisionSnapshot, ChannelControlSnapshot, ChannelDeliveryAttemptSnapshot,
    ChannelDeliveryTickResult, ChannelIdentityBindingSnapshot, ChannelIngressDiagnosticSnapshot,
    ChannelPairingSnapshot, ChannelPromptEvidenceSnapshot, ChannelSnapshot,
    ChannelThreadBindingSnapshot, ChannelTraceListItemSnapshot, ChannelTraceSnapshot,
    ChannelTransportPollSnapshot, ChannelTransportTestSnapshot, FeishuProductionConfigSnapshot,
    FeishuTransportCheckSnapshot, QueuedChannelDeliverySnapshot,
};
pub use channel::workflow::stream::{
    run_channel_stream_supervisor, ChannelStreamSupervisorConfig, ChannelStreamSupervisorInput,
    ChannelStreamSupervisorOutcome,
};
pub use channel::workflow::trace::{
    create_or_recover_channel_trace, inspect_channel_trace_snapshot, ChannelTraceContext,
};
pub use compatibility::{
    CompatibilityAppService, CompatibilityEntrySnapshot, CompatibilityMatrixSnapshot,
};
pub use extensions::catalog_projection::{
    assemble_skill_catalog_projection, skill_catalog_cache_key, ExplainSkillCatalogRequest,
    ListSkillCatalogRequest, SkillCatalogCacheLookup, SkillCatalogProjectionAssemblyInput,
    SkillCatalogProjectionCache, SkillCatalogProjectionCacheKey,
};
pub use extensions::catalog_snapshot::{
    build_skill_catalog_entry_snapshot, build_skill_catalog_projection, sort_skill_catalog_entries,
    SkillCatalogDiagnosticsSummaryInput, SkillCatalogDiagnosticsSummarySnapshot,
    SkillCatalogEffectivenessSummaryInput, SkillCatalogEffectivenessSummarySnapshot,
    SkillCatalogEntryIdentityInput, SkillCatalogEntryIdentitySnapshot, SkillCatalogEntrySnapshot,
    SkillCatalogEntrySnapshotInput, SkillCatalogExplainSnapshot, SkillCatalogLifecycleSummaryInput,
    SkillCatalogLifecycleSummarySnapshot, SkillCatalogMetadataSourceRoot, SkillCatalogProjection,
    SkillCatalogReadinessSummaryInput, SkillCatalogReadinessSummarySnapshot,
    SkillCatalogScopeMetadata, SkillCatalogScopeSnapshot, SkillCatalogSnapshotSafetyError,
    SkillCatalogSourceIdentityInput, SkillCatalogSourceIdentitySnapshot,
    SkillCatalogSourceScopeInput,
};
pub use extensions::lifecycle::ExecutableSourceRollbackEvidenceRequest;
pub use extensions::skill_attachment_evaluator::{
    derive_available_tool_names_and_toolsets, evaluate_lifecycle_skill_attachment,
    evaluate_skill_package_attachment, ResolvedSkillAttachment, SkillAttachmentDecision,
    SkillAttachmentPolicy, SkillRuntimeEnvironmentSnapshot, SkippedSkillAttachment,
};
pub use extensions::skill_authoring::{
    build_skill_authoring_check_snapshot, build_skill_authoring_dry_run_snapshot,
    validate_check_skill_package_request, validate_create_skill_package_request,
    validate_dry_run_skill_package_request, CheckSkillPackageRequest, CreateSkillPackageRequest,
    DryRunSkillPackageRequest, SkillAuthoringBlockSummaryInput, SkillAuthoringBlockSummarySnapshot,
    SkillAuthoringCheckSnapshot, SkillAuthoringCreateSnapshot, SkillAuthoringDryRunSnapshot,
    SkillAuthoringIssueCounts, SkillAuthoringIssueInput, SkillAuthoringIssueSnapshot,
    SkillAuthoringRequirementInput, SkillAuthoringRequirementSnapshot,
    SkillAuthoringSnapshotSafetyError, SkillAuthoringValidationError,
    SkillAuthoringWouldRequireInput, SkillAuthoringWouldRequireSnapshot,
    ValidatedCheckSkillPackageRequest, ValidatedCreateSkillPackageRequest,
    ValidatedDryRunSkillPackageRequest, MAX_SKILL_AUTHORING_CATEGORY_BYTES,
    MAX_SKILL_AUTHORING_DESCRIPTION_BYTES, MAX_SKILL_AUTHORING_NAME_BYTES,
    MAX_SKILL_AUTHORING_PROMPT_BYTES, MAX_SKILL_AUTHORING_TAGS, MAX_SKILL_AUTHORING_TAG_BYTES,
};
pub use extensions::skill_authoring_check::{check_skill_package_fresh, SkillAuthoringCheckError};
pub use extensions::skill_authoring_dry_run::{
    dry_run_skill_package_fresh, SkillAuthoringDryRunError,
};
pub use extensions::skill_authoring_service::{SkillAuthoringCreateError, SkillAuthoringService};
pub use extensions::skill_authoring_template::render_skill_package_template;
pub use extensions::skill_daily_plan::{
    build_focused_skill_daily_plan, build_recommended_skill_daily_plan,
    validate_preview_skill_daily_plan_request, PreviewSkillDailyPlanRequest,
    SkillDailyPlanSnapshot, SkillDailyPlanValidationError, ValidatedPreviewSkillDailyPlanRequest,
    ValidatedSkillDailyPlanIntent, DEFAULT_SKILL_DAILY_PLAN_LIMIT,
    MAX_SKILL_DAILY_PLAN_ACTIVE_NAMES, MAX_SKILL_DAILY_PLAN_LIMIT, MAX_SKILL_DAILY_PLAN_NAME_BYTES,
    MAX_SKILL_DAILY_PLAN_PROMPT_BYTES,
};
pub use extensions::skill_daily_plan_projection::{
    project_skill_daily_action_item, SkillDailyActionItem, SkillDailyActionItemInput,
    SkillDailyPlanSnapshotSafetyError,
};
pub use extensions::skill_daily_plan_service::{
    focused_plan_from_catalog, recommended_plan_from_snapshot, SkillDailyPlanError,
};
pub use knowledge::{
    normalize_knowledge_hits, KnowledgeAggregateDiagnostics, KnowledgeBackendDiagnostic,
    KnowledgeCoordinator, KnowledgeCoordinatorError, KnowledgeCoordinatorErrorKind,
    KnowledgeCoordinatorRequest, KnowledgeCoordinatorResult, KnowledgeHitPolicy,
    KnowledgeHitPolicyDecision, KnowledgeIdentitySelection, KnowledgeLatencyBucket,
    KnowledgeTrustTier,
};
pub use learning::skill_effectiveness::{
    AttachmentDecisionFact, AttributedSkill, AutomaticRecordingDisposition,
    ExplicitSkillFeedbackChoice, ExplicitSkillFeedbackError, ExplicitSkillFeedbackRequest,
    GetSkillEffectivenessFeedbackRequest, OutcomeAttributionSkipReason, RecommendationEmittedFact,
    SelectionSucceededFact, SkillEffectivenessFeedbackReadError, SkillEffectivenessLearningService,
    SkillFeedbackDiagnostic, SkillFeedbackDiagnosticKind, SkillFeedbackDiagnostics,
    SkillFeedbackFailureCategory, SkillFeedbackOperation, TerminalOutcomeFact,
    SKILL_FEEDBACK_DIAGNOSTIC_CAPACITY,
};
pub use scheduler::{
    SchedulerCancelRequest, SchedulerHealthReason, SchedulerHealthState, SchedulerLeaseState,
    SchedulerOperationSnapshot, SchedulerOperationsService, SchedulerProcessMetricsSnapshot,
    SchedulerQueueFilter, SchedulerQueueItemSnapshot, SchedulerQueueMetricsSnapshot,
    SchedulerRecoveryPreviewSnapshot, SchedulerRetryConfig, SchedulerRetryRequest,
    SchedulerRuntimeConfig, SchedulerRuntimeSnapshot, SchedulerShutdownOutcome,
    SchedulerStatusSnapshot, SchedulerSupervisor, SchedulerSupervisorHandle,
    SchedulerSupervisorSnapshotReader, SchedulerSupervisorStopSignal, SchedulerTickSummary,
    SchedulerWorkDetailSnapshot, SchedulerWorkerConfig, SchedulerWorkerKind,
    SchedulerWorkerRuntime, SchedulerWorkerSnapshot, SchedulerWorkerState,
    SchedulerWorkerStatusSnapshot,
};
pub use zen_agent_domain::SkillAuthoringPosture;

pub use extensions::session_skill_attachment::{
    AttachSessionSkillDirectRequest, DetachSessionSkillRequest, GetSessionSkillStateRequest,
    ResolveSkillAttachmentProposalDecision, ResolveSkillAttachmentProposalRequest,
    SessionSkillAttachmentServiceError, SessionSkillAttachmentServiceErrorKind,
    SessionSkillAttachmentSnapshot, SessionSkillMutationSnapshot, SessionSkillOperatorSource,
    SessionSkillPendingProposalSnapshot, SessionSkillStateSnapshot,
    MAX_SESSION_SKILL_MUTATION_SUMMARY_BYTES,
};
pub use extensions::session_skill_maintenance::{
    SessionSkillMaintenancePolicy, SessionSkillMaintenanceRunner, SessionSkillMaintenanceSnapshot,
};
pub use extensions::session_skill_metrics::{
    inspect_session_skill_metrics, SessionSkillMetricsInspector,
};
pub use extensions::skill_preview::{
    build_skill_preview_snapshot, project_skill_preview_budget, project_skill_preview_tool_json,
    PreviewSkillForSessionRequest, SessionSkillRecommendationRequest, SkillDiscoveryEvidenceRecord,
    SkillPreviewBuildError, SkillPreviewBuildInput, SkillPreviewContentIdentity,
    SkillPreviewDiagnostics, SkillPreviewExecutableSummary, SkillPreviewExecution,
    SkillPreviewLinkedFile, SkillPreviewMetadata, SkillPreviewNextAction,
    SkillPreviewOmittedCounts, SkillPreviewPosture, SkillPreviewProposalSummary,
    SkillPreviewServiceError, SkillPreviewServiceErrorKind, SkillPreviewSnapshot,
    SkillRecommendationExecution, ValidatedPreviewSkillForSessionRequest,
    MAX_SKILL_PREVIEW_DIAGNOSTICS, MAX_SKILL_PREVIEW_INTENT_BYTES, MAX_SKILL_PREVIEW_LINKED_FILES,
    MAX_SKILL_PREVIEW_RELATIVE_PATH_BYTES, MAX_SKILL_PREVIEW_REQUIREMENTS, MAX_SKILL_PREVIEW_TAGS,
    MAX_SKILL_PREVIEW_TAG_BYTES, MAX_SKILL_PREVIEW_TEXT_BYTES, MAX_SKILL_PREVIEW_TOOL_RESULT_BYTES,
};
pub use extensions::skill_prompt_renderer::{
    build_skill_index_entries, project_skill_authoring_render, render_available_skill_index,
    render_skill_context, SkillAuthoringRenderProjection, SkillIndexEntry,
    MAX_SKILL_DRY_RUN_RENDERED_BYTES,
};
pub use zen_agent_domain::{
    SkillAuthoringBudgetPosture, SkillAuthoringRequirementKind, SkillAuthoringSimulationPosture,
    SkillAuthoringWouldRequireKind,
};

pub use extensions::skill_recommendation::{
    evaluate_skill_recommendations, score_skill_recommendation_text,
    skill_effectiveness_adjustment, validate_recommend_skills_request, RecommendSkillsRequest,
    SkillRecommendationEntrySnapshot, SkillRecommendationOmittedCounts,
    SkillRecommendationSnapshot, SkillRecommendationTextScore, SkillRecommendationValidationError,
    ValidatedRecommendSkillsRequest, DEFAULT_SKILL_RECOMMENDATION_LIMIT,
    MAX_SKILL_RECOMMENDATION_LIMIT, MAX_SKILL_RECOMMENDATION_PROMPT_BYTES,
};
pub use extensions::snapshot::{
    ExtensionsCatalogSnapshot, GatewaySnapshot, McpRegistryApplyRequest, McpRegistryApplySnapshot,
    McpRegistryApproveRequest, McpRegistryCandidateSnapshot, McpRegistryDiscoverRequest,
    McpRegistryDiscoverSnapshot, McpRegistryDraftSnapshot, PluginSnapshot,
    RemoteCatalogEntryOperatorSnapshot, RemoteRegistryInstallReviewSnapshot,
    RemoteRegistryRefreshSnapshot, RemoteRegistrySourceOperatorSnapshot,
    RemoteRegistryStagedProposalSnapshot, SkillPackageReadinessPackageSnapshot,
    SkillPackageReadinessSnapshot, SkillSnapshot,
};
pub use external_source_trust::{
    build_external_source_trust_policy_snapshot, build_trust_readiness_source,
    ExternalSourceTrustPolicySnapshot, ExternalSourceTrustRequirement,
};
pub use hook::{
    build_hook_definition_snapshot, build_hook_diagnostics_snapshot, HookAppService,
    HookDefinitionAppSnapshot, HookDiagnosticsSnapshot,
};
pub use learning::snapshot::{
    ExperienceRecordSnapshot, LearningIntentRouteResultSnapshot, LearningIntentSnapshot,
    LearningIntentSourceSnapshot, ProfileFactSnapshot, SkillCandidateContentBlockSnapshot,
    SkillCandidateSnapshot, SkillCandidateSourceSnapshot, SkillLifecycleReadinessEntrySnapshot,
    SkillLifecycleReadinessSnapshot, SkillPackageExportSnapshot, SkillRegistryEntrySnapshot,
    SkillVersionSnapshot,
};
pub use mcp::authorization::{
    McpAuthorizationAppService, McpAuthorizationPollOperatorResult,
    McpAuthorizationRevokeOperatorResult, McpAuthorizationStartOperatorResult,
    McpAuthorizationStatusSnapshot, McpPkceAuthorizationStartOperatorResult, McpPkceCallbackInput,
};
pub use mcp::operator::{
    digest_mcp_config, McpOperatorConfigCatalogInput, McpOperatorConfigErrorInput,
    McpOperatorConfigInput,
};
pub use mcp::resource_read::{read_mcp_resource, ReadMcpResourceRequest};
pub use mcp::snapshot::{
    McpResourceReadOutcomeSnapshot, McpResourceReadSnapshot, McpRuntimeDiagnosticsSnapshot,
    McpServerDiagnosticsSnapshot, McpToolInvokeOutcomeSnapshot,
};
pub use memory::diagnostics::{
    MemoryDepositionDiagnosticsSnapshot, MemoryRecallToolDiagnosticsSnapshot,
};
pub use memory::privacy::{
    evaluate_embedding_query_privacy as evaluate_embedding_query_privacy_for_test,
    evaluate_memory_embedding_content_privacy as evaluate_memory_embedding_content_privacy_for_test,
    EmbeddingQueryPrivacyDecision, EmbeddingQueryPrivacyInput, MemoryEmbeddingContentPrivacyInput,
    MemoryEmbeddingContentSourceKind, MemoryEmbeddingPrivacyDecision,
};
pub use memory::snapshot::{MemoryEvidenceSnapshot, MemorySnapshot};
pub use memory::workflow::deposition::MemoryDepositionProposalInput;
pub use memory::workflow::importance::build_recall_candidate_boosts;
pub use memory::workflow::on_demand_recall::{
    MemoryOnDemandRecallInput, MemoryOnDemandRecallProjection,
};
pub use memory::workflow::recall_fusion::{
    execute_recall_fusion, execute_recall_fusion_shadow, merge_recall_fusion_shadow,
    RecallFusionShadowExecution, RecallFusionShadowInput, RecallFusionShadowOutput,
};
pub use memory::workflow::recall_scoring::{
    finalize_recall_selection, normalize_and_gate_recall_candidates, normalize_channel_score,
    plan_normalized_memory_recall, RecallScoreNormalizer,
};
pub use memory::workflow::retrieval::{
    normalized_candidates_to_outcome,
    plan_hybrid_memory_recall as plan_hybrid_memory_recall_for_test,
    plan_legacy_hybrid_memory_recall, HybridRecallPlannerInput,
};
pub use provider_check::{
    run_provider_check, snapshot_from_evidence, ProviderCheckRequest, ProviderCheckRunInput,
    ProviderCheckRunOutput, ProviderCheckRunner, ProviderCheckSnapshot,
};
pub use provider_profile::{build_provider_profile_snapshot, ProviderProfileSnapshot};
pub use readiness::dependency_preparation::{
    create_dependency_preparation_proposal, inspect_dependency_preparation,
    review_dependency_preparation_proposal, run_dependency_preparation_proposal,
    DependencyPreparationRunEvidence,
};
pub use readiness::managed_runtime_bootstrap::{
    run_managed_runtime_bootstrap_workflow, ManagedRuntimeBootstrapWorkflowInput,
    ManagedRuntimeBootstrapWorkflowOutput,
};
pub use readiness::managed_runtime_cache_lifecycle::{
    apply_managed_runtime_cache_cleanup, create_managed_runtime_cache_prune_proposal,
    inspect_managed_runtime_cache_entry, list_managed_runtime_cache_entries,
    verify_managed_runtime_cache_entry, ManagedRuntimeCacheCleanupInput,
    ManagedRuntimeCacheEntryInput, ManagedRuntimeCacheLifecycleInput,
};
pub use readiness::managed_runtime_status::{
    list_managed_runtime_statuses, ManagedRuntimeLatestBootstrapSummary, ManagedRuntimeStatusInput,
    ManagedRuntimeStatusSnapshot,
};
pub use readiness::snapshot::{
    ReadinessCheckSnapshot, ReadinessRequest, ReadinessSnapshot, ReadinessSummarySnapshot,
    SandboxReadinessInput,
};
pub use readiness::workflow::{
    build_basic_readiness_snapshot as build_basic_readiness_snapshot_for_test,
    build_coder_mutation_tools_readiness_check as build_coder_mutation_tools_readiness_check_for_test,
    build_credential_readiness_check as build_credential_readiness_check_for_test,
    build_external_source_trust_readiness_check as build_external_source_trust_readiness_check_for_test,
    build_feishu_channel_readiness_check as build_feishu_channel_readiness_check_for_test,
    build_hook_lifecycle_readiness_check as build_hook_lifecycle_readiness_check_for_test,
    build_invalid_mcp_server_static_readiness_input as build_invalid_mcp_server_static_readiness_input_for_test,
    build_llm_compaction_readiness_check as build_llm_compaction_readiness_check_for_test,
    build_local_executable_sources_readiness_check as build_local_executable_sources_readiness_check_for_test,
    build_local_plugin_executable_readiness_check as build_local_plugin_executable_readiness_check_for_test,
    build_managed_runtime_readiness_check as build_managed_runtime_readiness_check_for_test,
    build_mcp_credential_readiness_check as build_mcp_credential_readiness_check_for_test,
    build_mcp_server_static_readiness_input as build_mcp_server_static_readiness_input_for_test,
    build_mcp_static_readiness_check as build_mcp_static_readiness_check_for_test,
    build_path_readiness_check as build_path_readiness_check_for_test,
    build_policy_sandbox_budget_readiness_check as build_policy_sandbox_budget_readiness_check_for_test,
    build_prompt_context_readiness_check as build_prompt_context_readiness_check_for_test,
    build_provider_profile_readiness_check as build_provider_profile_readiness_check_for_test,
    build_readiness_snapshot as build_readiness_snapshot_for_test,
    build_registry_static_readiness_check,
    build_sandbox_readiness_check as build_sandbox_readiness_check_for_test,
    build_session_skill_readiness_check,
    build_shell_readiness_check as build_shell_readiness_check_for_test,
    build_skill_executable_readiness_check as build_skill_executable_readiness_check_for_test,
    build_skill_lifecycle_readiness_check as build_skill_lifecycle_readiness_check_for_test,
    build_skill_package_catalog_readiness_check as build_skill_package_catalog_readiness_check_for_test,
    build_skill_readiness_check as build_skill_readiness_check_for_test,
    build_tool_readiness_check as build_tool_readiness_check_for_test,
    readiness_check as readiness_check_for_test, BasicReadinessInput,
    CoderToolPlaceholderReadinessInput, CoderToolReadinessInput, CredentialReadinessInput,
    CredentialReadinessReferenceInput, ExternalSourceTrustReadinessInput,
    ExternalSourceTrustReadinessSourceInput, FeishuChannelReadinessInput, HookReadinessInput,
    LlmCompactionReadinessInput, LocalExecutableSourceReadinessInput,
    LocalExecutableSourcesReadinessInput, ManagedRuntimeReadinessInput,
    McpServerStaticReadinessConfigInput, McpServerStaticReadinessErrorInput,
    McpServerStaticReadinessInput, McpStaticReadinessInput, PathReadinessInput,
    PolicySandboxBudgetReadinessInput, PromptContextReadinessInput, ProviderProfileReadinessInput,
    ReadinessBuildInput, RegistryStaticReadinessInput, RegistryStaticReadinessSourceInput,
    SessionSkillReadinessInput, ShellReadinessInput, SkillLifecycleReadinessCheckInput,
    SkillPackageReadinessCheckInput, SkillReadinessInput, SkillReadinessSkip, ToolReadinessInput,
};
pub use service_shell::{
    HealthSnapshot, ServiceShellAppService, SessionShellSnapshot, VersionSnapshot,
};
pub use session::api::{
    AdmitSubmitPromptProbe, CancelTurnInput, CancelTurnOutcome, CancelTurnResult,
    InterruptSessionResult, ResumeSessionResult, StartSessionInput, SubmitPromptDispatchMode,
    SubmitPromptInput, SubmitPromptResult, TrustedIngressContext,
};
#[doc(hidden)]
pub use session::context_evidence::semantic_fold_evaluation_from_execution_result as semantic_fold_evaluation_from_execution_result_for_test;
pub use session::context_service::PromptContextSnapshot;
pub use session::diagnostics::{
    build_latest_compaction_checkpoint_diagnostics as build_latest_compaction_checkpoint_diagnostics_for_test,
    build_llm_compaction_diagnostics as build_llm_compaction_diagnostics_for_test,
    LatestCompactionCheckpointDiagnosticsSnapshot, LlmCompactionDiagnosticsSnapshot,
};
pub use session::reduction::{
    accumulate_stage_controls_for_test, adapt_deterministic_autocompact_stage_for_test,
    adapt_microcompact_stage_for_test, adapt_stage_error_for_test,
    adapt_tool_projection_reload_stage_for_test, adapt_transcript_stage_metadata_for_test,
    build_reduction_apply_plan_for_test, final_pressure_recheck_for_test,
    final_pressure_recheck_trace_for_test, guard_linked_pipeline_failure_fixture_for_test,
    inspect_production_reduction_context_for_test, merge_production_reduction_trace_for_test,
    production_reduction_context_from_prompt_trace_for_test,
    production_reduction_stage_order_for_test, reduce_messages_noop_for_test,
    reduce_messages_with_production_context_and_events_for_test,
    reduce_messages_with_production_context_for_test,
    reduce_messages_with_production_orchestrator_for_test,
    reduce_messages_with_production_pressure_for_test,
    reduce_messages_with_transcript_llm_pipeline_for_test,
    reduce_tool_loop_recheck_messages_for_test, reduce_tool_output_projection_for_test,
    replay_sequence_guard_for_test, run_composable_reduction_pipeline_for_test,
    run_composable_reduction_pipeline_with_request_view_for_test,
    run_guard_linked_pipeline_fixture_for_test, run_tool_projection_reload_stage_for_test,
    run_transcript_llm_autocompact_stage_for_test,
    summarize_tool_output_with_optional_llm_for_test, OptionalLlmToolSummaryTestOutcome,
    ProductionReductionTestOutcome, StageAccumulationTestOutcome, StageAdapterTestOutcome,
    ToolLoopRecheckReductionTestOutcome,
};
pub use session::reduction::{
    apply_context_guard_failures_for_test, evaluate_final_hard_limit_for_test,
    FinalGuardTestOutcome,
};
pub use session::snapshot::{
    BudgetUsageAppSnapshot, ContextStatsSnapshot, RuntimeEventDeltaSnapshot,
    SessionDiagnosticsSnapshot, SessionListItemSnapshot, SessionListSnapshot,
    SessionRuntimeSnapshot, SessionTranscriptItemSnapshot, SessionTranscriptSnapshot,
};
pub use session::workflow::bounded_frontier::{
    freeze_frontier_invocation as freeze_frontier_invocation_for_test,
    load_frontier_catch_up as load_frontier_catch_up_for_test,
    product_error_for_noneligible as product_error_for_noneligible_for_test,
    repair_quarantined_projection as repair_quarantined_projection_for_test,
    run_bounded_frontier as run_bounded_frontier_for_test,
    select_frontier_messages as select_frontier_messages_for_test,
    BoundedFrontierRecomputeStep as BoundedFrontierRecomputeStepForTest,
    EphemeralFrontierValidation as EphemeralFrontierValidationForTest,
    FrontierAttemptIdentity as FrontierAttemptIdentityForTest,
    FrontierCandidateRegistry as FrontierCandidateRegistryForTest,
    FrontierOwnedPlanInput as FrontierOwnedPlanInputForTest,
    FrontierRecomputePlanSource as FrontierRecomputePlanSourceForTest,
    PreparedBoundedReplay as PreparedBoundedReplayForTest,
    PreparedFrontierInvocation as PreparedFrontierInvocationForTest,
    QuarantinedProjectionRepairInput as QuarantinedProjectionRepairInputForTest,
    QuarantinedProjectionRepairResult as QuarantinedProjectionRepairResultForTest,
    SelectedFrontierMessages as SelectedFrontierMessagesForTest,
    ValidatedFrontierCandidate as ValidatedFrontierCandidateForTest,
};
pub use session::workflow::compression::{
    build_microcompact_decision as build_microcompact_decision_for_test,
    build_reactive_retry_compaction_decision as build_reactive_retry_compaction_decision_for_test,
    build_session_memory_checkpoint_decision as build_session_memory_checkpoint_decision_for_test,
    checkpoint_record_from_decision as checkpoint_record_from_decision_for_test,
    checkpoint_record_from_reactive_retry_decision as checkpoint_record_from_reactive_retry_decision_for_test,
    deterministic_compaction_summary as deterministic_compaction_summary_for_test,
    stub_llm_compaction_summary as stub_llm_compaction_summary_for_test,
    CompactionSummarizerRequest, CompactionSummarizerResult, CompressionWorkflowDecision,
    ReactiveRetryCompactionDecision,
};
#[doc(hidden)]
pub use session::workflow::frontier::project_semantic_fact_seeds as project_semantic_fact_seeds_for_test;
#[doc(hidden)]
pub use session::workflow::frontier::{
    fold_frontier_summary as fold_frontier_summary_for_test,
    materialize_frontier_candidate as materialize_frontier_candidate_for_test,
    plan_frontier as plan_frontier_for_test,
    plan_frontier_with_rebuild_context as plan_frontier_with_rebuild_context_for_test,
    select_frontier_prefix as select_frontier_prefix_for_test,
    validate_frontier_candidate as validate_frontier_candidate_for_test,
    FrontierCandidateValidationDecision as FrontierCandidateValidationDecisionForTest,
    FrontierCandidateValidationInput as FrontierCandidateValidationInputForTest,
    FrontierFoldError as FrontierFoldErrorForTest, FrontierFoldInput as FrontierFoldInputForTest,
    FrontierFoldOutput as FrontierFoldOutputForTest, FrontierPlanInput as FrontierPlanInputForTest,
    FrontierPlanWithRebuildContext as FrontierPlanWithRebuildContextForTest,
    FrontierPrefixSelection as FrontierPrefixSelectionForTest,
    FrontierSelectionDecision as FrontierSelectionDecisionForTest,
    FrontierSelectionInput as FrontierSelectionInputForTest,
    FrontierSemanticRebuildContext as FrontierSemanticRebuildContextForTest,
    MaterializedFrontierCandidate as MaterializedFrontierCandidateForTest,
    SemanticFactProjectionError,
};
pub use session::workflow::llm_compaction_breaker::{
    apply_llm_compaction_attempt as apply_llm_compaction_attempt_for_test,
    plan_llm_compaction_attempt as plan_llm_compaction_attempt_for_test,
    run_planned_llm_compaction_attempt as run_planned_llm_compaction_attempt_for_test,
    LlmCompactionAttemptDisposition, LlmCompactionAttemptPlan,
};
pub use session::workflow::llm_compaction_integration::{
    apply_llm_compaction_summary as apply_llm_compaction_summary_for_test, ApplyLlmCompactionInput,
    ApplyLlmCompactionOutput, DeterministicCompactionSummarizer, LlmCompactionSummarizer,
    OwnedChatModelLlmCompactionSummarizer, StubLlmCompactionSummarizer,
};
pub use session::workflow::prompt_sanitization::sanitize_context_diagnostic_note_for_test;
pub use session::workflow::prompt_sections::{
    compose_projection_sections_for_test, compose_prompt_section_metadata_for_test,
    compose_prompt_sections_contract_for_test, compose_prompt_sections_for_test,
    compose_prompt_source_sections_for_test, render_channel_prompt_evidence, PromptSectionSnapshot,
};
pub use session::workflow::replay::prepare_bounded_submit_frontier as prepare_bounded_submit_frontier_for_test;
pub use session::workflow::replay::{
    load_or_rebuild_session_prompt_context, project_assistant_terminal,
    AssistantTerminalProjection, SessionPromptContext,
};
pub use session::workflow::replay_frames::{
    build_replay_frames as build_replay_frames_for_test,
    validate_frontier_prefix as validate_frontier_prefix_for_test, ReplayAtomicGroupKey,
    ReplayFrameBuildError, ReplayFrameBuildResult, ReplayFrameSeed,
};
pub use session::workflow::replay_loader_contract::{
    ReplayLoadStopReason, ReplaySequenceGap, ReplayWindowLoadOutput, ReplayWindowLoadRequest,
    ReplayWindowLoader,
};
pub use session::workflow::replay_projection::{
    decode_replay_projection as decode_replay_projection_for_test, ReplayProjectionDecodeStatus,
    ReplayProjectionPayload,
};
pub use session::workflow::replay_window_loader::StoreReplayWindowLoader;
#[doc(hidden)]
pub use session::workflow::semantic_fold::{
    apply_semantic_breaker_observation as apply_semantic_breaker_observation_for_test,
    classify_semantic_seed as classify_semantic_seed_for_test,
    extract_semantic_render_input as extract_semantic_render_input_for_test,
    plan_semantic_breaker_attempt as plan_semantic_breaker_attempt_for_test,
    prepare_semantic_request as prepare_semantic_request_for_test,
    semantic_attempt_telemetry as semantic_attempt_telemetry_for_test,
    validate_semantic_dispatch_binding as validate_semantic_dispatch_binding_for_test,
    ChatModelSemanticRenderer, PreparedSemanticRequest, SemanticAttemptTelemetry,
    SemanticBreakerAttemptPlan, SemanticBreakerObservation,
};
#[doc(hidden)]
pub use session::workflow::semantic_fold::{
    assemble_semantic_candidate as assemble_semantic_candidate_for_test,
    execute_semantic_fold as execute_semantic_fold_for_test, SemanticAttemptRegistry,
    SemanticCandidateAssembly as SemanticCandidateAssemblyForTest, SemanticFoldExecutionResult,
};
pub use session::workflow::submit_prompt::ensure_submit_current_user_once as ensure_submit_current_user_once_for_test;
pub use session::workflow::submit_prompt::run_bounded_frontier as run_submit_bounded_frontier_for_test;
pub use session::workflow::submit_prompt::{
    assemble_turn_messages_with_compression_context_for_test,
    build_prompt_pressure_trace_for_messages as build_prompt_pressure_trace_for_messages_for_test,
    llm_compaction_pressure_gate_allows as llm_compaction_pressure_gate_allows_for_test,
    resolve_llm_compaction_pressure_state as resolve_llm_compaction_pressure_state_for_test,
    CompressionPromptContext, PromptPressureInput as PromptPressureInputForTest,
};
pub use zen_agent_domain::McpOperatorOAuthRegistrationSummary;

pub use app::services::memory::build_memory_quality_snapshot_from_rows as build_memory_quality_snapshot_from_rows_for_test;
pub use scheduler::recurrence::{
    MissedRunAction, MissedRunEvaluation, RecurrenceOccurrence, ScheduleTimeAdjustment,
};
pub use stewardship::api::{
    ActivateScheduleIntentRequest, ActivateScheduleIntentResult, AggregatedDiagnosticsRequest,
    CancelRecurringTriggerRequest, CreateFollowUpRequest, CreateScheduleIntentRequest,
    CreateStewardshipGoalRequest, CreateWatchTriggerRequest, DraftFollowUpResumeRequest,
    ExecuteScheduledAutomationRunsRequest, ListUpcomingSchedulesRequest,
    ManualFollowUpResumeRequest, NonTimeTriggerFireResult, PauseRecurringTriggerRequest,
    PreviewScheduleRequest, RejectScheduleIntentRequest, ResumeRecurringTriggerRequest,
};
pub use stewardship::snapshot::{
    build_scheduled_automation_run_snapshot, AggregatedDiagnosticsSnapshot,
    DraftFollowUpResumeSnapshot, FollowUpSchedulerTickResult, FollowUpTaskSnapshot,
    GoalMemoryLinkSnapshot, ParsedScheduleIntent, ScheduleIntentSnapshot,
    ScheduleRunPreviewSnapshot, ScheduledAutomationRunSnapshot, ScheduledAutomationTickResult,
    StewardshipGoalSnapshot, WatchTriggerSnapshot,
};
pub use stewardship::workflow::schedules::{
    build_schedule_run_preview_for_test, compute_next_due_after_for_test,
    compute_next_due_after_in_timezone_for_test, parse_schedule_intent_text_for_test,
};

pub fn evaluate_missed_runs_for_test(
    recurrence: &zen_agent_domain::ScheduleIntentRecurrence,
    timezone: &str,
    due_at: time::OffsetDateTime,
    now: time::OffsetDateTime,
    policy: zen_agent_domain::ScheduleMissedRunPolicy,
) -> anyhow::Result<MissedRunEvaluation> {
    scheduler::recurrence::RecurrenceCalculator
        .evaluate_missed_runs(recurrence, timezone, due_at, now, policy)
}

pub fn recurrence_next_after_for_test(
    recurrence: &zen_agent_domain::ScheduleIntentRecurrence,
    timezone: &str,
    after: time::OffsetDateTime,
) -> anyhow::Result<RecurrenceOccurrence> {
    scheduler::recurrence::RecurrenceCalculator.next_after(recurrence, timezone, after)
}

pub fn recurrence_upcoming_for_test(
    recurrence: &zen_agent_domain::ScheduleIntentRecurrence,
    timezone: &str,
    after: time::OffsetDateTime,
    limit: usize,
) -> anyhow::Result<Vec<RecurrenceOccurrence>> {
    scheduler::recurrence::RecurrenceCalculator.upcoming(recurrence, timezone, after, limit)
}
pub use task::api::{
    ApprovalDecisionSummary, ApprovalExpirySweepResult, ApprovalResponseResult, ExpirePendingApprovalsInput,
    RespondApprovalOptions, SchedulerTickResult,
};
pub use task::snapshot::{
    ApprovalRequestSnapshot, BackgroundJobSnapshot, DelegatedTaskPlanSnapshot,
    ExecutableSourceDiagnosticsSnapshot, RememberedApprovalDecisionSnapshot,
    SandboxApprovalProtocolSnapshot, TaskDiagnosticsSnapshot, TaskEventDeltaSnapshot,
    TaskGraphChildDiagnosticsSnapshot, TaskGraphDiagnosticsSnapshot,
    TaskGraphResumeProjectionSnapshot, TaskRuntimeSnapshot, ToolCallSnapshot,
    ToolDiagnosticsEntrySnapshot, ToolDiagnosticsSnapshot, ToolRegistryConflictSnapshot,
};

fn unique_temp_workspace_root(prefix: &str) -> PathBuf {
    std::env::temp_dir().join(format!("{prefix}-{}", uuid::Uuid::new_v4()))
}

pub fn build_bootstrap_workspace() -> WorkspaceId {
    bootstrap_workspace("default")
}

#[allow(clippy::too_many_arguments)]
pub fn memory_quality_snapshot_for_readiness_test(
    committed_memory_count: u32,
    turn_sample_count: u32,
    skipped_rate: f64,
    keyword_fallback_rate: f64,
    importance_coverage_rate: f64,
    paraphrase_miss_proxy_rate: f64,
    deposition_accepted_write_count: u32,
) -> anyhow::Result<zen_agent_domain::MemoryQualitySnapshot> {
    let on_demand_recall_turn_count = turn_sample_count.max(1);
    let deposition_proposed_count = 5;
    zen_agent_domain::MemoryQualitySnapshot::new(
        "default".to_owned(),
        7,
        30,
        time::OffsetDateTime::UNIX_EPOCH,
        zen_agent_domain::MemoryQualityMetrics {
            turn_sample_count,
            on_demand_recall_turn_count,
            recall_ok_count: turn_sample_count
                .saturating_sub((skipped_rate * f64::from(turn_sample_count)).round() as u32),
            recall_skipped_count: (skipped_rate * f64::from(turn_sample_count)).round() as u32,
            recall_degraded_count: 0,
            fts_count: turn_sample_count.saturating_sub(
                (keyword_fallback_rate * f64::from(turn_sample_count)).round() as u32,
            ),
            keyword_fallback_count: (keyword_fallback_rate * f64::from(turn_sample_count)).round()
                as u32,
            selected_memory_counts: vec![0; turn_sample_count as usize],
            committed_memory_count,
            committed_importance_tag_count: (importance_coverage_rate
                * f64::from(committed_memory_count))
            .round() as u32,
            deposition_proposed_count,
            deposition_accepted_write_count,
            paraphrase_proxy_miss_count: (paraphrase_miss_proxy_rate
                * f64::from(on_demand_recall_turn_count))
            .round() as u32,
            ..zen_agent_domain::MemoryQualityMetrics::default()
        },
    )
}

pub async fn build_compatibility_snapshot_for_p5_m4() -> anyhow::Result<CompatibilityMatrixSnapshot>
{
    let service = CompatibilityAppService::new(StaticCompatibilityCatalog::for_p5_m4());
    service.list_compatibility().await
}

pub use extensions::skill_usage::{
    ConfirmSkillUseRequest, PrepareSkillUseRequest, SkillUsageAction, SkillUsageError,
    SkillUsageErrorKind, SkillUseMutationSnapshot, SkillUseOutcome, SkillUseReviewSnapshot,
};

pub use extensions::skill_usage::{
    GetSessionSkillUsageRequest, SessionSkillUsageSnapshot, SkillUsageAdmission,
    SkillUsageItemSnapshot, SkillUsageLastTurn, SkillUsageSelection, SkillUsageSourceKind,
    SkillUsageSourceScope, SkillUsageSourceSnapshot,
};

pub mod mobile_access;

pub use history::tools::RuntimeHistoryDeps;
pub mod repository;
