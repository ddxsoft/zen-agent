use crate::memory::diagnostics::{
    MemoryDepositionDiagnosticsSnapshot, MemoryRecallCitationSnapshot,
    MemoryRecallToolDiagnosticsSnapshot,
};
use crate::task::snapshot::{
    ApprovalRequestSnapshot, BackgroundJobSnapshot, TaskRuntimeSnapshot, ToolDiagnosticsSnapshot,
};
use zen_agent_domain::{
    ApprovalRequestRecord, BackgroundJobRecord, ContextGuardState, ContextSignalEmittedPayload,
    LocalEcosystemSnapshot, RuntimeEventRecord, SessionRecord, TaskRecord,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionRuntimeSnapshot {
    pub session_id: String,
    pub lifecycle_state: String,
    pub workspace_id: String,
    pub authorization_root: PathBuf,
    pub working_directory: PathBuf,
    pub runtime_event_count: usize,
    pub last_event_type: Option<String>,
    pub latest_task_id: Option<String>,
    pub latest_task_lifecycle_state: Option<String>,
    pub latest_approval_request_id: Option<String>,
    pub latest_approval_request_state: Option<String>,
    pub latest_background_job_id: Option<String>,
    pub latest_background_job_state: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionListItemSnapshot {
    pub session_id: String,
    pub lifecycle_state: String,
    pub workspace_id: String,
    pub authorization_root: PathBuf,
    pub working_directory: PathBuf,
    pub runtime_event_count: usize,
    pub last_event_type: Option<String>,
    pub last_activity_at: String,
    pub title_summary: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionListSnapshot {
    pub items: Vec<SessionListItemSnapshot>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionTranscriptItemSnapshot {
    pub sequence_no: i64,
    pub role: String,
    pub text: String,
    pub source_event_type: String,
    pub recorded_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionTranscriptSnapshot {
    pub session_id: String,
    pub items: Vec<SessionTranscriptItemSnapshot>,
    pub runtime_event_count: usize,
    pub last_event_type: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuntimeEventDeltaSnapshot {
    pub sequence_no: i64,
    pub event_kind: String,
    pub payload_json: String,
    pub recorded_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BudgetUsageAppSnapshot {
    pub session_id: String,
    pub consumed_tool_units: u32,
    pub max_tool_units: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContextStatsSnapshot {
    pub utilization_pct: u8,
    pub pressure_source: String,
    pub compaction_disabled: bool,
    pub consecutive_compaction_failures: u8,
    pub last_reduction_outcome: String,
    pub last_reduction_stage: String,
    pub last_reduction_bytes_freed: u64,
    pub invocation: String,
    pub effective_units_before: Option<u32>,
    pub effective_units_after: Option<u32>,
    pub reduction_apply_mode: String,
    pub reduction_apply_degraded_reason: Option<String>,
}

pub(crate) fn build_context_stats_snapshot(
    latest_context: Option<&ContextSignalEmittedPayload>,
    guard_state: Option<&ContextGuardState>,
) -> Option<ContextStatsSnapshot> {
    let latest_context = latest_context?;
    let utilization_pct = if latest_context.max_context_units == 0 {
        0
    } else {
        ((latest_context.used_context_units.saturating_mul(100)) / latest_context.max_context_units)
            .min(100) as u8
    };
    Some(ContextStatsSnapshot {
        utilization_pct,
        pressure_source: latest_context.pressure_source.clone(),
        compaction_disabled: guard_state
            .map(|state| state.compaction_disabled)
            .unwrap_or(false),
        consecutive_compaction_failures: guard_state
            .map(|state| state.consecutive_compaction_failures)
            .unwrap_or(0),
        last_reduction_outcome: latest_context.reduction_outcome.clone(),
        last_reduction_stage: latest_context.reduction_stage.clone(),
        last_reduction_bytes_freed: latest_context.reduction_bytes_freed,
        invocation: latest_context.reduction_invocation.clone(),
        effective_units_before: latest_context.effective_units_before,
        effective_units_after: latest_context.effective_units_after,
        reduction_apply_mode: if latest_context.reduction_apply_mode.is_empty() {
            "no_apply".to_owned()
        } else {
            latest_context.reduction_apply_mode.clone()
        },
        reduction_apply_degraded_reason: latest_context
            .reduction_apply_degraded_reason
            .clone()
            .filter(|reason| !reason.is_empty()),
    })
}

pub(crate) fn build_session_snapshot(
    session: &SessionRecord,
    events: &[RuntimeEventRecord],
    latest_task: Option<&TaskRecord>,
    latest_approval: Option<&ApprovalRequestRecord>,
    latest_background_job: Option<&BackgroundJobRecord>,
) -> SessionRuntimeSnapshot {
    build_session_snapshot_from_summary(
        session,
        &zen_agent_ports::SessionRuntimeEventSummary {
            event_count: events.len(),
            last_sequence_no: events.last().map(|event| event.sequence_no),
            last_event_kind: events
                .last()
                .map(|event| event.event_kind.as_str().to_owned()),
            last_recorded_at: events.last().map(|event| event.recorded_at),
        },
        latest_task,
        latest_approval,
        latest_background_job,
    )
}

pub(crate) fn build_session_snapshot_from_summary(
    session: &SessionRecord,
    summary: &zen_agent_ports::SessionRuntimeEventSummary,
    latest_task: Option<&TaskRecord>,
    latest_approval: Option<&ApprovalRequestRecord>,
    latest_background_job: Option<&BackgroundJobRecord>,
) -> SessionRuntimeSnapshot {
    SessionRuntimeSnapshot {
        session_id: session.session_id.0.to_string(),
        lifecycle_state: session.lifecycle_state.as_str().to_owned(),
        workspace_id: session.workspace_id.clone(),
        authorization_root: session.authorization_root.clone(),
        working_directory: session.working_directory.clone(),
        runtime_event_count: summary.event_count,
        last_event_type: summary.last_event_kind.clone(),
        latest_task_id: latest_task.map(|task| task.task_id.0.to_string()),
        latest_task_lifecycle_state: latest_task
            .map(|task| task.lifecycle_state.as_str().to_owned()),
        latest_approval_request_id: latest_approval
            .map(|approval| approval.approval_request_id.0.to_string()),
        latest_approval_request_state: latest_approval
            .map(|approval| approval.approval_state.as_str().to_owned()),
        latest_background_job_id: latest_background_job
            .map(|background_job| background_job.background_job_id.0.to_string()),
        latest_background_job_state: latest_background_job
            .map(|background_job| background_job.lifecycle_state.as_str().to_owned()),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionDiagnosticsSnapshot {
    pub session: SessionRuntimeSnapshot,
    pub latest_task: Option<TaskRuntimeSnapshot>,
    pub latest_approval: Option<ApprovalRequestSnapshot>,
    pub latest_background_job: Option<BackgroundJobSnapshot>,
    pub tool_diagnostics: Option<ToolDiagnosticsSnapshot>,
    pub local_ecosystem: Option<LocalEcosystemSnapshot>,
    pub budget_usage: BudgetUsageAppSnapshot,
    pub runtime_events: Vec<RuntimeEventDeltaSnapshot>,
    pub latest_runtime_sequence_no: i64,
    pub latest_streaming_event_type: Option<String>,
    pub latest_thinking_delta_count: Option<u32>,
    pub latest_thinking_event_summary: Option<String>,
    pub latest_provider_usage_summary: Option<String>,
    pub latest_provider_cost_summary: Option<String>,
    pub latest_context_pressure_state: Option<String>,
    pub latest_context_used_units: Option<u32>,
    pub latest_context_current_estimated_input_units: Option<u32>,
    pub latest_context_estimator_revision: Option<u16>,
    pub latest_context_budget_envelope: Option<zen_agent_domain::ContextBudgetEnvelope>,
    pub latest_context_max_units: Option<u32>,
    pub latest_context_pressure_source: Option<String>,
    pub latest_context_calibration_source: Option<String>,
    pub latest_context_degraded_reason: Option<String>,
    pub context_stats: Option<ContextStatsSnapshot>,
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
    pub memory_recall_vector_readiness_state: Option<String>,
    pub memory_recall_vector_policy_state: Option<String>,
    pub memory_recall_vector_degraded_reason: Option<String>,
    pub memory_recall_vector_candidate_count: Option<u32>,
    pub memory_recall_hybrid_selected_count: Option<u32>,
    pub memory_recall_index_state: Option<String>,
    pub working_memory_state: Option<String>,
    pub working_memory_selected_count: Option<u32>,
    pub working_memory_rendered_chars: Option<u32>,
    pub working_memory_note: Option<String>,
    pub tool_rule_projection_state: Option<String>,
    pub tool_rule_projection_count: Option<u32>,
    pub tool_rule_projection_rendered_chars: Option<u32>,
    pub tool_rule_projection_truncated: Option<bool>,
    pub tool_rule_projection_note: Option<String>,
    pub memory_deposition: Option<MemoryDepositionDiagnosticsSnapshot>,
    pub memory_recall_tool: Option<MemoryRecallToolDiagnosticsSnapshot>,
    pub profile_context_state: Option<String>,
    pub profile_context_count: Option<u32>,
    pub active_skill_version_count: Option<u32>,
    pub latest_active_skill_version_ids: Vec<String>,
    pub latest_active_skill_content_hash: Option<String>,
    pub latest_active_skill_filesystem_provenance_kind: Option<String>,
    pub latest_active_skill_filesystem_package_name: Option<String>,
    pub latest_active_skill_filesystem_package_path: Option<String>,
    pub latest_exported_skill_package_path: Option<String>,
    pub skill_context_state: Option<String>,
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
    pub context_request_source: Option<String>,
    pub context_policy_source: Option<String>,
    pub context_policy_normalization_reason: Option<String>,
    pub global_planner_selected_candidate_count: Option<u32>,
    pub global_planner_dropped_candidate_count: Option<u32>,
    pub global_planner_planning_latency_micros: Option<u64>,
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
    pub latest_tool_compaction_rule_id: Option<String>,
    pub latest_tool_compaction_original_bytes: Option<u32>,
    pub latest_tool_compaction_compacted_bytes: Option<u32>,
    pub latest_tool_compaction_reason: Option<String>,
    pub latest_tool_name: Option<String>,
    pub latest_tool_outcome: Option<String>,
    pub latest_tool_contract_kind: Option<String>,
    pub latest_tool_not_executed: Option<bool>,
    pub latest_tool_message: Option<String>,
    pub latest_failure_chain: Option<String>,
    pub latest_stuck_reason: Option<String>,
    pub latest_recovery_path: Option<String>,
    pub latest_replay_rebuild_source: Option<String>,
    pub latest_experience_id: Option<String>,
    pub latest_experience_outcome: Option<String>,
    pub latest_experience_extraction_status: Option<String>,
    pub latest_experience_summary: Option<String>,
    pub latest_skill_candidate_id: Option<String>,
    pub latest_skill_candidate_state: Option<String>,
    pub latest_skill_candidate_risk_label: Option<String>,
    pub latest_skill_candidate_summary: Option<String>,
    pub learning_intent_count: Option<u32>,
    pub pending_learning_intent_count: Option<u32>,
    pub latest_learning_intent_kind: Option<String>,
    pub latest_learning_intent_state: Option<String>,
    pub latest_learning_route_target: Option<String>,
    pub learning_degraded_reason: Option<String>,
    pub memory_evidence_chunk_count: Option<u32>,
    pub memory_evidence_pending_review_count: Option<u32>,
    pub latest_memory_evidence_chunk_id: Option<String>,
    pub latest_memory_evidence_source_kind: Option<String>,
    pub latest_memory_evidence_lifecycle_state: Option<String>,
    pub memory_evidence_prompt_summary_count: Option<u32>,
    pub memory_evidence_source_ordering: Option<String>,
    pub memory_evidence_degraded_reason: Option<String>,
    pub latest_channel_message_id: Option<String>,
    pub latest_channel_user_id: Option<String>,
    pub latest_channel_identity_binding_id: Option<String>,
    pub latest_channel_thread_binding_id: Option<String>,
    pub latest_channel_attachment_skipped_reason: Option<String>,
    pub latest_channel_ingress_diagnostic_id: Option<String>,
    pub latest_channel_source_event_id: Option<String>,
    pub latest_channel_adapter_id: Option<String>,
    pub latest_channel_thread_id: Option<String>,
    pub latest_channel_delivery_state: Option<String>,
}
use std::path::PathBuf;
