use crate::task::snapshot::{
    ApprovalRequestSnapshot, BackgroundJobSnapshot, TaskRuntimeSnapshot, ToolDiagnosticsSnapshot,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionRuntimeSnapshot {
    pub session_id: String,
    pub lifecycle_state: String,
    pub workspace_id: String,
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
pub struct SessionDiagnosticsSnapshot {
    pub session: SessionRuntimeSnapshot,
    pub latest_task: Option<TaskRuntimeSnapshot>,
    pub latest_approval: Option<ApprovalRequestSnapshot>,
    pub latest_background_job: Option<BackgroundJobSnapshot>,
    pub tool_diagnostics: Option<ToolDiagnosticsSnapshot>,
    pub budget_usage: BudgetUsageAppSnapshot,
    pub runtime_events: Vec<RuntimeEventDeltaSnapshot>,
    pub latest_runtime_sequence_no: i64,
    pub latest_streaming_event_type: Option<String>,
    pub latest_context_pressure_state: Option<String>,
    pub latest_context_used_units: Option<u32>,
    pub latest_context_max_units: Option<u32>,
    pub memory_recall_state: Option<String>,
    pub memory_recall_count: Option<u32>,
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
