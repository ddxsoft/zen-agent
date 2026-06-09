#![allow(dead_code)]

use std::sync::Arc;

use zen_agent_domain::{
    MemoryEvidenceChunk, MemoryFailureCategory, MemoryRecallCitationPayload, MemoryRecord,
    ModelMessage, ModelToolCall, PolicyDecision, ProfileFact, SessionId, SessionRecord,
    SkillContextBlock, TaskLifecycleState, TaskRecord,
};

use crate::task::snapshot::ApprovalRequestSnapshot;

pub(crate) type ProviderCostEstimator =
    Arc<dyn Fn(ProviderCostEstimateRequest) -> ProviderCostEstimate + Send + Sync>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderCostEstimateRequest {
    pub provider: String,
    pub model: String,
    pub input_tokens: Option<u32>,
    pub output_tokens: Option<u32>,
    pub total_tokens: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderCostEstimate {
    pub currency: String,
    pub input_microunits: Option<u64>,
    pub output_microunits: Option<u64>,
    pub total_microunits: Option<u64>,
    pub state: String,
    pub reason: String,
}

#[derive(Debug, Clone)]
pub(crate) struct ToolExecutionAppOutcome {
    pub task: TaskRecord,
    pub assistant_text: String,
    pub runtime_event_count: usize,
    pub last_event_type: String,
}

#[derive(Debug, Clone)]
pub(crate) struct TaskTransitionRecommendation {
    pub next: TaskLifecycleState,
    pub reason: String,
}

impl TaskTransitionRecommendation {
    pub(crate) fn tool_execution_finished() -> Self {
        Self {
            next: TaskLifecycleState::Executing,
            reason: "tool execution finished".to_owned(),
        }
    }
}

#[derive(Debug, Clone)]
pub(crate) struct RegisteredToolExecutionOutcome {
    pub task: TaskRecord,
    pub tool_result_message: ModelMessage,
    pub next_sequence_no: i64,
    pub pending_task_transitions: Vec<ToolTaskTransitionIntent>,
    pub recommended_task_transition: Option<TaskTransitionRecommendation>,
}

#[derive(Debug, Clone)]
pub(crate) enum RegisteredToolExecutionResult {
    Executed(RegisteredToolExecutionOutcome),
    Failed(ToolCallFailureOutcome),
}

#[derive(Debug, Clone)]
pub(crate) enum RegisteredToolCallAppOutcome {
    Executed(RegisteredToolExecutionOutcome),
    WaitingApproval(ApprovalRequestSnapshot),
}

#[derive(Debug, Clone)]
pub(crate) struct ToolCallFailureOutcome {
    pub message: String,
    pub pending_task_transitions: Vec<ToolTaskTransitionIntent>,
}

impl ToolCallFailureOutcome {
    pub(crate) fn new(
        message: impl Into<String>,
        pending_task_transitions: Vec<ToolTaskTransitionIntent>,
    ) -> Self {
        Self {
            message: message.into(),
            pending_task_transitions,
        }
    }
}

#[derive(Debug, Clone)]
pub(crate) enum ToolCallExecutionOutcome {
    Completed(RegisteredToolCallAppOutcome),
    Failed(ToolCallFailureOutcome),
}

#[derive(Debug, Clone)]
pub(crate) enum ToolTaskTransitionIntent {
    MarkToolRequested {
        session_id: SessionId,
        task: TaskRecord,
        next_sequence_no: i64,
    },
    MarkToolRequestedWithoutRuntimeEvent {
        task: TaskRecord,
    },
    MarkToolFailed {
        session_id: SessionId,
        task: TaskRecord,
        reason: String,
        next_sequence_no: i64,
    },
    MarkTaskFailed {
        task: TaskRecord,
        reason: String,
    },
}

#[derive(Debug, Clone)]
pub(crate) struct GatewayIngressContext {
    pub gateway_name: String,
    pub external_thread_id: String,
    pub binding_state: String,
}

#[derive(Debug, Clone)]
pub(crate) struct ChannelPromptEvidenceInput {
    pub adapter_id: String,
    pub channel_kind: String,
    pub risk_class: String,
    pub external_message_id: String,
    pub external_thread_id: String,
    pub external_user_id: String,
    pub identity_binding_id: Option<String>,
    pub thread_binding_id: Option<String>,
    pub binding_state: String,
    pub attachment_skipped_reason: Option<String>,
    pub ingress_diagnostic_id: Option<String>,
    pub source_ingress_event_id: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PromptExecutionMode {
    Normal,
    DraftOnlyNoTools,
}

#[derive(Debug, Clone)]
pub(crate) struct TaskExecutionState {
    pub task: TaskRecord,
}

#[derive(Debug, Clone)]
pub(crate) struct RuntimeTaskTransitionOutcome {
    pub task: TaskRecord,
    pub next_sequence_no: i64,
}

#[derive(Debug, Clone)]
pub(crate) struct TaskTransitionInput {
    pub task: TaskRecord,
    pub next: TaskLifecycleState,
    pub reason: String,
}

#[derive(Debug, Clone)]
pub(crate) struct ExecuteToolCallInput {
    pub session: SessionRecord,
    pub task: TaskRecord,
    pub tool_call: ModelToolCall,
    pub sequence_start: i64,
    pub completion_mode: String,
}

#[derive(Debug, Clone)]
pub(crate) struct ApprovedToolContinuationInput {
    pub session: SessionRecord,
    pub task: TaskRecord,
    pub tool_name: String,
    pub input_json: String,
    pub provider_tool_call_id: Option<String>,
    pub sandbox_profile_name: String,
    pub estimated_tool_units: u32,
    pub sequence_start: i64,
}

#[derive(Debug, Clone)]
pub(crate) struct PolicyToolApprovalRequest {
    pub session: SessionRecord,
    pub task: TaskRecord,
    pub tool_name: String,
    pub input_json: String,
    pub provider_tool_call_id: Option<String>,
    pub policy_decision: PolicyDecision,
    pub sequence_start: i64,
    pub completion_mode: String,
}

#[derive(Debug, Clone)]
pub(crate) enum PolicyToolApprovalOutcome {
    RememberedApproved {
        pattern_key: String,
        next_sequence_no: i64,
    },
    WaitingApproval(ApprovalRequestSnapshot),
}

#[derive(Debug, Clone)]
pub(crate) struct ApprovalResponseResolutionInput {
    pub approval_request_id: String,
    pub decision: String,
    pub note: String,
    pub remember_for_profile: bool,
}

#[derive(Debug, Clone)]
pub(crate) struct ApprovalResponseResolution {
    pub approval_request_id: String,
    pub approval_state: String,
    pub task: TaskRecord,
    pub session_id: zen_agent_domain::SessionId,
    pub requested_action: String,
    pub resolution_note: String,
    pub policy_tool_action: Option<ApprovalPolicyToolAction>,
    pub next_sequence_no: i64,
}

#[derive(Debug, Clone)]
pub(crate) struct ApprovalPolicyToolAction {
    pub tool_name: String,
    pub input_json: String,
    pub estimated_tool_units: u32,
    pub sandbox_profile_name: String,
    pub completion_mode: String,
    pub provider_tool_call_id: Option<String>,
}

#[derive(Debug, Clone)]
pub(crate) struct ApprovedToolContinuationPreparation {
    pub task: TaskRecord,
    pub next_sequence_no: i64,
}

#[derive(Debug, Clone)]
pub(crate) struct PromptContextSourceRequest {
    pub workspace_id: String,
    pub session_id: String,
    pub active_goal_id: Option<String>,
    pub prompt_text: String,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct PromptContextSourceData {
    pub memories: Vec<MemoryRecord>,
    pub memory_evidence: Vec<MemoryEvidenceChunk>,
    pub profile_facts: Vec<ProfileFact>,
    pub skill_blocks: Vec<SkillContextBlock>,
    pub memory_recall_state: String,
    pub memory_recall_error: Option<MemoryFailureCategory>,
    pub memory_recall_note: String,
    pub memory_recall_summary: Option<String>,
    pub memory_recall_citations: Vec<MemoryRecallCitationPayload>,
}
