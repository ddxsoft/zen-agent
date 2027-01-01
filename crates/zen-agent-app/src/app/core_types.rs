#![allow(dead_code)]

use std::sync::Arc;

use zen_agent_domain::{
    ChatCompletionResult, MemoryEvidenceChunk, MemoryFailureCategory, MemoryRecallCitationPayload,
    MemoryRecord, ModelMessage, ModelToolCall, PolicyDecision, ProfileFact, PromptGuardSourceKind,
    SessionId, SessionRecord, SkillContextBlock, TaskId, TaskLifecycleState, TaskRecord,
};
use zen_agent_ports::ChatModelCapabilityMetadata;

use crate::task::snapshot::ApprovalRequestSnapshot;
use crate::{
    channel::snapshot::ChannelPromptEvidenceSnapshot,
    session::context_planning::candidate::ContextPlanningSeed,
    session::workflow::{
        replay::SessionPromptContext, skill_attachment::SkillAttachmentResolution,
        submit_prompt::PromptAssemblyTrace,
    },
    task::workflow::tool_calls::ParsedToolPrompt,
};

pub type ProviderCostEstimator =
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
    // Synthetic results (plan-mode blocks, delegated calls) have no local
    // execution record. Provider message IDs are a separate namespace.
    pub local_tool_call_id: Option<zen_agent_domain::ToolCallId>,
    pub tool_result_message: ModelMessage,
    pub next_sequence_no: i64,
    pub pending_task_transitions: Vec<ToolTaskTransitionIntent>,
    pub recommended_task_transition: Option<TaskTransitionRecommendation>,
    pub is_unknown_or_invisible_reject: bool,
}

#[derive(Debug, Clone)]
pub(crate) enum RegisteredToolExecutionResult {
    Executed(RegisteredToolExecutionOutcome),
    WaitingApproval(ApprovalRequestSnapshot),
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
    pub channel_trace_id: Option<String>,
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
pub(crate) struct PreparedSubmitSessionInput {
    pub session_id: String,
    pub ingress: crate::session::api::TrustedIngressContext,
}

#[derive(Debug, Clone)]
pub(crate) struct PreparedSubmitSessionOutcome {
    pub session: SessionRecord,
    pub ingress: crate::session::api::TrustedIngressContext,
}

#[derive(Debug, Clone)]
pub(crate) struct PreparedSubmitPromptContextInput {
    pub allow_llm_compaction: bool,
    pub session: SessionRecord,
}

#[derive(Debug, Clone)]
pub(crate) struct PreparedSubmitPromptContextOutcome {
    pub prompt_context: SessionPromptContext,
}

#[derive(Debug, Clone)]
pub(crate) struct PreparedSubmitForSessionInput {
    pub ingress: crate::session::api::TrustedIngressContext,
    pub session: SessionRecord,
    pub prompt_text: String,
    pub skill_resolution: SkillAttachmentResolution,
    pub gateway_ingress: Option<GatewayIngressContext>,
    pub channel_evidence: Option<ChannelPromptEvidenceInput>,
    pub prompt_mode: PromptExecutionMode,
    pub reserved_task_id: Option<TaskId>,
}

#[derive(Debug, Clone)]
pub(crate) struct PreparedSubmitEvidenceInput {
    pub session: SessionRecord,
    pub planned_task: TaskRecord,
    pub gateway_ingress: Option<GatewayIngressContext>,
    pub channel_evidence: Option<ChannelPromptEvidenceInput>,
    pub next_sequence_no: i64,
}

#[derive(Debug, Clone)]
pub(crate) struct PreparedSubmitEvidenceOutcome {
    pub channel_evidence_snapshot: Option<ChannelPromptEvidenceSnapshot>,
    pub next_sequence_no: i64,
}

#[derive(Debug, Clone)]
pub(crate) struct PreparedPromptGuardInput {
    pub session: SessionRecord,
    pub prompt_text: String,
    pub planned_task: TaskRecord,
    pub next_sequence_no: i64,
    pub source_kind: PromptGuardSourceKind,
}

#[derive(Debug, Clone)]
pub(crate) struct PreparedPromptGuardOutcome {
    pub planned_task: TaskRecord,
    pub next_sequence_no: i64,
}

#[derive(Debug, Clone)]
pub(crate) struct PreparedSubmitUserPromptInput {
    pub session: SessionRecord,
    pub planned_task: TaskRecord,
    pub prompt_text: String,
    pub memory_authority: crate::memory::workflow::archivist_source::MemoryArchivistAuthority,
    pub next_sequence_no: i64,
}

#[derive(Debug, Clone)]
pub(crate) struct PreparedSubmitSkillContextInput {
    pub session: SessionRecord,
    pub planned_task: TaskRecord,
    pub skill_resolution: SkillAttachmentResolution,
    pub next_sequence_no: i64,
}

#[derive(Debug, Clone)]
pub(crate) struct PreparedPromptSubmit {
    pub turn_context: crate::session::cancellation::TurnExecutionContext,
    pub branch: PreparedTaskSubmitBranch,
    pub session: SessionRecord,
    pub prompt_text: String,
    pub skill_resolution: SkillAttachmentResolution,
    pub prompt_context: SessionPromptContext,
    pub planned_task: TaskRecord,
    pub next_sequence_no: i64,
    pub channel_evidence_snapshot: Option<ChannelPromptEvidenceSnapshot>,
    pub prompt_mode: PromptExecutionMode,
    pub approval_source: zen_agent_domain::ApprovalSource,
    /// Server-authoritative ingress that created this submit; used to derive
    /// the approval origin for explicit `approval:` prompts.
    pub ingress: crate::session::api::TrustedIngressContext,
}

#[derive(Debug, Clone)]
pub(crate) enum PreparedTaskSubmitBranch {
    Background {
        job_type: String,
        payload_json: String,
    },
    Tool {
        tool_prompt: ParsedToolPrompt,
    },
    RetiredToolAlias,
    Approval {
        requested_action: String,
    },
    Model,
}

#[derive(Debug, Clone)]
pub(crate) struct PreparedInlinePromptSubmit {
    pub turn_context: crate::session::cancellation::TurnExecutionContext,
    pub session: SessionRecord,
    pub prompt_text: String,
    pub skill_resolution: SkillAttachmentResolution,
    pub prompt_context: SessionPromptContext,
    pub executing_task: TaskRecord,
    pub next_sequence_no: i64,
    pub channel_evidence_snapshot: Option<ChannelPromptEvidenceSnapshot>,
    pub prompt_mode: PromptExecutionMode,
    pub approval_source: zen_agent_domain::ApprovalSource,
    pub ingress: crate::session::api::TrustedIngressContext,
}

#[derive(Debug, Clone)]
pub(crate) struct PreparedBackgroundPromptSubmit {
    pub session: SessionRecord,
    pub planned_task: TaskRecord,
    pub job_type: String,
    pub payload_json: String,
    pub next_sequence_no: i64,
}

#[derive(Debug, Clone)]
pub(crate) struct PreparedApprovalPromptRequest {
    pub inline: PreparedInlinePromptSubmit,
    pub requested_action: String,
}

#[derive(Debug, Clone)]
pub(crate) struct PreparedModelPromptContext {
    pub inline: PreparedInlinePromptSubmit,
    pub messages: Vec<ModelMessage>,
    pub prompt_trace: PromptAssemblyTrace,
    pub knowledge: crate::app::services::knowledge::KnowledgePromptOutcome,
    pub skill_index_entry_count: u32,
    pub skill_index_rendered_bytes: u32,
    pub context_planning_seed: ContextPlanningSeed,
    pub context_evidence_base: crate::session::context_evidence::AttemptEvidenceBase,
}

#[derive(Debug, Clone)]
pub(crate) struct PreparedModelPromptSubmit {
    pub skill_resolution: SkillAttachmentResolution,
    pub turn_context: crate::session::cancellation::TurnExecutionContext,
    pub session: SessionRecord,
    pub executing_task: TaskRecord,
    pub messages: Vec<ModelMessage>,
    pub next_sequence_no: i64,
    pub prompt_mode: PromptExecutionMode,
    pub approval_source: zen_agent_domain::ApprovalSource,
    pub context_planning_seed: ContextPlanningSeed,
    pub context_evidence_base: crate::session::context_evidence::AttemptEvidenceBase,
}

#[derive(Debug, Clone)]
pub(crate) struct PreparedModelCallStart {
    pub input: PreparedModelPromptSubmit,
    pub metadata: ChatModelCapabilityMetadata,
    pub model_supports_tools: bool,
}

#[derive(Debug, Clone)]
pub(crate) struct PreparedModelCompletionAttempt {
    pub skill_resolution: SkillAttachmentResolution,
    pub turn_context: crate::session::cancellation::TurnExecutionContext,
    pub session: SessionRecord,
    pub executing_task: TaskRecord,
    pub messages: Vec<ModelMessage>,
    pub next_sequence_no: i64,
    pub metadata: ChatModelCapabilityMetadata,
    pub tools: Vec<zen_agent_domain::ToolSpec>,
    pub context_planning_seed: ContextPlanningSeed,
    pub context_evidence_base: crate::session::context_evidence::AttemptEvidenceBase,
}

#[derive(Debug, Clone)]
pub(crate) struct PreparedModelCompletionAttemptResult {
    pub selected_skill_slots: Vec<usize>,
    pub completion: ChatCompletionResult,
    pub reasoning_content: Option<String>,
    pub request_tools: Vec<zen_agent_domain::ToolSpec>,
    pub tool_name_projection: zen_agent_domain::ToolNameProjectionSnapshot,
    pub next_sequence_no: i64,
}

#[derive(Debug, Clone)]
pub(crate) struct PreparedModelCompletionContinuation {
    pub turn_context: crate::session::cancellation::TurnExecutionContext,
    pub session: SessionRecord,
    pub executing_task: TaskRecord,
    pub messages: Vec<ModelMessage>,
    pub next_sequence_no: i64,
    pub prompt_mode: PromptExecutionMode,
    pub initial_completion: ChatCompletionResult,
    pub initial_reasoning_content: Option<String>,
    pub request_tools: Vec<zen_agent_domain::ToolSpec>,
    pub tool_name_projection: zen_agent_domain::ToolNameProjectionSnapshot,
    pub approval_source: zen_agent_domain::ApprovalSource,
    pub context_planning_seed: ContextPlanningSeed,
    pub context_evidence_base: crate::session::context_evidence::AttemptEvidenceBase,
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
    pub turn_context: crate::session::cancellation::TurnExecutionContext,
    pub session: SessionRecord,
    pub task: TaskRecord,
    pub tool_call: ModelToolCall,
    pub sequence_start: i64,
    pub completion_mode: String,
    pub approval_source: zen_agent_domain::ApprovalSource,
    /// `None` disables the visible-tool gate (operator `tool:` path).
    /// `Some(names)` enables the gate against the completion's tools snapshot.
    pub visible_tool_names: Option<Vec<String>>,
    pub provider_callable_tool_names: Option<Vec<String>>,
}

#[derive(Debug, Clone)]
pub(crate) struct ApprovedToolContinuationInput {
    pub policy_decision: Option<PolicyDecision>,
    pub web_approval_binding: Option<crate::retrieval::admission::WebApprovalBinding>,
    pub sealed_binding: Option<zen_agent_domain::SealedToolBinding>,
    pub turn_context: crate::session::cancellation::TurnExecutionContext,
    pub approval_request_id: Option<String>,
    pub session: SessionRecord,
    pub task: TaskRecord,
    pub tool_name: String,
    pub input_json: String,
    pub provider_tool_call_id: Option<String>,
    pub sandbox_profile_name: String,
    pub estimated_tool_units: u32,
    pub sequence_start: i64,
    pub mcp_approval_binding_digest: Option<String>,
    pub mcp_grant_binding_digest: Option<String>,
    pub mcp_mutation_scope: Option<String>,
    pub mcp_network_scope: Option<String>,
    pub mcp_risk_class: Option<String>,
    pub mcp_grant_expires_at: Option<String>,
    pub approval_scope: Option<zen_agent_domain::ApprovalScope>,
    pub scoped_process_continuation:
        Option<crate::app::scoped_approval_handoff::PreparedSandboxContinuation>,
}

#[derive(Debug, Clone)]
pub(crate) struct PolicyToolApprovalRequest {
    pub web_approval_binding: Option<crate::retrieval::admission::WebApprovalBinding>,
    pub sealed_binding: Option<zen_agent_domain::SealedToolBinding>,
    pub ingress: crate::session::api::TrustedIngressContext,
    pub session: SessionRecord,
    pub task: TaskRecord,
    pub tool_name: String,
    pub input_json: String,
    pub provider_tool_call_id: Option<String>,
    pub policy_decision: PolicyDecision,
    pub sequence_start: i64,
    pub completion_mode: String,
    pub approval_source: zen_agent_domain::ApprovalSource,
    pub mcp_approval_binding_digest: Option<String>,
    pub mcp_grant_binding_digest: Option<String>,
    pub mcp_mutation_scope: Option<String>,
    pub mcp_network_scope: Option<String>,
    pub mcp_risk_class: Option<String>,
    pub mcp_grant_expires_at: Option<String>,
    pub mcp_grant_allows_session: bool,
    pub mcp_preview_summary_json: Option<String>,
    pub mcp_input_digest: Option<String>,
    pub mcp_approval_expires_at: Option<String>,
}

#[derive(Clone)]
pub(crate) enum PolicyToolApprovalOutcome {
    WaitingApproval(ApprovalRequestSnapshot),
    Authorized {
        binding: Box<zen_agent_domain::PolicyToolReplayInput>,
        request_id: String,
        tool_call_id: String,
        next_sequence_no: i64,
    },
}

#[derive(Debug, Clone)]
pub(crate) struct ApprovalResponseResolutionInput {
    pub expected_updated_at: Option<time::OffsetDateTime>,
    pub approval_request_id: String,
    pub decision: String,
    pub note: String,
    pub remember_for_profile: bool,
    pub requested_scope: Option<zen_agent_domain::ApprovalScope>,
    pub session_id: Option<String>,
    pub turn_id: Option<String>,
    pub tool_call_id: Option<String>,
    pub request_id: Option<String>,
    pub ingress: crate::session::api::TrustedIngressContext,
}

#[derive(Debug, Clone)]
pub(crate) struct ScopedProcessApprovalRequest {
    pub session: SessionRecord,
    pub task: TaskRecord,
    pub request_id: String,
    pub tool_call_id: String,
    pub tool_name: String,
    pub command: Option<String>,
    pub sequence_start: i64,
}

#[derive(Debug, Clone)]
pub(crate) struct ApprovalResponseResolution {
    pub decision_only: bool,
    /// Independent export approval; never resumes or transitions the content turn.
    pub document_export: bool,
    pub turn_context: Option<crate::session::cancellation::TurnExecutionContext>,
    pub approval_request_id: String,
    pub tool_call_id: String,
    pub request_id: String,
    pub approval_source: zen_agent_domain::ApprovalSource,
    pub approval_state: String,
    pub effective_scope: zen_agent_domain::ApprovalScope,
    pub task: TaskRecord,
    pub session_id: zen_agent_domain::SessionId,
    pub requested_action: String,
    pub resolution_note: String,
    pub policy_tool_action: Option<ApprovalPolicyToolAction>,
    pub scoped_process_continuation:
        Option<crate::app::scoped_approval_handoff::PreparedSandboxContinuation>,
    pub scoped_output_request_id: Option<zen_agent_domain::ScopedApprovalRequestId>,
    pub next_sequence_no: i64,
}

#[derive(Debug, Clone)]
pub(crate) struct ApprovalPolicyToolAction {
    pub policy_decision: Option<PolicyDecision>,
    pub web_approval_binding: Option<crate::retrieval::admission::WebApprovalBinding>,
    pub sealed_binding: Option<zen_agent_domain::SealedToolBinding>,
    pub tool_name: String,
    pub input_json: String,
    pub estimated_tool_units: u32,
    pub sandbox_profile_name: String,
    pub completion_mode: String,
    pub provider_tool_call_id: Option<String>,
    pub mcp_approval_binding_digest: Option<String>,
    pub mcp_grant_binding_digest: Option<String>,
    pub mcp_mutation_scope: Option<String>,
    pub mcp_network_scope: Option<String>,
    pub mcp_risk_class: Option<String>,
    pub mcp_grant_expires_at: Option<String>,
}

#[derive(Debug, Clone)]
pub(crate) struct ApprovedToolContinuationPreparation {
    pub task: TaskRecord,
    pub next_sequence_no: i64,
}

#[derive(Debug, Clone)]
pub(crate) struct PromptContextSourceRequest {
    pub owner_id: zen_agent_domain::UserId,
    pub knowledge_deadline: time::OffsetDateTime,
    pub knowledge_cancellation: tokio_util::sync::CancellationToken,
    pub workspace_id: String,
    pub session_id: String,
    pub active_goal_id: Option<String>,
    pub prompt_text: String,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct PromptContextSourceData {
    pub recall_evidence: Option<zen_agent_domain::RecallEvidence>,
    pub memories: Vec<MemoryRecord>,
    pub working_memories: Vec<MemoryRecord>,
    pub working_memory_state: String,
    pub working_memory_selected_count: Option<u32>,
    pub working_memory_rendered_chars: Option<u32>,
    pub working_memory_note: Option<String>,
    pub tool_rule_memories: Vec<MemoryRecord>,
    pub tool_rule_projection_state: String,
    pub tool_rule_projection_count: u32,
    pub tool_rule_projection_rendered_chars: u32,
    pub tool_rule_projection_truncated: bool,
    pub tool_rule_projection_note: String,
    pub memory_evidence: Vec<MemoryEvidenceChunk>,
    pub memory_evidence_degraded_reason: Option<String>,
    pub profile_facts: Vec<ProfileFact>,
    pub profile_context_degraded_reason: Option<String>,
    pub skill_blocks: Vec<Vec<SkillContextBlock>>,
    pub skill_context_degraded_reason: Option<String>,
    pub memory_recall_state: String,
    pub memory_recall_error: Option<MemoryFailureCategory>,
    pub memory_recall_note: String,
    pub memory_recall_summary: Option<String>,
    pub memory_recall_citations: Vec<MemoryRecallCitationPayload>,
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
    pub knowledge: crate::app::services::knowledge::KnowledgePromptOutcome,
}
