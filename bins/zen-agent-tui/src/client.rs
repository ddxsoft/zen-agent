use anyhow::Result;
use tokio::time::{timeout, Duration};
use zen_agent_proto::control::{
    approval_control_client::ApprovalControlClient, autonomy_control_client::AutonomyControlClient,
    channel_control_client::ChannelControlClient,
    diagnostics_control_client::DiagnosticsControlClient,
    extension_control_client::ExtensionControlClient, health_control_client::HealthControlClient,
    learning_intent_control_client::LearningIntentControlClient,
    memory_evidence_control_client::MemoryEvidenceControlClient,
    profile_control_client::ProfileControlClient, provider_control_client::ProviderControlClient,
    runtime_control_client::RuntimeControlClient, session_control_client::SessionControlClient,
    skill_candidate_control_client::SkillCandidateControlClient,
    skill_lifecycle_control_client::SkillLifecycleControlClient,
    stewardship_control_client::StewardshipControlClient, task_control_client::TaskControlClient,
    ActivateSkillVersionRequest,
    AggregatedDiagnosticsSnapshot as ProtoAggregatedDiagnosticsSnapshot,
    ApprovalRequestSnapshot as ProtoApprovalRequestSnapshot,
    AutonomyAuditEventSnapshot as ProtoAutonomyAuditEventSnapshot,
    AutonomyLevelSnapshot as ProtoAutonomyLevelSnapshot,
    BackgroundJobSnapshot as ProtoBackgroundJobSnapshot,
    BudgetUsageSnapshot as ProtoBudgetUsageSnapshot, CancelChildTaskRequest,
    CancelTaskGraphRequest, CancelTaskRequest,
    ChannelBindingDecisionSnapshot as ProtoChannelBindingDecisionSnapshot,
    ChannelDeliveryWorkerStatusSnapshot as ProtoChannelDeliveryWorkerStatusSnapshot,
    ChannelIdentityBindingSnapshot as ProtoChannelIdentityBindingSnapshot,
    ChannelIngressDiagnosticSnapshot as ProtoChannelIngressDiagnosticSnapshot,
    ChannelSnapshot as ProtoChannelSnapshot,
    ChannelThreadBindingSnapshot as ProtoChannelThreadBindingSnapshot,
    DelegationScopeSnapshot as ProtoDelegationScopeSnapshot,
    DeliveryAttemptSnapshot as ProtoDeliveryAttemptSnapshot, DisableSkillRegistryEntryRequest,
    DraftFollowUpResumeSnapshot as ProtoDraftFollowUpResumeSnapshot,
    EcosystemSourceSnapshot as ProtoEcosystemSourceSnapshot,
    EcosystemToolSnapshot as ProtoEcosystemToolSnapshot,
    ExternalSourceTrustPolicySnapshot as ProtoExternalSourceTrustPolicySnapshot,
    FeishuChannelCheckEvidenceSnapshot as ProtoFeishuChannelCheckEvidenceSnapshot,
    FollowUpTaskSnapshot as ProtoFollowUpTaskSnapshot, GetAggregatedDiagnosticsRequest,
    GetAutonomyLevelRequest, GetChannelDeliveryWorkerStatusRequest,
    GetMcpAuthorizationStatusRequest, GetProviderStatusRequest, GetSessionDiagnosticsRequest,
    GetSessionRequest, GetSessionShellRequest, GetSessionTranscriptRequest,
    GetSkillCandidateRequest, GetTaskDiagnosticsRequest, GetTaskGraphRequest, GetVersionRequest,
    GoalMemoryLinkSnapshot as ProtoGoalMemoryLinkSnapshot,
    HealthCheckRequest, ImportSkillCandidateRequest, InterruptSessionRequest,
    LearningIntentRouteResultSnapshot as ProtoLearningIntentRouteResultSnapshot,
    LearningIntentSnapshot as ProtoLearningIntentSnapshot,
    LearningIntentSourceSnapshot as ProtoLearningIntentSourceSnapshot,
    ListAutonomyAuditEventsRequest, ListChannelBindingDecisionsRequest, ListChannelBindingsRequest,
    ListChannelDeliveryAttemptsRequest, ListChannelIngressDiagnosticsRequest,
    ListChannelThreadBindingsRequest, ListChannelsRequest, ListDelegationScopesRequest,
    ListExternalSourceTrustPoliciesRequest, ListFollowUpsRequest, ListGoalMemoryLinksRequest,
    ListLearningIntentsRequest, ListManagedRuntimesRequest, ListMemoryEvidenceRequest,
    ListProfileFactsRequest, ListProviderProfilesRequest, ListRemoteRegistriesRequest,
    ListRemoteRegistryStagedProposalsRequest, ListSkillCandidatesRequest, ListSkillPackagesRequest,
    ListSkillRegistryEntriesRequest, ListStewardshipGoalsRequest, ListTaskGraphsRequest,
    ListTasksRequest, ListUpcomingSchedulesRequest, ListWatchTriggersRequest,
    LocalEcosystemSnapshot as ProtoLocalEcosystemSnapshot,
    ManagedRuntimeStatusSnapshot as ProtoManagedRuntimeStatusSnapshot,
    McpAuthorizationSnapshot as ProtoMcpAuthorizationSnapshot,
    McpResourceReadOutcomeSnapshot as ProtoMcpResourceReadOutcomeSnapshot,
    McpRuntimeDiagnosticsSnapshot as ProtoMcpRuntimeDiagnosticsSnapshot,
    McpServerDiagnosticsSnapshot as ProtoMcpServerDiagnosticsSnapshot,
    McpToolInvokeOutcomeSnapshot as ProtoMcpToolInvokeOutcomeSnapshot,
    MemoryDepositionDiagnosticsSnapshot as ProtoMemoryDepositionDiagnosticsSnapshot,
    MemoryEvidenceChunkSnapshot as ProtoMemoryEvidenceChunkSnapshot,
    MemoryEvidenceProvenanceSnapshot as ProtoMemoryEvidenceProvenanceSnapshot,
    MemoryRecallCitationSnapshot as ProtoMemoryRecallCitationSnapshot,
    MemoryRecallToolDiagnosticsSnapshot as ProtoMemoryRecallToolDiagnosticsSnapshot,
    ProfileFactSnapshot as ProtoProfileFactSnapshot,
    ProviderCheckEvidenceSnapshot as ProtoProviderCheckEvidenceSnapshot,
    ProviderProfileSnapshot as ProtoProviderProfileSnapshot,
    ProviderStatusSnapshot as ProtoProviderStatusSnapshot,
    RemoteRegistrySourceOperatorSnapshot as ProtoRemoteRegistrySourceOperatorSnapshot,
    RemoteRegistryStagedProposalSnapshot as ProtoRemoteRegistryStagedProposalSnapshot,
    RespondApprovalRequest, ResumeParentFromTaskGraphRequest, ResumeSessionRequest,
    RetireSkillRegistryEntryRequest, ReviewLearningIntentRequest, ReviewSkillCandidateRequest,
    RollbackSkillRegistryEntryRequest, RouteLearningIntentRequest, RunFeishuTransportCheckRequest,
    RuntimeEventSnapshot as ProtoRuntimeEventSnapshot,
    ScheduleRunPreviewSnapshot as ProtoScheduleRunPreviewSnapshot,
    SkillCandidateSnapshot as ProtoSkillCandidateSnapshot,
    SkillRegistryEntrySnapshot as ProtoSkillRegistryEntrySnapshot,
    SkillVersionSnapshot as ProtoSkillVersionSnapshot,
    StewardshipGoalSnapshot as ProtoStewardshipGoalSnapshot, SubmitPromptRequest,
    TaskEventSnapshot as ProtoTaskEventSnapshot,
    TaskGraphChildDiagnosticsSnapshot as ProtoTaskGraphChildDiagnosticsSnapshot,
    TaskGraphDiagnosticsSnapshot as ProtoTaskGraphDiagnosticsSnapshot,
    TaskGraphResumeProjectionSnapshot as ProtoTaskGraphResumeProjectionSnapshot,
    ToolCallSnapshot as ProtoToolCallSnapshot,
    ToolDiagnosticsEntrySnapshot as ProtoToolDiagnosticsEntrySnapshot,
    ToolDiagnosticsSnapshot as ProtoToolDiagnosticsSnapshot,
    ToolRegistryConflictSnapshot as ProtoToolRegistryConflictSnapshot, WatchSessionEventsRequest,
    WatchTriggerSnapshot as ProtoWatchTriggerSnapshot,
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
    pub skill_packages: Vec<SkillPackageSummarySnapshot>,
    pub remote_registries: Vec<RemoteRegistrySourceOperatorSnapshot>,
    pub remote_staged_proposals: Vec<RemoteRegistryStagedProposalSnapshot>,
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
pub struct SkillPackageSummarySnapshot {
    pub name: String,
    pub source: String,
    pub runtime_state: String,
    pub disabled_reason: String,
    pub scan_verdict: String,
    pub is_attachable: bool,
    pub readiness_state: String,
    pub latest_evidence_kind: String,
    pub latest_evidence_reason_code: String,
    pub latest_evidence_reason: String,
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

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RemoteRegistrySourceOperatorSnapshot {
    pub registry_id: String,
    pub display_name: String,
    pub enabled: bool,
    pub transport: String,
    pub latest_refresh_reason_code: Option<String>,
    pub latest_refresh_entry_count: u64,
    pub latest_refresh_blocked_entry_count: u64,
    pub redaction_marker: String,
    pub next_action: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RemoteRegistryStagedProposalSnapshot {
    pub proposal_id: String,
    pub registry_id: String,
    pub entry_id: String,
    pub target_kind: String,
    pub state: String,
    pub redaction_marker: String,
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
pub struct SessionSnapshot {
    pub session_id: String,
    pub lifecycle_state: String,
    pub workspace_id: String,
    pub runtime_event_count: u64,
    pub last_event_type: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskSnapshot {
    pub task_id: String,
    pub session_id: String,
    pub lifecycle_state: String,
    pub input_text: String,
    pub last_event_type: String,
    pub latest_approval_request_state: String,
    pub latest_background_job_state: String,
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
    pub content_hash: String,
    pub rollout_state: String,
    pub usage_count: u64,
    pub successful_usage_count: u64,
    pub failed_usage_count: u64,
    pub latest_outcome: Option<String>,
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
    pub state: String,
    pub active_version_id: Option<String>,
    pub versions: Vec<SkillVersionSnapshot>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskEventSnapshot {
    pub sequence_no: u64,
    pub event_type: String,
    pub payload_json: String,
    pub recorded_at: String,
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
    pub latest_channel_message_id: Option<String>,
    pub latest_channel_user_id: Option<String>,
    pub latest_channel_identity_binding_id: Option<String>,
    pub latest_channel_thread_binding_id: Option<String>,
    pub latest_channel_attachment_skipped_reason: Option<String>,
    pub latest_channel_ingress_diagnostic_id: Option<String>,
    pub latest_channel_source_event_id: Option<String>,
    pub profile_context_state: Option<String>,
    pub profile_context_count: Option<u32>,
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
            latest_channel_message_id: None,
            latest_channel_user_id: None,
            latest_channel_identity_binding_id: None,
            latest_channel_thread_binding_id: None,
            latest_channel_attachment_skipped_reason: None,
            latest_channel_ingress_diagnostic_id: None,
            latest_channel_source_event_id: None,
            profile_context_state: None,
            profile_context_count: None,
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
pub struct ChannelSnapshot {
    pub adapter_id: String,
    pub kind: String,
    pub state: String,
    pub risk_class: String,
    pub capabilities: Vec<String>,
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
pub struct ChannelTransportPilotSnapshot {
    pub adapter_id: String,
    pub status: String,
    pub details: String,
    pub next_cursor: String,
    pub polled_messages: u32,
    pub accepted_messages: u32,
    pub review_needed: u32,
    pub duplicate_messages: u32,
    pub degraded_reason: String,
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
    pub recurrence_summary: String,
    pub timezone: String,
    pub next_due_at: String,
    pub state: String,
    pub review_state: String,
    pub required_autonomy_level: String,
    pub watch_trigger_created: bool,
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

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ScheduledAutomationRunSnapshot {
    pub scheduled_automation_run_id: String,
    pub goal_id: String,
    pub watch_trigger_id: String,
    pub kind: String,
    pub state: String,
    pub dedupe_key: String,
    pub scheduler_gate_policy: String,
    pub scheduler_gate_reason: String,
    pub blocked_reason: String,
    pub degraded_reason: String,
    pub graph_evidence_pointer: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ScheduledAutomationTickResult {
    pub deduped_count: u64,
    pub missed_count: u64,
    pub retry_scheduled_count: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GoalMemoryLinkSnapshot {
    pub goal_memory_link_id: String,
    pub goal_id: String,
    pub kind: String,
    pub source_id: String,
    pub source_description: String,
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
pub struct ChatWorkflowSnapshot {
    pub session: SessionSnapshot,
    pub transcript: SessionTranscriptSnapshot,
    pub latest_task: Option<TaskSnapshot>,
    pub latest_approval: Option<ApprovalRequestSnapshot>,
    pub budget_usage: BudgetUsageSnapshot,
    pub runtime_events: Vec<RuntimeEventSnapshot>,
    pub latest_context_pressure_state: Option<String>,
    pub latest_context_used_units: Option<u32>,
    pub latest_context_max_units: Option<u32>,
    pub memory_recall_state: Option<String>,
    pub memory_recall_count: Option<u32>,
    pub latest_memory_recall_summary: Option<String>,
    pub memory_recall_citations: Vec<MemoryRecallCitationSnapshot>,
    pub memory_write_state: Option<String>,
    pub recovery_projection_state: Option<String>,
    pub latest_compression_summary: Option<String>,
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
    pub latest_tool_name: String,
    pub latest_tool_outcome: String,
    pub latest_tool_contract_kind: String,
    pub latest_tool_not_executed: bool,
    pub latest_tool_message: String,
    pub latest_failure_chain: Option<String>,
    pub latest_stuck_reason: Option<String>,
    pub latest_recovery_path: Option<String>,
    pub latest_replay_rebuild_source: Option<String>,
    pub profile_context_state: Option<String>,
    pub profile_context_count: Option<u32>,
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
pub struct SubmitPromptSnapshot {
    pub session_id: String,
    pub assistant_text: String,
    pub task_id: String,
    pub task_lifecycle_state: String,
    pub approval_request_id: String,
    pub approval_request_state: String,
    pub applied_skills: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApprovalResponseSnapshot {
    pub approval_request_id: String,
    pub approval_state: String,
    pub task_id: String,
    pub task_lifecycle_state: String,
}

pub async fn fetch_status_snapshot(endpoint: String) -> Result<ControlPlaneStatusSnapshot> {
    let mut health = HealthControlClient::connect(endpoint.clone()).await?;
    let mut version = RuntimeControlClient::connect(endpoint.clone()).await?;
    let mut session = SessionControlClient::connect(endpoint.clone()).await?;
    let mut extensions = ExtensionControlClient::connect(endpoint).await?;

    let health = health.check(HealthCheckRequest {}).await?.into_inner();
    let version = version
        .get_version(GetVersionRequest {})
        .await?
        .into_inner();
    let session = session
        .get_session_shell(GetSessionShellRequest {})
        .await?
        .into_inner();
    let skill_packages = extensions
        .list_skill_packages(ListSkillPackagesRequest {})
        .await?
        .into_inner()
        .packages
        .into_iter()
        .map(|package| SkillPackageSummarySnapshot {
            name: package.name,
            source: package.source,
            runtime_state: package.runtime_state,
            disabled_reason: package.disabled_reason,
            scan_verdict: package.scan_verdict,
            is_attachable: package.is_attachable,
            readiness_state: package.readiness_state,
            latest_evidence_kind: package.latest_evidence_kind,
            latest_evidence_reason_code: package.latest_evidence_reason_code,
            latest_evidence_reason: package.latest_evidence_reason,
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
        .collect();
    let remote_registries = extensions
        .list_remote_registries(ListRemoteRegistriesRequest {})
        .await?
        .into_inner()
        .registries
        .into_iter()
        .map(map_remote_registry_source_operator_snapshot)
        .collect();
    let remote_staged_proposals = extensions
        .list_remote_registry_staged_proposals(ListRemoteRegistryStagedProposalsRequest {})
        .await?
        .into_inner()
        .proposals
        .into_iter()
        .map(map_remote_registry_staged_proposal_snapshot)
        .collect();

    Ok(ControlPlaneStatusSnapshot {
        service_name: health.service_name,
        status: health.status,
        crate_version: version.crate_version,
        protocol_version: version.protocol_version,
        phase: version.phase,
        session_store_ready: session.session_store_ready,
        supported_rpcs: session.supported_rpcs,
        skill_packages,
        remote_registries,
        remote_staged_proposals,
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

pub async fn fetch_tasks_snapshot(endpoint: String) -> Result<Vec<TaskSnapshot>> {
    let mut tasks = TaskControlClient::connect(endpoint).await?;
    let reply = tasks.list_tasks(ListTasksRequest {}).await?.into_inner();
    Ok(reply
        .tasks
        .into_iter()
        .map(|task| TaskSnapshot {
            task_id: task.task_id,
            session_id: task.session_id,
            lifecycle_state: task.lifecycle_state,
            input_text: task.input_text,
            last_event_type: task.last_event_type,
            latest_approval_request_state: task.latest_approval_request_state,
            latest_background_job_state: task.latest_background_job_state,
        })
        .collect())
}

pub async fn fetch_task_graphs_snapshot(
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

pub async fn fetch_task_graph_snapshot(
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

pub async fn submit_prompt(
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
        assistant_text: reply.assistant_text,
        task_id: reply.task_id,
        task_lifecycle_state: reply.task_lifecycle_state,
        approval_request_id: reply.approval_request_id,
        approval_request_state: reply.approval_request_state,
        applied_skills: reply.applied_skills,
    })
}

pub async fn respond_approval(
    endpoint: String,
    approval_request_id: String,
    decision: String,
    note: String,
) -> Result<ApprovalResponseSnapshot> {
    let mut approval = ApprovalControlClient::connect(endpoint).await?;
    let reply = approval
        .respond_approval(RespondApprovalRequest {
            approval_request_id,
            decision,
            note,
            remember_for_profile: false,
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

pub async fn fetch_session_diagnostics(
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
            .map(map_runtime_event_snapshot)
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
        learning_intent_count: non_zero(reply.learning_intent_count),
        pending_learning_intent_count: non_zero(reply.pending_learning_intent_count),
        latest_learning_intent_kind: non_empty(reply.latest_learning_intent_kind),
        latest_learning_intent_state: non_empty(reply.latest_learning_intent_state),
        latest_learning_route_target: non_empty(reply.latest_learning_route_target),
        learning_degraded_reason: non_empty(reply.learning_degraded_reason),
    })
}

pub async fn fetch_provider_status(endpoint: String) -> Result<ProviderStatusSnapshot> {
    let mut provider = ProviderControlClient::connect(endpoint).await?;
    let reply = provider
        .get_provider_status(GetProviderStatusRequest {})
        .await?
        .into_inner();
    Ok(map_provider_status_snapshot(
        reply.status.expect("provider status should exist"),
    ))
}

pub async fn fetch_mcp_authorization_status(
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

pub async fn fetch_provider_profiles(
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

pub async fn fetch_external_source_trust_policies(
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

pub async fn fetch_channels(endpoint: String) -> Result<Vec<ChannelSnapshot>> {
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

pub async fn fetch_channel_thread_bindings(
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

pub async fn fetch_channel_bindings(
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

pub async fn fetch_channel_binding_decisions(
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

pub async fn fetch_channel_ingress_diagnostics(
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

pub async fn fetch_channel_delivery_attempts(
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

pub async fn fetch_feishu_transport_check(
    endpoint: String,
    adapter_id: String,
) -> Result<FeishuCheckSnapshot> {
    let mut channels = ChannelControlClient::connect(endpoint).await?;
    let reply = channels
        .run_feishu_transport_check(RunFeishuTransportCheckRequest {
            adapter_id,
            operator_id: "tui".to_owned(),
        })
        .await?
        .into_inner();
    Ok(map_feishu_check_snapshot(
        reply.check.expect("feishu check snapshot should exist"),
    ))
}

pub async fn fetch_autonomy_level(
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

pub async fn fetch_delegation_scopes(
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

pub async fn fetch_autonomy_audit_events(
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

pub async fn fetch_stewardship_goals(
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

pub async fn fetch_follow_ups(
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

pub async fn fetch_watch_triggers(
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

pub async fn fetch_upcoming_schedules(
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

pub async fn fetch_goal_memory_links(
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

pub async fn fetch_memory_evidence(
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

pub async fn fetch_chat_workflow_snapshot(
    endpoint: String,
    session_id: String,
) -> Result<ChatWorkflowSnapshot> {
    let diagnostics =
        fetch_session_diagnostics(endpoint.clone(), session_id.clone(), 0, 64).await?;
    let transcript = fetch_session_transcript(endpoint, session_id).await?;

    Ok(ChatWorkflowSnapshot {
        session: diagnostics.session,
        transcript,
        latest_task: diagnostics.latest_task,
        latest_approval: diagnostics.latest_approval,
        budget_usage: diagnostics.budget_usage,
        runtime_events: diagnostics.runtime_events,
        latest_context_pressure_state: diagnostics.latest_context_pressure_state,
        latest_context_used_units: diagnostics.latest_context_used_units,
        latest_context_max_units: diagnostics.latest_context_max_units,
        memory_recall_state: diagnostics.memory_recall_state,
        memory_recall_count: diagnostics.memory_recall_count,
        latest_memory_recall_summary: diagnostics.latest_memory_recall_summary,
        memory_recall_citations: diagnostics.memory_recall_citations,
        memory_write_state: diagnostics.memory_write_state,
        recovery_projection_state: diagnostics.recovery_projection_state,
        latest_compression_summary: diagnostics.latest_compression_summary,
        latest_provider_error_category: diagnostics.latest_provider_error_category,
        latest_provider_error_message: diagnostics.latest_provider_error_message,
        latest_provider_error_provider: diagnostics.latest_provider_error_provider,
        latest_provider_error_model: diagnostics.latest_provider_error_model,
        latest_provider_error_note: diagnostics.latest_provider_error_note,
        active_provider: diagnostics.active_provider,
        active_model: diagnostics.active_model,
        active_streaming_state: diagnostics.active_streaming_state,
        active_streaming_unsupported_reason: diagnostics.active_streaming_unsupported_reason,
        active_tool_calls_state: diagnostics.active_tool_calls_state,
        active_tool_calls_unsupported_reason: diagnostics.active_tool_calls_unsupported_reason,
        active_max_context_units: diagnostics.active_max_context_units,
        latest_tool_name: diagnostics.latest_tool_name,
        latest_tool_outcome: diagnostics.latest_tool_outcome,
        latest_tool_contract_kind: diagnostics.latest_tool_contract_kind,
        latest_tool_not_executed: diagnostics.latest_tool_not_executed,
        latest_tool_message: diagnostics.latest_tool_message,
        latest_failure_chain: diagnostics.latest_failure_chain,
        latest_stuck_reason: diagnostics.latest_stuck_reason,
        latest_recovery_path: diagnostics.latest_recovery_path,
        latest_replay_rebuild_source: diagnostics.latest_replay_rebuild_source,
        profile_context_state: diagnostics.profile_context_state,
        profile_context_count: diagnostics.profile_context_count,
    })
}

pub async fn fetch_profile_facts(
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

pub async fn fetch_skill_candidates(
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

pub async fn fetch_learning_intents(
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

pub async fn fetch_skill_registry_entries(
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

pub async fn fetch_task_diagnostics(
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
            .map(map_task_event_snapshot)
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

pub async fn cancel_task(endpoint: String, task_id: String, note: String) -> Result<TaskSnapshot> {
    let mut tasks = TaskControlClient::connect(endpoint).await?;
    let reply = tasks
        .cancel_task(CancelTaskRequest { task_id, note })
        .await?
        .into_inner();

    Ok(map_task_snapshot(reply.task.expect("task should exist")))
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

fn map_session_snapshot(session: zen_agent_proto::control::GetSessionReply) -> SessionSnapshot {
    SessionSnapshot {
        session_id: session.session_id,
        lifecycle_state: session.lifecycle_state,
        workspace_id: session.workspace_id,
        runtime_event_count: session.runtime_event_count,
        last_event_type: session.last_event_type,
    }
}

fn map_task_snapshot(task: zen_agent_proto::control::TaskSnapshot) -> TaskSnapshot {
    TaskSnapshot {
        task_id: task.task_id,
        session_id: task.session_id,
        lifecycle_state: task.lifecycle_state,
        input_text: task.input_text,
        last_event_type: task.last_event_type,
        latest_approval_request_state: task.latest_approval_request_state,
        latest_background_job_state: task.latest_background_job_state,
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
        command: approval.command.filter(|value| !value.is_empty()),
        path: approval.path.filter(|value| !value.is_empty()),
        workspace_root: approval.workspace_root.filter(|value| !value.is_empty()),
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

fn map_runtime_event_snapshot(event: ProtoRuntimeEventSnapshot) -> RuntimeEventSnapshot {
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

fn map_task_event_snapshot(event: ProtoTaskEventSnapshot) -> TaskEventSnapshot {
    TaskEventSnapshot {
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

fn map_channel_snapshot(channel: ProtoChannelSnapshot) -> ChannelSnapshot {
    ChannelSnapshot {
        adapter_id: channel.adapter_id,
        kind: channel.kind,
        state: channel.state,
        risk_class: channel.risk_class,
        capabilities: channel.capabilities,
    }
}

pub fn map_feishu_check_snapshot_for_test(
    snapshot: ProtoFeishuChannelCheckEvidenceSnapshot,
) -> FeishuCheckSnapshot {
    map_feishu_check_snapshot(snapshot)
}

fn map_feishu_check_snapshot(
    snapshot: ProtoFeishuChannelCheckEvidenceSnapshot,
) -> FeishuCheckSnapshot {
    FeishuCheckSnapshot {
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

fn map_remote_registry_source_operator_snapshot(
    snapshot: ProtoRemoteRegistrySourceOperatorSnapshot,
) -> RemoteRegistrySourceOperatorSnapshot {
    RemoteRegistrySourceOperatorSnapshot {
        registry_id: snapshot.registry_id,
        display_name: snapshot.display_name,
        enabled: snapshot.enabled,
        transport: snapshot.transport,
        latest_refresh_reason_code: snapshot.latest_refresh_reason_code,
        latest_refresh_entry_count: snapshot.latest_refresh_entry_count,
        latest_refresh_blocked_entry_count: snapshot.latest_refresh_blocked_entry_count,
        redaction_marker: snapshot.redaction_marker,
        next_action: snapshot.next_action,
    }
}

fn map_remote_registry_staged_proposal_snapshot(
    snapshot: ProtoRemoteRegistryStagedProposalSnapshot,
) -> RemoteRegistryStagedProposalSnapshot {
    RemoteRegistryStagedProposalSnapshot {
        proposal_id: snapshot.proposal_id,
        registry_id: snapshot.registry_id,
        entry_id: snapshot.entry_id,
        target_kind: snapshot.target_kind,
        state: snapshot.state,
        redaction_marker: snapshot.redaction_marker,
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
        state: entry.state,
        active_version_id: non_empty(entry.active_version_id),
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
        content_hash: version.content_hash,
        rollout_state: version.rollout_state,
        usage_count: version.usage_count,
        successful_usage_count: version.successful_usage_count,
        failed_usage_count: version.failed_usage_count,
        latest_outcome: non_empty(version.latest_outcome),
        filesystem_provenance_kind: non_empty(version.filesystem_provenance_kind),
        filesystem_package_name: non_empty(version.filesystem_package_name),
        filesystem_package_version: non_empty(version.filesystem_package_version),
        filesystem_package_path: non_empty(version.filesystem_package_path),
        filesystem_operator_note: non_empty(version.filesystem_operator_note),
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
