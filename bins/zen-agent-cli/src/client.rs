use anyhow::Result;
use tokio::time::{timeout, Duration};
use zen_agent_proto::control::{
    approval_control_client::ApprovalControlClient, autonomy_control_client::AutonomyControlClient,
    channel_control_client::ChannelControlClient,
    compatibility_control_client::CompatibilityControlClient,
    diagnostics_control_client::DiagnosticsControlClient,
    extension_control_client::ExtensionControlClient, health_control_client::HealthControlClient,
    learning_intent_control_client::LearningIntentControlClient,
    memory_evidence_control_client::MemoryEvidenceControlClient,
    profile_control_client::ProfileControlClient, provider_control_client::ProviderControlClient,
    runtime_control_client::RuntimeControlClient, session_control_client::SessionControlClient,
    skill_candidate_control_client::SkillCandidateControlClient,
    skill_lifecycle_control_client::SkillLifecycleControlClient,
    stewardship_control_client::StewardshipControlClient, task_control_client::TaskControlClient,
    ActivateScheduleIntentRequest, ActivateSkillVersionRequest,
    AggregatedDiagnosticsSnapshot as ProtoAggregatedDiagnosticsSnapshot,
    ApplyMcpRegistryDraftRequest, ApprovalRequestSnapshot as ProtoApprovalRequestSnapshot,
    ApproveChannelBindingRequest, ApproveRemoteRegistryReviewRequest, ApproveScheduleIntentRequest,
    AutonomyAuditEventSnapshot as ProtoAutonomyAuditEventSnapshot,
    AutonomyDecisionSnapshot as ProtoAutonomyDecisionSnapshot,
    AutonomyLevelSnapshot as ProtoAutonomyLevelSnapshot,
    BackgroundJobSnapshot as ProtoBackgroundJobSnapshot, BootstrapManagedRuntimeRequest,
    BudgetUsageSnapshot as ProtoBudgetUsageSnapshot,
    CanaryPromotionRecordSnapshot as ProtoCanaryPromotionRecordSnapshot, CancelChildTaskRequest,
    CancelFollowUpRequest, CancelRecurringTriggerRequest, CancelScheduleIntentRequest,
    CancelTaskGraphRequest, CancelTaskRequest,
    ChannelBindingDecisionSnapshot as ProtoChannelBindingDecisionSnapshot,
    ChannelDeliveryWorkerStatusSnapshot as ProtoChannelDeliveryWorkerStatusSnapshot,
    ChannelIdentityBindingSnapshot as ProtoChannelIdentityBindingSnapshot,
    ChannelIngressDiagnosticSnapshot as ProtoChannelIngressDiagnosticSnapshot,
    ChannelSnapshot as ProtoChannelSnapshot,
    ChannelThreadBindingSnapshot as ProtoChannelThreadBindingSnapshot, CheckProviderProfileRequest,
    CloseStewardshipGoalRequest, CommitMemoryImportanceRequest,
    CompatibilityEntry as ProtoCompatibilityEntry, CreateDelegatedTaskPlanRequest,
    CreateFollowUpRequest, CreateScheduleIntentRequest, CreateStewardshipGoalRequest,
    CreateWatchTriggerRequest, DecideAutonomyRequest,
    DelegationScopeSnapshot as ProtoDelegationScopeSnapshot,
    DeliveryAttemptSnapshot as ProtoDeliveryAttemptSnapshot, DisableProfileFactRequest,
    DisableSkillRegistryEntryRequest,
    DraftFollowUpResumeSnapshot as ProtoDraftFollowUpResumeSnapshot, DraftResumeFollowUpRequest,
    EcosystemSourceSnapshot as ProtoEcosystemSourceSnapshot,
    EcosystemToolSnapshot as ProtoEcosystemToolSnapshot, EvaluateFollowUpTriggersRequest,
    ExecutableSourceLifecycleEvidence as ProtoExecutableSourceLifecycleEvidence,
    ExecutableSourceLifecycleSnapshot as ProtoExecutableSourceLifecycleSnapshot,
    ExecuteScheduledAutomationRunsRequest, ExplainFollowUpRequest, ExplainProfileFactRequest,
    ExplainSkillPackageRequest, ExportSkillPackageRequest,
    ExternalSourceTrustPolicySnapshot as ProtoExternalSourceTrustPolicySnapshot,
    FollowUpTaskSnapshot as ProtoFollowUpTaskSnapshot, GetAggregatedDiagnosticsRequest,
    GetAutonomyLevelRequest, GetCanaryPromotionAssessmentRequest,
    GetChannelDeliveryWorkerStatusRequest, GetFollowUpRequest,
    GetMcpAuthorizationStatusRequest, GetMemoryQualityRequest, GetProfileFactRequest,
    GetProviderStatusRequest, GetReadinessRequest, GetScheduleIntentRequest,
    GetSessionDiagnosticsRequest, GetSessionRequest, GetSessionShellRequest,
    GetSessionTranscriptRequest, GetSkillCandidateRequest, GetStewardshipGoalRequest,
    GetTaskDiagnosticsRequest, GetTaskGraphRequest, GetTaskRequest, GetVersionRequest,
    GetWorkspaceReductionMetricsRequest, GoalMemoryLinkSnapshot as ProtoGoalMemoryLinkSnapshot,
    GrantDelegationScopeRequest, HealthCheckRequest, ImportSkillCandidateRequest,
    ImportSkillPackageRequest, InspectExecutableSourceLifecycleRequest, InspectMcpServerRequest,
    InspectRemoteCatalogEntryRequest, InspectRemoteRegistryRequest, InspectSkillPackageRequest,
    InterruptSessionRequest,
    LearningIntentRouteResultSnapshot as ProtoLearningIntentRouteResultSnapshot,
    LearningIntentSnapshot as ProtoLearningIntentSnapshot,
    LearningIntentSourceSnapshot as ProtoLearningIntentSourceSnapshot,
    ListAutonomyAuditEventsRequest, ListCanaryPromotionAssessmentsRequest,
    ListChannelBindingDecisionsRequest, ListChannelBindingsRequest,
    ListChannelDeliveryAttemptsRequest, ListChannelIngressDiagnosticsRequest,
    ListChannelThreadBindingsRequest, ListChannelsRequest, ListCompatibilityRequest,
    ListDelegationScopesRequest, ListExtensionsRequest, ListExternalSourceTrustPoliciesRequest,
    ListFollowUpsRequest, ListGoalMemoryLinksRequest, ListLearningIntentsRequest,
    ListManagedRuntimesRequest, ListMcpServersRequest, ListMemoryEvidenceRequest,
    ListMemoryImportanceRequest, ListModelsRequest, ListProfileFactsRequest,
    ListProviderProfilesRequest, ListRememberedApprovalsRequest, ListRemoteCatalogEntriesRequest,
    ListRemoteRegistriesRequest, ListRemoteRegistryStagedProposalsRequest,
    ListScheduleIntentsRequest, ListScheduledAutomationRunsRequest, ListSkillCandidatesRequest,
    ListSkillPackagesRequest, ListSkillRegistryEntriesRequest, ListStewardshipGoalsRequest,
    ListTaskGraphsRequest, ListTasksRequest, ListUpcomingSchedulesRequest,
    ListWatchTriggersRequest, LocalEcosystemSnapshot as ProtoLocalEcosystemSnapshot,
    ManagedRuntimeStatusSnapshot as ProtoManagedRuntimeStatusSnapshot, ManualResumeFollowUpRequest,
    McpAuthorizationSnapshot as ProtoMcpAuthorizationSnapshot,
    McpResourceReadOutcomeSnapshot as ProtoMcpResourceReadOutcomeSnapshot,
    McpRuntimeDiagnosticsSnapshot as ProtoMcpRuntimeDiagnosticsSnapshot,
    McpServerAuthorizationStartSnapshot as ProtoMcpServerAuthorizationStartSnapshot,
    McpServerCheckEvidence as ProtoMcpServerCheckEvidence,
    McpServerDiagnosticsSnapshot as ProtoMcpServerDiagnosticsSnapshot,
    McpServerOperatorSnapshot as ProtoMcpServerOperatorSnapshot,
    McpToolInvokeOutcomeSnapshot as ProtoMcpToolInvokeOutcomeSnapshot,
    MemoryDepositionDiagnosticsSnapshot as ProtoMemoryDepositionDiagnosticsSnapshot,
    MemoryEvidenceChunkSnapshot as ProtoMemoryEvidenceChunkSnapshot,
    MemoryEvidenceProvenanceSnapshot as ProtoMemoryEvidenceProvenanceSnapshot,
    MemoryImportanceSnapshot as ProtoMemoryImportanceSnapshot,
    MemoryQualitySnapshot as ProtoMemoryQualitySnapshot,
    MemoryRecallCitationSnapshot as ProtoMemoryRecallCitationSnapshot,
    MemoryRecallToolDiagnosticsSnapshot as ProtoMemoryRecallToolDiagnosticsSnapshot,
    ModelDescriptor as ProtoModelDescriptor, OverrideMemoryImportanceRequest,
    PauseRecurringTriggerRequest, PollChannelTransportReply, PollChannelTransportRequest,
    PreviewScheduleRequest, ProfileFactSnapshot as ProtoProfileFactSnapshot,
    ProviderCheckEvidenceSnapshot as ProtoProviderCheckEvidenceSnapshot,
    ProviderProfileSnapshot as ProtoProviderProfileSnapshot,
    ProviderStatusSnapshot as ProtoProviderStatusSnapshot,
    ReadinessCheckSnapshot as ProtoReadinessCheckSnapshot,
    ReadinessSnapshot as ProtoReadinessSnapshot,
    ReadinessSummarySnapshot as ProtoReadinessSummarySnapshot, RebindChannelThreadRequest,
    RecallMemoryOnDemandRequest, RecordCanaryPromotionAssessmentRequest,
    ReductionMetricsRollup as ProtoReductionMetricsRollup, ReductionMetricsRollupKey,
    RefreshRemoteRegistryRequest, RejectChannelBindingRequest, RejectRemoteRegistryReviewRequest,
    RejectScheduleIntentRequest,
    RememberedApprovalDecisionSnapshot as ProtoRememberedApprovalDecisionSnapshot,
    RemoteCatalogEntryOperatorSnapshot as ProtoRemoteCatalogEntryOperatorSnapshot,
    RemoteRegistryInstallReviewSnapshot as ProtoRemoteRegistryInstallReviewSnapshot,
    RemoteRegistryRefreshSnapshot as ProtoRemoteRegistryRefreshSnapshot,
    RemoteRegistrySourceOperatorSnapshot as ProtoRemoteRegistrySourceOperatorSnapshot,
    RemoteRegistryStagedProposalSnapshot as ProtoRemoteRegistryStagedProposalSnapshot,
    ResetChannelBindingRequest, ResetProfileFactsRequest, RespondApprovalRequest,
    ResumeParentFromTaskGraphRequest, ResumeRecurringTriggerRequest, ResumeSessionRequest,
    RetireSkillRegistryEntryRequest, ReviewDelegatedTaskPlanRequest, ReviewLearningIntentRequest,
    ReviewRemoteCatalogEntryRequest, ReviewSkillCandidateRequest, RevokeDelegationScopeRequest,
    RevokeMcpAuthorizationRequest, RevokeRememberedApprovalRequest,
    RollbackSkillRegistryEntryRequest, RouteLearningIntentRequest, RunFeishuTransportCheckRequest,
    RuntimeEventSnapshot as ProtoRuntimeEventSnapshot,
    ScheduleIntentSnapshot as ProtoScheduleIntentSnapshot,
    ScheduleRunPreviewSnapshot as ProtoScheduleRunPreviewSnapshot,
    ScheduledAutomationRunSnapshot as ProtoScheduledAutomationRunSnapshot, SetAutonomyLevelRequest,
    SetChannelEnabledRequest, SetExecutableSourceLifecycleRequest, SetMcpServerEnabledRequest,
    SetSkillPackageStateRequest, SkillCandidateSnapshot as ProtoSkillCandidateSnapshot,
    SkillPackageExportSnapshot as ProtoSkillPackageExportSnapshot,
    SkillRegistryEntrySnapshot as ProtoSkillRegistryEntrySnapshot,
    SkillVersionSnapshot as ProtoSkillVersionSnapshot, StartMcpAuthorizationRequest,
    StartSessionRequest, StewardshipGoalSnapshot as ProtoStewardshipGoalSnapshot,
    SubmitChannelIngressRequest, SubmitGatewayPromptRequest, SubmitPromptRequest,
    SwitchModelRequest, SwitchProviderProfileRequest, TaskEventSnapshot as ProtoTaskEventSnapshot,
    TaskGraphChildDiagnosticsSnapshot as ProtoTaskGraphChildDiagnosticsSnapshot,
    TaskGraphDiagnosticsSnapshot as ProtoTaskGraphDiagnosticsSnapshot,
    TaskGraphResumeProjectionSnapshot as ProtoTaskGraphResumeProjectionSnapshot,
    TestChannelRequest, TestChannelTransportReply, TestChannelTransportRequest,
    TickChannelDeliveryReply, TickChannelDeliveryRequest, TickChannelTransportDeliveryReply,
    TickChannelTransportDeliveryRequest, ToolCallSnapshot as ProtoToolCallSnapshot,
    ToolDiagnosticsEntrySnapshot as ProtoToolDiagnosticsEntrySnapshot,
    ToolDiagnosticsSnapshot as ProtoToolDiagnosticsSnapshot,
    ToolRegistryConflictSnapshot as ProtoToolRegistryConflictSnapshot,
    UpsertExternalSourceTrustPolicyRequest, ViewSkillPackageFileRequest, WatchSessionEventsRequest,
    WatchTaskEventsRequest, WatchTriggerSnapshot as ProtoWatchTriggerSnapshot,
};
use zen_agent_proto::control::{
    ApplyRuntimeCacheCleanupRequest, CreateDependencyPreparationProposalRequest,
    CreateRuntimeCachePruneProposalRequest,
    DependencyPreparationProposalSnapshot as ProtoDependencyPreparationProposalSnapshot,
    DependencyPreparationSnapshot as ProtoDependencyPreparationSnapshot,
    InspectDependencyPreparationRequest, InspectRuntimeCacheEntryRequest,
    ListRuntimeCacheEntriesRequest, ListRuntimeSourcePoliciesRequest,
    ReviewDependencyPreparationProposalRequest, RunDependencyPreparationProposalRequest,
    RuntimeCacheCleanupEvidenceSnapshot as ProtoRuntimeCacheCleanupEvidenceSnapshot,
    RuntimeCacheEntrySnapshot as ProtoRuntimeCacheEntrySnapshot,
    RuntimeCachePruneProposalSnapshot as ProtoRuntimeCachePruneProposalSnapshot,
    RuntimeSourcePolicySnapshot as ProtoRuntimeSourcePolicySnapshot,
    VerifyRuntimeCacheEntryRequest,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ControlPlaneStatusSnapshot {
    pub service_name: String,
    pub status: String,
    pub crate_version: String,
    pub protocol_version: String,
    pub phase: String,
    pub session_store_ready: bool,
    pub supported_rpcs: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpRegistryApplySnapshot {
    pub state: String,
    pub reason_code: String,
    pub config_revision: Option<String>,
    pub next_action: String,
    pub redaction_marker: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ManagedRuntimeStatusSnapshot {
    pub runtime_kind: String,
    pub enabled: bool,
    pub required_version: String,
    pub resolution_state: String,
    pub resolution_source: String,
    pub reason_code: String,
    pub resolved_version: Option<String>,
    pub path_label: Option<String>,
    pub cache_key: Option<String>,
    pub checksum_state: Option<String>,
    pub download_source_label: Option<String>,
    pub operator_hint: Option<String>,
    pub side_effects: String,
    pub latest_bootstrap_state: Option<String>,
    pub latest_bootstrap_reason_code: Option<String>,
    pub latest_bootstrap_source: Option<String>,
    pub latest_bootstrap_cache_key: Option<String>,
    pub latest_bootstrap_checksum_state: Option<String>,
    pub latest_bootstrap_download_source_label: Option<String>,
    pub latest_bootstrap_path_label: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuntimeSourcePolicyRuleSnapshot {
    pub source_label: String,
    pub url_prefix: String,
    pub required_checksum: bool,
    pub supported_platforms: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuntimeSourcePolicySnapshot {
    pub policy_id: String,
    pub enabled: bool,
    pub offline_mode: bool,
    pub rules: Vec<RuntimeSourcePolicyRuleSnapshot>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DependencyPreparationSnapshot {
    pub manager: String,
    pub state: String,
    pub reason_code: String,
    pub manifest_path_label: String,
    pub lockfile_path_label: Option<String>,
    pub dependency_root_label: Option<String>,
    pub operator_hint: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DependencyPreparationCommandPreviewSnapshot {
    pub executable: String,
    pub args: Vec<String>,
    pub working_dir_label: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DependencyPreparationProposalSnapshot {
    pub proposal_id: String,
    pub manager: String,
    pub state: String,
    pub reason_code: String,
    pub command: Option<DependencyPreparationCommandPreviewSnapshot>,
    pub workspace_impact_summary: String,
    pub required_sandbox_capabilities: Vec<String>,
    pub requires_approval: bool,
    pub run_policy: String,
    pub review_decision: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DependencyPreparationRunResult {
    pub proposal_id: String,
    pub state: String,
    pub reason_code: String,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuntimeCacheEntrySnapshot {
    pub runtime_kind: String,
    pub cache_key: String,
    pub required_version: String,
    pub resolved_version: Option<String>,
    pub manifest_status: String,
    pub verification_state: Option<String>,
    pub checksum_state: Option<String>,
    pub source_label: Option<String>,
    pub path_label: String,
    pub reason_code: String,
    pub operator_hint: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuntimeCachePruneProposalSnapshot {
    pub proposal_id: String,
    pub dry_run: bool,
    pub entries: Vec<RuntimeCacheEntrySnapshot>,
    pub reason_code: String,
    pub requires_operator_intent: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuntimeCacheCleanupEvidenceSnapshot {
    pub proposal_id: String,
    pub applied: bool,
    pub deleted_cache_keys: Vec<String>,
    pub skipped_cache_keys: Vec<String>,
    pub reason_code: String,
    pub operator_hint: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TranscriptItemSnapshot {
    pub sequence_no: u64,
    pub role: String,
    pub text: String,
    pub source_event_type: String,
    pub recorded_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionTranscriptSnapshot {
    pub session_id: String,
    pub items: Vec<TranscriptItemSnapshot>,
    pub runtime_event_count: u64,
    pub last_event_type: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuntimeEventSnapshot {
    pub session_id: String,
    pub sequence_no: u64,
    pub event_type: String,
    pub payload_json: String,
    pub recorded_at: String,
    pub requested_after_sequence_no: u64,
    pub latest_sequence_no: u64,
    pub replay_kind: String,
    pub stream_terminal: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionSnapshot {
    pub session_id: String,
    pub lifecycle_state: String,
    pub workspace_id: String,
    pub runtime_event_count: u64,
    pub last_event_type: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SubmitPromptSnapshot {
    pub session_id: String,
    pub lifecycle_state: String,
    pub workspace_id: String,
    pub assistant_text: String,
    pub runtime_event_count: u64,
    pub last_event_type: String,
    pub task_id: String,
    pub task_lifecycle_state: String,
    pub approval_request_id: String,
    pub approval_request_state: String,
    pub background_job_id: String,
    pub background_job_state: String,
    pub applied_skills: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApprovalResponseSnapshot {
    pub approval_request_id: String,
    pub approval_state: String,
    pub task_id: String,
    pub task_lifecycle_state: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskSnapshot {
    pub task_id: String,
    pub session_id: String,
    pub lifecycle_state: String,
    pub workspace_id: String,
    pub input_text: String,
    pub task_event_count: u64,
    pub last_event_type: String,
    pub latest_approval_request_id: String,
    pub latest_approval_request_state: String,
    pub latest_background_job_id: String,
    pub latest_background_job_state: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskEventSnapshot {
    pub task_id: String,
    pub sequence_no: u64,
    pub event_type: String,
    pub payload_json: String,
    pub recorded_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskGraphChildDiagnosticsSnapshot {
    pub task_id: String,
    pub lifecycle_state: String,
    pub relationship_kind: String,
    pub propagation_policy: String,
    pub operator_reason: String,
    pub progress_state: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskGraphDiagnosticsSnapshot {
    pub root_task_id: String,
    pub inspected_task_id: String,
    pub parent_task_id: Option<String>,
    pub graph_depth: u32,
    pub child_count: u64,
    pub running_child_count: u64,
    pub completed_child_count: u64,
    pub failed_child_count: u64,
    pub canceled_child_count: u64,
    pub waiting_approval_child_count: u64,
    pub progress_state: String,
    pub parent_propagation_state: String,
    pub resume_readiness: String,
    pub latest_child_failure: Option<String>,
    pub latest_child_approval: Option<String>,
    pub children: Vec<TaskGraphChildDiagnosticsSnapshot>,
    pub redaction_marker: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DelegatedTaskScopeSnapshot {
    pub workspace_id: String,
    pub session_id: String,
    pub goal: String,
    pub input_summary: String,
    pub allowed_toolsets: Vec<String>,
    pub denied_toolsets: Vec<String>,
    pub allowed_tools: Vec<String>,
    pub sandbox_capabilities: Vec<String>,
    pub budget_cap_units: u32,
    pub approval_posture: String,
    pub skill_attachment_policy: String,
    pub memory_context_policy: String,
    pub operator_reason: String,
    pub redaction_marker: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DelegatedTaskPlanSnapshot {
    pub plan_id: String,
    pub parent_task_id: String,
    pub state: String,
    pub scope: Option<DelegatedTaskScopeSnapshot>,
    pub propagation_policy: String,
    pub review_reason: String,
    pub child_task_id: Option<String>,
    pub redaction_marker: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskGraphResumeProjectionSnapshot {
    pub parent_task_id: String,
    pub progress_state: String,
    pub completed_child_count: u64,
    pub failed_child_count: u64,
    pub canceled_child_count: u64,
    pub child_completion_summary: Vec<String>,
    pub child_failure_summary: Vec<String>,
    pub bounded_output_summary: Vec<String>,
    pub redaction_marker: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CreateDelegatedTaskPlanCommand {
    pub parent_task_id: String,
    pub goal: String,
    pub requested_toolsets: Vec<String>,
    pub requested_sandbox_capabilities: Vec<String>,
    pub requested_budget_cap_units: u32,
    pub requested_approval_posture: String,
    pub operator_reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BudgetUsageSnapshot {
    pub session_id: String,
    pub consumed_tool_units: u32,
    pub max_tool_units: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolCallSnapshot {
    pub tool_call_id: String,
    pub task_id: String,
    pub tool_name: String,
    pub lifecycle_state: String,
    pub output_json: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApprovalRequestSnapshot {
    pub approval_request_id: String,
    pub task_id: String,
    pub approval_state: String,
    pub requested_action: String,
    pub reason: String,
    pub resolution_note: String,
    pub command: Option<String>,
    pub path: Option<String>,
    pub workspace_root: Option<String>,
    pub sandbox_profile_name: String,
    pub estimated_tool_units: u32,
    pub risk_reason: String,
    pub pattern_key: String,
    pub operator_explanation: String,
    pub remembered_decision_state: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BackgroundJobSnapshot {
    pub background_job_id: String,
    pub task_id: String,
    pub lifecycle_state: String,
    pub job_type: String,
    pub due_at: String,
    pub output_json: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionDiagnosticsSnapshot {
    pub session: SessionSnapshot,
    pub latest_task: Option<TaskSnapshot>,
    pub latest_approval: Option<ApprovalRequestSnapshot>,
    pub latest_background_job: Option<BackgroundJobSnapshot>,
    pub tool_diagnostics: Option<ToolDiagnosticsSnapshot>,
    pub local_ecosystem: Option<LocalEcosystemSnapshot>,
    pub budget_usage: BudgetUsageSnapshot,
    pub runtime_events: Vec<RuntimeEventSnapshot>,
    pub latest_thinking_delta_count: Option<u32>,
    pub latest_thinking_event_summary: Option<String>,
    pub latest_provider_usage_summary: Option<String>,
    pub latest_provider_cost_summary: Option<String>,
    pub latest_context_pressure_state: Option<String>,
    pub latest_context_used_units: Option<u32>,
    pub latest_context_max_units: Option<u32>,
    pub context_effective_units_before: Option<u32>,
    pub context_effective_units_after: Option<u32>,
    pub reduction_apply_mode: Option<String>,
    pub reduction_apply_degraded_reason: Option<String>,
    pub memory_recall_state: Option<String>,
    pub memory_recall_count: Option<u32>,
    pub latest_memory_recall_summary: Option<String>,
    pub memory_recall_citations: Vec<MemoryRecallCitationSnapshot>,
    pub memory_recall_adapter_path: Option<String>,
    pub memory_recall_candidate_count: Option<u32>,
    pub memory_recall_scored_count: Option<u32>,
    pub memory_recall_post_min_score_count: Option<u32>,
    pub memory_recall_selected_count: Option<u32>,
    pub memory_recall_zero_match_bucket: Option<String>,
    pub memory_recall_degraded_reason: Option<String>,
    pub memory_recall_top_result_breakdown: Option<String>,
    pub tool_rule_projection_state: Option<String>,
    pub tool_rule_projection_count: Option<u32>,
    pub tool_rule_projection_rendered_chars: Option<u32>,
    pub tool_rule_projection_truncated: Option<bool>,
    pub tool_rule_projection_note: Option<String>,
    pub memory_deposition: Option<MemoryDepositionDiagnosticsSnapshot>,
    pub memory_recall_tool: Option<MemoryRecallToolDiagnosticsSnapshot>,
    pub memory_write_state: Option<String>,
    pub recovery_projection_state: Option<String>,
    pub latest_compression_summary: Option<String>,
    pub latest_checkpoint_id: Option<String>,
    pub latest_checkpoint_layer: Option<String>,
    pub latest_checkpoint_trigger_reason: Option<String>,
    pub latest_checkpoint_source_sequence_start: Option<i64>,
    pub latest_checkpoint_source_sequence_end: Option<i64>,
    pub latest_checkpoint_gap: Option<i64>,
    pub microcompact_available: Option<bool>,
    pub reactive_retry_available: Option<bool>,
    pub latest_retry_attempt_id: Option<String>,
    pub latest_retry_state: Option<String>,
    pub latest_retry_trigger_error: Option<String>,
    pub latest_retry_input_units_before: Option<u32>,
    pub latest_retry_input_units_after: Option<u32>,
    pub llm_compaction_policy_enabled: Option<bool>,
    pub llm_compaction_configured_mode: Option<String>,
    pub llm_compaction_active_mode: Option<String>,
    pub llm_compaction_breaker_state: Option<String>,
    pub llm_compaction_breaker_reason: Option<String>,
    pub llm_compaction_consecutive_failures: Option<u32>,
    pub latest_llm_compaction_attempt_id: Option<String>,
    pub latest_llm_compaction_attempt_layer: Option<String>,
    pub latest_llm_compaction_attempt_state: Option<String>,
    pub latest_llm_compaction_provider: Option<String>,
    pub latest_llm_compaction_model: Option<String>,
    pub latest_llm_compaction_input_units: Option<u32>,
    pub latest_llm_compaction_output_units: Option<u32>,
    pub latest_llm_compaction_fallback_reason: Option<String>,
    pub latest_llm_compaction_validation_failure: Option<String>,
    pub latest_llm_compaction_cost_micros: Option<u64>,
    pub llm_compaction_deterministic_fallback_available: Option<bool>,
    pub latest_provider_error_category: Option<String>,
    pub latest_provider_error_message: Option<String>,
    pub latest_provider_error_provider: Option<String>,
    pub latest_provider_error_model: Option<String>,
    pub latest_provider_error_note: Option<String>,
    pub active_provider: Option<String>,
    pub active_model: Option<String>,
    pub active_streaming_state: Option<String>,
    pub active_streaming_unsupported_reason: Option<String>,
    pub active_tool_calls_state: Option<String>,
    pub active_tool_calls_unsupported_reason: Option<String>,
    pub active_max_context_units: Option<u32>,
    pub latest_policy_tool_category: Option<String>,
    pub latest_policy_tool_scope: Option<String>,
    pub latest_policy_tool_permission_level: Option<String>,
    pub latest_policy_tool_toolset: Option<String>,
    pub latest_policy_tool_source: Option<String>,
    pub latest_policy_tool_availability: Option<String>,
    pub latest_policy_requires_approval_hint: Option<bool>,
    pub latest_sandbox_required_capabilities: Vec<String>,
    pub latest_sandbox_tool_permission_level: Option<String>,
    pub latest_sandbox_tool_toolset: Option<String>,
    pub latest_budget_tool_toolset: Option<String>,
    pub latest_budget_tool_source: Option<String>,
    pub latest_budget_default_compaction_rule: Option<String>,
    pub latest_tool_name: String,
    pub latest_tool_outcome: String,
    pub latest_tool_contract_kind: String,
    pub latest_tool_not_executed: bool,
    pub latest_tool_message: String,
    pub latest_failure_chain: Option<String>,
    pub latest_stuck_reason: Option<String>,
    pub latest_recovery_path: Option<String>,
    pub latest_replay_rebuild_source: Option<String>,
    pub latest_experience_id: Option<String>,
    pub latest_experience_outcome: Option<String>,
    pub latest_experience_extraction_status: Option<String>,
    pub latest_experience_summary: Option<String>,
    pub latest_channel_message_id: Option<String>,
    pub latest_channel_user_id: Option<String>,
    pub latest_channel_identity_binding_id: Option<String>,
    pub latest_channel_thread_binding_id: Option<String>,
    pub latest_channel_attachment_skipped_reason: Option<String>,
    pub latest_channel_ingress_diagnostic_id: Option<String>,
    pub latest_channel_source_event_id: Option<String>,
    pub profile_context_state: Option<String>,
    pub profile_context_count: Option<u32>,
    pub active_skill_version_count: Option<u32>,
    pub latest_active_skill_version_ids: Vec<String>,
    pub skill_context_state: Option<String>,
    pub learning_intent_count: Option<u32>,
    pub pending_learning_intent_count: Option<u32>,
    pub latest_learning_intent_kind: Option<String>,
    pub latest_learning_intent_state: Option<String>,
    pub latest_learning_route_target: Option<String>,
    pub learning_degraded_reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemoryRecallCitationSnapshot {
    pub memory_id: String,
    pub scope: String,
    pub score: u32,
    pub reason: String,
    pub matched_terms: Vec<String>,
    pub title: String,
    pub updated_at: String,
    pub degraded_reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemoryDepositionHygieneSnapshot {
    pub run_retention_limit: u32,
    pub candidate_retention_limit: u32,
    pub duplicate_window: u32,
    pub observed_run_count: u32,
    pub observed_candidate_count: u32,
    pub duplicate_count: u32,
    pub latest_duplicate_reason: Option<String>,
    pub accepted_count: u32,
    pub accepted_sanitized_count: u32,
    pub zero_accepted_run_streak: u32,
    pub misconfiguration_hints: Vec<String>,
    pub degraded_reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemoryDepositionDiagnosticsSnapshot {
    pub policy_enabled: bool,
    pub archivist_mode: String,
    pub archivist_trigger: String,
    pub archivist_preset: String,
    pub threshold_opt_in_effective: bool,
    pub threshold_turn_count: u32,
    pub threshold_tool_call_count: u32,
    pub threshold_context_pressure_basis_points: u32,
    pub latest_threshold_outcome: Option<String>,
    pub latest_run_trigger: Option<String>,
    pub latest_run_source_sequence_start: Option<i64>,
    pub latest_run_source_sequence_end: Option<i64>,
    pub proposed_count: u32,
    pub skipped_count: u32,
    pub accepted_count: u32,
    pub degraded_count: u32,
    pub duplicate_count: u32,
    pub latest_candidate_kind: Option<String>,
    pub latest_candidate_state: Option<String>,
    pub latest_skip_reason: Option<String>,
    pub latest_degraded_reason: Option<String>,
    pub latest_confidence_label: Option<String>,
    pub accepted_write_count: u32,
    pub accepted_write_sanitization_posture: String,
    pub confidence_vs_recall_score_note: String,
    pub diagnostics_degraded_reason: Option<String>,
    pub hygiene: Option<MemoryDepositionHygieneSnapshot>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemoryRecallToolDiagnosticsSnapshot {
    pub state: String,
    pub reason: String,
    pub citation_count: u32,
    pub summary: Option<String>,
    pub rendered_chars: u64,
    pub diagnostics_degraded_reason: Option<String>,
    pub adapter_path: String,
    pub candidate_count: u32,
    pub scored_count: u32,
    pub post_min_score_count: u32,
    pub selected_count: u32,
    pub zero_match_bucket: Option<String>,
    pub degraded_reason: Option<String>,
    pub top_result_breakdown: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemoryRecallOnDemandSnapshot {
    pub state: String,
    pub reason: String,
    pub summary: Option<String>,
    pub citations: Vec<MemoryRecallCitationSnapshot>,
    pub rendered_chars: u64,
    pub adapter_path: String,
    pub candidate_count: u32,
    pub scored_count: u32,
    pub post_min_score_count: u32,
    pub selected_count: u32,
    pub zero_match_bucket: Option<String>,
    pub degraded_reason: Option<String>,
    pub top_result_breakdown: Option<String>,
}

impl SessionDiagnosticsSnapshot {
    pub fn empty_for_test() -> Self {
        Self {
            session: SessionSnapshot {
                session_id: String::new(),
                lifecycle_state: String::new(),
                workspace_id: String::new(),
                runtime_event_count: 0,
                last_event_type: String::new(),
            },
            latest_task: None,
            latest_approval: None,
            latest_background_job: None,
            tool_diagnostics: None,
            local_ecosystem: None,
            budget_usage: BudgetUsageSnapshot {
                session_id: String::new(),
                consumed_tool_units: 0,
                max_tool_units: 0,
            },
            runtime_events: Vec::new(),
            latest_thinking_delta_count: None,
            latest_thinking_event_summary: None,
            latest_provider_usage_summary: None,
            latest_provider_cost_summary: None,
            latest_context_pressure_state: None,
            latest_context_used_units: None,
            latest_context_max_units: None,
            context_effective_units_before: None,
            context_effective_units_after: None,
            reduction_apply_mode: None,
            reduction_apply_degraded_reason: None,
            memory_recall_state: None,
            memory_recall_count: None,
            latest_memory_recall_summary: None,
            memory_recall_citations: Vec::new(),
            memory_recall_adapter_path: None,
            memory_recall_candidate_count: None,
            memory_recall_scored_count: None,
            memory_recall_post_min_score_count: None,
            memory_recall_selected_count: None,
            memory_recall_zero_match_bucket: None,
            memory_recall_degraded_reason: None,
            memory_recall_top_result_breakdown: None,
            tool_rule_projection_state: None,
            tool_rule_projection_count: None,
            tool_rule_projection_rendered_chars: None,
            tool_rule_projection_truncated: None,
            tool_rule_projection_note: None,
            memory_deposition: None,
            memory_recall_tool: None,
            memory_write_state: None,
            recovery_projection_state: None,
            latest_compression_summary: None,
            latest_checkpoint_id: None,
            latest_checkpoint_layer: None,
            latest_checkpoint_trigger_reason: None,
            latest_checkpoint_source_sequence_start: None,
            latest_checkpoint_source_sequence_end: None,
            latest_checkpoint_gap: None,
            microcompact_available: None,
            reactive_retry_available: None,
            latest_retry_attempt_id: None,
            latest_retry_state: None,
            latest_retry_trigger_error: None,
            latest_retry_input_units_before: None,
            latest_retry_input_units_after: None,
            llm_compaction_policy_enabled: None,
            llm_compaction_configured_mode: None,
            llm_compaction_active_mode: None,
            llm_compaction_breaker_state: None,
            llm_compaction_breaker_reason: None,
            llm_compaction_consecutive_failures: None,
            latest_llm_compaction_attempt_id: None,
            latest_llm_compaction_attempt_layer: None,
            latest_llm_compaction_attempt_state: None,
            latest_llm_compaction_provider: None,
            latest_llm_compaction_model: None,
            latest_llm_compaction_input_units: None,
            latest_llm_compaction_output_units: None,
            latest_llm_compaction_fallback_reason: None,
            latest_llm_compaction_validation_failure: None,
            latest_llm_compaction_cost_micros: None,
            llm_compaction_deterministic_fallback_available: None,
            latest_provider_error_category: None,
            latest_provider_error_message: None,
            latest_provider_error_provider: None,
            latest_provider_error_model: None,
            latest_provider_error_note: None,
            active_provider: None,
            active_model: None,
            active_streaming_state: None,
            active_streaming_unsupported_reason: None,
            active_tool_calls_state: None,
            active_tool_calls_unsupported_reason: None,
            active_max_context_units: None,
            latest_policy_tool_category: None,
            latest_policy_tool_scope: None,
            latest_policy_tool_permission_level: None,
            latest_policy_tool_toolset: None,
            latest_policy_tool_source: None,
            latest_policy_tool_availability: None,
            latest_policy_requires_approval_hint: None,
            latest_sandbox_required_capabilities: Vec::new(),
            latest_sandbox_tool_permission_level: None,
            latest_sandbox_tool_toolset: None,
            latest_budget_tool_toolset: None,
            latest_budget_tool_source: None,
            latest_budget_default_compaction_rule: None,
            latest_tool_name: String::new(),
            latest_tool_outcome: String::new(),
            latest_tool_contract_kind: String::new(),
            latest_tool_not_executed: false,
            latest_tool_message: String::new(),
            latest_failure_chain: None,
            latest_stuck_reason: None,
            latest_recovery_path: None,
            latest_replay_rebuild_source: None,
            latest_experience_id: None,
            latest_experience_outcome: None,
            latest_experience_extraction_status: None,
            latest_experience_summary: None,
            latest_channel_message_id: None,
            latest_channel_user_id: None,
            latest_channel_identity_binding_id: None,
            latest_channel_thread_binding_id: None,
            latest_channel_attachment_skipped_reason: None,
            latest_channel_ingress_diagnostic_id: None,
            latest_channel_source_event_id: None,
            profile_context_state: None,
            profile_context_count: None,
            active_skill_version_count: None,
            latest_active_skill_version_ids: Vec::new(),
            skill_context_state: None,
            learning_intent_count: None,
            pending_learning_intent_count: None,
            latest_learning_intent_kind: None,
            latest_learning_intent_state: None,
            latest_learning_route_target: None,
            learning_degraded_reason: None,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LocalEcosystemSnapshot {
    pub ecosystem_ready: bool,
    pub source_count: u32,
    pub visible_tool_count: u32,
    pub hidden_tool_count: u32,
    pub mcp_server_count: u32,
    pub skill_package_count: u32,
    pub plugin_source_count: u32,
    pub invalid_count: u32,
    pub trust_blocked_count: u32,
    pub credential_missing_count: u32,
    pub degraded_count: u32,
    pub conflicted_count: u32,
    pub side_effects: String,
    pub next_actions: Vec<String>,
    pub sources: Vec<EcosystemSourceSnapshot>,
    pub tools: Vec<EcosystemToolSnapshot>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EcosystemSourceSnapshot {
    pub source_id: String,
    pub display_name: String,
    pub source_kind: String,
    pub state: String,
    pub reason_code: String,
    pub original_reason_code: String,
    pub trust_state: String,
    pub credential_refs: Vec<String>,
    pub lifecycle_state: String,
    pub rollback_posture: String,
    pub latest_evidence: String,
    pub next_actions: Vec<String>,
    pub recoverable: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EcosystemToolSnapshot {
    pub tool_name: String,
    pub source_id: String,
    pub visibility: String,
    pub reason_code: String,
    pub original_reason_code: String,
    pub requires_approval: bool,
    pub required_sandbox_capabilities: Vec<String>,
    pub next_actions: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolRegistryConflictSnapshot {
    pub tool_name: String,
    pub source_names: Vec<String>,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolDiagnosticsEntrySnapshot {
    pub name: String,
    pub description: String,
    pub source: String,
    pub category: String,
    pub scope: String,
    pub permission_level: String,
    pub toolset: String,
    pub required_sandbox_capabilities: Vec<String>,
    pub requires_approval_hint: bool,
    pub availability: String,
    pub is_high_frequency: bool,
    pub max_result_bytes: Option<u32>,
    pub default_compaction_rule: String,
    pub concurrency_safe: bool,
    pub model_visible: bool,
    pub visibility_reason_code: String,
    pub visibility_reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExecutableSourceDiagnosticsSnapshot {
    pub source_kind: String,
    pub source_id: String,
    pub source_version: String,
    pub display_name: String,
    pub enabled: bool,
    pub state: String,
    pub reason_code: String,
    pub trust_policy_ref: Option<String>,
    pub required_sandbox_capabilities: Vec<String>,
    pub requires_approval_count: u32,
    pub tool_count: u32,
    pub normalized_tool_names: Vec<String>,
    pub required_env_names: Vec<String>,
    pub required_config_keys: Vec<String>,
    pub conflict_tool_names: Vec<String>,
    pub conflict_source_names: Vec<String>,
    pub next_action: Option<String>,
    pub lifecycle_state: String,
    pub latest_lifecycle_reason_code: String,
    pub latest_lifecycle_reason: String,
    pub recoverable: bool,
    pub rollback_posture: String,
    pub latest_runtime_kind: String,
    pub latest_runtime_source: String,
    pub latest_runtime_state: String,
    pub latest_runtime_version: String,
    pub latest_runtime_path_label: String,
    pub latest_runtime_reason_code: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolDiagnosticsSnapshot {
    pub registered_tool_count: u32,
    pub visible_tool_count: u32,
    pub conflict_count: u32,
    pub toolsets: Vec<String>,
    pub tools: Vec<ToolDiagnosticsEntrySnapshot>,
    pub conflicts: Vec<ToolRegistryConflictSnapshot>,
    pub executable_sources: Vec<ExecutableSourceDiagnosticsSnapshot>,
    pub mcp_runtime: Option<McpRuntimeDiagnosticsSnapshot>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpServerDiagnosticsSnapshot {
    pub server_id: String,
    pub transport: String,
    pub endpoint_summary: String,
    pub network_egress_posture: String,
    pub tls_policy: String,
    pub connection_state: String,
    pub catalog_state: String,
    pub trust_state: String,
    pub read_only: bool,
    pub tool_count: u32,
    pub resource_count: u32,
    pub conflict_owners: Vec<String>,
    pub reason_code: String,
    pub degraded_reason: String,
    pub latest_check_reason_code: String,
    pub latest_check_message: String,
    pub latest_check_checked_at: String,
    pub latest_check_transport: String,
    pub latest_check_network_egress_posture: String,
    pub latest_check_tls_policy: String,
    pub latest_runtime_kind: String,
    pub latest_runtime_source: String,
    pub latest_runtime_state: String,
    pub latest_runtime_version: String,
    pub latest_runtime_path_label: String,
    pub latest_runtime_reason_code: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpServerCheckEvidenceSnapshot {
    pub evidence_id: String,
    pub workspace_id: String,
    pub server_id: String,
    pub config_digest: String,
    pub runtime_state: String,
    pub reason_code: String,
    pub message: String,
    pub credential_refs: Vec<String>,
    pub trust_state: String,
    pub startup_result: String,
    pub timeout_ms: u64,
    pub tool_count: u32,
    pub resource_count: u32,
    pub degraded_resource_count: u32,
    pub degraded_tool_count: u32,
    pub transport: String,
    pub endpoint_summary: String,
    pub network_egress_posture: String,
    pub tls_policy: String,
    pub response_byte_bound: u64,
    pub transport_error_category: String,
    pub redaction_marker: String,
    pub checked_at: String,
    pub runtime_kind: String,
    pub runtime_source: String,
    pub runtime_resolution_state: String,
    pub runtime_version: String,
    pub runtime_path_label: String,
    pub runtime_reason_code: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpServerOperatorSnapshot {
    pub server_id: String,
    pub display_name: String,
    pub enabled: bool,
    pub transport: String,
    pub endpoint_summary: String,
    pub network_egress_posture: String,
    pub tls_policy: String,
    pub runtime_state: String,
    pub reason_code: String,
    pub config_digest: String,
    pub startup_policy: String,
    pub read_only: bool,
    pub credential_refs: Vec<String>,
    pub trust_state: String,
    pub allowed_tool_name_prefixes: Vec<String>,
    pub allowed_resource_uri_prefixes: Vec<String>,
    pub latest_check: Option<McpServerCheckEvidenceSnapshot>,
    pub next_action: String,
    pub runtime_kind: String,
    pub runtime_source: String,
    pub runtime_resolution_state: String,
    pub runtime_version: String,
    pub runtime_path_label: String,
    pub runtime_reason_code: String,
    pub authorization_state: Option<String>,
    pub authorization_reason_code: Option<String>,
    pub authorization_expiry: Option<String>,
    pub authorization_redaction_marker: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpServerAuthorizationStartSnapshot {
    pub server_id: String,
    pub job_id: String,
    pub verification_uri: String,
    pub user_code: String,
    pub expires_at: String,
    pub poll_interval_secs: u64,
    pub state: String,
    pub reason_code: String,
    pub redaction_marker: String,
    pub grant_type: String,
    pub authorization_url: String,
    pub redirect_uri: String,
    pub callback_address: String,
    pub binding_digest: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpAuthorizationSnapshot {
    pub server_id: String,
    pub state: String,
    pub reason_code: String,
    pub job_id: String,
    pub job_state: String,
    pub next_action: String,
    pub redaction_marker: String,
    pub grant_type: String,
    pub binding_digest: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExecutableSourceLifecycleEvidenceSnapshot {
    pub evidence_id: String,
    pub workspace_id: String,
    pub source_kind: String,
    pub source_id: String,
    pub tool_names: Vec<String>,
    pub action: String,
    pub previous_state: String,
    pub next_state: String,
    pub reason_code: String,
    pub reason: String,
    pub operator_intent_id: String,
    pub trust_state: String,
    pub credential_refs: Vec<String>,
    pub manifest_digest: String,
    pub tool_metadata_digest: String,
    pub rollback_posture: String,
    pub next_action: String,
    pub recorded_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExecutableSourceLifecycleSnapshot {
    pub source_kind: String,
    pub source_id: String,
    pub state: String,
    pub recoverable: bool,
    pub rollback_posture: String,
    pub latest_transition: Option<ExecutableSourceLifecycleEvidenceSnapshot>,
    pub next_action: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpResourceReadOutcomeSnapshot {
    pub server_id: String,
    pub transport: String,
    pub normalized_resource_uri: String,
    pub outcome: String,
    pub original_bytes: u32,
    pub returned_bytes: u32,
    pub truncated: bool,
    pub reason_code: String,
    pub truncation_reason_code: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpToolInvokeOutcomeSnapshot {
    pub server_id: String,
    pub transport: String,
    pub normalized_tool_name: String,
    pub raw_tool_name: String,
    pub outcome: String,
    pub original_bytes: u32,
    pub returned_bytes: u32,
    pub truncated: bool,
    pub reason_code: String,
    pub truncation_reason_code: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpRuntimeDiagnosticsSnapshot {
    pub configured_server_count: u32,
    pub active_connection_count: u32,
    pub degraded_connection_count: u32,
    pub conflict_count: u32,
    pub servers: Vec<McpServerDiagnosticsSnapshot>,
    pub latest_resource_read: Option<McpResourceReadOutcomeSnapshot>,
    pub latest_tool_invoke: Option<McpToolInvokeOutcomeSnapshot>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderRouteSummarySnapshot {
    pub provider: String,
    pub model: String,
    pub route_id: String,
    pub api_format: String,
    pub streaming_state: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderStatusSnapshot {
    pub provider: String,
    pub api_format: String,
    pub provider_family: String,
    pub api_version: Option<String>,
    pub active_model: String,
    pub base_url: Option<String>,
    pub api_key_env: Option<String>,
    pub timeout_secs: u64,
    pub streaming: bool,
    pub tool_calls: bool,
    pub max_context_units: Option<u32>,
    pub unsupported_feature_reason: Option<String>,
    pub streaming_state: String,
    pub streaming_unsupported_reason: Option<String>,
    pub tool_calls_state: String,
    pub tool_calls_unsupported_reason: Option<String>,
    pub runtime_implementation: String,
    pub active_route_summary: String,
    pub fallback_routes: Vec<ProviderRouteSummarySnapshot>,
    pub streaming_mode: String,
    pub catalog_validation_state: String,
    pub rollback_hint: String,
    pub latest_provider_check_status: String,
    pub latest_provider_check_reason: String,
    pub latest_provider_fallback_summary: String,
    pub latest_provider_error_category: String,
    pub latest_provider_error_message: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderProfileSnapshot {
    pub profile_id: String,
    pub profile_name: String,
    pub provider: String,
    pub provider_family: String,
    pub api_format: String,
    pub api_version: Option<String>,
    pub endpoint_posture: String,
    pub auth_source: String,
    pub credential_ref: Option<String>,
    pub base_url_host_summary: Option<String>,
    pub default_model: String,
    pub active_model: String,
    pub allowed_model_count: u32,
    pub tool_calls_state: String,
    pub tool_calls_unsupported_reason: Option<String>,
    pub streaming_state: String,
    pub streaming_unsupported_reason: Option<String>,
    pub max_context_units: u32,
    pub auto_compact_threshold: u32,
    pub readiness_state: String,
    pub trust_policy_ref: Option<String>,
    pub latest_check: Option<ProviderCheckEvidenceSnapshot>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderCheckEvidenceSnapshot {
    pub provider: String,
    pub provider_family: String,
    pub profile_name: String,
    pub profile_id: String,
    pub active_model: String,
    pub api_format: String,
    pub api_version: Option<String>,
    pub base_url_host_summary: Option<String>,
    pub transport: String,
    pub credential_ref: Option<String>,
    pub trust_state: String,
    pub endpoint_posture: String,
    pub redaction_marker: String,
    pub checked_at: String,
    pub status: String,
    pub reason_code: String,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExternalSourceTrustPolicySnapshot {
    pub source_kind: String,
    pub source_id: String,
    pub allowed_credential_scopes: Vec<String>,
    pub allowed_tool_permission_levels: Vec<String>,
    pub allowed_transports: Vec<String>,
    pub allow_network_egress: bool,
    pub allow_local_process: bool,
    pub secret_injection_mode: String,
    pub diagnostics_visibility: String,
    pub approval_requirement_override: Option<String>,
    pub redaction_policy_ref: Option<String>,
    pub readiness_state: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExternalSourceTrustUpsertRequest {
    pub source_kind: String,
    pub source_id: String,
    pub transport: String,
    pub allow_network_egress: bool,
    pub allow_local_process: bool,
    pub credential_scope: String,
    pub permission: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelDescriptorSnapshot {
    pub model: String,
    pub display_name: String,
    pub max_context_units: Option<u32>,
    pub supports_tools: bool,
    pub supports_streaming: bool,
    pub streaming_state: String,
    pub streaming_unsupported_reason: Option<String>,
    pub tool_calls_state: String,
    pub tool_calls_unsupported_reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskDiagnosticsSnapshot {
    pub task: TaskSnapshot,
    pub latest_approval: Option<ApprovalRequestSnapshot>,
    pub background_jobs: Vec<BackgroundJobSnapshot>,
    pub tool_calls: Vec<ToolCallSnapshot>,
    pub task_events: Vec<TaskEventSnapshot>,
    pub channel_prompt_evidence: Option<ChannelPromptEvidenceSnapshot>,
    pub draft_follow_up_resume: Option<DraftFollowUpResumeSnapshot>,
    pub latest_failure_chain: String,
    pub latest_stuck_reason: String,
    pub latest_recovery_path: String,
    pub latest_replay_rebuild_source: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChannelPromptEvidenceSnapshot {
    pub task_id: String,
    pub adapter_id: String,
    pub channel_kind: String,
    pub risk_class: String,
    pub external_message_id: String,
    pub external_thread_id: String,
    pub external_user_id: String,
    pub identity_binding_id: String,
    pub thread_binding_id: String,
    pub binding_state: String,
    pub attachment_skipped_reason: String,
    pub ingress_diagnostic_id: String,
    pub source_ingress_event_id: String,
    pub delivery_target: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GatewaySnapshot {
    pub name: String,
    pub description: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PluginSnapshot {
    pub name: String,
    pub description: String,
    pub allowed_rpcs: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillSnapshot {
    pub name: String,
    pub description: String,
    pub context_titles: Vec<String>,
    pub source: String,
    pub format: String,
    pub scan_verdict: String,
    pub is_attachable: bool,
    pub linked_file_count: u32,
    pub required_environment_variables: Vec<String>,
    pub required_config_keys: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtensionsCatalogSnapshot {
    pub gateways: Vec<GatewaySnapshot>,
    pub plugins: Vec<PluginSnapshot>,
    pub skills: Vec<SkillSnapshot>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillPackageSummarySnapshot {
    pub name: String,
    pub description: String,
    pub version: String,
    pub category: String,
    pub tags: Vec<String>,
    pub source: String,
    pub format: String,
    pub runtime_state: String,
    pub disabled_reason: String,
    pub scan_verdict: String,
    pub is_attachable: bool,
    pub readiness_state: String,
    pub linked_file_count: u32,
    pub reason_code: String,
    pub attach_decision: String,
    pub script_warning_count: u32,
    pub unsafe_linked_file_count: u32,
    pub oversized_linked_file_count: u32,
    pub redaction_marker: String,
    pub authoring_status: String,
    pub authoring_issue_count: u32,
    pub authoring_error_count: u32,
    pub authoring_warning_count: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillPackageLinkedFileSnapshot {
    pub relative_path: String,
    pub kind: String,
    pub size_bytes: u64,
    pub scan_state: String,
    pub reasons: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillAuthoringDiagnosticIssueSnapshot {
    pub severity: String,
    pub reason_code: String,
    pub source: String,
    pub message: String,
    pub next_action: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillAuthoringDiagnosticsSnapshot {
    pub skill_name: String,
    pub package_path: String,
    pub status: String,
    pub issue_count: u32,
    pub issues: Vec<SkillAuthoringDiagnosticIssueSnapshot>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillPackageInspectSnapshot {
    pub name: String,
    pub description: String,
    pub version: String,
    pub category: String,
    pub tags: Vec<String>,
    pub source: String,
    pub format: String,
    pub runtime_state: String,
    pub disabled_reason: String,
    pub platforms: Vec<String>,
    pub requires_toolsets: Vec<String>,
    pub required_environment_variables: Vec<String>,
    pub required_config_keys: Vec<String>,
    pub scan_verdict: String,
    pub scan_reasons: Vec<String>,
    pub is_attachable: bool,
    pub linked_files: Vec<SkillPackageLinkedFileSnapshot>,
    pub reason_code: String,
    pub attach_decision: String,
    pub script_warning_count: u32,
    pub unsafe_linked_file_count: u32,
    pub oversized_linked_file_count: u32,
    pub redaction_marker: String,
    pub authoring_diagnostics: Option<SkillAuthoringDiagnosticsSnapshot>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillPackageStateSnapshot {
    pub skill_name: String,
    pub runtime_state: String,
    pub disabled_reason: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillPackageFileViewSnapshot {
    pub skill_name: String,
    pub relative_path: String,
    pub content: String,
    pub size_bytes: u64,
    pub truncated: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillPackageExplanationSnapshot {
    pub skill_name: String,
    pub runtime_state: String,
    pub attach_decision: String,
    pub reason_code: String,
    pub reason: String,
    pub scan_verdict: String,
    pub disabled_reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RemoteRegistryRefreshSnapshot {
    pub evidence_id: String,
    pub registry_id: String,
    pub transport: String,
    pub reason_code: String,
    pub index_url_summary: String,
    pub entry_count: u64,
    pub blocked_entry_count: u64,
    pub degraded_entry_count: u64,
    pub redaction_marker: String,
    pub refreshed_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RemoteRegistrySourceOperatorSnapshot {
    pub registry_id: String,
    pub display_name: String,
    pub enabled: bool,
    pub transport: String,
    pub index_url_summary: String,
    pub trust_policy_ref: Option<String>,
    pub credential_ref: Option<String>,
    pub latest_refresh_reason_code: Option<String>,
    pub latest_refresh_entry_count: u64,
    pub latest_refresh_blocked_entry_count: u64,
    pub redaction_marker: String,
    pub next_action: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RemoteCatalogEntryOperatorSnapshot {
    pub registry_id: String,
    pub entry_id: String,
    pub kind: String,
    pub state: String,
    pub name: String,
    pub summary: String,
    pub publisher: String,
    pub version: String,
    pub digest_algorithm: String,
    pub digest: String,
    pub license: String,
    pub capability_declarations: Vec<String>,
    pub required_credentials: Vec<String>,
    pub required_transports: Vec<String>,
    pub declared_tools: Vec<String>,
    pub declared_resources: Vec<String>,
    pub sandbox_projection: String,
    pub approval_projection: String,
    pub budget_projection: String,
    pub compatibility_warnings: Vec<String>,
    pub reason_code: String,
    pub redaction_marker: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RemoteRegistryInstallReviewSnapshot {
    pub review_id: String,
    pub registry_id: String,
    pub entry_id: String,
    pub entry_kind: String,
    pub entry_name: String,
    pub entry_version: String,
    pub publisher: String,
    pub digest_algorithm: String,
    pub digest: String,
    pub license: String,
    pub capability_declarations: Vec<String>,
    pub required_credentials: Vec<String>,
    pub required_transports: Vec<String>,
    pub sandbox_projection: String,
    pub approval_projection: String,
    pub budget_projection: String,
    pub compatibility_warnings: Vec<String>,
    pub target_kind: String,
    pub target_summary: String,
    pub stageable: bool,
    pub decision: String,
    pub reason_code: String,
    pub reviewed_by: Option<String>,
    pub review_note: Option<String>,
    pub created_at: String,
    pub decided_at: Option<String>,
    pub redaction_marker: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RemoteRegistryStagedProposalSnapshot {
    pub proposal_id: String,
    pub review_id: String,
    pub registry_id: String,
    pub entry_id: String,
    pub source_digest_algorithm: String,
    pub source_digest: String,
    pub target_kind: String,
    pub target_summary: String,
    pub state: String,
    pub next_action: String,
    pub created_at: String,
    pub redaction_marker: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompatibilityEntrySnapshot {
    pub entry_id: String,
    pub legacy_surface: String,
    pub replacement_surface: String,
    pub status: String,
    pub operator_action: String,
    pub evidence_ref: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GatewayPromptSnapshot {
    pub session_id: String,
    pub task_id: String,
    pub task_lifecycle_state: String,
    pub created_session: bool,
    pub applied_skills: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChannelSnapshot {
    pub adapter_id: String,
    pub kind: String,
    pub state: String,
    pub risk_class: String,
    pub capabilities: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChannelThreadBindingSnapshot {
    pub thread_binding_id: String,
    pub adapter_id: String,
    pub external_thread_id: String,
    pub session_id: String,
    pub state: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChannelIdentityBindingSnapshot {
    pub identity_binding_id: String,
    pub adapter_id: String,
    pub external_user_id: String,
    pub state: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChannelBindingsSnapshot {
    pub identity_bindings: Vec<ChannelIdentityBindingSnapshot>,
    pub thread_bindings: Vec<ChannelThreadBindingSnapshot>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChannelBindingResetSnapshot {
    pub identity_binding: Option<ChannelIdentityBindingSnapshot>,
    pub thread_binding: Option<ChannelThreadBindingSnapshot>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChannelBindingDecisionSnapshot {
    pub binding_decision_id: String,
    pub adapter_id: String,
    pub external_user_id: String,
    pub external_thread_id: String,
    pub decision_kind: String,
    pub reason: String,
    pub operator_id: String,
    pub created_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChannelIngressDiagnosticSnapshot {
    pub ingress_diagnostic_id: String,
    pub adapter_id: String,
    pub external_message_id: String,
    pub external_thread_id: String,
    pub external_user_id: String,
    pub binding_state: String,
    pub duplicate_reason: String,
    pub out_of_order_reason: String,
    pub attachment_skipped_reason: String,
    pub payload_hash: String,
    pub cursor: String,
    pub received_at: String,
    pub normalized_at: String,
    pub binding_decision_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChannelDeliveryAttemptSnapshot {
    pub delivery_attempt_id: String,
    pub egress_event_id: String,
    pub state: String,
    pub details: String,
    pub retry_count: u32,
    pub max_attempts: u32,
    pub next_attempt_at: String,
    pub last_error: String,
    pub terminal_reason: String,
    pub adapter_payload_hash: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChannelDeliveryTickSnapshot {
    pub processed_attempts: u32,
    pub sent: u32,
    pub retry_scheduled: u32,
    pub degraded: u32,
    pub failed: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChannelDeliveryWorkerStatusSnapshot {
    pub enabled: bool,
    pub lease_name: String,
    pub lease_acquired: bool,
    pub holder_summary: String,
    pub held_by_current_process: bool,
    pub heartbeat_at: String,
    pub expires_at: String,
    pub last_tick_started_at: String,
    pub last_tick_finished_at: String,
    pub last_tick_result_summary: String,
    pub contention_state: String,
    pub backoff_reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChannelTestResultSnapshot {
    pub adapter_id: String,
    pub status: String,
    pub details: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChannelTransportTestResultSnapshot {
    pub adapter_id: String,
    pub status: String,
    pub details: String,
    pub checked_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChannelTransportPollSnapshot {
    pub adapter_id: String,
    pub cursor: String,
    pub next_cursor: String,
    pub polled_messages: u32,
    pub accepted_messages: u32,
    pub review_needed: u32,
    pub duplicate_messages: u32,
    pub degraded_reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FeishuCheckSnapshot {
    pub adapter_id: String,
    pub state: String,
    pub reason_code: String,
    pub transport: String,
    pub endpoint_host_summary: String,
    pub credential_ref_summary: Vec<String>,
    pub trust_posture: String,
    pub network_egress_posture: String,
    pub redaction_marker: String,
    pub message: Option<String>,
    pub checked_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChannelIngressSubmitSnapshot {
    pub session_id: String,
    pub task_id: String,
    pub task_lifecycle_state: String,
    pub created_session: bool,
    pub duplicate_ingress: bool,
    pub binding_state: String,
    pub binding_decision_id: String,
    pub ingress_diagnostic_id: String,
    pub duplicate_reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StewardshipGoalSnapshot {
    pub goal_id: String,
    pub title: String,
    pub state: String,
    pub success_criteria: String,
    pub stewardship_scope: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FollowUpTaskSnapshot {
    pub follow_up_task_id: String,
    pub goal_id: String,
    pub session_id: String,
    pub action_summary: String,
    pub state: String,
    pub ready_reason: String,
    pub cancel_reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DraftFollowUpResumeSnapshot {
    pub follow_up_task_id: String,
    pub goal_id: String,
    pub source_session_id: String,
    pub draft_task_id: String,
    pub status: String,
    pub autonomy_decision_kind: String,
    pub blocked_reason: String,
    pub delegation_scope_id: String,
    pub channel_adapter_id: String,
    pub external_thread_id: String,
    pub source_channel_message_id: String,
    pub trigger_evidence: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct WatchTriggerSnapshot {
    pub watch_trigger_id: String,
    pub goal_id: String,
    pub follow_up_task_id: String,
    pub kind: String,
    pub state: String,
    pub due_at: String,
    pub channel_adapter_id: String,
    pub external_thread_id: String,
    pub task_id: String,
    pub fire_reason: String,
    pub cancel_reason: String,
    pub origin_schedule_intent_id: String,
    pub recurrence_summary: String,
    pub timezone: String,
    pub next_due_at: String,
    pub last_fired_at: String,
    pub run_count: u32,
    pub failure_count: u32,
    pub scheduler_gate_policy: String,
    pub scheduler_gate_reason: String,
    pub pause_reason: String,
    pub degraded_reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ScheduleIntentSnapshot {
    pub schedule_intent_id: String,
    pub workspace_id: String,
    pub goal_id: String,
    pub goal_proposal: String,
    pub action_summary: String,
    pub recurrence_kind: String,
    pub recurrence_summary: String,
    pub timezone: String,
    pub next_due_at: String,
    pub target_action: String,
    pub target_channel_id: String,
    pub allowed_tools: Vec<String>,
    pub required_autonomy_level: String,
    pub source_text: String,
    pub prompt_guard_verdict: String,
    pub state: String,
    pub review_state: String,
    pub review_note: String,
    pub blocked_reason: String,
    pub cancel_reason: String,
    pub watch_trigger_created: bool,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ScheduleRunPreviewSnapshot {
    pub schedule_intent_id: String,
    pub watch_trigger_id: String,
    pub workspace_id: String,
    pub goal_id: String,
    pub action_summary: String,
    pub recurrence_summary: String,
    pub timezone: String,
    pub next_due_at: String,
    pub upcoming_due_at: Vec<String>,
    pub scheduler_gate_policy: String,
    pub scheduler_gate_reason: String,
    pub missed_run_policy: String,
    pub missed_run_outcome: String,
    pub retry_policy: String,
    pub retry_posture: String,
    pub reason_code: String,
    pub blocked_reason: String,
    pub degraded_reason: String,
    pub side_effects: String,
    pub redaction_marker: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GoalMemoryLinkSnapshot {
    pub goal_memory_link_id: String,
    pub goal_id: String,
    pub kind: String,
    pub source_id: String,
    pub source_description: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ScheduledAutomationRunSnapshot {
    pub scheduled_automation_run_id: String,
    pub workspace_id: String,
    pub goal_id: String,
    pub follow_up_task_id: String,
    pub watch_trigger_id: String,
    pub origin_schedule_intent_id: String,
    pub trigger_run_count: u32,
    pub kind: String,
    pub state: String,
    pub dedupe_key: String,
    pub action_summary: String,
    pub autonomy_level: String,
    pub autonomy_decision_kind: String,
    pub scheduler_gate_policy: String,
    pub scheduler_gate_reason: String,
    pub prompt_guard_verdict: String,
    pub approval_request_id: String,
    pub delivery_attempt_id: String,
    pub tool_call_id: String,
    pub draft_task_id: String,
    pub audit_event_id: String,
    pub blocked_reason: String,
    pub degraded_reason: String,
    pub graph_evidence_pointer: String,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ScheduledAutomationTickResult {
    pub inspected_count: u64,
    pub observed_count: u64,
    pub draft_created_count: u64,
    pub approval_created_count: u64,
    pub delivery_queued_count: u64,
    pub tool_executed_count: u64,
    pub blocked_count: u64,
    pub degraded_count: u64,
    pub deduped_count: u64,
    pub missed_count: u64,
    pub retry_scheduled_count: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemoryEvidenceProvenanceSnapshot {
    pub source_kind: String,
    pub source_identity: String,
    pub source_session_id: String,
    pub source_task_id: String,
    pub source_goal_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemoryEvidenceSnapshot {
    pub chunk_id: String,
    pub workspace_id: String,
    pub normalized_content: String,
    pub chunk_index: u32,
    pub score: u32,
    pub lifecycle_state: String,
    pub review_state: String,
    pub provenance: MemoryEvidenceProvenanceSnapshot,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemoryImportanceSnapshot {
    pub workspace_id: String,
    pub memory_id: String,
    pub tag: String,
    pub signal: String,
    pub source: String,
    pub review_state: String,
    pub operator_note: Option<String>,
    pub updated_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemoryQualitySnapshot {
    pub workspace_id: String,
    pub active_memory_count: u32,
    pub archived_memory_count: u32,
    pub deposition_pending_count: u32,
    pub deposition_accepted_count: u32,
    pub deposition_skipped_count: u32,
    pub deposition_rejected_count: u32,
    pub committed_importance_count: u32,
    pub skipped_deposition_rate_basis_points: u32,
    pub recall_zero_match_rate_basis_points: u32,
    pub recall_degraded_rate_basis_points: u32,
    pub recall_keyword_fallback_rate_basis_points: u32,
    pub recall_high_confidence_rate_basis_points: u32,
    pub vector_candidate_readiness: String,
    pub advisory_notes: Vec<String>,
    pub degraded_reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AggregatedDiagnosticsSnapshot {
    pub scope_kind: String,
    pub session_id: Option<String>,
    pub goal_id: Option<String>,
    pub channel_adapter_id: Option<String>,
    pub active_goal_id: Option<String>,
    pub latest_task_id: Option<String>,
    pub latest_channel_adapter_id: Option<String>,
    pub latest_channel_thread_id: Option<String>,
    pub latest_channel_message_id: Option<String>,
    pub latest_channel_delivery_state: Option<String>,
    pub latest_autonomy_decision_kind: Option<String>,
    pub latest_draft_status: Option<String>,
    pub latest_draft_task_id: Option<String>,
    pub follow_up_count: u32,
    pub ready_follow_up_count: u32,
    pub watch_trigger_count: u32,
    pub goal_memory_link_count: u32,
    pub memory_evidence_chunk_count: u32,
    pub memory_evidence_pending_review_count: u32,
    pub latest_memory_evidence_chunk_id: Option<String>,
    pub latest_memory_evidence_source_kind: Option<String>,
    pub latest_memory_evidence_lifecycle_state: Option<String>,
    pub memory_evidence_degraded_reason: Option<String>,
    pub learning_intent_count: u32,
    pub pending_learning_intent_count: u32,
    pub latest_learning_intent_kind: Option<String>,
    pub latest_learning_intent_state: Option<String>,
    pub latest_learning_route_target: Option<String>,
    pub learning_degraded_reason: Option<String>,
    pub latest_prompt_guard_verdict: Option<String>,
    pub latest_prompt_guard_reason_code: Option<String>,
    pub latest_tool_compaction_rule_id: Option<String>,
    pub latest_tool_compaction_original_bytes: Option<u32>,
    pub latest_tool_compaction_compacted_bytes: Option<u32>,
    pub latest_tool_compaction_reason: Option<String>,
    pub tool_compaction_degraded_reason: Option<String>,
    pub tool_registered_count: u32,
    pub tool_visible_count: u32,
    pub tool_conflict_count: u32,
    pub toolsets: Vec<String>,
    pub schedule_intent_count: u32,
    pub pending_schedule_intent_count: u32,
    pub latest_schedule_intent_id: Option<String>,
    pub latest_schedule_intent_state: Option<String>,
    pub latest_schedule_next_due_at: Option<String>,
    pub schedule_intent_degraded_reason: Option<String>,
    pub recurring_trigger_count: u32,
    pub due_recurring_trigger_count: u32,
    pub latest_recurring_trigger_id: Option<String>,
    pub latest_recurring_next_due_at: Option<String>,
    pub latest_recurring_last_fired_at: Option<String>,
    pub latest_scheduler_gate_policy: Option<String>,
    pub latest_scheduler_gate_reason: Option<String>,
    pub recurring_trigger_degraded_reason: Option<String>,
    pub scheduled_automation_run_count: u32,
    pub latest_scheduled_automation_run_id: Option<String>,
    pub latest_scheduled_automation_state: Option<String>,
    pub latest_scheduled_automation_kind: Option<String>,
    pub latest_scheduled_automation_autonomy_decision_kind: Option<String>,
    pub latest_scheduled_automation_delivery_attempt_id: Option<String>,
    pub latest_scheduled_automation_tool_call_id: Option<String>,
    pub latest_scheduled_automation_approval_request_id: Option<String>,
    pub scheduled_automation_degraded_reason: Option<String>,
    pub degraded_sections: Vec<String>,
    pub goal_memory_links: Vec<GoalMemoryLinkSnapshot>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReductionMetricsRollupSnapshot {
    pub workspace_id: String,
    pub policy_digest: String,
    pub policy_source: String,
    pub provider: String,
    pub model: String,
    pub effective_max_context_units: u32,
    pub invocation_kind: String,
    pub sample_schema_revision: u32,
    pub window_start_unix_secs: i64,
    pub window_end_unix_secs: i64,
    pub eligible_invocation_count: u64,
    pub apply_success_count: u64,
    pub noop_count: u64,
    pub context_exhausted_count: u64,
    pub compaction_disabled_count: u64,
    pub replay_baseline_skip_count: u64,
    pub degraded_reason_nonzero_count: u64,
    pub llm_attempt_count: u64,
    pub llm_breaker_open_count: u64,
    pub llm_validation_failure_count: u64,
    pub llm_provider_timeout_count: u64,
    pub effective_units_ratio_p95_x100: Option<u32>,
    pub insufficient_data: bool,
    pub insufficient_data_reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReductionMetricsRollupKeySnapshot {
    pub workspace_id: String,
    pub policy_digest: String,
    pub policy_source: String,
    pub provider: String,
    pub model: String,
    pub effective_max_context_units: u32,
    pub invocation_kind: String,
    pub sample_schema_revision: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecordCanaryPromotionAssessmentInput {
    pub workspace_id: String,
    pub baseline_key: ReductionMetricsRollupKeySnapshot,
    pub canary_key: ReductionMetricsRollupKeySnapshot,
    pub baseline_window_start_unix_secs: i64,
    pub baseline_window_end_unix_secs: i64,
    pub canary_window_start_unix_secs: i64,
    pub canary_window_end_unix_secs: i64,
    pub rollback_owner: String,
    pub operator_note: Option<String>,
    pub intent: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CanaryPromotionRecordSnapshot {
    pub record_id: String,
    pub workspace_id: String,
    pub baseline_policy_digest: String,
    pub canary_policy_digest: String,
    pub baseline_policy_source: String,
    pub canary_policy_source: String,
    pub provider: String,
    pub model: String,
    pub effective_max_context_units: u32,
    pub invocation_kind: String,
    pub sample_schema_revision: u32,
    pub baseline_window_start_unix_secs: i64,
    pub baseline_window_end_unix_secs: i64,
    pub canary_window_start_unix_secs: i64,
    pub canary_window_end_unix_secs: i64,
    pub baseline_eligible_invocation_count: u64,
    pub canary_eligible_invocation_count: u64,
    pub baseline_context_exhausted_rate_bps: u32,
    pub canary_context_exhausted_rate_bps: u32,
    pub baseline_compaction_disabled_rate_bps: u32,
    pub canary_compaction_disabled_rate_bps: u32,
    pub baseline_replay_baseline_skip_rate_bps: u32,
    pub canary_replay_baseline_skip_rate_bps: u32,
    pub baseline_llm_attempt_count: u64,
    pub canary_llm_attempt_count: u64,
    pub baseline_llm_breaker_open_count: u64,
    pub canary_llm_breaker_open_count: u64,
    pub baseline_llm_validation_failure_count: u64,
    pub canary_llm_validation_failure_count: u64,
    pub baseline_llm_provider_timeout_count: u64,
    pub canary_llm_provider_timeout_count: u64,
    pub baseline_pressure_p95_x100: Option<u32>,
    pub canary_pressure_p95_x100: Option<u32>,
    pub pressure_improvement_x100: Option<i32>,
    pub degraded_reason_nonzero: bool,
    pub slo_verdict: String,
    pub insufficient_data_reason: Option<String>,
    pub rollback_owner: String,
    pub operator_note: Option<String>,
    pub recorded_at_unix_secs: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReadinessCheckSnapshot {
    pub check_id: String,
    pub category: String,
    pub state: String,
    pub reason_code: String,
    pub message: String,
    pub evidence_json: String,
    pub next_action: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ReadinessSummarySnapshot {
    pub ready_count: u32,
    pub warning_count: u32,
    pub blocked_count: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReadinessSnapshot {
    pub snapshot_id: String,
    pub generated_at: String,
    pub workspace_id: String,
    pub session_id: Option<String>,
    pub overall_state: String,
    pub checks: Vec<ReadinessCheckSnapshot>,
    pub summary: ReadinessSummarySnapshot,
    pub next_actions: Vec<String>,
    pub side_effects: String,
}

impl ReadinessSnapshot {
    pub fn for_test_blocked() -> Self {
        Self {
            snapshot_id: "snapshot-1".to_owned(),
            generated_at: "2026-05-21T00:00:00Z".to_owned(),
            workspace_id: "default".to_owned(),
            session_id: None,
            overall_state: "blocked".to_owned(),
            checks: vec![ReadinessCheckSnapshot {
                check_id: "path.safety".to_owned(),
                category: "path".to_owned(),
                state: "blocked".to_owned(),
                reason_code: "readiness.path.sensitive_path".to_owned(),
                message: "path preview targets a sensitive path".to_owned(),
                evidence_json: r#"{"normalized_path_hint":".env"}"#.to_owned(),
                next_action: Some(
                    "Choose a non-sensitive workspace path before execution.".to_owned(),
                ),
            }],
            summary: ReadinessSummarySnapshot {
                ready_count: 0,
                warning_count: 0,
                blocked_count: 1,
            },
            next_actions: vec!["Choose a non-sensitive workspace path before execution.".to_owned()],
            side_effects: "none".to_owned(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ReadinessCommand {
    pub session_id: Option<String>,
    pub prompt_text: Option<String>,
    pub skill_names: Vec<String>,
    pub shell_command: Option<String>,
    pub path: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TriggerEvaluationSnapshot {
    pub fired_trigger_count: u64,
    pub ready_follow_up_count: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AutonomyLevelSnapshot {
    pub workspace_id: String,
    pub level: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DelegationScopeSnapshot {
    pub delegation_scope_id: String,
    pub workspace_id: String,
    pub goal_id: String,
    pub autonomy_level: String,
    pub allowed_actions: Vec<String>,
    pub allowed_tools: Vec<String>,
    pub allowed_channels: Vec<String>,
    pub state: String,
    pub grant_reason: String,
    pub revoke_reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AutonomyDecisionSnapshot {
    pub decision_kind: String,
    pub action_kind: String,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AutonomyAuditEventSnapshot {
    pub autonomy_audit_event_id: String,
    pub workspace_id: String,
    pub event_kind: String,
    pub delegation_scope_id: String,
    pub decision_kind: String,
    pub action_kind: String,
    pub reason: String,
    pub evidence: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GrantDelegationScopeCommand {
    pub workspace_id: String,
    pub goal_id: String,
    pub autonomy_level: String,
    pub allowed_actions: Vec<String>,
    pub allowed_tools: Vec<String>,
    pub allowed_channels: Vec<String>,
    pub starts_at: String,
    pub expires_at: String,
    pub grant_reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecideAutonomyCommand {
    pub workspace_id: String,
    pub action_kind: String,
    pub goal_id: Option<String>,
    pub session_id: Option<String>,
    pub channel_adapter_id: Option<String>,
    pub tool_name: Option<String>,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RememberedApprovalDecisionSnapshot {
    pub remembered_approval_id: String,
    pub profile_id: String,
    pub pattern_key: String,
    pub decision: String,
    pub note: String,
    pub created_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProfileFactSnapshot {
    pub profile_fact_id: String,
    pub profile_key: String,
    pub workspace_id: Option<String>,
    pub kind: String,
    pub scope: String,
    pub state: String,
    pub value: String,
    pub explanation: String,
    pub confidence: u32,
    pub stable_evidence_count: u32,
    pub source_experience_ids: Vec<String>,
    pub disabled_reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProfileExplanationSnapshot {
    pub profile_fact_id: String,
    pub explanation: String,
    pub source_experience_ids: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillCandidateSourceSnapshot {
    pub source_kind: String,
    pub source_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillCandidateContentBlockSnapshot {
    pub title: String,
    pub content: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillCandidateSnapshot {
    pub skill_candidate_id: String,
    pub dedupe_key: String,
    pub title: String,
    pub rationale: String,
    pub proposed_blocks: Vec<SkillCandidateContentBlockSnapshot>,
    pub source_links: Vec<SkillCandidateSourceSnapshot>,
    pub risk_label: String,
    pub state: String,
    pub confidence: u32,
    pub review_decision: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LearningIntentSourceSnapshot {
    pub source_kind: String,
    pub source_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LearningIntentRouteResultSnapshot {
    pub target: String,
    pub target_id: String,
    pub status: String,
    pub degraded_reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LearningIntentSnapshot {
    pub learning_intent_id: String,
    pub workspace_id: String,
    pub kind: String,
    pub proposed_content: String,
    pub confidence: u32,
    pub risk_label: String,
    pub dedupe_key: String,
    pub review_state: String,
    pub source_session_id: String,
    pub source_task_id: String,
    pub source_goal_id: String,
    pub source_links: Vec<LearningIntentSourceSnapshot>,
    pub route_result: Option<LearningIntentRouteResultSnapshot>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillVersionSnapshot {
    pub skill_version_id: String,
    pub version: u32,
    pub rollout_state: String,
    pub content_hash: String,
    pub context_titles: Vec<String>,
    pub usage_count: u64,
    pub successful_usage_count: u64,
    pub failed_usage_count: u64,
    pub operator_correction_count: u64,
    pub latest_outcome: Option<String>,
    pub source_candidate_id: Option<String>,
    pub filesystem_provenance_kind: Option<String>,
    pub filesystem_package_name: Option<String>,
    pub filesystem_package_version: Option<String>,
    pub filesystem_package_path: Option<String>,
    pub filesystem_operator_note: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillRegistryEntrySnapshot {
    pub skill_registry_entry_id: String,
    pub stable_name: String,
    pub display_name: String,
    pub description: String,
    pub state: String,
    pub active_version_id: Option<String>,
    pub source_candidate_id: Option<String>,
    pub versions: Vec<SkillVersionSnapshot>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillPackageExportSnapshot {
    pub skill_registry_entry_id: String,
    pub skill_version_id: String,
    pub stable_name: String,
    pub package_dir: String,
    pub skill_md_relative_path: String,
    pub content_hash: String,
    pub operator_note: String,
    pub overwritten: bool,
}

pub async fn fetch_status_snapshot(endpoint: String) -> Result<ControlPlaneStatusSnapshot> {
    let mut health = HealthControlClient::connect(endpoint.clone()).await?;
    let mut version = RuntimeControlClient::connect(endpoint.clone()).await?;
    let mut session = SessionControlClient::connect(endpoint).await?;

    let health = health.check(HealthCheckRequest {}).await?.into_inner();
    let version = version
        .get_version(GetVersionRequest {})
        .await?
        .into_inner();
    let session = session
        .get_session_shell(GetSessionShellRequest {})
        .await?
        .into_inner();

    Ok(ControlPlaneStatusSnapshot {
        service_name: health.service_name,
        status: health.status,
        crate_version: version.crate_version,
        protocol_version: version.protocol_version,
        phase: version.phase,
        session_store_ready: session.session_store_ready,
        supported_rpcs: session.supported_rpcs,
    })
}

pub async fn fetch_managed_runtime_statuses(
    endpoint: String,
) -> Result<Vec<ManagedRuntimeStatusSnapshot>> {
    let mut runtime = RuntimeControlClient::connect(endpoint).await?;
    let reply = runtime
        .list_managed_runtimes(ListManagedRuntimesRequest {
            cache_dir: String::new(),
        })
        .await?
        .into_inner();
    Ok(reply
        .runtimes
        .into_iter()
        .map(map_managed_runtime_status_snapshot)
        .collect())
}

pub async fn bootstrap_managed_runtime(
    endpoint: String,
    runtime_kind: String,
    download_source: String,
    checksum: String,
    cache_dir: Option<String>,
) -> Result<(String, String)> {
    let mut runtime = RuntimeControlClient::connect(endpoint).await?;
    let reply = runtime
        .bootstrap_managed_runtime(BootstrapManagedRuntimeRequest {
            runtime_kind,
            download_source,
            checksum,
            cache_dir: cache_dir.unwrap_or_default(),
        })
        .await?
        .into_inner();
    Ok((reply.evidence_json, reply.resolved_evidence_json))
}

pub async fn fetch_runtime_source_policies(
    endpoint: String,
) -> Result<Vec<RuntimeSourcePolicySnapshot>> {
    let mut runtime = RuntimeControlClient::connect(endpoint).await?;
    let reply = runtime
        .list_runtime_source_policies(ListRuntimeSourcePoliciesRequest {})
        .await?
        .into_inner();
    Ok(reply
        .policies
        .into_iter()
        .map(map_runtime_source_policy_snapshot)
        .collect())
}

pub async fn inspect_dependency_preparation(
    endpoint: String,
    manager: String,
    manifest_path_label: String,
    lockfile_path_label: Option<String>,
    dependency_root_label: Option<String>,
) -> Result<DependencyPreparationSnapshot> {
    let mut runtime = RuntimeControlClient::connect(endpoint).await?;
    let reply = runtime
        .inspect_dependency_preparation(InspectDependencyPreparationRequest {
            manager,
            manifest_path_label,
            lockfile_path_label,
            dependency_root_label,
        })
        .await?
        .into_inner();
    reply
        .snapshot
        .map(map_dependency_preparation_snapshot)
        .ok_or_else(|| anyhow::anyhow!("dependency preparation snapshot missing"))
}

pub async fn create_dependency_preparation_proposal(
    endpoint: String,
    manager: String,
    manifest_path_label: String,
    lockfile_path_label: Option<String>,
    dependency_root_label: Option<String>,
) -> Result<DependencyPreparationProposalSnapshot> {
    let mut runtime = RuntimeControlClient::connect(endpoint).await?;
    let reply = runtime
        .create_dependency_preparation_proposal(CreateDependencyPreparationProposalRequest {
            manager,
            manifest_path_label,
            lockfile_path_label,
            dependency_root_label,
        })
        .await?
        .into_inner();
    reply
        .proposal
        .map(map_dependency_preparation_proposal)
        .ok_or_else(|| anyhow::anyhow!("dependency preparation proposal missing"))
}

pub async fn review_dependency_preparation_proposal(
    endpoint: String,
    proposal_id: String,
    decision: String,
) -> Result<DependencyPreparationProposalSnapshot> {
    let mut runtime = RuntimeControlClient::connect(endpoint).await?;
    let reply = runtime
        .review_dependency_preparation_proposal(ReviewDependencyPreparationProposalRequest {
            proposal_id,
            decision,
        })
        .await?
        .into_inner();
    reply
        .proposal
        .map(map_dependency_preparation_proposal)
        .ok_or_else(|| anyhow::anyhow!("reviewed dependency proposal missing"))
}

pub async fn run_dependency_preparation_proposal(
    endpoint: String,
    proposal_id: String,
) -> Result<DependencyPreparationRunResult> {
    let mut runtime = RuntimeControlClient::connect(endpoint).await?;
    let reply = runtime
        .run_dependency_preparation_proposal(RunDependencyPreparationProposalRequest {
            proposal_id,
        })
        .await?
        .into_inner();
    Ok(DependencyPreparationRunResult {
        proposal_id: reply.proposal_id,
        state: reply.state,
        reason_code: reply.reason_code,
        message: reply.message,
    })
}

pub async fn list_runtime_cache_entries(
    endpoint: String,
    cache_dir: Option<String>,
) -> Result<Vec<RuntimeCacheEntrySnapshot>> {
    let mut runtime = RuntimeControlClient::connect(endpoint).await?;
    let reply = runtime
        .list_runtime_cache_entries(ListRuntimeCacheEntriesRequest {
            cache_dir: cache_dir.unwrap_or_default(),
        })
        .await?
        .into_inner();
    Ok(reply
        .entries
        .into_iter()
        .map(map_runtime_cache_entry)
        .collect())
}

pub async fn inspect_runtime_cache_entry(
    endpoint: String,
    cache_dir: Option<String>,
    cache_key: String,
) -> Result<RuntimeCacheEntrySnapshot> {
    let mut runtime = RuntimeControlClient::connect(endpoint).await?;
    let reply = runtime
        .inspect_runtime_cache_entry(InspectRuntimeCacheEntryRequest {
            cache_dir: cache_dir.unwrap_or_default(),
            cache_key,
        })
        .await?
        .into_inner();
    reply
        .entry
        .map(map_runtime_cache_entry)
        .ok_or_else(|| anyhow::anyhow!("runtime cache entry missing"))
}

pub async fn verify_runtime_cache_entry(
    endpoint: String,
    cache_dir: Option<String>,
    cache_key: String,
) -> Result<RuntimeCacheEntrySnapshot> {
    let mut runtime = RuntimeControlClient::connect(endpoint).await?;
    let reply = runtime
        .verify_runtime_cache_entry(VerifyRuntimeCacheEntryRequest {
            cache_dir: cache_dir.unwrap_or_default(),
            cache_key,
        })
        .await?
        .into_inner();
    reply
        .entry
        .map(map_runtime_cache_entry)
        .ok_or_else(|| anyhow::anyhow!("runtime cache entry missing"))
}

pub async fn create_runtime_cache_prune_proposal(
    endpoint: String,
    cache_dir: Option<String>,
) -> Result<RuntimeCachePruneProposalSnapshot> {
    let mut runtime = RuntimeControlClient::connect(endpoint).await?;
    let reply = runtime
        .create_runtime_cache_prune_proposal(CreateRuntimeCachePruneProposalRequest {
            cache_dir: cache_dir.unwrap_or_default(),
        })
        .await?
        .into_inner();
    reply
        .proposal
        .map(map_runtime_cache_prune_proposal)
        .ok_or_else(|| anyhow::anyhow!("runtime cache prune proposal missing"))
}

pub async fn apply_runtime_cache_cleanup(
    endpoint: String,
    cache_dir: Option<String>,
    apply: bool,
    proposal: RuntimeCachePruneProposalSnapshot,
) -> Result<RuntimeCacheCleanupEvidenceSnapshot> {
    let mut runtime = RuntimeControlClient::connect(endpoint).await?;
    let reply = runtime
        .apply_runtime_cache_cleanup(ApplyRuntimeCacheCleanupRequest {
            cache_dir: cache_dir.unwrap_or_default(),
            apply,
            proposal: Some(proto_runtime_cache_prune_proposal(proposal)),
        })
        .await?
        .into_inner();
    reply
        .evidence
        .map(map_runtime_cache_cleanup_evidence)
        .ok_or_else(|| anyhow::anyhow!("runtime cache cleanup evidence missing"))
}

pub async fn start_session(endpoint: String) -> Result<SessionSnapshot> {
    let mut session = SessionControlClient::connect(endpoint).await?;
    let reply = session
        .start_session(StartSessionRequest {})
        .await?
        .into_inner();

    Ok(SessionSnapshot {
        session_id: reply.session_id,
        lifecycle_state: reply.lifecycle_state,
        workspace_id: reply.workspace_id,
        runtime_event_count: reply.runtime_event_count,
        last_event_type: reply.last_event_type,
    })
}

pub async fn submit_prompt(
    endpoint: String,
    session_id: String,
    prompt_text: String,
) -> Result<SubmitPromptSnapshot> {
    submit_prompt_with_skills(endpoint, session_id, prompt_text, Vec::new()).await
}

pub async fn submit_prompt_with_skills(
    endpoint: String,
    session_id: String,
    prompt_text: String,
    skill_names: Vec<String>,
) -> Result<SubmitPromptSnapshot> {
    let mut session = SessionControlClient::connect(endpoint).await?;
    let reply = session
        .submit_prompt(SubmitPromptRequest {
            session_id,
            prompt_text,
            skill_names,
        })
        .await?
        .into_inner();

    Ok(SubmitPromptSnapshot {
        session_id: reply.session_id,
        lifecycle_state: reply.lifecycle_state,
        workspace_id: reply.workspace_id,
        assistant_text: reply.assistant_text,
        runtime_event_count: reply.runtime_event_count,
        last_event_type: reply.last_event_type,
        task_id: reply.task_id,
        task_lifecycle_state: reply.task_lifecycle_state,
        approval_request_id: reply.approval_request_id,
        approval_request_state: reply.approval_request_state,
        background_job_id: reply.background_job_id,
        background_job_state: reply.background_job_state,
        applied_skills: reply.applied_skills,
    })
}

pub async fn respond_approval(
    endpoint: String,
    approval_request_id: String,
    decision: String,
    note: String,
    remember_for_profile: bool,
) -> Result<ApprovalResponseSnapshot> {
    let mut approval = ApprovalControlClient::connect(endpoint).await?;
    let reply = approval
        .respond_approval(RespondApprovalRequest {
            approval_request_id,
            decision,
            note,
            remember_for_profile,
        })
        .await?
        .into_inner();

    Ok(ApprovalResponseSnapshot {
        approval_request_id: reply.approval_request_id,
        approval_state: reply.approval_state,
        task_id: reply.task_id,
        task_lifecycle_state: reply.task_lifecycle_state,
    })
}

pub async fn list_extensions(endpoint: String) -> Result<ExtensionsCatalogSnapshot> {
    let mut extensions = ExtensionControlClient::connect(endpoint).await?;
    let reply = extensions
        .list_extensions(ListExtensionsRequest {})
        .await?
        .into_inner();

    Ok(ExtensionsCatalogSnapshot {
        gateways: reply
            .gateways
            .into_iter()
            .map(|gateway| GatewaySnapshot {
                name: gateway.name,
                description: gateway.description,
            })
            .collect(),
        plugins: reply
            .plugins
            .into_iter()
            .map(|plugin| PluginSnapshot {
                name: plugin.name,
                description: plugin.description,
                allowed_rpcs: plugin.allowed_rpcs,
            })
            .collect(),
        skills: reply
            .skills
            .into_iter()
            .map(|skill| SkillSnapshot {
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
    })
}

pub async fn list_mcp_servers(endpoint: String) -> Result<Vec<McpServerOperatorSnapshot>> {
    let mut extensions = ExtensionControlClient::connect(endpoint).await?;
    let reply = extensions
        .list_mcp_servers(ListMcpServersRequest {})
        .await?
        .into_inner();

    Ok(reply
        .servers
        .into_iter()
        .map(map_mcp_server_operator_snapshot)
        .collect())
}

pub async fn inspect_mcp_server(
    endpoint: String,
    server_id: String,
) -> Result<Option<McpServerOperatorSnapshot>> {
    let mut extensions = ExtensionControlClient::connect(endpoint).await?;
    let reply = extensions
        .inspect_mcp_server(InspectMcpServerRequest { server_id })
        .await?
        .into_inner();

    Ok(reply.server.map(map_mcp_server_operator_snapshot))
}

pub async fn set_mcp_server_enabled(
    endpoint: String,
    server_id: String,
    enabled: bool,
    reason: String,
) -> Result<Option<McpServerOperatorSnapshot>> {
    let mut extensions = ExtensionControlClient::connect(endpoint).await?;
    let reply = extensions
        .set_mcp_server_enabled(SetMcpServerEnabledRequest {
            server_id,
            enabled,
            reason,
        })
        .await?
        .into_inner();

    Ok(reply.server.map(map_mcp_server_operator_snapshot))
}

pub async fn check_mcp_server(
    endpoint: String,
    server_id: String,
) -> Result<Option<McpServerCheckEvidenceSnapshot>> {
    let mut extensions = ExtensionControlClient::connect(endpoint).await?;
    let reply = extensions
        .check_mcp_server(zen_agent_proto::control::CheckMcpServerRequest { server_id })
        .await?
        .into_inner();

    Ok(reply.evidence.map(map_mcp_server_check_evidence))
}

pub async fn start_mcp_authorization(
    endpoint: String,
    server_id: String,
    pkce: bool,
) -> Result<Option<McpServerAuthorizationStartSnapshot>> {
    let mut extensions = ExtensionControlClient::connect(endpoint).await?;
    let reply = extensions
        .start_mcp_authorization(StartMcpAuthorizationRequest {
            server_id,
            grant_intent: if pkce { 2 } else { 0 },
        })
        .await?
        .into_inner();
    Ok(reply.authorization.map(map_mcp_authorization_start))
}

pub async fn get_mcp_authorization_status(
    endpoint: String,
    server_id: String,
) -> Result<Option<McpAuthorizationSnapshot>> {
    let mut extensions = ExtensionControlClient::connect(endpoint).await?;
    let reply = extensions
        .get_mcp_authorization_status(GetMcpAuthorizationStatusRequest { server_id })
        .await?
        .into_inner();
    Ok(reply.authorization.map(map_mcp_authorization_status))
}

pub async fn revoke_mcp_authorization(
    endpoint: String,
    server_id: String,
) -> Result<Option<McpAuthorizationSnapshot>> {
    let mut extensions = ExtensionControlClient::connect(endpoint).await?;
    let reply = extensions
        .revoke_mcp_authorization(RevokeMcpAuthorizationRequest { server_id })
        .await?
        .into_inner();
    Ok(reply.authorization.map(map_mcp_authorization_status))
}

pub async fn apply_mcp_registry_draft(
    endpoint: String,
    workspace_id: String,
    candidate_id: String,
    draft_digest: String,
    expected_config_revision: Option<String>,
) -> Result<Option<McpRegistryApplySnapshot>> {
    let mut extensions = ExtensionControlClient::connect(endpoint).await?;
    let reply = extensions
        .apply_mcp_registry_draft(ApplyMcpRegistryDraftRequest {
            workspace_id,
            candidate_id,
            draft_digest,
            expected_config_revision,
        })
        .await?
        .into_inner();
    Ok(reply.apply.map(|apply| McpRegistryApplySnapshot {
        state: apply.state,
        reason_code: apply.reason_code,
        config_revision: apply.config_revision,
        next_action: apply.next_action,
        redaction_marker: apply.redaction_marker,
    }))
}

pub async fn list_remote_registries(
    endpoint: String,
) -> Result<Vec<RemoteRegistrySourceOperatorSnapshot>> {
    let mut extensions = ExtensionControlClient::connect(endpoint).await?;
    let reply = extensions
        .list_remote_registries(ListRemoteRegistriesRequest {})
        .await?
        .into_inner();
    Ok(reply
        .registries
        .into_iter()
        .map(map_remote_registry_source_operator_snapshot)
        .collect())
}

pub async fn inspect_remote_registry(
    endpoint: String,
    registry_id: String,
) -> Result<Option<RemoteRegistrySourceOperatorSnapshot>> {
    let mut extensions = ExtensionControlClient::connect(endpoint).await?;
    let reply = extensions
        .inspect_remote_registry(InspectRemoteRegistryRequest { registry_id })
        .await?
        .into_inner();
    Ok(reply
        .registry
        .map(map_remote_registry_source_operator_snapshot))
}

pub async fn refresh_remote_registry(
    endpoint: String,
    registry_id: String,
) -> Result<Option<RemoteRegistryRefreshSnapshot>> {
    let mut extensions = ExtensionControlClient::connect(endpoint).await?;
    let reply = extensions
        .refresh_remote_registry(RefreshRemoteRegistryRequest { registry_id })
        .await?
        .into_inner();
    Ok(reply.refresh.map(map_remote_registry_refresh_snapshot))
}

pub async fn list_remote_catalog_entries(
    endpoint: String,
    registry_id: String,
) -> Result<Vec<RemoteCatalogEntryOperatorSnapshot>> {
    let mut extensions = ExtensionControlClient::connect(endpoint).await?;
    let reply = extensions
        .list_remote_catalog_entries(ListRemoteCatalogEntriesRequest { registry_id })
        .await?
        .into_inner();
    Ok(reply
        .entries
        .into_iter()
        .map(map_remote_catalog_entry_operator_snapshot)
        .collect())
}

pub async fn inspect_remote_catalog_entry(
    endpoint: String,
    registry_id: String,
    entry_id: String,
) -> Result<Option<RemoteCatalogEntryOperatorSnapshot>> {
    let mut extensions = ExtensionControlClient::connect(endpoint).await?;
    let reply = extensions
        .inspect_remote_catalog_entry(InspectRemoteCatalogEntryRequest {
            registry_id,
            entry_id,
        })
        .await?
        .into_inner();
    Ok(reply.entry.map(map_remote_catalog_entry_operator_snapshot))
}

pub async fn review_remote_catalog_entry(
    endpoint: String,
    registry_id: String,
    entry_id: String,
) -> Result<Option<RemoteRegistryInstallReviewSnapshot>> {
    let mut extensions = ExtensionControlClient::connect(endpoint).await?;
    let reply = extensions
        .review_remote_catalog_entry(ReviewRemoteCatalogEntryRequest {
            registry_id,
            entry_id,
        })
        .await?
        .into_inner();
    Ok(reply
        .review
        .map(map_remote_registry_install_review_snapshot))
}

pub async fn approve_remote_registry_review(
    endpoint: String,
    review_id: String,
    reviewed_by: String,
    review_note: String,
) -> Result<Option<RemoteRegistryInstallReviewSnapshot>> {
    let mut extensions = ExtensionControlClient::connect(endpoint).await?;
    let reply = extensions
        .approve_remote_registry_review(ApproveRemoteRegistryReviewRequest {
            review_id,
            reviewed_by,
            review_note,
        })
        .await?
        .into_inner();
    Ok(reply
        .review
        .map(map_remote_registry_install_review_snapshot))
}

pub async fn reject_remote_registry_review(
    endpoint: String,
    review_id: String,
    reviewed_by: String,
    review_note: String,
) -> Result<Option<RemoteRegistryInstallReviewSnapshot>> {
    let mut extensions = ExtensionControlClient::connect(endpoint).await?;
    let reply = extensions
        .reject_remote_registry_review(RejectRemoteRegistryReviewRequest {
            review_id,
            reviewed_by,
            review_note,
        })
        .await?
        .into_inner();
    Ok(reply
        .review
        .map(map_remote_registry_install_review_snapshot))
}

pub async fn list_remote_registry_staged_proposals(
    endpoint: String,
) -> Result<Vec<RemoteRegistryStagedProposalSnapshot>> {
    let mut extensions = ExtensionControlClient::connect(endpoint).await?;
    let reply = extensions
        .list_remote_registry_staged_proposals(ListRemoteRegistryStagedProposalsRequest {})
        .await?
        .into_inner();
    Ok(reply
        .proposals
        .into_iter()
        .map(map_remote_registry_staged_proposal_snapshot)
        .collect())
}

pub async fn inspect_executable_source_lifecycle(
    endpoint: String,
    source_kind: String,
    source_id: String,
) -> Result<Option<ExecutableSourceLifecycleSnapshot>> {
    let mut extensions = ExtensionControlClient::connect(endpoint).await?;
    let reply = extensions
        .inspect_executable_source_lifecycle(InspectExecutableSourceLifecycleRequest {
            source_kind,
            source_id,
        })
        .await?
        .into_inner();

    Ok(reply.source.map(map_executable_source_lifecycle_snapshot))
}

pub async fn set_executable_source_lifecycle(
    endpoint: String,
    source_kind: String,
    source_id: String,
    action: String,
    reason: String,
    rollback_posture: String,
) -> Result<Option<ExecutableSourceLifecycleSnapshot>> {
    let mut extensions = ExtensionControlClient::connect(endpoint).await?;
    let reply = extensions
        .set_executable_source_lifecycle(SetExecutableSourceLifecycleRequest {
            source_kind,
            source_id,
            action,
            reason,
            rollback_posture,
            operator_intent_id: "operator:cli".to_owned(),
        })
        .await?
        .into_inner();

    Ok(reply.source.map(map_executable_source_lifecycle_snapshot))
}

pub async fn submit_gateway_prompt(
    endpoint: String,
    gateway_name: String,
    external_thread_id: String,
    prompt_text: String,
    skill_names: Vec<String>,
) -> Result<GatewayPromptSnapshot> {
    let mut extensions = ExtensionControlClient::connect(endpoint).await?;
    let reply = extensions
        .submit_gateway_prompt(SubmitGatewayPromptRequest {
            gateway_name,
            external_thread_id,
            prompt_text,
            skill_names,
        })
        .await?
        .into_inner();

    Ok(GatewayPromptSnapshot {
        session_id: reply.session_id,
        task_id: reply.task_id,
        task_lifecycle_state: reply.task_lifecycle_state,
        created_session: reply.created_session,
        applied_skills: reply.applied_skills,
    })
}

pub async fn list_skill_packages(endpoint: String) -> Result<Vec<SkillPackageSummarySnapshot>> {
    let mut extensions = ExtensionControlClient::connect(endpoint).await?;
    let reply = extensions
        .list_skill_packages(ListSkillPackagesRequest {})
        .await?
        .into_inner();
    Ok(reply
        .packages
        .into_iter()
        .map(|package| SkillPackageSummarySnapshot {
            name: package.name,
            description: package.description,
            version: package.version,
            category: package.category,
            tags: package.tags,
            source: package.source,
            format: package.format,
            runtime_state: package.runtime_state,
            disabled_reason: package.disabled_reason,
            scan_verdict: package.scan_verdict,
            is_attachable: package.is_attachable,
            readiness_state: package.readiness_state,
            linked_file_count: package.linked_file_count,
            reason_code: package.reason_code,
            attach_decision: package.attach_decision,
            script_warning_count: package.script_warning_count,
            unsafe_linked_file_count: package.unsafe_linked_file_count,
            oversized_linked_file_count: package.oversized_linked_file_count,
            redaction_marker: package.redaction_marker,
            authoring_status: package.authoring_status,
            authoring_issue_count: package.authoring_issue_count,
            authoring_error_count: package.authoring_error_count,
            authoring_warning_count: package.authoring_warning_count,
        })
        .collect())
}

pub async fn inspect_skill_package(
    endpoint: String,
    skill_name: String,
) -> Result<SkillPackageInspectSnapshot> {
    let mut extensions = ExtensionControlClient::connect(endpoint).await?;
    let package = extensions
        .inspect_skill_package(InspectSkillPackageRequest { skill_name })
        .await?
        .into_inner()
        .package
        .ok_or_else(|| anyhow::anyhow!("skill package not found"))?;
    Ok(SkillPackageInspectSnapshot {
        name: package.name,
        description: package.description,
        version: package.version,
        category: package.category,
        tags: package.tags,
        source: package.source,
        format: package.format,
        runtime_state: package.runtime_state,
        disabled_reason: package.disabled_reason,
        platforms: package.platforms,
        requires_toolsets: package.requires_toolsets,
        required_environment_variables: package.required_environment_variables,
        required_config_keys: package.required_config_keys,
        scan_verdict: package.scan_verdict,
        scan_reasons: package.scan_reasons,
        is_attachable: package.is_attachable,
        linked_files: package
            .linked_files
            .into_iter()
            .map(|file| SkillPackageLinkedFileSnapshot {
                relative_path: file.relative_path,
                kind: file.kind,
                size_bytes: file.size_bytes,
                scan_state: file.scan_state,
                reasons: file.reasons,
            })
            .collect(),
        reason_code: package.reason_code,
        attach_decision: package.attach_decision,
        script_warning_count: package.script_warning_count,
        unsafe_linked_file_count: package.unsafe_linked_file_count,
        oversized_linked_file_count: package.oversized_linked_file_count,
        redaction_marker: package.redaction_marker,
        authoring_diagnostics: package.authoring_diagnostics.map(|diagnostics| {
            SkillAuthoringDiagnosticsSnapshot {
                skill_name: diagnostics.skill_name,
                package_path: diagnostics.package_path,
                status: diagnostics.status,
                issue_count: diagnostics.issue_count,
                issues: diagnostics
                    .issues
                    .into_iter()
                    .map(|issue| SkillAuthoringDiagnosticIssueSnapshot {
                        severity: issue.severity,
                        reason_code: issue.reason_code,
                        source: issue.source,
                        message: issue.message,
                        next_action: issue.next_action,
                    })
                    .collect(),
            }
        }),
    })
}

pub async fn view_skill_package_file(
    endpoint: String,
    skill_name: String,
    relative_path: String,
) -> Result<SkillPackageFileViewSnapshot> {
    let mut extensions = ExtensionControlClient::connect(endpoint).await?;
    let view = extensions
        .view_skill_package_file(ViewSkillPackageFileRequest {
            skill_name,
            relative_path,
        })
        .await?
        .into_inner();
    Ok(SkillPackageFileViewSnapshot {
        skill_name: view.skill_name,
        relative_path: view.relative_path,
        content: view.content,
        size_bytes: view.size_bytes,
        truncated: view.truncated,
    })
}

pub async fn set_skill_package_state(
    endpoint: String,
    skill_name: String,
    runtime_state: String,
    disabled_reason: String,
) -> Result<SkillPackageStateSnapshot> {
    let mut extensions = ExtensionControlClient::connect(endpoint).await?;
    let state = extensions
        .set_skill_package_state(SetSkillPackageStateRequest {
            skill_name,
            runtime_state,
            disabled_reason,
        })
        .await?
        .into_inner();
    Ok(SkillPackageStateSnapshot {
        skill_name: state.skill_name,
        runtime_state: state.runtime_state,
        disabled_reason: state.disabled_reason,
        updated_at: state.updated_at,
    })
}

pub async fn explain_skill_package(
    endpoint: String,
    skill_name: String,
) -> Result<SkillPackageExplanationSnapshot> {
    let mut extensions = ExtensionControlClient::connect(endpoint).await?;
    let explanation = extensions
        .explain_skill_package(ExplainSkillPackageRequest { skill_name })
        .await?
        .into_inner();
    Ok(SkillPackageExplanationSnapshot {
        skill_name: explanation.skill_name,
        runtime_state: explanation.runtime_state,
        attach_decision: explanation.attach_decision,
        reason_code: explanation.reason_code,
        reason: explanation.reason,
        scan_verdict: explanation.scan_verdict,
        disabled_reason: explanation.disabled_reason,
    })
}

pub async fn list_channels(endpoint: String) -> Result<Vec<ChannelSnapshot>> {
    let mut channels = ChannelControlClient::connect(endpoint).await?;
    let reply = channels
        .list_channels(ListChannelsRequest {})
        .await?
        .into_inner();
    Ok(reply
        .channels
        .into_iter()
        .map(map_channel_snapshot)
        .collect())
}

pub async fn set_channel_enabled(
    endpoint: String,
    adapter_id: String,
    enabled: bool,
) -> Result<Option<ChannelSnapshot>> {
    let mut channels = ChannelControlClient::connect(endpoint).await?;
    let reply = channels
        .set_channel_enabled(SetChannelEnabledRequest {
            adapter_id,
            enabled,
        })
        .await?
        .into_inner();
    Ok(reply.channel.map(map_channel_snapshot))
}

pub async fn test_channel(
    endpoint: String,
    adapter_id: String,
) -> Result<ChannelTestResultSnapshot> {
    let mut channels = ChannelControlClient::connect(endpoint).await?;
    let reply = channels
        .test_channel(TestChannelRequest { adapter_id })
        .await?
        .into_inner();
    Ok(ChannelTestResultSnapshot {
        adapter_id: reply.adapter_id,
        status: reply.status,
        details: reply.details,
    })
}

pub async fn test_channel_transport(
    endpoint: String,
    adapter_id: String,
) -> Result<ChannelTransportTestResultSnapshot> {
    let mut channels = ChannelControlClient::connect(endpoint).await?;
    let reply = channels
        .test_channel_transport(TestChannelTransportRequest { adapter_id })
        .await?
        .into_inner();
    Ok(map_channel_transport_test_snapshot(reply))
}

pub async fn poll_channel_transport(
    endpoint: String,
    adapter_id: String,
    cursor: Option<String>,
    limit: usize,
) -> Result<ChannelTransportPollSnapshot> {
    let mut channels = ChannelControlClient::connect(endpoint).await?;
    let reply = channels
        .poll_channel_transport(PollChannelTransportRequest {
            adapter_id,
            cursor: cursor.unwrap_or_default(),
            limit: limit as u32,
        })
        .await?
        .into_inner();
    Ok(map_channel_transport_poll_snapshot(reply))
}

pub async fn submit_channel_ingress(
    endpoint: String,
    adapter_id: String,
    external_message_id: String,
    external_thread_id: String,
    external_user_id: String,
    text: String,
) -> Result<ChannelIngressSubmitSnapshot> {
    let mut channels = ChannelControlClient::connect(endpoint).await?;
    let reply = channels
        .submit_channel_ingress(SubmitChannelIngressRequest {
            adapter_id,
            external_message_id,
            external_thread_id,
            external_user_id,
            text,
            attachments_json: "[]".to_owned(),
            skill_names: vec![],
        })
        .await?
        .into_inner();
    Ok(ChannelIngressSubmitSnapshot {
        session_id: reply.session_id,
        task_id: reply.task_id,
        task_lifecycle_state: reply.task_lifecycle_state,
        created_session: reply.created_session,
        duplicate_ingress: reply.duplicate_ingress,
        binding_state: reply.binding_state,
        binding_decision_id: reply.binding_decision_id,
        ingress_diagnostic_id: reply.ingress_diagnostic_id,
        duplicate_reason: reply.duplicate_reason,
    })
}

pub async fn list_channel_bindings(
    endpoint: String,
    adapter_id: Option<String>,
) -> Result<ChannelBindingsSnapshot> {
    let mut channels = ChannelControlClient::connect(endpoint).await?;
    let reply = channels
        .list_channel_bindings(ListChannelBindingsRequest {
            adapter_id: adapter_id.unwrap_or_default(),
        })
        .await?
        .into_inner();
    Ok(ChannelBindingsSnapshot {
        identity_bindings: reply
            .identity_bindings
            .into_iter()
            .map(map_channel_identity_binding_snapshot)
            .collect(),
        thread_bindings: reply
            .thread_bindings
            .into_iter()
            .map(map_channel_thread_binding_snapshot)
            .collect(),
    })
}

pub async fn approve_channel_binding(
    endpoint: String,
    adapter_id: String,
    external_user_id: String,
    external_thread_id: String,
    workspace_id: String,
    session_id: Option<String>,
    reason: String,
    operator_id: String,
) -> Result<Option<ChannelBindingDecisionSnapshot>> {
    let mut channels = ChannelControlClient::connect(endpoint).await?;
    let reply = channels
        .approve_channel_binding(ApproveChannelBindingRequest {
            adapter_id,
            external_user_id,
            external_thread_id,
            workspace_id,
            session_id: session_id.unwrap_or_default(),
            reason,
            operator_id,
        })
        .await?
        .into_inner();
    Ok(reply.decision.map(map_channel_binding_decision_snapshot))
}

pub async fn reject_channel_binding(
    endpoint: String,
    adapter_id: String,
    external_user_id: String,
    external_thread_id: String,
    workspace_id: String,
    reason: String,
    operator_id: String,
) -> Result<Option<ChannelBindingDecisionSnapshot>> {
    let mut channels = ChannelControlClient::connect(endpoint).await?;
    let reply = channels
        .reject_channel_binding(RejectChannelBindingRequest {
            adapter_id,
            external_user_id,
            external_thread_id,
            workspace_id,
            reason,
            operator_id,
        })
        .await?
        .into_inner();
    Ok(reply.decision.map(map_channel_binding_decision_snapshot))
}

pub async fn reset_channel_binding(
    endpoint: String,
    binding_kind: String,
    binding_id: String,
    reason: String,
    operator_id: String,
) -> Result<ChannelBindingResetSnapshot> {
    let mut channels = ChannelControlClient::connect(endpoint).await?;
    let reply = channels
        .reset_channel_binding(ResetChannelBindingRequest {
            binding_kind,
            binding_id,
            reason,
            operator_id,
        })
        .await?
        .into_inner();
    Ok(ChannelBindingResetSnapshot {
        identity_binding: reply
            .identity_binding
            .map(map_channel_identity_binding_snapshot),
        thread_binding: reply
            .thread_binding
            .map(map_channel_thread_binding_snapshot),
    })
}

pub async fn rebind_channel_thread(
    endpoint: String,
    thread_binding_id: String,
    session_id: String,
    workspace_id: String,
    reason: String,
    operator_id: String,
) -> Result<Option<ChannelThreadBindingSnapshot>> {
    let mut channels = ChannelControlClient::connect(endpoint).await?;
    let reply = channels
        .rebind_channel_thread(RebindChannelThreadRequest {
            thread_binding_id,
            session_id,
            workspace_id,
            reason,
            operator_id,
        })
        .await?
        .into_inner();
    Ok(reply
        .thread_binding
        .map(map_channel_thread_binding_snapshot))
}

pub async fn list_channel_binding_decisions(
    endpoint: String,
    adapter_id: Option<String>,
    limit: usize,
) -> Result<Vec<ChannelBindingDecisionSnapshot>> {
    let mut channels = ChannelControlClient::connect(endpoint).await?;
    let reply = channels
        .list_channel_binding_decisions(ListChannelBindingDecisionsRequest {
            adapter_id: adapter_id.unwrap_or_default(),
            limit: limit as u32,
        })
        .await?
        .into_inner();
    Ok(reply
        .decisions
        .into_iter()
        .map(map_channel_binding_decision_snapshot)
        .collect())
}

pub async fn list_channel_ingress_diagnostics(
    endpoint: String,
    adapter_id: Option<String>,
    limit: usize,
) -> Result<Vec<ChannelIngressDiagnosticSnapshot>> {
    let mut channels = ChannelControlClient::connect(endpoint).await?;
    let reply = channels
        .list_channel_ingress_diagnostics(ListChannelIngressDiagnosticsRequest {
            adapter_id: adapter_id.unwrap_or_default(),
            limit: limit as u32,
        })
        .await?
        .into_inner();
    Ok(reply
        .diagnostics
        .into_iter()
        .map(map_channel_ingress_diagnostic_snapshot)
        .collect())
}

pub async fn list_channel_thread_bindings(
    endpoint: String,
    adapter_id: Option<String>,
) -> Result<Vec<ChannelThreadBindingSnapshot>> {
    let mut channels = ChannelControlClient::connect(endpoint).await?;
    let reply = channels
        .list_channel_thread_bindings(ListChannelThreadBindingsRequest {
            adapter_id: adapter_id.unwrap_or_default(),
        })
        .await?
        .into_inner();
    Ok(reply
        .bindings
        .into_iter()
        .map(map_channel_thread_binding_snapshot)
        .collect())
}

pub async fn list_channel_delivery_attempts(
    endpoint: String,
    limit: usize,
) -> Result<Vec<ChannelDeliveryAttemptSnapshot>> {
    let mut channels = ChannelControlClient::connect(endpoint).await?;
    let reply = channels
        .list_channel_delivery_attempts(ListChannelDeliveryAttemptsRequest {
            limit: limit as u32,
        })
        .await?
        .into_inner();
    Ok(reply
        .attempts
        .into_iter()
        .map(map_channel_delivery_attempt_snapshot)
        .collect())
}

pub async fn fetch_channel_delivery_worker_status(
    endpoint: String,
) -> Result<ChannelDeliveryWorkerStatusSnapshot> {
    let mut channels = ChannelControlClient::connect(endpoint).await?;
    let reply = channels
        .get_channel_delivery_worker_status(GetChannelDeliveryWorkerStatusRequest {})
        .await?
        .into_inner();
    let status = reply
        .status
        .ok_or_else(|| anyhow::anyhow!("channel delivery worker status missing"))?;
    Ok(map_channel_delivery_worker_status_snapshot(status))
}

pub async fn tick_channel_delivery(
    endpoint: String,
    limit: usize,
) -> Result<ChannelDeliveryTickSnapshot> {
    let mut channels = ChannelControlClient::connect(endpoint).await?;
    let reply = channels
        .tick_channel_delivery(TickChannelDeliveryRequest {
            limit: limit as u32,
        })
        .await?
        .into_inner();
    Ok(map_channel_delivery_tick_snapshot(reply))
}

pub async fn tick_channel_transport_delivery(
    endpoint: String,
    adapter_id: String,
    limit: usize,
) -> Result<ChannelDeliveryTickSnapshot> {
    let mut channels = ChannelControlClient::connect(endpoint).await?;
    let reply = channels
        .tick_channel_transport_delivery(TickChannelTransportDeliveryRequest {
            adapter_id,
            limit: limit as u32,
        })
        .await?
        .into_inner();
    Ok(map_channel_transport_delivery_tick_snapshot(reply))
}

pub async fn run_feishu_transport_check(
    endpoint: String,
    adapter_id: String,
) -> Result<FeishuCheckSnapshot> {
    let mut channels = ChannelControlClient::connect(endpoint).await?;
    let reply = channels
        .run_feishu_transport_check(RunFeishuTransportCheckRequest {
            adapter_id,
            operator_id: "operator:cli".to_owned(),
        })
        .await?
        .into_inner();
    let check = reply
        .check
        .ok_or_else(|| anyhow::anyhow!("feishu check snapshot missing"))?;
    Ok(FeishuCheckSnapshot {
        adapter_id: check.adapter_id,
        state: check.state,
        reason_code: check.reason_code,
        transport: check.transport,
        endpoint_host_summary: check.endpoint_host_summary,
        credential_ref_summary: check.credential_ref_summary,
        trust_posture: check.trust_posture,
        network_egress_posture: check.network_egress_posture,
        redaction_marker: check.redaction_marker,
        message: check.message,
        checked_at: check.checked_at,
    })
}

pub async fn create_stewardship_goal(
    endpoint: String,
    title: String,
    success_criteria: String,
    stewardship_scope: String,
) -> Result<Option<StewardshipGoalSnapshot>> {
    let mut stewardship = StewardshipControlClient::connect(endpoint).await?;
    let reply = stewardship
        .create_stewardship_goal(CreateStewardshipGoalRequest {
            title,
            success_criteria,
            stewardship_scope,
        })
        .await?
        .into_inner();
    Ok(reply.goal.map(map_stewardship_goal_snapshot))
}

pub async fn list_stewardship_goals(
    endpoint: String,
    state: Option<String>,
    limit: usize,
) -> Result<Vec<StewardshipGoalSnapshot>> {
    let mut stewardship = StewardshipControlClient::connect(endpoint).await?;
    let reply = stewardship
        .list_stewardship_goals(ListStewardshipGoalsRequest {
            state: state.unwrap_or_default(),
            limit: limit as u32,
        })
        .await?
        .into_inner();
    Ok(reply
        .goals
        .into_iter()
        .map(map_stewardship_goal_snapshot)
        .collect())
}

pub async fn get_stewardship_goal(
    endpoint: String,
    goal_id: String,
) -> Result<Option<StewardshipGoalSnapshot>> {
    let mut stewardship = StewardshipControlClient::connect(endpoint).await?;
    let reply = stewardship
        .get_stewardship_goal(GetStewardshipGoalRequest { goal_id })
        .await?
        .into_inner();
    Ok(reply.goal.map(map_stewardship_goal_snapshot))
}

pub async fn close_stewardship_goal(
    endpoint: String,
    goal_id: String,
    reason: String,
) -> Result<Option<StewardshipGoalSnapshot>> {
    let mut stewardship = StewardshipControlClient::connect(endpoint).await?;
    let reply = stewardship
        .close_stewardship_goal(CloseStewardshipGoalRequest { goal_id, reason })
        .await?
        .into_inner();
    Ok(reply.goal.map(map_stewardship_goal_snapshot))
}

pub async fn create_follow_up(
    endpoint: String,
    goal_id: String,
    session_id: String,
    action_summary: String,
) -> Result<Option<FollowUpTaskSnapshot>> {
    let mut stewardship = StewardshipControlClient::connect(endpoint).await?;
    let reply = stewardship
        .create_follow_up(CreateFollowUpRequest {
            goal_id,
            session_id,
            action_summary,
        })
        .await?
        .into_inner();
    Ok(reply.follow_up.map(map_follow_up_snapshot))
}

pub async fn list_follow_ups(
    endpoint: String,
    goal_id: String,
    limit: usize,
) -> Result<Vec<FollowUpTaskSnapshot>> {
    let mut stewardship = StewardshipControlClient::connect(endpoint).await?;
    let reply = stewardship
        .list_follow_ups(ListFollowUpsRequest {
            goal_id,
            limit: limit as u32,
        })
        .await?
        .into_inner();
    Ok(reply
        .follow_ups
        .into_iter()
        .map(map_follow_up_snapshot)
        .collect())
}

pub async fn get_follow_up(
    endpoint: String,
    follow_up_task_id: String,
) -> Result<Option<FollowUpTaskSnapshot>> {
    let mut stewardship = StewardshipControlClient::connect(endpoint).await?;
    let reply = stewardship
        .get_follow_up(GetFollowUpRequest { follow_up_task_id })
        .await?
        .into_inner();
    Ok(reply.follow_up.map(map_follow_up_snapshot))
}

pub async fn cancel_follow_up(
    endpoint: String,
    follow_up_task_id: String,
    reason: String,
) -> Result<Option<FollowUpTaskSnapshot>> {
    let mut stewardship = StewardshipControlClient::connect(endpoint).await?;
    let reply = stewardship
        .cancel_follow_up(CancelFollowUpRequest {
            follow_up_task_id,
            reason,
        })
        .await?
        .into_inner();
    Ok(reply.follow_up.map(map_follow_up_snapshot))
}

pub async fn explain_follow_up(endpoint: String, follow_up_task_id: String) -> Result<String> {
    let mut stewardship = StewardshipControlClient::connect(endpoint).await?;
    let reply = stewardship
        .explain_follow_up(ExplainFollowUpRequest { follow_up_task_id })
        .await?
        .into_inner();
    Ok(reply.explanation)
}

pub async fn create_watch_trigger(
    endpoint: String,
    goal_id: String,
    follow_up_task_id: String,
    kind: String,
    due_at: String,
    channel_adapter_id: String,
    external_thread_id: String,
    task_id: String,
) -> Result<Option<WatchTriggerSnapshot>> {
    let mut stewardship = StewardshipControlClient::connect(endpoint).await?;
    let reply = stewardship
        .create_watch_trigger(CreateWatchTriggerRequest {
            goal_id,
            follow_up_task_id,
            kind,
            due_at,
            channel_adapter_id,
            external_thread_id,
            task_id,
        })
        .await?
        .into_inner();
    Ok(reply.trigger.map(map_watch_trigger_snapshot))
}

pub async fn list_watch_triggers(
    endpoint: String,
    goal_id: String,
    limit: usize,
) -> Result<Vec<WatchTriggerSnapshot>> {
    let mut stewardship = StewardshipControlClient::connect(endpoint).await?;
    let reply = stewardship
        .list_watch_triggers(ListWatchTriggersRequest {
            goal_id,
            limit: limit as u32,
        })
        .await?
        .into_inner();
    Ok(reply
        .triggers
        .into_iter()
        .map(map_watch_trigger_snapshot)
        .collect())
}

pub async fn create_schedule_intent(
    endpoint: String,
    workspace_id: String,
    goal_id: Option<String>,
    natural_language: String,
    target_channel_id: Option<String>,
    allowed_tools: Vec<String>,
    required_autonomy_level: String,
) -> Result<Option<ScheduleIntentSnapshot>> {
    let mut stewardship = StewardshipControlClient::connect(endpoint).await?;
    let reply = stewardship
        .create_schedule_intent(CreateScheduleIntentRequest {
            workspace_id,
            goal_id: goal_id.unwrap_or_default(),
            natural_language,
            target_channel_id: target_channel_id.unwrap_or_default(),
            allowed_tools,
            required_autonomy_level,
        })
        .await?
        .into_inner();
    Ok(reply.intent.map(map_schedule_intent_snapshot))
}

pub async fn list_schedule_intents(
    endpoint: String,
    workspace_id: String,
    state: Option<String>,
    limit: usize,
) -> Result<Vec<ScheduleIntentSnapshot>> {
    let mut stewardship = StewardshipControlClient::connect(endpoint).await?;
    let reply = stewardship
        .list_schedule_intents(ListScheduleIntentsRequest {
            workspace_id,
            state: state.unwrap_or_default(),
            limit: limit as u32,
        })
        .await?
        .into_inner();
    Ok(reply
        .intents
        .into_iter()
        .map(map_schedule_intent_snapshot)
        .collect())
}

pub async fn get_schedule_intent(
    endpoint: String,
    schedule_intent_id: String,
) -> Result<Option<ScheduleIntentSnapshot>> {
    let mut stewardship = StewardshipControlClient::connect(endpoint).await?;
    let reply = stewardship
        .get_schedule_intent(GetScheduleIntentRequest { schedule_intent_id })
        .await?
        .into_inner();
    Ok(reply.intent.map(map_schedule_intent_snapshot))
}

pub async fn cancel_schedule_intent(
    endpoint: String,
    schedule_intent_id: String,
    reason: String,
) -> Result<Option<ScheduleIntentSnapshot>> {
    let mut stewardship = StewardshipControlClient::connect(endpoint).await?;
    let reply = stewardship
        .cancel_schedule_intent(CancelScheduleIntentRequest {
            schedule_intent_id,
            reason,
        })
        .await?
        .into_inner();
    Ok(reply.intent.map(map_schedule_intent_snapshot))
}

pub async fn preview_schedule(
    endpoint: String,
    schedule_intent_id: String,
    now: String,
) -> Result<Option<ScheduleRunPreviewSnapshot>> {
    let mut stewardship = StewardshipControlClient::connect(endpoint).await?;
    let reply = stewardship
        .preview_schedule(PreviewScheduleRequest {
            schedule_intent_id,
            now,
        })
        .await?
        .into_inner();
    Ok(reply.preview.map(map_schedule_run_preview_snapshot))
}

pub async fn approve_schedule_intent(
    endpoint: String,
    schedule_intent_id: String,
    review_note: String,
) -> Result<Option<ScheduleIntentSnapshot>> {
    let mut stewardship = StewardshipControlClient::connect(endpoint).await?;
    let reply = stewardship
        .approve_schedule_intent(ApproveScheduleIntentRequest {
            schedule_intent_id,
            review_note,
        })
        .await?
        .into_inner();
    Ok(reply.intent.map(map_schedule_intent_snapshot))
}

pub async fn reject_schedule_intent(
    endpoint: String,
    schedule_intent_id: String,
    review_note: String,
) -> Result<Option<ScheduleIntentSnapshot>> {
    let mut stewardship = StewardshipControlClient::connect(endpoint).await?;
    let reply = stewardship
        .reject_schedule_intent(RejectScheduleIntentRequest {
            schedule_intent_id,
            review_note,
        })
        .await?
        .into_inner();
    Ok(reply.intent.map(map_schedule_intent_snapshot))
}

pub async fn activate_schedule_intent(
    endpoint: String,
    schedule_intent_id: String,
    operator_note: String,
) -> Result<Option<ScheduleIntentSnapshot>> {
    let mut stewardship = StewardshipControlClient::connect(endpoint).await?;
    let reply = stewardship
        .activate_schedule_intent(ActivateScheduleIntentRequest {
            schedule_intent_id,
            operator_note,
        })
        .await?
        .into_inner();
    Ok(reply.intent.map(map_schedule_intent_snapshot))
}

pub async fn pause_recurring_trigger(
    endpoint: String,
    watch_trigger_id: String,
    reason: String,
) -> Result<Option<WatchTriggerSnapshot>> {
    let mut stewardship = StewardshipControlClient::connect(endpoint).await?;
    let reply = stewardship
        .pause_recurring_trigger(PauseRecurringTriggerRequest {
            watch_trigger_id,
            reason,
        })
        .await?
        .into_inner();
    Ok(reply.trigger.map(map_watch_trigger_snapshot))
}

pub async fn resume_recurring_trigger(
    endpoint: String,
    watch_trigger_id: String,
    reason: String,
) -> Result<Option<WatchTriggerSnapshot>> {
    let mut stewardship = StewardshipControlClient::connect(endpoint).await?;
    let reply = stewardship
        .resume_recurring_trigger(ResumeRecurringTriggerRequest {
            watch_trigger_id,
            reason,
        })
        .await?
        .into_inner();
    Ok(reply.trigger.map(map_watch_trigger_snapshot))
}

pub async fn cancel_recurring_trigger(
    endpoint: String,
    watch_trigger_id: String,
    reason: String,
) -> Result<Option<WatchTriggerSnapshot>> {
    let mut stewardship = StewardshipControlClient::connect(endpoint).await?;
    let reply = stewardship
        .cancel_recurring_trigger(CancelRecurringTriggerRequest {
            watch_trigger_id,
            reason,
        })
        .await?
        .into_inner();
    Ok(reply.trigger.map(map_watch_trigger_snapshot))
}

pub async fn list_upcoming_schedules(
    endpoint: String,
    workspace_id: String,
    now: String,
    limit: usize,
) -> Result<Vec<ScheduleRunPreviewSnapshot>> {
    let mut stewardship = StewardshipControlClient::connect(endpoint).await?;
    let reply = stewardship
        .list_upcoming_schedules(ListUpcomingSchedulesRequest {
            workspace_id,
            now,
            limit: limit as u32,
        })
        .await?
        .into_inner();
    Ok(reply
        .previews
        .into_iter()
        .map(map_schedule_run_preview_snapshot)
        .collect())
}

pub async fn evaluate_follow_up_triggers(
    endpoint: String,
    limit: usize,
) -> Result<TriggerEvaluationSnapshot> {
    let mut stewardship = StewardshipControlClient::connect(endpoint).await?;
    let reply = stewardship
        .evaluate_follow_up_triggers(EvaluateFollowUpTriggersRequest {
            limit: limit as u32,
        })
        .await?
        .into_inner();
    Ok(TriggerEvaluationSnapshot {
        fired_trigger_count: reply.fired_trigger_count,
        ready_follow_up_count: reply.ready_follow_up_count,
    })
}

pub async fn execute_scheduled_automation_runs(
    endpoint: String,
    workspace_id: String,
    limit: usize,
) -> Result<ScheduledAutomationTickResult> {
    let mut stewardship = StewardshipControlClient::connect(endpoint).await?;
    let reply = stewardship
        .execute_scheduled_automation_runs(ExecuteScheduledAutomationRunsRequest {
            workspace_id,
            limit: limit as u32,
        })
        .await?
        .into_inner();
    Ok(ScheduledAutomationTickResult {
        inspected_count: reply.inspected_count,
        observed_count: reply.observed_count,
        draft_created_count: reply.draft_created_count,
        approval_created_count: reply.approval_created_count,
        delivery_queued_count: reply.delivery_queued_count,
        tool_executed_count: reply.tool_executed_count,
        blocked_count: reply.blocked_count,
        degraded_count: reply.degraded_count,
        deduped_count: reply.deduped_count,
        missed_count: reply.missed_count,
        retry_scheduled_count: reply.retry_scheduled_count,
    })
}

pub async fn list_scheduled_automation_runs(
    endpoint: String,
    goal_id: String,
    limit: usize,
) -> Result<Vec<ScheduledAutomationRunSnapshot>> {
    let mut stewardship = StewardshipControlClient::connect(endpoint).await?;
    let reply = stewardship
        .list_scheduled_automation_runs(ListScheduledAutomationRunsRequest {
            goal_id,
            limit: limit as u32,
        })
        .await?
        .into_inner();
    Ok(reply
        .runs
        .into_iter()
        .map(map_scheduled_automation_run_snapshot)
        .collect())
}

pub async fn manual_resume_follow_up(
    endpoint: String,
    follow_up_task_id: String,
    reason: String,
) -> Result<Option<FollowUpTaskSnapshot>> {
    let mut stewardship = StewardshipControlClient::connect(endpoint).await?;
    let reply = stewardship
        .manual_resume_follow_up(ManualResumeFollowUpRequest {
            follow_up_task_id,
            reason,
        })
        .await?
        .into_inner();
    Ok(reply.follow_up.map(map_follow_up_snapshot))
}

pub async fn draft_resume_follow_up(
    endpoint: String,
    follow_up_task_id: String,
    operator_reason: String,
) -> Result<Option<DraftFollowUpResumeSnapshot>> {
    let mut stewardship = StewardshipControlClient::connect(endpoint).await?;
    let reply = stewardship
        .draft_resume_follow_up(DraftResumeFollowUpRequest {
            follow_up_task_id,
            operator_reason,
        })
        .await?
        .into_inner();
    Ok(reply.draft.map(map_draft_follow_up_resume_snapshot))
}

pub async fn list_goal_memory_links(
    endpoint: String,
    goal_id: String,
    limit: usize,
) -> Result<Vec<GoalMemoryLinkSnapshot>> {
    let mut stewardship = StewardshipControlClient::connect(endpoint).await?;
    let reply = stewardship
        .list_goal_memory_links(ListGoalMemoryLinksRequest {
            goal_id,
            limit: limit as u32,
        })
        .await?
        .into_inner();
    Ok(reply
        .links
        .into_iter()
        .map(map_goal_memory_link_snapshot)
        .collect())
}

pub async fn list_memory_evidence(
    endpoint: String,
    workspace_id: String,
    goal_id: Option<String>,
    session_id: Option<String>,
    scope: String,
    limit: usize,
) -> Result<Vec<MemoryEvidenceSnapshot>> {
    let mut memory_evidence = MemoryEvidenceControlClient::connect(endpoint).await?;
    let reply = memory_evidence
        .list_memory_evidence(ListMemoryEvidenceRequest {
            workspace_id,
            goal_id: goal_id.unwrap_or_default(),
            session_id: session_id.unwrap_or_default(),
            scope,
            limit: limit as u32,
        })
        .await?
        .into_inner();
    Ok(reply
        .chunks
        .into_iter()
        .map(map_memory_evidence_snapshot)
        .collect())
}

pub async fn recall_memory_on_demand(
    endpoint: String,
    workspace_id: String,
    session_id: Option<String>,
    query_text: String,
    scopes: Vec<String>,
    limit: usize,
    min_score: Option<u32>,
    char_budget: Option<usize>,
) -> Result<MemoryRecallOnDemandSnapshot> {
    let mut memory = MemoryEvidenceControlClient::connect(endpoint).await?;
    let reply = memory
        .recall_memory_on_demand(RecallMemoryOnDemandRequest {
            workspace_id,
            session_id,
            query_text,
            scopes,
            limit: limit as u32,
            min_score,
            char_budget: char_budget.map(|value| value as u32),
        })
        .await?
        .into_inner();
    Ok(MemoryRecallOnDemandSnapshot {
        state: reply.state,
        reason: reply.reason,
        summary: reply.summary,
        citations: reply
            .citations
            .into_iter()
            .map(map_memory_recall_citation_snapshot)
            .collect(),
        rendered_chars: reply.rendered_chars,
        adapter_path: reply.adapter_path,
        candidate_count: reply.candidate_count,
        scored_count: reply.scored_count,
        post_min_score_count: reply.post_min_score_count,
        selected_count: reply.selected_count,
        zero_match_bucket: reply.zero_match_bucket,
        degraded_reason: reply.degraded_reason,
        top_result_breakdown: reply.top_result_breakdown,
    })
}

pub async fn list_memory_importance(
    endpoint: String,
    workspace_id: String,
    review_state: Option<String>,
    limit: usize,
) -> Result<Vec<MemoryImportanceSnapshot>> {
    let mut memory = MemoryEvidenceControlClient::connect(endpoint).await?;
    let reply = memory
        .list_memory_importance(ListMemoryImportanceRequest {
            workspace_id,
            review_state: review_state.unwrap_or_default(),
            limit: limit as u32,
        })
        .await?
        .into_inner();
    Ok(reply
        .records
        .into_iter()
        .map(map_memory_importance_snapshot)
        .collect())
}

pub async fn get_memory_quality(
    endpoint: String,
    workspace_id: String,
) -> Result<MemoryQualitySnapshot> {
    let mut memory = MemoryEvidenceControlClient::connect(endpoint).await?;
    let snapshot = memory
        .get_memory_quality(GetMemoryQualityRequest { workspace_id })
        .await?
        .into_inner()
        .snapshot
        .ok_or_else(|| anyhow::anyhow!("missing memory quality snapshot"))?;
    Ok(map_memory_quality_snapshot(snapshot))
}

pub async fn commit_memory_importance(
    endpoint: String,
    workspace_id: String,
    memory_id: String,
    operator_note: String,
) -> Result<MemoryImportanceSnapshot> {
    let mut memory = MemoryEvidenceControlClient::connect(endpoint).await?;
    let record = memory
        .commit_memory_importance(CommitMemoryImportanceRequest {
            workspace_id,
            memory_id,
            operator_note,
        })
        .await?
        .into_inner()
        .record
        .ok_or_else(|| anyhow::anyhow!("missing memory importance record"))?;
    Ok(map_memory_importance_snapshot(record))
}

pub async fn override_memory_importance(
    endpoint: String,
    workspace_id: String,
    memory_id: String,
    tag: String,
    operator_note: String,
) -> Result<MemoryImportanceSnapshot> {
    let mut memory = MemoryEvidenceControlClient::connect(endpoint).await?;
    let record = memory
        .override_memory_importance(OverrideMemoryImportanceRequest {
            workspace_id,
            memory_id,
            tag,
            operator_note,
        })
        .await?
        .into_inner()
        .record
        .ok_or_else(|| anyhow::anyhow!("missing memory importance record"))?;
    Ok(map_memory_importance_snapshot(record))
}

pub async fn fetch_aggregated_diagnostics(
    endpoint: String,
    session_id: Option<String>,
    goal_id: Option<String>,
    channel_adapter_id: Option<String>,
    limit: usize,
) -> Result<AggregatedDiagnosticsSnapshot> {
    let mut diagnostics = DiagnosticsControlClient::connect(endpoint).await?;
    let reply = diagnostics
        .get_aggregated_diagnostics(GetAggregatedDiagnosticsRequest {
            session_id: session_id.unwrap_or_default(),
            goal_id: goal_id.unwrap_or_default(),
            channel_adapter_id: channel_adapter_id.unwrap_or_default(),
            limit: limit as u32,
        })
        .await?
        .into_inner();
    reply
        .snapshot
        .map(map_aggregated_diagnostics_snapshot)
        .ok_or_else(|| anyhow::anyhow!("aggregated diagnostics not returned"))
}

pub async fn fetch_workspace_reduction_metrics(
    endpoint: String,
    workspace_id: String,
    window_start_unix_secs: i64,
    window_end_unix_secs: i64,
) -> Result<Vec<ReductionMetricsRollupSnapshot>> {
    let mut diagnostics = DiagnosticsControlClient::connect(endpoint).await?;
    let reply = diagnostics
        .get_workspace_reduction_metrics(GetWorkspaceReductionMetricsRequest {
            workspace_id,
            window_start_unix_secs,
            window_end_unix_secs,
        })
        .await?
        .into_inner();
    Ok(reply
        .rollups
        .into_iter()
        .map(map_reduction_metrics_rollup_snapshot)
        .collect())
}

pub async fn record_canary_promotion_assessment(
    endpoint: String,
    input: RecordCanaryPromotionAssessmentInput,
) -> Result<CanaryPromotionRecordSnapshot> {
    let mut diagnostics = DiagnosticsControlClient::connect(endpoint).await?;
    let reply = diagnostics
        .record_canary_promotion_assessment(RecordCanaryPromotionAssessmentRequest {
            workspace_id: input.workspace_id,
            baseline_key: Some(map_reduction_metrics_rollup_key(input.baseline_key)),
            canary_key: Some(map_reduction_metrics_rollup_key(input.canary_key)),
            baseline_window_start_unix_secs: input.baseline_window_start_unix_secs,
            baseline_window_end_unix_secs: input.baseline_window_end_unix_secs,
            canary_window_start_unix_secs: input.canary_window_start_unix_secs,
            canary_window_end_unix_secs: input.canary_window_end_unix_secs,
            rollback_owner: input.rollback_owner,
            operator_note: input.operator_note,
            intent: input.intent,
        })
        .await?
        .into_inner();
    reply
        .record
        .map(map_canary_promotion_record_snapshot)
        .ok_or_else(|| anyhow::anyhow!("canary promotion assessment record not returned"))
}

pub async fn get_canary_promotion_assessment(
    endpoint: String,
    record_id: String,
) -> Result<Option<CanaryPromotionRecordSnapshot>> {
    let mut diagnostics = DiagnosticsControlClient::connect(endpoint).await?;
    let reply = diagnostics
        .get_canary_promotion_assessment(GetCanaryPromotionAssessmentRequest { record_id })
        .await?
        .into_inner();
    Ok(reply.record.map(map_canary_promotion_record_snapshot))
}

pub async fn list_canary_promotion_assessments(
    endpoint: String,
    workspace_id: String,
    limit: usize,
) -> Result<Vec<CanaryPromotionRecordSnapshot>> {
    let mut diagnostics = DiagnosticsControlClient::connect(endpoint).await?;
    let reply = diagnostics
        .list_canary_promotion_assessments(ListCanaryPromotionAssessmentsRequest {
            workspace_id,
            limit: limit as u32,
        })
        .await?
        .into_inner();
    Ok(reply
        .records
        .into_iter()
        .map(map_canary_promotion_record_snapshot)
        .collect())
}

pub async fn get_readiness(
    endpoint: String,
    command: ReadinessCommand,
) -> Result<ReadinessSnapshot> {
    let mut diagnostics = DiagnosticsControlClient::connect(endpoint).await?;
    let reply = diagnostics
        .get_readiness(GetReadinessRequest {
            session_id: command.session_id,
            prompt_text: command.prompt_text.unwrap_or_default(),
            skill_names: command.skill_names,
            shell_command: command.shell_command.unwrap_or_default(),
            path: command.path.unwrap_or_default(),
        })
        .await?
        .into_inner();
    reply
        .snapshot
        .map(map_readiness_snapshot)
        .ok_or_else(|| anyhow::anyhow!("readiness snapshot not returned"))
}

pub async fn set_autonomy_level(
    endpoint: String,
    workspace_id: String,
    level: String,
) -> Result<AutonomyLevelSnapshot> {
    let mut autonomy = AutonomyControlClient::connect(endpoint).await?;
    let reply = autonomy
        .set_autonomy_level(SetAutonomyLevelRequest {
            workspace_id,
            level,
        })
        .await?
        .into_inner();
    Ok(map_autonomy_level_snapshot(
        reply.level.expect("autonomy level should exist"),
    ))
}

pub async fn get_autonomy_level(
    endpoint: String,
    workspace_id: String,
) -> Result<AutonomyLevelSnapshot> {
    let mut autonomy = AutonomyControlClient::connect(endpoint).await?;
    let reply = autonomy
        .get_autonomy_level(GetAutonomyLevelRequest { workspace_id })
        .await?
        .into_inner();
    Ok(map_autonomy_level_snapshot(
        reply.level.expect("autonomy level should exist"),
    ))
}

pub async fn grant_delegation_scope(
    endpoint: String,
    request: GrantDelegationScopeCommand,
) -> Result<DelegationScopeSnapshot> {
    let mut autonomy = AutonomyControlClient::connect(endpoint).await?;
    let reply = autonomy
        .grant_delegation_scope(GrantDelegationScopeRequest {
            workspace_id: request.workspace_id,
            goal_id: request.goal_id,
            autonomy_level: request.autonomy_level,
            allowed_actions: request.allowed_actions,
            allowed_tools: request.allowed_tools,
            allowed_channels: request.allowed_channels,
            starts_at: request.starts_at,
            expires_at: request.expires_at,
            grant_reason: request.grant_reason,
        })
        .await?
        .into_inner();
    Ok(map_delegation_scope_snapshot(
        reply.scope.expect("delegation scope should exist"),
    ))
}

pub async fn list_delegation_scopes(
    endpoint: String,
    workspace_id: String,
    state: Option<String>,
    limit: usize,
) -> Result<Vec<DelegationScopeSnapshot>> {
    let mut autonomy = AutonomyControlClient::connect(endpoint).await?;
    let reply = autonomy
        .list_delegation_scopes(ListDelegationScopesRequest {
            workspace_id,
            state: state.unwrap_or_default(),
            limit: limit as u32,
        })
        .await?
        .into_inner();
    Ok(reply
        .scopes
        .into_iter()
        .map(map_delegation_scope_snapshot)
        .collect())
}

pub async fn revoke_delegation_scope(
    endpoint: String,
    delegation_scope_id: String,
    reason: String,
) -> Result<Option<DelegationScopeSnapshot>> {
    let mut autonomy = AutonomyControlClient::connect(endpoint).await?;
    let reply = autonomy
        .revoke_delegation_scope(RevokeDelegationScopeRequest {
            delegation_scope_id,
            reason,
        })
        .await?
        .into_inner();
    Ok(reply.scope.map(map_delegation_scope_snapshot))
}

pub async fn decide_autonomy(
    endpoint: String,
    request: DecideAutonomyCommand,
) -> Result<AutonomyDecisionSnapshot> {
    let mut autonomy = AutonomyControlClient::connect(endpoint).await?;
    let reply = autonomy
        .decide_autonomy(DecideAutonomyRequest {
            workspace_id: request.workspace_id,
            action_kind: request.action_kind,
            goal_id: request.goal_id.unwrap_or_default(),
            session_id: request.session_id.unwrap_or_default(),
            channel_adapter_id: request.channel_adapter_id.unwrap_or_default(),
            tool_name: request.tool_name.unwrap_or_default(),
            reason: request.reason,
        })
        .await?
        .into_inner();
    Ok(map_autonomy_decision_snapshot(
        reply.decision.expect("autonomy decision should exist"),
    ))
}

pub async fn list_autonomy_audit_events(
    endpoint: String,
    workspace_id: String,
    limit: usize,
) -> Result<Vec<AutonomyAuditEventSnapshot>> {
    let mut autonomy = AutonomyControlClient::connect(endpoint).await?;
    let reply = autonomy
        .list_autonomy_audit_events(ListAutonomyAuditEventsRequest {
            workspace_id,
            limit: limit as u32,
        })
        .await?
        .into_inner();
    Ok(reply
        .events
        .into_iter()
        .map(map_autonomy_audit_event_snapshot)
        .collect())
}

pub async fn list_compatibility(endpoint: String) -> Result<Vec<CompatibilityEntrySnapshot>> {
    let mut compatibility = CompatibilityControlClient::connect(endpoint).await?;
    let reply = compatibility
        .list_compatibility(ListCompatibilityRequest {})
        .await?
        .into_inner();

    Ok(reply
        .entries
        .into_iter()
        .map(map_compatibility_entry_snapshot)
        .collect())
}

pub async fn fetch_session_transcript(
    endpoint: String,
    session_id: String,
) -> Result<SessionTranscriptSnapshot> {
    let mut session = SessionControlClient::connect(endpoint).await?;
    let reply = session
        .get_session_transcript(GetSessionTranscriptRequest { session_id })
        .await?
        .into_inner();

    Ok(SessionTranscriptSnapshot {
        session_id: reply.session_id,
        items: reply
            .items
            .into_iter()
            .map(|item| TranscriptItemSnapshot {
                sequence_no: item.sequence_no,
                role: item.role,
                text: item.text,
                source_event_type: item.source_event_type,
                recorded_at: item.recorded_at,
            })
            .collect(),
        runtime_event_count: reply.runtime_event_count,
        last_event_type: reply.last_event_type,
    })
}

pub async fn watch_session_events_until(
    endpoint: String,
    session_id: String,
    after_sequence_no: u64,
    replay_limit: u32,
    limit: usize,
) -> Result<Vec<RuntimeEventSnapshot>> {
    let mut session = SessionControlClient::connect(endpoint).await?;
    let mut stream = session
        .watch_session_events(WatchSessionEventsRequest {
            session_id,
            after_sequence_no,
            replay_limit,
        })
        .await?
        .into_inner();
    let mut events = Vec::new();

    while events.len() < limit {
        let next = timeout(Duration::from_millis(250), stream.message()).await;
        let Some(event) = (match next {
            Ok(reply) => reply?,
            Err(_) => break,
        }) else {
            break;
        };
        events.push(RuntimeEventSnapshot {
            session_id: event.session_id,
            sequence_no: event.sequence_no,
            event_type: event.event_type,
            payload_json: event.payload_json,
            recorded_at: event.recorded_at,
            requested_after_sequence_no: event.requested_after_sequence_no,
            latest_sequence_no: event.latest_sequence_no,
            replay_kind: event.replay_kind,
            stream_terminal: event.stream_terminal,
        });
    }

    Ok(events)
}

pub async fn fetch_session_snapshot(
    endpoint: String,
    session_id: String,
) -> Result<SessionSnapshot> {
    let mut session = SessionControlClient::connect(endpoint).await?;
    let reply = session
        .get_session(GetSessionRequest { session_id })
        .await?
        .into_inner();

    Ok(SessionSnapshot {
        session_id: reply.session_id,
        lifecycle_state: reply.lifecycle_state,
        workspace_id: reply.workspace_id,
        runtime_event_count: reply.runtime_event_count,
        last_event_type: reply.last_event_type,
    })
}

pub async fn get_session_diagnostics(
    endpoint: String,
    session_id: String,
    after_sequence_no: u64,
    limit: u32,
) -> Result<SessionDiagnosticsSnapshot> {
    let mut diagnostics = DiagnosticsControlClient::connect(endpoint).await?;
    let reply = diagnostics
        .get_session_diagnostics(GetSessionDiagnosticsRequest {
            session_id,
            after_sequence_no,
            limit,
        })
        .await?
        .into_inner();

    Ok(SessionDiagnosticsSnapshot {
        session: map_session_snapshot(reply.session.expect("session should exist")),
        latest_task: reply.latest_task.map(map_task_snapshot),
        latest_approval: reply.latest_approval.map(map_approval_snapshot),
        latest_background_job: reply.latest_background_job.map(map_background_job_snapshot),
        tool_diagnostics: reply.tool_diagnostics.map(map_tool_diagnostics_snapshot),
        local_ecosystem: reply.local_ecosystem.map(map_local_ecosystem_snapshot),
        budget_usage: map_budget_usage_snapshot(reply.budget_usage.expect("budget should exist")),
        runtime_events: reply
            .runtime_events
            .into_iter()
            .map(map_runtime_event_delta_snapshot)
            .collect(),
        latest_thinking_delta_count: non_zero(reply.latest_thinking_delta_count),
        latest_thinking_event_summary: non_empty(reply.latest_thinking_event_summary),
        latest_provider_usage_summary: non_empty(reply.latest_provider_usage_summary),
        latest_provider_cost_summary: non_empty(reply.latest_provider_cost_summary),
        latest_context_pressure_state: non_empty(reply.latest_context_pressure_state),
        latest_context_used_units: non_zero(reply.latest_context_used_units),
        latest_context_max_units: non_zero(reply.latest_context_max_units),
        context_effective_units_before: non_zero(reply.context_effective_units_before),
        context_effective_units_after: non_zero(reply.context_effective_units_after),
        reduction_apply_mode: non_empty(reply.reduction_apply_mode),
        reduction_apply_degraded_reason: non_empty(reply.reduction_apply_degraded_reason),
        memory_recall_state: non_empty(reply.memory_recall_state),
        memory_recall_count: non_zero(reply.memory_recall_count),
        latest_memory_recall_summary: non_empty(reply.latest_memory_recall_summary),
        memory_recall_citations: reply
            .memory_recall_citations
            .into_iter()
            .map(map_memory_recall_citation_snapshot)
            .collect(),
        memory_recall_adapter_path: non_empty(reply.memory_recall_adapter_path),
        memory_recall_candidate_count: non_zero(reply.memory_recall_candidate_count),
        memory_recall_scored_count: non_zero(reply.memory_recall_scored_count),
        memory_recall_post_min_score_count: non_zero(reply.memory_recall_post_min_score_count),
        memory_recall_selected_count: non_zero(reply.memory_recall_selected_count),
        memory_recall_zero_match_bucket: non_empty(reply.memory_recall_zero_match_bucket),
        memory_recall_degraded_reason: non_empty(reply.memory_recall_degraded_reason),
        memory_recall_top_result_breakdown: non_empty(reply.memory_recall_top_result_breakdown),
        tool_rule_projection_state: non_empty(reply.tool_rule_projection_state),
        tool_rule_projection_count: non_zero(reply.tool_rule_projection_count),
        tool_rule_projection_rendered_chars: non_zero(reply.tool_rule_projection_rendered_chars),
        tool_rule_projection_truncated: Some(reply.tool_rule_projection_truncated),
        tool_rule_projection_note: non_empty(reply.tool_rule_projection_note),
        memory_deposition: reply
            .memory_deposition
            .map(map_memory_deposition_diagnostics_snapshot),
        memory_recall_tool: reply
            .memory_recall_tool
            .map(map_memory_recall_tool_diagnostics_snapshot),
        memory_write_state: non_empty(reply.memory_write_state),
        recovery_projection_state: non_empty(reply.recovery_projection_state),
        latest_compression_summary: non_empty(reply.latest_compression_summary),
        latest_checkpoint_id: non_empty(reply.latest_checkpoint_id),
        latest_checkpoint_layer: non_empty(reply.latest_checkpoint_layer),
        latest_checkpoint_trigger_reason: non_empty(reply.latest_checkpoint_trigger_reason),
        latest_checkpoint_source_sequence_start: non_zero_i64(
            reply.latest_checkpoint_source_sequence_start,
        ),
        latest_checkpoint_source_sequence_end: non_zero_i64(
            reply.latest_checkpoint_source_sequence_end,
        ),
        latest_checkpoint_gap: non_zero_i64(reply.latest_checkpoint_gap),
        microcompact_available: Some(reply.microcompact_available),
        reactive_retry_available: Some(reply.reactive_retry_available),
        latest_retry_attempt_id: non_empty(reply.latest_retry_attempt_id),
        latest_retry_state: non_empty(reply.latest_retry_state),
        latest_retry_trigger_error: non_empty(reply.latest_retry_trigger_error),
        latest_retry_input_units_before: non_zero(reply.latest_retry_input_units_before),
        latest_retry_input_units_after: non_zero(reply.latest_retry_input_units_after),
        llm_compaction_policy_enabled: Some(reply.llm_compaction_policy_enabled),
        llm_compaction_configured_mode: non_empty(reply.llm_compaction_configured_mode),
        llm_compaction_active_mode: non_empty(reply.llm_compaction_active_mode),
        llm_compaction_breaker_state: non_empty(reply.llm_compaction_breaker_state),
        llm_compaction_breaker_reason: non_empty(reply.llm_compaction_breaker_reason),
        llm_compaction_consecutive_failures: non_zero(reply.llm_compaction_consecutive_failures),
        latest_llm_compaction_attempt_id: non_empty(reply.latest_llm_compaction_attempt_id),
        latest_llm_compaction_attempt_layer: non_empty(reply.latest_llm_compaction_attempt_layer),
        latest_llm_compaction_attempt_state: non_empty(reply.latest_llm_compaction_attempt_state),
        latest_llm_compaction_provider: non_empty(reply.latest_llm_compaction_provider),
        latest_llm_compaction_model: non_empty(reply.latest_llm_compaction_model),
        latest_llm_compaction_input_units: non_zero(reply.latest_llm_compaction_input_units),
        latest_llm_compaction_output_units: non_zero(reply.latest_llm_compaction_output_units),
        latest_llm_compaction_fallback_reason: non_empty(
            reply.latest_llm_compaction_fallback_reason,
        ),
        latest_llm_compaction_validation_failure: non_empty(
            reply.latest_llm_compaction_validation_failure,
        ),
        latest_llm_compaction_cost_micros: (reply.latest_llm_compaction_cost_micros != 0)
            .then_some(reply.latest_llm_compaction_cost_micros),
        llm_compaction_deterministic_fallback_available: Some(
            reply.llm_compaction_deterministic_fallback_available,
        ),
        latest_provider_error_category: non_empty(reply.latest_provider_error_category),
        latest_provider_error_message: non_empty(reply.latest_provider_error_message),
        latest_provider_error_provider: non_empty(reply.latest_provider_error_provider),
        latest_provider_error_model: non_empty(reply.latest_provider_error_model),
        latest_provider_error_note: non_empty(reply.latest_provider_error_note),
        active_provider: non_empty(reply.active_provider),
        active_model: non_empty(reply.active_model),
        active_streaming_state: non_empty(reply.active_streaming_state),
        active_streaming_unsupported_reason: reply.active_streaming_unsupported_reason,
        active_tool_calls_state: non_empty(reply.active_tool_calls_state),
        active_tool_calls_unsupported_reason: reply.active_tool_calls_unsupported_reason,
        active_max_context_units: reply.active_max_context_units,
        latest_policy_tool_category: non_empty(reply.latest_policy_tool_category),
        latest_policy_tool_scope: non_empty(reply.latest_policy_tool_scope),
        latest_policy_tool_permission_level: non_empty(reply.latest_policy_tool_permission_level),
        latest_policy_tool_toolset: non_empty(reply.latest_policy_tool_toolset),
        latest_policy_tool_source: non_empty(reply.latest_policy_tool_source),
        latest_policy_tool_availability: non_empty(reply.latest_policy_tool_availability),
        latest_policy_requires_approval_hint: Some(reply.latest_policy_requires_approval_hint),
        latest_sandbox_required_capabilities: reply.latest_sandbox_required_capabilities,
        latest_sandbox_tool_permission_level: non_empty(reply.latest_sandbox_tool_permission_level),
        latest_sandbox_tool_toolset: non_empty(reply.latest_sandbox_tool_toolset),
        latest_budget_tool_toolset: non_empty(reply.latest_budget_tool_toolset),
        latest_budget_tool_source: non_empty(reply.latest_budget_tool_source),
        latest_budget_default_compaction_rule: non_empty(
            reply.latest_budget_default_compaction_rule,
        ),
        latest_tool_name: reply.latest_tool_name,
        latest_tool_outcome: reply.latest_tool_outcome,
        latest_tool_contract_kind: reply.latest_tool_contract_kind,
        latest_tool_not_executed: reply.latest_tool_not_executed,
        latest_tool_message: reply.latest_tool_message,
        latest_failure_chain: non_empty(reply.latest_failure_chain),
        latest_stuck_reason: non_empty(reply.latest_stuck_reason),
        latest_recovery_path: non_empty(reply.latest_recovery_path),
        latest_replay_rebuild_source: non_empty(reply.latest_replay_rebuild_source),
        latest_experience_id: non_empty(reply.latest_experience_id),
        latest_experience_outcome: non_empty(reply.latest_experience_outcome),
        latest_experience_extraction_status: non_empty(reply.latest_experience_extraction_status),
        latest_experience_summary: non_empty(reply.latest_experience_summary),
        latest_channel_message_id: non_empty(reply.latest_channel_message_id),
        latest_channel_user_id: non_empty(reply.latest_channel_user_id),
        latest_channel_identity_binding_id: non_empty(reply.latest_channel_identity_binding_id),
        latest_channel_thread_binding_id: non_empty(reply.latest_channel_thread_binding_id),
        latest_channel_attachment_skipped_reason: non_empty(
            reply.latest_channel_attachment_skipped_reason,
        ),
        latest_channel_ingress_diagnostic_id: non_empty(reply.latest_channel_ingress_diagnostic_id),
        latest_channel_source_event_id: non_empty(reply.latest_channel_source_event_id),
        profile_context_state: non_empty(reply.profile_context_state),
        profile_context_count: non_zero(reply.profile_context_count),
        active_skill_version_count: non_zero(reply.active_skill_version_count),
        latest_active_skill_version_ids: reply.latest_active_skill_version_ids,
        skill_context_state: non_empty(reply.skill_context_state),
        learning_intent_count: non_zero(reply.learning_intent_count),
        pending_learning_intent_count: non_zero(reply.pending_learning_intent_count),
        latest_learning_intent_kind: non_empty(reply.latest_learning_intent_kind),
        latest_learning_intent_state: non_empty(reply.latest_learning_intent_state),
        latest_learning_route_target: non_empty(reply.latest_learning_route_target),
        learning_degraded_reason: non_empty(reply.learning_degraded_reason),
    })
}

pub async fn list_remembered_approvals(
    endpoint: String,
) -> Result<Vec<RememberedApprovalDecisionSnapshot>> {
    let mut approval = ApprovalControlClient::connect(endpoint).await?;
    let reply = approval
        .list_remembered_approvals(ListRememberedApprovalsRequest {})
        .await?
        .into_inner();
    Ok(reply
        .decisions
        .into_iter()
        .map(map_remembered_approval_snapshot)
        .collect())
}

pub async fn revoke_remembered_approval(
    endpoint: String,
    remembered_approval_id: String,
) -> Result<bool> {
    let mut approval = ApprovalControlClient::connect(endpoint).await?;
    let reply = approval
        .revoke_remembered_approval(RevokeRememberedApprovalRequest {
            remembered_approval_id,
        })
        .await?
        .into_inner();
    Ok(reply.revoked)
}

pub async fn list_profile_facts(
    endpoint: String,
    state: Option<String>,
    limit: usize,
) -> Result<Vec<ProfileFactSnapshot>> {
    let mut profile = ProfileControlClient::connect(endpoint).await?;
    let reply = profile
        .list_profile_facts(ListProfileFactsRequest {
            state: state.unwrap_or_default(),
            limit: limit as u32,
        })
        .await?
        .into_inner();
    Ok(reply
        .facts
        .into_iter()
        .map(map_profile_fact_snapshot)
        .collect())
}

pub async fn get_profile_fact(
    endpoint: String,
    profile_fact_id: String,
) -> Result<Option<ProfileFactSnapshot>> {
    let mut profile = ProfileControlClient::connect(endpoint).await?;
    let reply = profile
        .get_profile_fact(GetProfileFactRequest { profile_fact_id })
        .await?
        .into_inner();
    Ok(reply.fact.map(map_profile_fact_snapshot))
}

pub async fn explain_profile_fact(
    endpoint: String,
    profile_fact_id: String,
) -> Result<ProfileExplanationSnapshot> {
    let mut profile = ProfileControlClient::connect(endpoint).await?;
    let reply = profile
        .explain_profile_fact(ExplainProfileFactRequest { profile_fact_id })
        .await?
        .into_inner();
    Ok(ProfileExplanationSnapshot {
        profile_fact_id: reply.profile_fact_id,
        explanation: reply.explanation,
        source_experience_ids: reply.source_experience_ids,
    })
}

pub async fn disable_profile_fact(
    endpoint: String,
    profile_fact_id: String,
    reason: String,
) -> Result<Option<ProfileFactSnapshot>> {
    let mut profile = ProfileControlClient::connect(endpoint).await?;
    let reply = profile
        .disable_profile_fact(DisableProfileFactRequest {
            profile_fact_id,
            reason,
        })
        .await?
        .into_inner();
    Ok(reply.fact.map(map_profile_fact_snapshot))
}

pub async fn reset_profile_facts(endpoint: String) -> Result<u64> {
    let mut profile = ProfileControlClient::connect(endpoint).await?;
    let reply = profile
        .reset_profile_facts(ResetProfileFactsRequest {})
        .await?
        .into_inner();
    Ok(reply.reset_count)
}

pub async fn list_skill_candidates(
    endpoint: String,
    state: Option<String>,
    limit: usize,
) -> Result<Vec<SkillCandidateSnapshot>> {
    let mut skill_candidates = SkillCandidateControlClient::connect(endpoint).await?;
    let reply = skill_candidates
        .list_skill_candidates(ListSkillCandidatesRequest {
            state: state.unwrap_or_default(),
            limit: limit as u32,
        })
        .await?
        .into_inner();
    Ok(reply
        .candidates
        .into_iter()
        .map(map_skill_candidate_snapshot)
        .collect())
}

pub async fn get_skill_candidate(
    endpoint: String,
    skill_candidate_id: String,
) -> Result<Option<SkillCandidateSnapshot>> {
    let mut skill_candidates = SkillCandidateControlClient::connect(endpoint).await?;
    let reply = skill_candidates
        .get_skill_candidate(GetSkillCandidateRequest { skill_candidate_id })
        .await?
        .into_inner();
    Ok(reply.candidate.map(map_skill_candidate_snapshot))
}

pub async fn review_skill_candidate(
    endpoint: String,
    skill_candidate_id: String,
    decision: String,
    operator_note: String,
) -> Result<Option<SkillCandidateSnapshot>> {
    let mut skill_candidates = SkillCandidateControlClient::connect(endpoint).await?;
    let reply = skill_candidates
        .review_skill_candidate(ReviewSkillCandidateRequest {
            skill_candidate_id,
            decision,
            operator_note,
        })
        .await?
        .into_inner();
    Ok(reply.candidate.map(map_skill_candidate_snapshot))
}

pub async fn list_learning_intents(
    endpoint: String,
    state_filter: Option<String>,
    limit: usize,
) -> Result<Vec<LearningIntentSnapshot>> {
    let mut learning = LearningIntentControlClient::connect(endpoint).await?;
    let reply = learning
        .list_learning_intents(ListLearningIntentsRequest {
            workspace_id: String::new(),
            state_filter: state_filter.unwrap_or_default(),
            limit: limit as u32,
        })
        .await?
        .into_inner();
    Ok(reply
        .intents
        .into_iter()
        .map(map_learning_intent_snapshot)
        .collect())
}

pub async fn review_learning_intent(
    endpoint: String,
    learning_intent_id: String,
    decision: String,
    reviewed_by: String,
    review_note: String,
) -> Result<Option<LearningIntentSnapshot>> {
    let mut learning = LearningIntentControlClient::connect(endpoint).await?;
    let reply = learning
        .review_learning_intent(ReviewLearningIntentRequest {
            learning_intent_id,
            decision,
            reviewed_by,
            review_note,
        })
        .await?
        .into_inner();
    Ok(reply.intent.map(map_learning_intent_snapshot))
}

pub async fn route_learning_intent(
    endpoint: String,
    learning_intent_id: String,
    operator_id: String,
    route_note: String,
) -> Result<Option<LearningIntentSnapshot>> {
    let mut learning = LearningIntentControlClient::connect(endpoint).await?;
    let reply = learning
        .route_learning_intent(RouteLearningIntentRequest {
            learning_intent_id,
            operator_id,
            route_note,
        })
        .await?
        .into_inner();
    Ok(reply.intent.map(map_learning_intent_snapshot))
}

pub async fn import_skill_candidate(
    endpoint: String,
    skill_candidate_id: String,
    operator_note: String,
) -> Result<Option<SkillRegistryEntrySnapshot>> {
    let mut lifecycle = SkillLifecycleControlClient::connect(endpoint).await?;
    let reply = lifecycle
        .import_skill_candidate(ImportSkillCandidateRequest {
            skill_candidate_id,
            operator_note,
        })
        .await?
        .into_inner();
    Ok(reply.entry.map(map_skill_registry_entry_snapshot))
}

pub async fn import_skill_package(
    endpoint: String,
    skill_name: String,
    operator_note: String,
) -> Result<Option<SkillRegistryEntrySnapshot>> {
    let mut lifecycle = SkillLifecycleControlClient::connect(endpoint).await?;
    let reply = lifecycle
        .import_skill_package(ImportSkillPackageRequest {
            skill_name,
            operator_note,
        })
        .await?
        .into_inner();
    Ok(reply.entry.map(map_skill_registry_entry_snapshot))
}

pub async fn export_skill_package(
    endpoint: String,
    skill_registry_entry_id: String,
    target_package_dir: Option<String>,
    overwrite: bool,
    operator_note: String,
) -> Result<Option<SkillPackageExportSnapshot>> {
    let mut lifecycle = SkillLifecycleControlClient::connect(endpoint).await?;
    let reply = lifecycle
        .export_skill_package(ExportSkillPackageRequest {
            skill_registry_entry_id,
            target_package_dir: target_package_dir.unwrap_or_default(),
            overwrite,
            operator_note,
        })
        .await?
        .into_inner();
    Ok(reply.export.map(map_skill_package_export_snapshot))
}

pub async fn list_skill_registry_entries(
    endpoint: String,
    state: Option<String>,
    limit: usize,
) -> Result<Vec<SkillRegistryEntrySnapshot>> {
    let mut lifecycle = SkillLifecycleControlClient::connect(endpoint).await?;
    let reply = lifecycle
        .list_skill_registry_entries(ListSkillRegistryEntriesRequest {
            state: state.unwrap_or_default(),
            limit: limit as u32,
        })
        .await?
        .into_inner();
    Ok(reply
        .entries
        .into_iter()
        .map(map_skill_registry_entry_snapshot)
        .collect())
}

pub async fn activate_skill_version(
    endpoint: String,
    skill_registry_entry_id: String,
    skill_version_id: String,
) -> Result<Option<SkillRegistryEntrySnapshot>> {
    let mut lifecycle = SkillLifecycleControlClient::connect(endpoint).await?;
    let reply = lifecycle
        .activate_skill_version(ActivateSkillVersionRequest {
            skill_registry_entry_id,
            skill_version_id,
        })
        .await?
        .into_inner();
    Ok(reply.entry.map(map_skill_registry_entry_snapshot))
}

pub async fn disable_skill_registry_entry(
    endpoint: String,
    skill_registry_entry_id: String,
) -> Result<Option<SkillRegistryEntrySnapshot>> {
    let mut lifecycle = SkillLifecycleControlClient::connect(endpoint).await?;
    let reply = lifecycle
        .disable_skill_registry_entry(DisableSkillRegistryEntryRequest {
            skill_registry_entry_id,
        })
        .await?
        .into_inner();
    Ok(reply.entry.map(map_skill_registry_entry_snapshot))
}

pub async fn retire_skill_registry_entry(
    endpoint: String,
    skill_registry_entry_id: String,
) -> Result<Option<SkillRegistryEntrySnapshot>> {
    let mut lifecycle = SkillLifecycleControlClient::connect(endpoint).await?;
    let reply = lifecycle
        .retire_skill_registry_entry(RetireSkillRegistryEntryRequest {
            skill_registry_entry_id,
        })
        .await?
        .into_inner();
    Ok(reply.entry.map(map_skill_registry_entry_snapshot))
}

pub async fn rollback_skill_registry_entry(
    endpoint: String,
    skill_registry_entry_id: String,
    target_skill_version_id: String,
) -> Result<Option<SkillRegistryEntrySnapshot>> {
    let mut lifecycle = SkillLifecycleControlClient::connect(endpoint).await?;
    let reply = lifecycle
        .rollback_skill_registry_entry(RollbackSkillRegistryEntryRequest {
            skill_registry_entry_id,
            target_skill_version_id,
        })
        .await?
        .into_inner();
    Ok(reply.entry.map(map_skill_registry_entry_snapshot))
}

pub async fn get_provider_status(endpoint: String) -> Result<ProviderStatusSnapshot> {
    let mut provider = ProviderControlClient::connect(endpoint).await?;
    let reply = provider
        .get_provider_status(GetProviderStatusRequest {})
        .await?
        .into_inner();
    Ok(map_provider_status_snapshot(
        reply.status.expect("provider status should exist"),
    ))
}

pub async fn list_models(endpoint: String) -> Result<Vec<ModelDescriptorSnapshot>> {
    let mut provider = ProviderControlClient::connect(endpoint).await?;
    let reply = provider
        .list_models(ListModelsRequest {})
        .await?
        .into_inner();
    Ok(reply
        .models
        .into_iter()
        .map(map_model_descriptor_snapshot)
        .collect())
}

pub async fn switch_model(endpoint: String, model: String) -> Result<ProviderStatusSnapshot> {
    let mut provider = ProviderControlClient::connect(endpoint).await?;
    let reply = provider
        .switch_model(SwitchModelRequest { model })
        .await?
        .into_inner();
    Ok(map_provider_status_snapshot(
        reply.status.expect("provider status should exist"),
    ))
}

pub async fn list_provider_profiles(
    endpoint: String,
) -> Result<(String, Vec<ProviderProfileSnapshot>)> {
    let mut provider = ProviderControlClient::connect(endpoint).await?;
    let reply = provider
        .list_provider_profiles(ListProviderProfilesRequest {})
        .await?
        .into_inner();
    Ok((
        reply.active_profile_name,
        reply
            .profiles
            .into_iter()
            .map(map_provider_profile_snapshot)
            .collect(),
    ))
}

pub async fn list_external_source_trust_policies(
    endpoint: String,
) -> Result<Vec<ExternalSourceTrustPolicySnapshot>> {
    let mut diagnostics = DiagnosticsControlClient::connect(endpoint).await?;
    let reply = diagnostics
        .list_external_source_trust_policies(ListExternalSourceTrustPoliciesRequest {})
        .await?
        .into_inner();
    Ok(reply
        .policies
        .into_iter()
        .map(map_external_source_trust_policy_snapshot)
        .collect())
}

pub async fn upsert_external_source_trust_policy(
    endpoint: String,
    request: ExternalSourceTrustUpsertRequest,
) -> Result<ExternalSourceTrustPolicySnapshot> {
    let mut diagnostics = DiagnosticsControlClient::connect(endpoint).await?;
    let reply = diagnostics
        .upsert_external_source_trust_policy(UpsertExternalSourceTrustPolicyRequest {
            source_kind: request.source_kind,
            source_id: request.source_id,
            allowed_credential_scopes: vec![request.credential_scope],
            allowed_tool_permission_levels: vec![request.permission],
            allowed_transports: vec![request.transport],
            allow_network_egress: request.allow_network_egress,
            allow_local_process: request.allow_local_process,
            secret_injection_mode: "env_reference_only".to_owned(),
            diagnostics_visibility: "redacted_summary".to_owned(),
            readiness_state: "trusted".to_owned(),
        })
        .await?
        .into_inner();
    Ok(map_external_source_trust_policy_snapshot(
        reply
            .policy
            .expect("upsert trust policy reply must include policy"),
    ))
}

pub async fn switch_provider_profile(
    endpoint: String,
    profile_name: String,
) -> Result<ProviderProfileSnapshot> {
    let mut provider = ProviderControlClient::connect(endpoint).await?;
    let reply = provider
        .switch_provider_profile(SwitchProviderProfileRequest { profile_name })
        .await?
        .into_inner();
    Ok(map_provider_profile_snapshot(
        reply.profile.expect("provider profile should exist"),
    ))
}

pub async fn check_provider_profile(
    endpoint: String,
    profile_name: Option<String>,
) -> Result<ProviderCheckEvidenceSnapshot> {
    let mut provider = ProviderControlClient::connect(endpoint).await?;
    let reply = provider
        .check_provider_profile(CheckProviderProfileRequest { profile_name })
        .await?
        .into_inner();
    Ok(map_provider_check_evidence_snapshot(
        reply
            .evidence
            .expect("provider check evidence should exist"),
    ))
}

pub async fn interrupt_session(endpoint: String, session_id: String) -> Result<SessionSnapshot> {
    let mut session = SessionControlClient::connect(endpoint).await?;
    let reply = session
        .interrupt_session(InterruptSessionRequest { session_id })
        .await?
        .into_inner();

    Ok(SessionSnapshot {
        session_id: reply.session_id,
        lifecycle_state: reply.lifecycle_state,
        workspace_id: reply.workspace_id,
        runtime_event_count: reply.runtime_event_count,
        last_event_type: reply.last_event_type,
    })
}

pub async fn resume_session(endpoint: String, session_id: String) -> Result<SessionSnapshot> {
    let mut session = SessionControlClient::connect(endpoint).await?;
    let reply = session
        .resume_session(ResumeSessionRequest { session_id })
        .await?
        .into_inner();

    Ok(SessionSnapshot {
        session_id: reply.session_id,
        lifecycle_state: reply.lifecycle_state,
        workspace_id: reply.workspace_id,
        runtime_event_count: reply.runtime_event_count,
        last_event_type: reply.last_event_type,
    })
}

pub async fn list_tasks(endpoint: String) -> Result<Vec<TaskSnapshot>> {
    let mut tasks = TaskControlClient::connect(endpoint).await?;
    let reply = tasks.list_tasks(ListTasksRequest {}).await?.into_inner();
    Ok(reply.tasks.into_iter().map(map_task_snapshot).collect())
}

pub async fn get_task(endpoint: String, task_id: String) -> Result<Option<TaskSnapshot>> {
    let mut tasks = TaskControlClient::connect(endpoint).await?;
    let reply = tasks
        .get_task(GetTaskRequest { task_id })
        .await?
        .into_inner();
    Ok(reply.task.map(map_task_snapshot))
}

pub async fn get_task_diagnostics(
    endpoint: String,
    task_id: String,
    after_sequence_no: u64,
    limit: u32,
) -> Result<TaskDiagnosticsSnapshot> {
    let mut diagnostics = DiagnosticsControlClient::connect(endpoint).await?;
    let reply = diagnostics
        .get_task_diagnostics(GetTaskDiagnosticsRequest {
            task_id,
            after_sequence_no,
            limit,
        })
        .await?
        .into_inner();

    Ok(TaskDiagnosticsSnapshot {
        task: map_task_snapshot(reply.task.expect("task should exist")),
        latest_approval: reply.latest_approval.map(map_approval_snapshot),
        background_jobs: reply
            .background_jobs
            .into_iter()
            .map(map_background_job_snapshot)
            .collect(),
        tool_calls: reply
            .tool_calls
            .into_iter()
            .map(map_tool_call_snapshot)
            .collect(),
        task_events: reply
            .task_events
            .into_iter()
            .map(map_task_event_delta_snapshot)
            .collect(),
        channel_prompt_evidence: reply
            .channel_prompt_evidence
            .map(map_channel_prompt_evidence_snapshot),
        draft_follow_up_resume: reply
            .draft_follow_up_resume
            .map(map_draft_follow_up_resume_snapshot),
        latest_failure_chain: reply.latest_failure_chain,
        latest_stuck_reason: reply.latest_stuck_reason,
        latest_recovery_path: reply.latest_recovery_path,
        latest_replay_rebuild_source: reply.latest_replay_rebuild_source,
    })
}

pub async fn list_task_graphs(
    endpoint: String,
    limit: usize,
) -> Result<Vec<TaskGraphDiagnosticsSnapshot>> {
    let mut tasks = TaskControlClient::connect(endpoint).await?;
    let reply = tasks
        .list_task_graphs(ListTaskGraphsRequest {
            limit: limit as u32,
        })
        .await?
        .into_inner();
    Ok(reply
        .graphs
        .into_iter()
        .map(map_task_graph_diagnostics_snapshot)
        .collect())
}

pub async fn get_task_graph(
    endpoint: String,
    task_id: String,
) -> Result<Option<TaskGraphDiagnosticsSnapshot>> {
    let mut tasks = TaskControlClient::connect(endpoint).await?;
    let reply = tasks
        .get_task_graph(GetTaskGraphRequest { task_id })
        .await?
        .into_inner();
    Ok(reply.graph.map(map_task_graph_diagnostics_snapshot))
}

pub async fn create_delegated_task_plan(
    endpoint: String,
    command: CreateDelegatedTaskPlanCommand,
) -> Result<Option<DelegatedTaskPlanSnapshot>> {
    let mut tasks = TaskControlClient::connect(endpoint).await?;
    let reply = tasks
        .create_delegated_task_plan(CreateDelegatedTaskPlanRequest {
            parent_task_id: command.parent_task_id,
            goal: command.goal,
            requested_toolsets: command.requested_toolsets,
            requested_sandbox_capabilities: command.requested_sandbox_capabilities,
            requested_budget_cap_units: command.requested_budget_cap_units,
            requested_approval_posture: command.requested_approval_posture,
            operator_reason: command.operator_reason,
        })
        .await?
        .into_inner();
    Ok(reply.plan.map(map_delegated_task_plan_snapshot))
}

pub async fn review_delegated_task_plan(
    endpoint: String,
    plan_id: String,
    decision: String,
    operator_reason: String,
) -> Result<Option<DelegatedTaskPlanSnapshot>> {
    let mut tasks = TaskControlClient::connect(endpoint).await?;
    let reply = tasks
        .review_delegated_task_plan(ReviewDelegatedTaskPlanRequest {
            plan_id,
            decision,
            operator_reason,
        })
        .await?
        .into_inner();
    Ok(reply.plan.map(map_delegated_task_plan_snapshot))
}

pub async fn cancel_child_task_graph(
    endpoint: String,
    child_task_id: String,
    note: String,
) -> Result<Option<TaskGraphDiagnosticsSnapshot>> {
    let mut tasks = TaskControlClient::connect(endpoint).await?;
    let reply = tasks
        .cancel_child_task(CancelChildTaskRequest {
            child_task_id,
            note,
        })
        .await?
        .into_inner();
    Ok(reply.graph.map(map_task_graph_diagnostics_snapshot))
}

pub async fn cancel_task_graph(
    endpoint: String,
    root_task_id: String,
    note: String,
) -> Result<Option<TaskGraphDiagnosticsSnapshot>> {
    let mut tasks = TaskControlClient::connect(endpoint).await?;
    let reply = tasks
        .cancel_task_graph(CancelTaskGraphRequest { root_task_id, note })
        .await?
        .into_inner();
    Ok(reply.graph.map(map_task_graph_diagnostics_snapshot))
}

pub async fn resume_parent_from_task_graph(
    endpoint: String,
    parent_task_id: String,
    operator_reason: String,
) -> Result<Option<TaskGraphResumeProjectionSnapshot>> {
    let mut tasks = TaskControlClient::connect(endpoint).await?;
    let reply = tasks
        .resume_parent_from_task_graph(ResumeParentFromTaskGraphRequest {
            parent_task_id,
            operator_reason,
        })
        .await?
        .into_inner();
    Ok(reply
        .projection
        .map(map_task_graph_resume_projection_snapshot))
}

fn map_channel_prompt_evidence_snapshot(
    snapshot: zen_agent_proto::control::ChannelPromptEvidenceSnapshot,
) -> ChannelPromptEvidenceSnapshot {
    ChannelPromptEvidenceSnapshot {
        task_id: snapshot.task_id,
        adapter_id: snapshot.adapter_id,
        channel_kind: snapshot.channel_kind,
        risk_class: snapshot.risk_class,
        external_message_id: snapshot.external_message_id,
        external_thread_id: snapshot.external_thread_id,
        external_user_id: snapshot.external_user_id,
        identity_binding_id: snapshot.identity_binding_id,
        thread_binding_id: snapshot.thread_binding_id,
        binding_state: snapshot.binding_state,
        attachment_skipped_reason: snapshot.attachment_skipped_reason,
        ingress_diagnostic_id: snapshot.ingress_diagnostic_id,
        source_ingress_event_id: snapshot.source_ingress_event_id,
        delivery_target: snapshot.delivery_target,
    }
}

fn map_draft_follow_up_resume_snapshot(
    snapshot: ProtoDraftFollowUpResumeSnapshot,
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

fn map_task_graph_child_diagnostics_snapshot(
    child: ProtoTaskGraphChildDiagnosticsSnapshot,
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
    graph: ProtoTaskGraphDiagnosticsSnapshot,
) -> TaskGraphDiagnosticsSnapshot {
    TaskGraphDiagnosticsSnapshot {
        root_task_id: graph.root_task_id,
        inspected_task_id: graph.inspected_task_id,
        parent_task_id: non_empty(graph.parent_task_id),
        graph_depth: graph.graph_depth,
        child_count: graph.child_count,
        running_child_count: graph.running_child_count,
        completed_child_count: graph.completed_child_count,
        failed_child_count: graph.failed_child_count,
        canceled_child_count: graph.canceled_child_count,
        waiting_approval_child_count: graph.waiting_approval_child_count,
        progress_state: graph.progress_state,
        parent_propagation_state: graph.parent_propagation_state,
        resume_readiness: graph.resume_readiness,
        latest_child_failure: non_empty(graph.latest_child_failure),
        latest_child_approval: non_empty(graph.latest_child_approval),
        children: graph
            .children
            .into_iter()
            .map(map_task_graph_child_diagnostics_snapshot)
            .collect(),
        redaction_marker: graph.redaction_marker,
    }
}

fn map_delegated_task_scope_snapshot(
    scope: zen_agent_proto::control::DelegatedTaskScopeSnapshot,
) -> DelegatedTaskScopeSnapshot {
    DelegatedTaskScopeSnapshot {
        workspace_id: scope.workspace_id,
        session_id: scope.session_id,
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
    plan: zen_agent_proto::control::DelegatedTaskPlanSnapshot,
) -> DelegatedTaskPlanSnapshot {
    DelegatedTaskPlanSnapshot {
        plan_id: plan.plan_id,
        parent_task_id: plan.parent_task_id,
        state: plan.state,
        scope: plan.scope.map(map_delegated_task_scope_snapshot),
        propagation_policy: plan.propagation_policy,
        review_reason: plan.review_reason,
        child_task_id: non_empty(plan.child_task_id),
        redaction_marker: plan.redaction_marker,
    }
}

fn map_task_graph_resume_projection_snapshot(
    projection: ProtoTaskGraphResumeProjectionSnapshot,
) -> TaskGraphResumeProjectionSnapshot {
    TaskGraphResumeProjectionSnapshot {
        parent_task_id: projection.parent_task_id,
        progress_state: projection.progress_state,
        completed_child_count: projection.completed_child_count,
        failed_child_count: projection.failed_child_count,
        canceled_child_count: projection.canceled_child_count,
        child_completion_summary: projection.child_completion_summary,
        child_failure_summary: projection.child_failure_summary,
        bounded_output_summary: projection.bounded_output_summary,
        redaction_marker: projection.redaction_marker,
    }
}

pub async fn cancel_task(endpoint: String, task_id: String, note: String) -> Result<TaskSnapshot> {
    let mut tasks = TaskControlClient::connect(endpoint).await?;
    let reply = tasks
        .cancel_task(CancelTaskRequest { task_id, note })
        .await?
        .into_inner();
    Ok(map_task_snapshot(reply.task.expect("task should exist")))
}

pub async fn watch_task_events_until(
    endpoint: String,
    task_id: String,
    after_sequence_no: u64,
    limit: usize,
) -> Result<Vec<TaskEventSnapshot>> {
    let mut tasks = TaskControlClient::connect(endpoint).await?;
    let mut stream = tasks
        .watch_task_events(WatchTaskEventsRequest {
            task_id,
            after_sequence_no,
        })
        .await?
        .into_inner();
    let mut events = Vec::new();

    while events.len() < limit {
        let Some(event) = stream.message().await? else {
            break;
        };
        events.push(TaskEventSnapshot {
            task_id: event.task_id,
            sequence_no: event.sequence_no,
            event_type: event.event_type,
            payload_json: event.payload_json,
            recorded_at: event.recorded_at,
        });
    }

    Ok(events)
}

fn map_task_snapshot(task: zen_agent_proto::control::TaskSnapshot) -> TaskSnapshot {
    TaskSnapshot {
        task_id: task.task_id,
        session_id: task.session_id,
        lifecycle_state: task.lifecycle_state,
        workspace_id: task.workspace_id,
        input_text: task.input_text,
        task_event_count: task.task_event_count,
        last_event_type: task.last_event_type,
        latest_approval_request_id: task.latest_approval_request_id,
        latest_approval_request_state: task.latest_approval_request_state,
        latest_background_job_id: task.latest_background_job_id,
        latest_background_job_state: task.latest_background_job_state,
    }
}

fn map_session_snapshot(session: zen_agent_proto::control::GetSessionReply) -> SessionSnapshot {
    SessionSnapshot {
        session_id: session.session_id,
        lifecycle_state: session.lifecycle_state,
        workspace_id: session.workspace_id,
        runtime_event_count: session.runtime_event_count,
        last_event_type: session.last_event_type,
    }
}

fn map_budget_usage_snapshot(budget: ProtoBudgetUsageSnapshot) -> BudgetUsageSnapshot {
    BudgetUsageSnapshot {
        session_id: budget.session_id,
        consumed_tool_units: budget.consumed_tool_units,
        max_tool_units: budget.max_tool_units,
    }
}

fn map_approval_snapshot(approval: ProtoApprovalRequestSnapshot) -> ApprovalRequestSnapshot {
    ApprovalRequestSnapshot {
        approval_request_id: approval.approval_request_id,
        task_id: approval.task_id,
        approval_state: approval.approval_state,
        requested_action: approval.requested_action,
        reason: approval.reason,
        resolution_note: approval.resolution_note,
        command: approval.command,
        path: approval.path,
        workspace_root: approval.workspace_root,
        sandbox_profile_name: approval.sandbox_profile_name,
        estimated_tool_units: approval.estimated_tool_units,
        risk_reason: approval.risk_reason,
        pattern_key: approval.pattern_key,
        operator_explanation: approval.operator_explanation,
        remembered_decision_state: approval.remembered_decision_state,
    }
}

fn map_background_job_snapshot(job: ProtoBackgroundJobSnapshot) -> BackgroundJobSnapshot {
    BackgroundJobSnapshot {
        background_job_id: job.background_job_id,
        task_id: job.task_id,
        lifecycle_state: job.lifecycle_state,
        job_type: job.job_type,
        due_at: job.due_at,
        output_json: job.output_json,
    }
}

fn map_runtime_event_delta_snapshot(event: ProtoRuntimeEventSnapshot) -> RuntimeEventSnapshot {
    RuntimeEventSnapshot {
        session_id: String::new(),
        sequence_no: event.sequence_no,
        event_type: event.event_type,
        payload_json: event.payload_json,
        recorded_at: event.recorded_at,
        requested_after_sequence_no: 0,
        latest_sequence_no: event.sequence_no,
        replay_kind: String::new(),
        stream_terminal: false,
    }
}

fn map_provider_status_snapshot(status: ProtoProviderStatusSnapshot) -> ProviderStatusSnapshot {
    ProviderStatusSnapshot {
        provider: status.provider,
        api_format: status.api_format,
        provider_family: status.provider_family,
        api_version: status.api_version,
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
        runtime_implementation: status.runtime_implementation,
        active_route_summary: status.active_route_summary,
        fallback_routes: status
            .fallback_routes
            .into_iter()
            .map(|route| ProviderRouteSummarySnapshot {
                provider: route.provider,
                model: route.model,
                route_id: route.route_id,
                api_format: route.api_format,
                streaming_state: route.streaming_state,
            })
            .collect(),
        streaming_mode: status.streaming_mode,
        catalog_validation_state: status.catalog_validation_state,
        rollback_hint: status.rollback_hint,
        latest_provider_check_status: status.latest_provider_check_status,
        latest_provider_check_reason: status.latest_provider_check_reason,
        latest_provider_fallback_summary: status.latest_provider_fallback_summary,
        latest_provider_error_category: status.latest_provider_error_category,
        latest_provider_error_message: status.latest_provider_error_message,
    }
}

fn map_provider_profile_snapshot(profile: ProtoProviderProfileSnapshot) -> ProviderProfileSnapshot {
    ProviderProfileSnapshot {
        profile_id: profile.profile_id,
        profile_name: profile.profile_name,
        provider: profile.provider,
        provider_family: profile.provider_family,
        api_format: profile.api_format,
        api_version: profile.api_version,
        endpoint_posture: profile.endpoint_posture,
        auth_source: profile.auth_source,
        credential_ref: profile.credential_ref,
        base_url_host_summary: profile.base_url_host_summary,
        default_model: profile.default_model,
        active_model: profile.active_model,
        allowed_model_count: profile.allowed_model_count,
        tool_calls_state: profile.tool_calls_state,
        tool_calls_unsupported_reason: profile.tool_calls_unsupported_reason,
        streaming_state: profile.streaming_state,
        streaming_unsupported_reason: profile.streaming_unsupported_reason,
        max_context_units: profile.max_context_units,
        auto_compact_threshold: profile.auto_compact_threshold,
        readiness_state: profile.readiness_state,
        trust_policy_ref: profile.trust_policy_ref,
        latest_check: profile
            .latest_check
            .map(map_provider_check_evidence_snapshot),
    }
}

fn map_provider_check_evidence_snapshot(
    evidence: ProtoProviderCheckEvidenceSnapshot,
) -> ProviderCheckEvidenceSnapshot {
    ProviderCheckEvidenceSnapshot {
        provider: evidence.provider,
        provider_family: evidence.provider_family,
        profile_name: evidence.profile_name,
        profile_id: evidence.profile_id,
        active_model: evidence.active_model,
        api_format: evidence.api_format,
        api_version: evidence.api_version,
        base_url_host_summary: evidence.base_url_host_summary,
        transport: evidence.transport,
        credential_ref: evidence.credential_ref,
        trust_state: evidence.trust_state,
        endpoint_posture: evidence.endpoint_posture,
        redaction_marker: evidence.redaction_marker,
        checked_at: evidence.checked_at,
        status: evidence.status,
        reason_code: evidence.reason_code,
        message: evidence.message,
    }
}

fn map_external_source_trust_policy_snapshot(
    policy: ProtoExternalSourceTrustPolicySnapshot,
) -> ExternalSourceTrustPolicySnapshot {
    ExternalSourceTrustPolicySnapshot {
        source_kind: policy.source_kind,
        source_id: policy.source_id,
        allowed_credential_scopes: policy.allowed_credential_scopes,
        allowed_tool_permission_levels: policy.allowed_tool_permission_levels,
        allowed_transports: policy.allowed_transports,
        allow_network_egress: policy.allow_network_egress,
        allow_local_process: policy.allow_local_process,
        secret_injection_mode: policy.secret_injection_mode,
        diagnostics_visibility: policy.diagnostics_visibility,
        approval_requirement_override: policy.approval_requirement_override,
        redaction_policy_ref: policy.redaction_policy_ref,
        readiness_state: policy.readiness_state,
    }
}

fn map_model_descriptor_snapshot(model: ProtoModelDescriptor) -> ModelDescriptorSnapshot {
    ModelDescriptorSnapshot {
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

fn map_task_event_delta_snapshot(event: ProtoTaskEventSnapshot) -> TaskEventSnapshot {
    TaskEventSnapshot {
        task_id: String::new(),
        sequence_no: event.sequence_no,
        event_type: event.event_type,
        payload_json: event.payload_json,
        recorded_at: event.recorded_at,
    }
}

fn map_tool_call_snapshot(call: ProtoToolCallSnapshot) -> ToolCallSnapshot {
    ToolCallSnapshot {
        tool_call_id: call.tool_call_id,
        task_id: call.task_id,
        tool_name: call.tool_name,
        lifecycle_state: call.lifecycle_state,
        output_json: call.output_json,
    }
}

fn map_compatibility_entry_snapshot(entry: ProtoCompatibilityEntry) -> CompatibilityEntrySnapshot {
    CompatibilityEntrySnapshot {
        entry_id: entry.entry_id,
        legacy_surface: entry.legacy_surface,
        replacement_surface: entry.replacement_surface,
        status: entry.status,
        operator_action: entry.operator_action,
        evidence_ref: entry.evidence_ref,
    }
}

fn map_channel_snapshot(channel: ProtoChannelSnapshot) -> ChannelSnapshot {
    ChannelSnapshot {
        adapter_id: channel.adapter_id,
        kind: channel.kind,
        state: channel.state,
        risk_class: channel.risk_class,
        capabilities: channel.capabilities,
    }
}

fn map_channel_identity_binding_snapshot(
    binding: ProtoChannelIdentityBindingSnapshot,
) -> ChannelIdentityBindingSnapshot {
    ChannelIdentityBindingSnapshot {
        identity_binding_id: binding.identity_binding_id,
        adapter_id: binding.adapter_id,
        external_user_id: binding.external_user_id,
        state: binding.state,
    }
}

fn map_channel_thread_binding_snapshot(
    binding: ProtoChannelThreadBindingSnapshot,
) -> ChannelThreadBindingSnapshot {
    ChannelThreadBindingSnapshot {
        thread_binding_id: binding.thread_binding_id,
        adapter_id: binding.adapter_id,
        external_thread_id: binding.external_thread_id,
        session_id: binding.session_id,
        state: binding.state,
    }
}

fn map_channel_binding_decision_snapshot(
    decision: ProtoChannelBindingDecisionSnapshot,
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
    }
}

fn map_channel_ingress_diagnostic_snapshot(
    diagnostic: ProtoChannelIngressDiagnosticSnapshot,
) -> ChannelIngressDiagnosticSnapshot {
    ChannelIngressDiagnosticSnapshot {
        ingress_diagnostic_id: diagnostic.ingress_diagnostic_id,
        adapter_id: diagnostic.adapter_id,
        external_message_id: diagnostic.external_message_id,
        external_thread_id: diagnostic.external_thread_id,
        external_user_id: diagnostic.external_user_id,
        binding_state: diagnostic.binding_state,
        duplicate_reason: diagnostic.duplicate_reason,
        out_of_order_reason: diagnostic.out_of_order_reason,
        attachment_skipped_reason: diagnostic.attachment_skipped_reason,
        payload_hash: diagnostic.payload_hash,
        cursor: diagnostic.cursor,
        received_at: diagnostic.received_at,
        normalized_at: diagnostic.normalized_at,
        binding_decision_id: diagnostic.binding_decision_id,
    }
}

fn map_channel_delivery_attempt_snapshot(
    attempt: ProtoDeliveryAttemptSnapshot,
) -> ChannelDeliveryAttemptSnapshot {
    ChannelDeliveryAttemptSnapshot {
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
    }
}

fn map_channel_delivery_tick_snapshot(
    reply: TickChannelDeliveryReply,
) -> ChannelDeliveryTickSnapshot {
    ChannelDeliveryTickSnapshot {
        processed_attempts: reply.processed_attempts,
        sent: reply.sent,
        retry_scheduled: reply.retry_scheduled,
        degraded: reply.degraded,
        failed: reply.failed,
    }
}

fn map_channel_delivery_worker_status_snapshot(
    status: ProtoChannelDeliveryWorkerStatusSnapshot,
) -> ChannelDeliveryWorkerStatusSnapshot {
    ChannelDeliveryWorkerStatusSnapshot {
        enabled: status.enabled,
        lease_name: status.lease_name,
        lease_acquired: status.lease_acquired,
        holder_summary: status.holder_summary,
        held_by_current_process: status.held_by_current_process,
        heartbeat_at: status.heartbeat_at,
        expires_at: status.expires_at,
        last_tick_started_at: status.last_tick_started_at,
        last_tick_finished_at: status.last_tick_finished_at,
        last_tick_result_summary: status.last_tick_result_summary,
        contention_state: status.contention_state,
        backoff_reason: status.backoff_reason,
    }
}

fn map_channel_transport_test_snapshot(
    reply: TestChannelTransportReply,
) -> ChannelTransportTestResultSnapshot {
    ChannelTransportTestResultSnapshot {
        adapter_id: reply.adapter_id,
        status: reply.status,
        details: reply.details,
        checked_at: reply.checked_at,
    }
}

fn map_channel_transport_poll_snapshot(
    reply: PollChannelTransportReply,
) -> ChannelTransportPollSnapshot {
    ChannelTransportPollSnapshot {
        adapter_id: reply.adapter_id,
        cursor: reply.cursor,
        next_cursor: reply.next_cursor,
        polled_messages: reply.polled_messages,
        accepted_messages: reply.accepted_messages,
        review_needed: reply.review_needed,
        duplicate_messages: reply.duplicate_messages,
        degraded_reason: reply.degraded_reason,
    }
}

fn map_channel_transport_delivery_tick_snapshot(
    reply: TickChannelTransportDeliveryReply,
) -> ChannelDeliveryTickSnapshot {
    ChannelDeliveryTickSnapshot {
        processed_attempts: reply.processed_attempts,
        sent: reply.sent,
        retry_scheduled: reply.retry_scheduled,
        degraded: reply.degraded,
        failed: reply.failed,
    }
}

fn map_stewardship_goal_snapshot(goal: ProtoStewardshipGoalSnapshot) -> StewardshipGoalSnapshot {
    StewardshipGoalSnapshot {
        goal_id: goal.goal_id,
        title: goal.title,
        state: goal.state,
        success_criteria: goal.success_criteria,
        stewardship_scope: goal.stewardship_scope,
    }
}

fn map_follow_up_snapshot(follow_up: ProtoFollowUpTaskSnapshot) -> FollowUpTaskSnapshot {
    FollowUpTaskSnapshot {
        follow_up_task_id: follow_up.follow_up_task_id,
        goal_id: follow_up.goal_id,
        session_id: follow_up.session_id,
        action_summary: follow_up.action_summary,
        state: follow_up.state,
        ready_reason: follow_up.ready_reason,
        cancel_reason: follow_up.cancel_reason,
    }
}

fn map_watch_trigger_snapshot(trigger: ProtoWatchTriggerSnapshot) -> WatchTriggerSnapshot {
    WatchTriggerSnapshot {
        watch_trigger_id: trigger.watch_trigger_id,
        goal_id: trigger.goal_id,
        follow_up_task_id: trigger.follow_up_task_id,
        kind: trigger.kind,
        state: trigger.state,
        due_at: trigger.due_at,
        channel_adapter_id: trigger.channel_adapter_id,
        external_thread_id: trigger.external_thread_id,
        task_id: trigger.task_id,
        fire_reason: trigger.fire_reason,
        cancel_reason: trigger.cancel_reason,
        origin_schedule_intent_id: trigger.origin_schedule_intent_id,
        recurrence_summary: trigger.recurrence_summary,
        timezone: trigger.timezone,
        next_due_at: trigger.next_due_at,
        last_fired_at: trigger.last_fired_at,
        run_count: trigger.run_count,
        failure_count: trigger.failure_count,
        scheduler_gate_policy: trigger.scheduler_gate_policy,
        scheduler_gate_reason: trigger.scheduler_gate_reason,
        pause_reason: trigger.pause_reason,
        degraded_reason: trigger.degraded_reason,
    }
}

fn map_schedule_intent_snapshot(intent: ProtoScheduleIntentSnapshot) -> ScheduleIntentSnapshot {
    ScheduleIntentSnapshot {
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
    preview: ProtoScheduleRunPreviewSnapshot,
) -> ScheduleRunPreviewSnapshot {
    ScheduleRunPreviewSnapshot {
        schedule_intent_id: preview.schedule_intent_id,
        watch_trigger_id: preview.watch_trigger_id,
        workspace_id: preview.workspace_id,
        goal_id: preview.goal_id,
        action_summary: preview.action_summary,
        recurrence_summary: preview.recurrence_summary,
        timezone: preview.timezone,
        next_due_at: preview.next_due_at,
        upcoming_due_at: preview.upcoming_due_at,
        scheduler_gate_policy: preview.scheduler_gate_policy,
        scheduler_gate_reason: preview.scheduler_gate_reason,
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

fn map_goal_memory_link_snapshot(link: ProtoGoalMemoryLinkSnapshot) -> GoalMemoryLinkSnapshot {
    GoalMemoryLinkSnapshot {
        goal_memory_link_id: link.goal_memory_link_id,
        goal_id: link.goal_id,
        kind: link.kind,
        source_id: link.source_id,
        source_description: link.source_description,
    }
}

fn map_memory_evidence_snapshot(chunk: ProtoMemoryEvidenceChunkSnapshot) -> MemoryEvidenceSnapshot {
    MemoryEvidenceSnapshot {
        chunk_id: chunk.chunk_id,
        workspace_id: chunk.workspace_id,
        normalized_content: chunk.normalized_content,
        chunk_index: chunk.chunk_index,
        score: chunk.score,
        lifecycle_state: chunk.lifecycle_state,
        review_state: chunk.review_state,
        provenance: map_memory_evidence_provenance_snapshot(chunk.provenance.unwrap_or(
            ProtoMemoryEvidenceProvenanceSnapshot {
                source_kind: String::new(),
                source_identity: String::new(),
                source_session_id: String::new(),
                source_task_id: String::new(),
                source_goal_id: String::new(),
            },
        )),
    }
}

fn map_tool_diagnostics_snapshot(
    snapshot: ProtoToolDiagnosticsSnapshot,
) -> ToolDiagnosticsSnapshot {
    ToolDiagnosticsSnapshot {
        registered_tool_count: snapshot.registered_tool_count,
        visible_tool_count: snapshot.visible_tool_count,
        conflict_count: snapshot.conflict_count,
        toolsets: snapshot.toolsets,
        tools: snapshot
            .tools
            .into_iter()
            .map(map_tool_diagnostics_entry_snapshot)
            .collect(),
        conflicts: snapshot
            .conflicts
            .into_iter()
            .map(map_tool_registry_conflict_snapshot)
            .collect(),
        executable_sources: snapshot
            .executable_sources
            .into_iter()
            .map(map_executable_source_diagnostics_snapshot)
            .collect(),
        mcp_runtime: snapshot
            .mcp_runtime
            .map(map_mcp_runtime_diagnostics_snapshot),
    }
}

fn map_local_ecosystem_snapshot(snapshot: ProtoLocalEcosystemSnapshot) -> LocalEcosystemSnapshot {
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
            .map(map_ecosystem_source_snapshot)
            .collect(),
        tools: snapshot
            .tools
            .into_iter()
            .map(map_ecosystem_tool_snapshot)
            .collect(),
    }
}

fn map_ecosystem_source_snapshot(source: ProtoEcosystemSourceSnapshot) -> EcosystemSourceSnapshot {
    EcosystemSourceSnapshot {
        source_id: source.source_id,
        display_name: source.display_name,
        source_kind: source.source_kind,
        state: source.state,
        reason_code: source.reason_code,
        original_reason_code: source.original_reason_code,
        trust_state: source.trust_state,
        credential_refs: source.credential_refs,
        lifecycle_state: source.lifecycle_state,
        rollback_posture: source.rollback_posture,
        latest_evidence: source.latest_evidence,
        next_actions: source.next_actions,
        recoverable: source.recoverable,
    }
}

fn map_ecosystem_tool_snapshot(tool: ProtoEcosystemToolSnapshot) -> EcosystemToolSnapshot {
    EcosystemToolSnapshot {
        tool_name: tool.tool_name,
        source_id: tool.source_id,
        visibility: tool.visibility,
        reason_code: tool.reason_code,
        original_reason_code: tool.original_reason_code,
        requires_approval: tool.requires_approval,
        required_sandbox_capabilities: tool.required_sandbox_capabilities,
        next_actions: tool.next_actions,
    }
}

fn map_managed_runtime_status_snapshot(
    snapshot: ProtoManagedRuntimeStatusSnapshot,
) -> ManagedRuntimeStatusSnapshot {
    ManagedRuntimeStatusSnapshot {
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
        latest_bootstrap_state: snapshot.latest_bootstrap_state,
        latest_bootstrap_reason_code: snapshot.latest_bootstrap_reason_code,
        latest_bootstrap_source: snapshot.latest_bootstrap_source,
        latest_bootstrap_cache_key: snapshot.latest_bootstrap_cache_key,
        latest_bootstrap_checksum_state: snapshot.latest_bootstrap_checksum_state,
        latest_bootstrap_download_source_label: snapshot.latest_bootstrap_download_source_label,
        latest_bootstrap_path_label: snapshot.latest_bootstrap_path_label,
    }
}

fn map_runtime_source_policy_snapshot(
    snapshot: ProtoRuntimeSourcePolicySnapshot,
) -> RuntimeSourcePolicySnapshot {
    RuntimeSourcePolicySnapshot {
        policy_id: snapshot.policy_id,
        enabled: snapshot.enabled,
        offline_mode: snapshot.offline_mode,
        rules: snapshot
            .rules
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

fn map_dependency_preparation_snapshot(
    snapshot: ProtoDependencyPreparationSnapshot,
) -> DependencyPreparationSnapshot {
    DependencyPreparationSnapshot {
        manager: snapshot.manager,
        state: snapshot.state,
        reason_code: snapshot.reason_code,
        manifest_path_label: snapshot.manifest_path_label,
        lockfile_path_label: snapshot.lockfile_path_label,
        dependency_root_label: snapshot.dependency_root_label,
        operator_hint: snapshot.operator_hint,
    }
}

fn map_dependency_preparation_proposal(
    proposal: ProtoDependencyPreparationProposalSnapshot,
) -> DependencyPreparationProposalSnapshot {
    DependencyPreparationProposalSnapshot {
        proposal_id: proposal.proposal_id,
        manager: proposal.manager,
        state: proposal.state,
        reason_code: proposal.reason_code,
        command: proposal
            .command
            .map(|command| DependencyPreparationCommandPreviewSnapshot {
                executable: command.executable,
                args: command.args,
                working_dir_label: command.working_dir_label,
            }),
        workspace_impact_summary: proposal.workspace_impact_summary,
        required_sandbox_capabilities: proposal.required_sandbox_capabilities,
        requires_approval: proposal.requires_approval,
        run_policy: proposal.run_policy,
        review_decision: proposal.review_decision,
    }
}

fn map_runtime_cache_entry(entry: ProtoRuntimeCacheEntrySnapshot) -> RuntimeCacheEntrySnapshot {
    RuntimeCacheEntrySnapshot {
        runtime_kind: entry.runtime_kind,
        cache_key: entry.cache_key,
        required_version: entry.required_version,
        resolved_version: entry.resolved_version,
        manifest_status: entry.manifest_status,
        verification_state: entry.verification_state,
        checksum_state: entry.checksum_state,
        source_label: entry.source_label,
        path_label: entry.path_label,
        reason_code: entry.reason_code,
        operator_hint: entry.operator_hint,
    }
}

fn map_runtime_cache_prune_proposal(
    proposal: ProtoRuntimeCachePruneProposalSnapshot,
) -> RuntimeCachePruneProposalSnapshot {
    RuntimeCachePruneProposalSnapshot {
        proposal_id: proposal.proposal_id,
        dry_run: proposal.dry_run,
        entries: proposal
            .entries
            .into_iter()
            .map(map_runtime_cache_entry)
            .collect(),
        reason_code: proposal.reason_code,
        requires_operator_intent: proposal.requires_operator_intent,
    }
}

fn map_runtime_cache_cleanup_evidence(
    evidence: ProtoRuntimeCacheCleanupEvidenceSnapshot,
) -> RuntimeCacheCleanupEvidenceSnapshot {
    RuntimeCacheCleanupEvidenceSnapshot {
        proposal_id: evidence.proposal_id,
        applied: evidence.applied,
        deleted_cache_keys: evidence.deleted_cache_keys,
        skipped_cache_keys: evidence.skipped_cache_keys,
        reason_code: evidence.reason_code,
        operator_hint: evidence.operator_hint,
    }
}

fn proto_runtime_cache_prune_proposal(
    proposal: RuntimeCachePruneProposalSnapshot,
) -> ProtoRuntimeCachePruneProposalSnapshot {
    ProtoRuntimeCachePruneProposalSnapshot {
        proposal_id: proposal.proposal_id,
        dry_run: proposal.dry_run,
        entries: proposal
            .entries
            .into_iter()
            .map(proto_runtime_cache_entry)
            .collect(),
        reason_code: proposal.reason_code,
        requires_operator_intent: proposal.requires_operator_intent,
    }
}

fn proto_runtime_cache_entry(entry: RuntimeCacheEntrySnapshot) -> ProtoRuntimeCacheEntrySnapshot {
    ProtoRuntimeCacheEntrySnapshot {
        runtime_kind: entry.runtime_kind,
        cache_key: entry.cache_key,
        required_version: entry.required_version,
        resolved_version: entry.resolved_version,
        manifest_status: entry.manifest_status,
        verification_state: entry.verification_state,
        checksum_state: entry.checksum_state,
        source_label: entry.source_label,
        path_label: entry.path_label,
        reason_code: entry.reason_code,
        operator_hint: entry.operator_hint,
    }
}

fn map_executable_source_diagnostics_snapshot(
    source: zen_agent_proto::control::ExecutableSourceDiagnosticsSnapshot,
) -> ExecutableSourceDiagnosticsSnapshot {
    ExecutableSourceDiagnosticsSnapshot {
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
        lifecycle_state: source.lifecycle_state,
        latest_lifecycle_reason_code: source.latest_lifecycle_reason_code,
        latest_lifecycle_reason: source.latest_lifecycle_reason,
        recoverable: source.recoverable,
        rollback_posture: source.rollback_posture,
        latest_runtime_kind: source.latest_runtime_kind,
        latest_runtime_source: source.latest_runtime_source,
        latest_runtime_state: source.latest_runtime_state,
        latest_runtime_version: source.latest_runtime_version,
        latest_runtime_path_label: source.latest_runtime_path_label,
        latest_runtime_reason_code: source.latest_runtime_reason_code,
    }
}

fn map_mcp_runtime_diagnostics_snapshot(
    snapshot: ProtoMcpRuntimeDiagnosticsSnapshot,
) -> McpRuntimeDiagnosticsSnapshot {
    McpRuntimeDiagnosticsSnapshot {
        configured_server_count: snapshot.configured_server_count,
        active_connection_count: snapshot.active_connection_count,
        degraded_connection_count: snapshot.degraded_connection_count,
        conflict_count: snapshot.conflict_count,
        servers: snapshot
            .servers
            .into_iter()
            .map(map_mcp_server_diagnostics_snapshot)
            .collect(),
        latest_resource_read: snapshot
            .latest_resource_read
            .map(map_mcp_resource_read_outcome_snapshot),
        latest_tool_invoke: snapshot
            .latest_tool_invoke
            .map(map_mcp_tool_invoke_outcome_snapshot),
    }
}

fn map_mcp_server_diagnostics_snapshot(
    snapshot: ProtoMcpServerDiagnosticsSnapshot,
) -> McpServerDiagnosticsSnapshot {
    McpServerDiagnosticsSnapshot {
        server_id: snapshot.server_id,
        transport: snapshot.transport,
        endpoint_summary: snapshot.endpoint_summary,
        network_egress_posture: snapshot.network_egress_posture,
        tls_policy: snapshot.tls_policy,
        connection_state: snapshot.connection_state,
        catalog_state: snapshot.catalog_state,
        trust_state: snapshot.trust_state,
        read_only: snapshot.read_only,
        tool_count: snapshot.tool_count,
        resource_count: snapshot.resource_count,
        conflict_owners: snapshot.conflict_owners,
        reason_code: snapshot.reason_code,
        degraded_reason: snapshot.degraded_reason,
        latest_check_reason_code: snapshot.latest_check_reason_code,
        latest_check_message: snapshot.latest_check_message,
        latest_check_checked_at: snapshot.latest_check_checked_at,
        latest_check_transport: snapshot.latest_check_transport,
        latest_check_network_egress_posture: snapshot.latest_check_network_egress_posture,
        latest_check_tls_policy: snapshot.latest_check_tls_policy,
        latest_runtime_kind: snapshot.latest_runtime_kind,
        latest_runtime_source: snapshot.latest_runtime_source,
        latest_runtime_state: snapshot.latest_runtime_state,
        latest_runtime_version: snapshot.latest_runtime_version,
        latest_runtime_path_label: snapshot.latest_runtime_path_label,
        latest_runtime_reason_code: snapshot.latest_runtime_reason_code,
    }
}

fn map_mcp_server_check_evidence(
    evidence: ProtoMcpServerCheckEvidence,
) -> McpServerCheckEvidenceSnapshot {
    McpServerCheckEvidenceSnapshot {
        evidence_id: evidence.evidence_id,
        workspace_id: evidence.workspace_id,
        server_id: evidence.server_id,
        config_digest: evidence.config_digest,
        runtime_state: evidence.runtime_state,
        reason_code: evidence.reason_code,
        message: evidence.message,
        credential_refs: evidence.credential_refs,
        trust_state: evidence.trust_state,
        startup_result: evidence.startup_result,
        timeout_ms: evidence.timeout_ms,
        tool_count: evidence.tool_count,
        resource_count: evidence.resource_count,
        degraded_resource_count: evidence.degraded_resource_count,
        degraded_tool_count: evidence.degraded_tool_count,
        transport: evidence.transport,
        endpoint_summary: evidence.endpoint_summary,
        network_egress_posture: evidence.network_egress_posture,
        tls_policy: evidence.tls_policy,
        response_byte_bound: evidence.response_byte_bound,
        transport_error_category: evidence.transport_error_category,
        redaction_marker: evidence.redaction_marker,
        checked_at: evidence.checked_at,
        runtime_kind: evidence.runtime_kind,
        runtime_source: evidence.runtime_source,
        runtime_resolution_state: evidence.runtime_resolution_state,
        runtime_version: evidence.runtime_version,
        runtime_path_label: evidence.runtime_path_label,
        runtime_reason_code: evidence.runtime_reason_code,
    }
}

fn map_mcp_server_operator_snapshot(
    snapshot: ProtoMcpServerOperatorSnapshot,
) -> McpServerOperatorSnapshot {
    McpServerOperatorSnapshot {
        server_id: snapshot.server_id,
        display_name: snapshot.display_name,
        enabled: snapshot.enabled,
        transport: snapshot.transport,
        endpoint_summary: snapshot.endpoint_summary,
        network_egress_posture: snapshot.network_egress_posture,
        tls_policy: snapshot.tls_policy,
        runtime_state: snapshot.runtime_state,
        reason_code: snapshot.reason_code,
        config_digest: snapshot.config_digest,
        startup_policy: snapshot.startup_policy,
        read_only: snapshot.read_only,
        credential_refs: snapshot.credential_refs,
        trust_state: snapshot.trust_state,
        allowed_tool_name_prefixes: snapshot.allowed_tool_name_prefixes,
        allowed_resource_uri_prefixes: snapshot.allowed_resource_uri_prefixes,
        latest_check: snapshot.latest_check.map(map_mcp_server_check_evidence),
        next_action: snapshot.next_action,
        runtime_kind: snapshot.runtime_kind,
        runtime_source: snapshot.runtime_source,
        runtime_resolution_state: snapshot.runtime_resolution_state,
        runtime_version: snapshot.runtime_version,
        runtime_path_label: snapshot.runtime_path_label,
        runtime_reason_code: snapshot.runtime_reason_code,
        authorization_state: snapshot.authorization_state,
        authorization_reason_code: snapshot.authorization_reason_code,
        authorization_expiry: snapshot.authorization_expiry,
        authorization_redaction_marker: snapshot.authorization_redaction_marker,
    }
}

fn map_mcp_authorization_start(
    snapshot: ProtoMcpServerAuthorizationStartSnapshot,
) -> McpServerAuthorizationStartSnapshot {
    McpServerAuthorizationStartSnapshot {
        server_id: snapshot.server_id,
        job_id: snapshot.job_id,
        verification_uri: snapshot.verification_uri,
        user_code: snapshot.user_code,
        expires_at: snapshot.expires_at,
        poll_interval_secs: snapshot.poll_interval_secs,
        state: snapshot.state,
        reason_code: snapshot.reason_code,
        redaction_marker: snapshot.redaction_marker,
        grant_type: snapshot.grant_type,
        authorization_url: snapshot.authorization_url,
        redirect_uri: snapshot.redirect_uri,
        callback_address: snapshot.callback_address,
        binding_digest: snapshot.binding_digest,
    }
}

fn map_mcp_authorization_status(
    snapshot: ProtoMcpAuthorizationSnapshot,
) -> McpAuthorizationSnapshot {
    McpAuthorizationSnapshot {
        server_id: snapshot.server_id,
        state: snapshot.state,
        reason_code: snapshot.reason_code,
        job_id: snapshot.job_id,
        job_state: snapshot.job_state,
        next_action: snapshot.next_action,
        redaction_marker: snapshot.redaction_marker,
        grant_type: snapshot.grant_type,
        binding_digest: snapshot.binding_digest,
    }
}

fn map_remote_registry_refresh_snapshot(
    snapshot: ProtoRemoteRegistryRefreshSnapshot,
) -> RemoteRegistryRefreshSnapshot {
    RemoteRegistryRefreshSnapshot {
        evidence_id: snapshot.evidence_id,
        registry_id: snapshot.registry_id,
        transport: snapshot.transport,
        reason_code: snapshot.reason_code,
        index_url_summary: snapshot.index_url_summary,
        entry_count: snapshot.entry_count,
        blocked_entry_count: snapshot.blocked_entry_count,
        degraded_entry_count: snapshot.degraded_entry_count,
        redaction_marker: snapshot.redaction_marker,
        refreshed_at: snapshot.refreshed_at,
    }
}

fn map_remote_registry_source_operator_snapshot(
    snapshot: ProtoRemoteRegistrySourceOperatorSnapshot,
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
        latest_refresh_entry_count: snapshot.latest_refresh_entry_count,
        latest_refresh_blocked_entry_count: snapshot.latest_refresh_blocked_entry_count,
        redaction_marker: snapshot.redaction_marker,
        next_action: snapshot.next_action,
    }
}

fn map_remote_catalog_entry_operator_snapshot(
    snapshot: ProtoRemoteCatalogEntryOperatorSnapshot,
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
    snapshot: ProtoRemoteRegistryInstallReviewSnapshot,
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
    snapshot: ProtoRemoteRegistryStagedProposalSnapshot,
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

fn map_executable_source_lifecycle_evidence(
    evidence: ProtoExecutableSourceLifecycleEvidence,
) -> ExecutableSourceLifecycleEvidenceSnapshot {
    ExecutableSourceLifecycleEvidenceSnapshot {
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
        operator_intent_id: evidence.operator_intent_id,
        trust_state: evidence.trust_state,
        credential_refs: evidence.credential_refs,
        manifest_digest: evidence.manifest_digest,
        tool_metadata_digest: evidence.tool_metadata_digest,
        rollback_posture: evidence.rollback_posture,
        next_action: evidence.next_action,
        recorded_at: evidence.recorded_at,
    }
}

fn map_executable_source_lifecycle_snapshot(
    snapshot: ProtoExecutableSourceLifecycleSnapshot,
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
        next_action: snapshot.next_action,
    }
}

fn map_mcp_resource_read_outcome_snapshot(
    snapshot: ProtoMcpResourceReadOutcomeSnapshot,
) -> McpResourceReadOutcomeSnapshot {
    McpResourceReadOutcomeSnapshot {
        server_id: snapshot.server_id,
        transport: snapshot.transport,
        normalized_resource_uri: snapshot.normalized_resource_uri,
        outcome: snapshot.outcome,
        original_bytes: snapshot.original_bytes,
        returned_bytes: snapshot.returned_bytes,
        truncated: snapshot.truncated,
        reason_code: snapshot.reason_code,
        truncation_reason_code: snapshot.truncation_reason_code,
    }
}

fn map_mcp_tool_invoke_outcome_snapshot(
    snapshot: ProtoMcpToolInvokeOutcomeSnapshot,
) -> McpToolInvokeOutcomeSnapshot {
    McpToolInvokeOutcomeSnapshot {
        server_id: snapshot.server_id,
        transport: snapshot.transport,
        normalized_tool_name: snapshot.normalized_tool_name,
        raw_tool_name: snapshot.raw_tool_name,
        outcome: snapshot.outcome,
        original_bytes: snapshot.original_bytes,
        returned_bytes: snapshot.returned_bytes,
        truncated: snapshot.truncated,
        reason_code: snapshot.reason_code,
        truncation_reason_code: snapshot.truncation_reason_code,
    }
}

fn map_tool_diagnostics_entry_snapshot(
    tool: ProtoToolDiagnosticsEntrySnapshot,
) -> ToolDiagnosticsEntrySnapshot {
    ToolDiagnosticsEntrySnapshot {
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
        max_result_bytes: non_zero(tool.max_result_bytes),
        default_compaction_rule: tool.default_compaction_rule,
        concurrency_safe: tool.concurrency_safe,
        model_visible: tool.model_visible,
        visibility_reason_code: tool.visibility_reason_code,
        visibility_reason: tool.visibility_reason,
    }
}

fn map_tool_registry_conflict_snapshot(
    conflict: ProtoToolRegistryConflictSnapshot,
) -> ToolRegistryConflictSnapshot {
    ToolRegistryConflictSnapshot {
        tool_name: conflict.tool_name,
        source_names: conflict.source_names,
        reason: conflict.reason,
    }
}

fn map_memory_evidence_provenance_snapshot(
    provenance: ProtoMemoryEvidenceProvenanceSnapshot,
) -> MemoryEvidenceProvenanceSnapshot {
    MemoryEvidenceProvenanceSnapshot {
        source_kind: provenance.source_kind,
        source_identity: provenance.source_identity,
        source_session_id: provenance.source_session_id,
        source_task_id: provenance.source_task_id,
        source_goal_id: provenance.source_goal_id,
    }
}

fn map_memory_recall_citation_snapshot(
    citation: ProtoMemoryRecallCitationSnapshot,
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

fn map_memory_importance_snapshot(
    record: ProtoMemoryImportanceSnapshot,
) -> MemoryImportanceSnapshot {
    MemoryImportanceSnapshot {
        workspace_id: record.workspace_id,
        memory_id: record.memory_id,
        tag: record.tag,
        signal: record.signal,
        source: record.source,
        review_state: record.review_state,
        operator_note: non_empty(record.operator_note),
        updated_at: record.updated_at,
    }
}

fn map_memory_quality_snapshot(snapshot: ProtoMemoryQualitySnapshot) -> MemoryQualitySnapshot {
    MemoryQualitySnapshot {
        workspace_id: snapshot.workspace_id,
        active_memory_count: snapshot.active_memory_count,
        archived_memory_count: snapshot.archived_memory_count,
        deposition_pending_count: snapshot.deposition_pending_count,
        deposition_accepted_count: snapshot.deposition_accepted_count,
        deposition_skipped_count: snapshot.deposition_skipped_count,
        deposition_rejected_count: snapshot.deposition_rejected_count,
        committed_importance_count: snapshot.committed_importance_count,
        skipped_deposition_rate_basis_points: memory_quality_basis_points(
            snapshot.skipped_deposition_rate,
        ),
        recall_zero_match_rate_basis_points: memory_quality_basis_points(
            snapshot.recall_zero_match_rate,
        ),
        recall_degraded_rate_basis_points: memory_quality_basis_points(
            snapshot.recall_degraded_rate,
        ),
        recall_keyword_fallback_rate_basis_points: memory_quality_basis_points(
            snapshot.recall_keyword_fallback_rate,
        ),
        recall_high_confidence_rate_basis_points: memory_quality_basis_points(
            snapshot.recall_high_confidence_rate,
        ),
        vector_candidate_readiness: snapshot.vector_candidate_readiness,
        advisory_notes: snapshot.advisory_notes,
        degraded_reason: snapshot.degraded_reason,
    }
}

fn memory_quality_basis_points(
    rate: Option<zen_agent_proto::control::MemoryQualityRateSnapshot>,
) -> u32 {
    rate.map(|rate| rate.basis_points).unwrap_or_default()
}

fn map_memory_deposition_diagnostics_snapshot(
    snapshot: ProtoMemoryDepositionDiagnosticsSnapshot,
) -> MemoryDepositionDiagnosticsSnapshot {
    MemoryDepositionDiagnosticsSnapshot {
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
        diagnostics_degraded_reason: snapshot.diagnostics_degraded_reason,
        hygiene: snapshot.hygiene.map(map_memory_deposition_hygiene_snapshot),
    }
}

fn map_memory_deposition_hygiene_snapshot(
    snapshot: zen_agent_proto::control::MemoryDepositionHygieneSnapshot,
) -> MemoryDepositionHygieneSnapshot {
    MemoryDepositionHygieneSnapshot {
        run_retention_limit: snapshot.run_retention_limit,
        candidate_retention_limit: snapshot.candidate_retention_limit,
        duplicate_window: snapshot.duplicate_window,
        observed_run_count: snapshot.observed_run_count,
        observed_candidate_count: snapshot.observed_candidate_count,
        duplicate_count: snapshot.duplicate_count,
        latest_duplicate_reason: snapshot.latest_duplicate_reason,
        accepted_count: snapshot.accepted_count,
        accepted_sanitized_count: snapshot.accepted_sanitized_count,
        zero_accepted_run_streak: snapshot.zero_accepted_run_streak,
        misconfiguration_hints: snapshot.misconfiguration_hints,
        degraded_reason: snapshot.degraded_reason,
    }
}

fn map_memory_recall_tool_diagnostics_snapshot(
    snapshot: ProtoMemoryRecallToolDiagnosticsSnapshot,
) -> MemoryRecallToolDiagnosticsSnapshot {
    MemoryRecallToolDiagnosticsSnapshot {
        state: snapshot.state,
        reason: snapshot.reason,
        citation_count: snapshot.citation_count,
        summary: snapshot.summary,
        rendered_chars: snapshot.rendered_chars,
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

fn map_aggregated_diagnostics_snapshot(
    snapshot: ProtoAggregatedDiagnosticsSnapshot,
) -> AggregatedDiagnosticsSnapshot {
    AggregatedDiagnosticsSnapshot {
        scope_kind: snapshot.scope_kind,
        session_id: non_empty(snapshot.session_id),
        goal_id: non_empty(snapshot.goal_id),
        channel_adapter_id: non_empty(snapshot.channel_adapter_id),
        active_goal_id: non_empty(snapshot.active_goal_id),
        latest_task_id: non_empty(snapshot.latest_task_id),
        latest_channel_adapter_id: non_empty(snapshot.latest_channel_adapter_id),
        latest_channel_thread_id: non_empty(snapshot.latest_channel_thread_id),
        latest_channel_message_id: non_empty(snapshot.latest_channel_message_id),
        latest_channel_delivery_state: non_empty(snapshot.latest_channel_delivery_state),
        latest_autonomy_decision_kind: non_empty(snapshot.latest_autonomy_decision_kind),
        latest_draft_status: non_empty(snapshot.latest_draft_status),
        latest_draft_task_id: non_empty(snapshot.latest_draft_task_id),
        follow_up_count: snapshot.follow_up_count,
        ready_follow_up_count: snapshot.ready_follow_up_count,
        watch_trigger_count: snapshot.watch_trigger_count,
        goal_memory_link_count: snapshot.goal_memory_link_count,
        memory_evidence_chunk_count: snapshot.memory_evidence_chunk_count,
        memory_evidence_pending_review_count: snapshot.memory_evidence_pending_review_count,
        latest_memory_evidence_chunk_id: non_empty(snapshot.latest_memory_evidence_chunk_id),
        latest_memory_evidence_source_kind: non_empty(snapshot.latest_memory_evidence_source_kind),
        latest_memory_evidence_lifecycle_state: non_empty(
            snapshot.latest_memory_evidence_lifecycle_state,
        ),
        memory_evidence_degraded_reason: non_empty(snapshot.memory_evidence_degraded_reason),
        learning_intent_count: snapshot.learning_intent_count,
        pending_learning_intent_count: snapshot.pending_learning_intent_count,
        latest_learning_intent_kind: non_empty(snapshot.latest_learning_intent_kind),
        latest_learning_intent_state: non_empty(snapshot.latest_learning_intent_state),
        latest_learning_route_target: non_empty(snapshot.latest_learning_route_target),
        learning_degraded_reason: non_empty(snapshot.learning_degraded_reason),
        latest_prompt_guard_verdict: non_empty(snapshot.latest_prompt_guard_verdict),
        latest_prompt_guard_reason_code: non_empty(snapshot.latest_prompt_guard_reason_code),
        latest_tool_compaction_rule_id: non_empty(snapshot.latest_tool_compaction_rule_id),
        latest_tool_compaction_original_bytes: non_zero(
            snapshot.latest_tool_compaction_original_bytes,
        ),
        latest_tool_compaction_compacted_bytes: non_zero(
            snapshot.latest_tool_compaction_compacted_bytes,
        ),
        latest_tool_compaction_reason: non_empty(snapshot.latest_tool_compaction_reason),
        tool_compaction_degraded_reason: non_empty(snapshot.tool_compaction_degraded_reason),
        tool_registered_count: snapshot.tool_registered_count,
        tool_visible_count: snapshot.tool_visible_count,
        tool_conflict_count: snapshot.tool_conflict_count,
        toolsets: snapshot.toolsets,
        schedule_intent_count: snapshot.schedule_intent_count,
        pending_schedule_intent_count: snapshot.pending_schedule_intent_count,
        latest_schedule_intent_id: non_empty(snapshot.latest_schedule_intent_id),
        latest_schedule_intent_state: non_empty(snapshot.latest_schedule_intent_state),
        latest_schedule_next_due_at: non_empty(snapshot.latest_schedule_next_due_at),
        schedule_intent_degraded_reason: non_empty(snapshot.schedule_intent_degraded_reason),
        recurring_trigger_count: snapshot.recurring_trigger_count,
        due_recurring_trigger_count: snapshot.due_recurring_trigger_count,
        latest_recurring_trigger_id: non_empty(snapshot.latest_recurring_trigger_id),
        latest_recurring_next_due_at: non_empty(snapshot.latest_recurring_next_due_at),
        latest_recurring_last_fired_at: non_empty(snapshot.latest_recurring_last_fired_at),
        latest_scheduler_gate_policy: non_empty(snapshot.latest_scheduler_gate_policy),
        latest_scheduler_gate_reason: non_empty(snapshot.latest_scheduler_gate_reason),
        recurring_trigger_degraded_reason: non_empty(snapshot.recurring_trigger_degraded_reason),
        scheduled_automation_run_count: snapshot.scheduled_automation_run_count,
        latest_scheduled_automation_run_id: non_empty(snapshot.latest_scheduled_automation_run_id),
        latest_scheduled_automation_state: non_empty(snapshot.latest_scheduled_automation_state),
        latest_scheduled_automation_kind: non_empty(snapshot.latest_scheduled_automation_kind),
        latest_scheduled_automation_autonomy_decision_kind: non_empty(
            snapshot.latest_scheduled_automation_autonomy_decision_kind,
        ),
        latest_scheduled_automation_delivery_attempt_id: non_empty(
            snapshot.latest_scheduled_automation_delivery_attempt_id,
        ),
        latest_scheduled_automation_tool_call_id: non_empty(
            snapshot.latest_scheduled_automation_tool_call_id,
        ),
        latest_scheduled_automation_approval_request_id: non_empty(
            snapshot.latest_scheduled_automation_approval_request_id,
        ),
        scheduled_automation_degraded_reason: non_empty(
            snapshot.scheduled_automation_degraded_reason,
        ),
        degraded_sections: snapshot.degraded_sections,
        goal_memory_links: snapshot
            .goal_memory_links
            .into_iter()
            .map(map_goal_memory_link_snapshot)
            .collect(),
    }
}

fn map_reduction_metrics_rollup_snapshot(
    snapshot: ProtoReductionMetricsRollup,
) -> ReductionMetricsRollupSnapshot {
    ReductionMetricsRollupSnapshot {
        workspace_id: snapshot.workspace_id,
        policy_digest: snapshot.policy_digest,
        policy_source: snapshot.policy_source,
        provider: snapshot.provider,
        model: snapshot.model,
        effective_max_context_units: snapshot.effective_max_context_units,
        invocation_kind: snapshot.invocation_kind,
        sample_schema_revision: snapshot.sample_schema_revision,
        window_start_unix_secs: snapshot.window_start_unix_secs,
        window_end_unix_secs: snapshot.window_end_unix_secs,
        eligible_invocation_count: snapshot.eligible_invocation_count,
        apply_success_count: snapshot.apply_success_count,
        noop_count: snapshot.noop_count,
        context_exhausted_count: snapshot.context_exhausted_count,
        compaction_disabled_count: snapshot.compaction_disabled_count,
        replay_baseline_skip_count: snapshot.replay_baseline_skip_count,
        degraded_reason_nonzero_count: snapshot.degraded_reason_nonzero_count,
        llm_attempt_count: snapshot.llm_attempt_count,
        llm_breaker_open_count: snapshot.llm_breaker_open_count,
        llm_validation_failure_count: snapshot.llm_validation_failure_count,
        llm_provider_timeout_count: snapshot.llm_provider_timeout_count,
        effective_units_ratio_p95_x100: snapshot.effective_units_ratio_p95_x100,
        insufficient_data: snapshot.insufficient_data,
        insufficient_data_reason: snapshot
            .insufficient_data_reason
            .filter(|reason| !reason.is_empty()),
    }
}

fn map_reduction_metrics_rollup_key(
    key: ReductionMetricsRollupKeySnapshot,
) -> ReductionMetricsRollupKey {
    ReductionMetricsRollupKey {
        workspace_id: key.workspace_id,
        policy_digest: key.policy_digest,
        policy_source: key.policy_source,
        provider: key.provider,
        model: key.model,
        effective_max_context_units: key.effective_max_context_units,
        invocation_kind: key.invocation_kind,
        sample_schema_revision: key.sample_schema_revision,
    }
}

fn map_canary_promotion_record_snapshot(
    snapshot: ProtoCanaryPromotionRecordSnapshot,
) -> CanaryPromotionRecordSnapshot {
    CanaryPromotionRecordSnapshot {
        record_id: snapshot.record_id,
        workspace_id: snapshot.workspace_id,
        baseline_policy_digest: snapshot.baseline_policy_digest,
        canary_policy_digest: snapshot.canary_policy_digest,
        baseline_policy_source: snapshot.baseline_policy_source,
        canary_policy_source: snapshot.canary_policy_source,
        provider: snapshot.provider,
        model: snapshot.model,
        effective_max_context_units: snapshot.effective_max_context_units,
        invocation_kind: snapshot.invocation_kind,
        sample_schema_revision: snapshot.sample_schema_revision,
        baseline_window_start_unix_secs: snapshot.baseline_window_start_unix_secs,
        baseline_window_end_unix_secs: snapshot.baseline_window_end_unix_secs,
        canary_window_start_unix_secs: snapshot.canary_window_start_unix_secs,
        canary_window_end_unix_secs: snapshot.canary_window_end_unix_secs,
        baseline_eligible_invocation_count: snapshot.baseline_eligible_invocation_count,
        canary_eligible_invocation_count: snapshot.canary_eligible_invocation_count,
        baseline_context_exhausted_rate_bps: snapshot.baseline_context_exhausted_rate_bps,
        canary_context_exhausted_rate_bps: snapshot.canary_context_exhausted_rate_bps,
        baseline_compaction_disabled_rate_bps: snapshot.baseline_compaction_disabled_rate_bps,
        canary_compaction_disabled_rate_bps: snapshot.canary_compaction_disabled_rate_bps,
        baseline_replay_baseline_skip_rate_bps: snapshot.baseline_replay_baseline_skip_rate_bps,
        canary_replay_baseline_skip_rate_bps: snapshot.canary_replay_baseline_skip_rate_bps,
        baseline_llm_attempt_count: snapshot.baseline_llm_attempt_count,
        canary_llm_attempt_count: snapshot.canary_llm_attempt_count,
        baseline_llm_breaker_open_count: snapshot.baseline_llm_breaker_open_count,
        canary_llm_breaker_open_count: snapshot.canary_llm_breaker_open_count,
        baseline_llm_validation_failure_count: snapshot.baseline_llm_validation_failure_count,
        canary_llm_validation_failure_count: snapshot.canary_llm_validation_failure_count,
        baseline_llm_provider_timeout_count: snapshot.baseline_llm_provider_timeout_count,
        canary_llm_provider_timeout_count: snapshot.canary_llm_provider_timeout_count,
        baseline_pressure_p95_x100: snapshot.baseline_pressure_p95_x100,
        canary_pressure_p95_x100: snapshot.canary_pressure_p95_x100,
        pressure_improvement_x100: snapshot.pressure_improvement_x100,
        degraded_reason_nonzero: snapshot.degraded_reason_nonzero,
        slo_verdict: snapshot.slo_verdict,
        insufficient_data_reason: snapshot
            .insufficient_data_reason
            .filter(|reason| !reason.is_empty()),
        rollback_owner: snapshot.rollback_owner,
        operator_note: snapshot.operator_note.filter(|note| !note.is_empty()),
        recorded_at_unix_secs: snapshot.recorded_at_unix_secs,
    }
}

fn map_readiness_snapshot(snapshot: ProtoReadinessSnapshot) -> ReadinessSnapshot {
    ReadinessSnapshot {
        snapshot_id: snapshot.snapshot_id,
        generated_at: snapshot.generated_at,
        workspace_id: snapshot.workspace_id,
        session_id: non_empty(snapshot.session_id.unwrap_or_default()),
        overall_state: snapshot.overall_state,
        checks: snapshot
            .checks
            .into_iter()
            .map(map_readiness_check_snapshot)
            .collect(),
        summary: snapshot
            .summary
            .map(map_readiness_summary_snapshot)
            .unwrap_or_default(),
        next_actions: snapshot.next_actions,
        side_effects: snapshot.side_effects,
    }
}

fn map_readiness_check_snapshot(check: ProtoReadinessCheckSnapshot) -> ReadinessCheckSnapshot {
    ReadinessCheckSnapshot {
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
    summary: ProtoReadinessSummarySnapshot,
) -> ReadinessSummarySnapshot {
    ReadinessSummarySnapshot {
        ready_count: summary.ready_count,
        warning_count: summary.warning_count,
        blocked_count: summary.blocked_count,
    }
}

fn map_scheduled_automation_run_snapshot(
    run: ProtoScheduledAutomationRunSnapshot,
) -> ScheduledAutomationRunSnapshot {
    ScheduledAutomationRunSnapshot {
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
        graph_evidence_pointer: run.graph_evidence_pointer,
        created_at: run.created_at,
        updated_at: run.updated_at,
    }
}

fn map_autonomy_level_snapshot(level: ProtoAutonomyLevelSnapshot) -> AutonomyLevelSnapshot {
    AutonomyLevelSnapshot {
        workspace_id: level.workspace_id,
        level: level.level,
    }
}

fn map_delegation_scope_snapshot(scope: ProtoDelegationScopeSnapshot) -> DelegationScopeSnapshot {
    DelegationScopeSnapshot {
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
    decision: ProtoAutonomyDecisionSnapshot,
) -> AutonomyDecisionSnapshot {
    AutonomyDecisionSnapshot {
        decision_kind: decision.decision_kind,
        action_kind: decision.action_kind,
        reason: decision.reason,
    }
}

fn map_autonomy_audit_event_snapshot(
    event: ProtoAutonomyAuditEventSnapshot,
) -> AutonomyAuditEventSnapshot {
    AutonomyAuditEventSnapshot {
        autonomy_audit_event_id: event.autonomy_audit_event_id,
        workspace_id: event.workspace_id,
        event_kind: event.event_kind,
        delegation_scope_id: event.delegation_scope_id,
        decision_kind: event.decision_kind,
        action_kind: event.action_kind,
        reason: event.reason,
        evidence: event.evidence,
    }
}

fn map_remembered_approval_snapshot(
    decision: ProtoRememberedApprovalDecisionSnapshot,
) -> RememberedApprovalDecisionSnapshot {
    RememberedApprovalDecisionSnapshot {
        remembered_approval_id: decision.remembered_approval_id,
        profile_id: decision.profile_id,
        pattern_key: decision.pattern_key,
        decision: decision.decision,
        note: decision.note,
        created_at: decision.created_at,
    }
}

fn map_profile_fact_snapshot(fact: ProtoProfileFactSnapshot) -> ProfileFactSnapshot {
    ProfileFactSnapshot {
        profile_fact_id: fact.profile_fact_id,
        profile_key: fact.profile_key,
        workspace_id: non_empty(fact.workspace_id),
        kind: fact.kind,
        scope: fact.scope,
        state: fact.state,
        value: fact.value,
        explanation: fact.explanation,
        confidence: fact.confidence,
        stable_evidence_count: fact.stable_evidence_count,
        source_experience_ids: fact.source_experience_ids,
        disabled_reason: non_empty(fact.disabled_reason),
    }
}

fn map_skill_candidate_snapshot(candidate: ProtoSkillCandidateSnapshot) -> SkillCandidateSnapshot {
    SkillCandidateSnapshot {
        skill_candidate_id: candidate.skill_candidate_id,
        dedupe_key: candidate.dedupe_key,
        title: candidate.title,
        rationale: candidate.rationale,
        proposed_blocks: candidate
            .proposed_blocks
            .into_iter()
            .map(|block| SkillCandidateContentBlockSnapshot {
                title: block.title,
                content: block.content,
            })
            .collect(),
        source_links: candidate
            .source_links
            .into_iter()
            .map(|source| SkillCandidateSourceSnapshot {
                source_kind: source.source_kind,
                source_id: source.source_id,
            })
            .collect(),
        risk_label: candidate.risk_label,
        state: candidate.state,
        confidence: candidate.confidence,
        review_decision: non_empty(candidate.review_decision),
    }
}

fn map_learning_intent_snapshot(intent: ProtoLearningIntentSnapshot) -> LearningIntentSnapshot {
    LearningIntentSnapshot {
        learning_intent_id: intent.learning_intent_id,
        workspace_id: intent.workspace_id,
        kind: intent.kind,
        proposed_content: intent.proposed_content,
        confidence: intent.confidence,
        risk_label: intent.risk_label,
        dedupe_key: intent.dedupe_key,
        review_state: intent.review_state,
        source_session_id: intent.source_session_id,
        source_task_id: intent.source_task_id,
        source_goal_id: intent.source_goal_id,
        source_links: intent
            .source_links
            .into_iter()
            .map(map_learning_intent_source_snapshot)
            .collect(),
        route_result: intent
            .route_result
            .map(map_learning_intent_route_result_snapshot),
    }
}

fn map_learning_intent_source_snapshot(
    source: ProtoLearningIntentSourceSnapshot,
) -> LearningIntentSourceSnapshot {
    LearningIntentSourceSnapshot {
        source_kind: source.source_kind,
        source_id: source.source_id,
    }
}

fn map_learning_intent_route_result_snapshot(
    route: ProtoLearningIntentRouteResultSnapshot,
) -> LearningIntentRouteResultSnapshot {
    LearningIntentRouteResultSnapshot {
        target: route.target,
        target_id: route.target_id,
        status: route.status,
        degraded_reason: non_empty(route.degraded_reason),
    }
}

fn map_skill_registry_entry_snapshot(
    entry: ProtoSkillRegistryEntrySnapshot,
) -> SkillRegistryEntrySnapshot {
    SkillRegistryEntrySnapshot {
        skill_registry_entry_id: entry.skill_registry_entry_id,
        stable_name: entry.stable_name,
        display_name: entry.display_name,
        description: entry.description,
        state: entry.state,
        active_version_id: non_empty(entry.active_version_id),
        source_candidate_id: non_empty(entry.source_candidate_id),
        versions: entry
            .versions
            .into_iter()
            .map(map_skill_version_snapshot)
            .collect(),
    }
}

fn map_skill_version_snapshot(version: ProtoSkillVersionSnapshot) -> SkillVersionSnapshot {
    SkillVersionSnapshot {
        skill_version_id: version.skill_version_id,
        version: version.version,
        rollout_state: version.rollout_state,
        content_hash: version.content_hash,
        context_titles: version.context_titles,
        usage_count: version.usage_count,
        successful_usage_count: version.successful_usage_count,
        failed_usage_count: version.failed_usage_count,
        operator_correction_count: version.operator_correction_count,
        latest_outcome: non_empty(version.latest_outcome),
        source_candidate_id: non_empty(version.source_candidate_id),
        filesystem_provenance_kind: non_empty(version.filesystem_provenance_kind),
        filesystem_package_name: non_empty(version.filesystem_package_name),
        filesystem_package_version: non_empty(version.filesystem_package_version),
        filesystem_package_path: non_empty(version.filesystem_package_path),
        filesystem_operator_note: non_empty(version.filesystem_operator_note),
    }
}

fn map_skill_package_export_snapshot(
    export: ProtoSkillPackageExportSnapshot,
) -> SkillPackageExportSnapshot {
    SkillPackageExportSnapshot {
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

fn non_empty(value: String) -> Option<String> {
    if value.is_empty() {
        None
    } else {
        Some(value)
    }
}

fn non_zero(value: u32) -> Option<u32> {
    if value == 0 {
        None
    } else {
        Some(value)
    }
}

fn non_zero_i64(value: i64) -> Option<i64> {
    if value == 0 {
        None
    } else {
        Some(value)
    }
}
