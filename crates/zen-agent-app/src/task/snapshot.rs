use crate::mcp::snapshot::McpRuntimeDiagnosticsSnapshot;
use crate::{ChannelPromptEvidenceSnapshot, DraftFollowUpResumeSnapshot};
use std::collections::BTreeSet;
use zen_agent_domain::{
    ApprovalRequestRecord, ApprovalSafetyContext, ApprovalScope, BackendKind, BackgroundJobRecord,
    DelegatedTaskScope, ExecutionOrigin, RedactedApprovalSummary, TaskEventRecord, TaskRecord,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolCallSnapshot {
    pub tool_call_id: String,
    pub task_id: String,
    pub tool_name: String,
    pub lifecycle_state: String,
    pub output_json: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApprovalRequestSnapshot {
    pub approval_request_id: String,
    pub task_id: String,
    pub approval_state: String,
    pub requested_action: String,
    pub reason: String,
    pub resolution_note: Option<String>,
    pub safety_context: Option<ApprovalSafetyContext>,
    pub approval_pattern_key: Option<String>,
    pub operator_explanation: Option<String>,
    pub remembered_decision_state: String,
    pub sandbox_approval: Option<SandboxApprovalProtocolSnapshot>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SandboxApprovalProtocolSnapshot {
    pub execution_summary: RedactedApprovalSummary,
    pub reusable_scope_summary: Option<RedactedApprovalSummary>,
    pub legal_scopes: BTreeSet<ApprovalScope>,
    pub requested_scope: ApprovalScope,
    pub effective_scope: Option<ApprovalScope>,
    pub origin: ExecutionOrigin,
    pub risks: Vec<String>,
    pub policy_revision: String,
    pub backend: BackendKind,
    pub bounded_attestation: String,
    pub expires_at: String,
    pub execution_state: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BackgroundJobSnapshot {
    pub background_job_id: String,
    pub task_id: String,
    pub lifecycle_state: String,
    pub job_type: String,
    pub payload_json: String,
    pub due_at: String,
    pub output_json: Option<String>,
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
    pub lifecycle_state: Option<String>,
    pub latest_lifecycle_reason_code: Option<String>,
    pub latest_lifecycle_reason: Option<String>,
    pub recoverable: bool,
    pub rollback_posture: String,
    pub latest_runtime_kind: Option<String>,
    pub latest_runtime_source: Option<String>,
    pub latest_runtime_state: Option<String>,
    pub latest_runtime_version: Option<String>,
    pub latest_runtime_path_label: Option<String>,
    pub latest_runtime_reason_code: Option<String>,
    pub next_action: Option<String>,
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
pub struct TaskRuntimeSnapshot {
    pub task_id: String,
    pub session_id: String,
    pub lifecycle_state: String,
    pub workspace_id: String,
    pub input_text: String,
    pub task_event_count: usize,
    pub last_event_type: Option<String>,
    pub latest_approval_request_id: Option<String>,
    pub latest_approval_request_state: Option<String>,
    pub latest_background_job_id: Option<String>,
    pub latest_background_job_state: Option<String>,
}

pub(crate) fn build_task_snapshot(
    task: &TaskRecord,
    events: &[TaskEventRecord],
    latest_approval: Option<&ApprovalRequestRecord>,
    latest_background_job: Option<&BackgroundJobRecord>,
) -> TaskRuntimeSnapshot {
    TaskRuntimeSnapshot {
        task_id: task.task_id.0.to_string(),
        session_id: task.session_id.0.to_string(),
        lifecycle_state: task.lifecycle_state.as_str().to_owned(),
        workspace_id: task.workspace_id.clone(),
        input_text: task.input_text.clone(),
        task_event_count: events.len(),
        last_event_type: events
            .last()
            .map(|event| event.event_kind.as_str().to_owned()),
        latest_approval_request_id: latest_approval
            .map(|approval| approval.approval_request_id.0.to_string()),
        latest_approval_request_state: latest_approval
            .map(|approval| approval.approval_state.as_str().to_owned()),
        latest_background_job_id: latest_background_job
            .map(|job| job.background_job_id.0.to_string()),
        latest_background_job_state: latest_background_job
            .map(|job| job.lifecycle_state.as_str().to_owned()),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StaticTaskGraphChildSnapshot {
    pub task_id: String,
    pub lifecycle_state: String,
    pub relationship_kind: String,
    pub propagation_policy: String,
    pub operator_reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StaticTaskGraphSnapshot {
    pub root_task_id: String,
    pub inspected_task_id: String,
    pub parent_task_id: Option<String>,
    pub relationship_kind: String,
    pub propagation_policy: Option<String>,
    pub graph_depth: u32,
    pub child_count: usize,
    pub children: Vec<StaticTaskGraphChildSnapshot>,
    pub redaction_marker: String,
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
    pub child_count: usize,
    pub running_child_count: usize,
    pub completed_child_count: usize,
    pub failed_child_count: usize,
    pub canceled_child_count: usize,
    pub waiting_approval_child_count: usize,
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
    pub completed_child_count: usize,
    pub failed_child_count: usize,
    pub canceled_child_count: usize,
    pub child_completion_summary: Vec<String>,
    pub child_failure_summary: Vec<String>,
    pub bounded_output_summary: Vec<String>,
    pub redaction_marker: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DelegatedTaskPlanSnapshot {
    pub plan_id: String,
    pub parent_task_id: String,
    pub state: String,
    pub scope: DelegatedTaskScope,
    pub propagation_policy: String,
    pub review_reason: String,
    pub child_task_id: Option<String>,
    pub redaction_marker: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskEventDeltaSnapshot {
    pub sequence_no: i64,
    pub event_kind: String,
    pub payload_json: String,
    pub recorded_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskDiagnosticsSnapshot {
    pub task: TaskRuntimeSnapshot,
    pub latest_approval: Option<ApprovalRequestSnapshot>,
    pub background_jobs: Vec<BackgroundJobSnapshot>,
    pub tool_calls: Vec<ToolCallSnapshot>,
    pub task_events: Vec<TaskEventDeltaSnapshot>,
    pub channel_prompt_evidence: Option<ChannelPromptEvidenceSnapshot>,
    pub draft_follow_up_resume: Option<DraftFollowUpResumeSnapshot>,
    pub latest_failure_chain: Option<String>,
    pub latest_stuck_reason: Option<String>,
    pub latest_recovery_path: Option<String>,
    pub latest_replay_rebuild_source: Option<String>,
}
