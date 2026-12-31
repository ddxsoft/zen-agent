use anyhow::{anyhow, Result};
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use uuid::Uuid;

use crate::{
    ContextBudgetEnvelope, ProgramOutputStream, SessionId, SessionSkillAttachment,
    SessionSkillName, SessionSkillReasonCode, SessionSkillState, SkillAttachmentProposal,
    MAX_SESSION_SKILL_REASON_CODES,
};

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct RuntimeEventId(pub Uuid);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum RuntimeEventKind {
    SessionStarted,
    UserPromptSubmitted,
    ChannelPromptEvidenceRecorded,
    DraftFollowUpResumeCreated,
    DraftFollowUpResumeBlocked,
    DraftFollowUpResumeApprovalEscalated,
    PromptGuardVerdictRecorded,
    ModelRetryScheduled,
    ProviderClientRebuilt,
    ModelFallbackSelected,
    AssistantTurnInterrupted,
    AssistantTurnFailed,
    ModelCallStarted,
    ModelCallCompleted,
    AssistantDelta,
    AssistantThinkingDelta,
    ProviderUsageRecorded,
    CalibrationObservationDegraded,
    ProviderCostEstimated,
    TaskStateChanged,
    ExecutionTodoChanged,
    ContextSignalEmitted,
    MemoryRecallShadowCompared,
    ContextFinalGuardEvaluated,
    KnowledgeRetrievalCompleted,
    WebResearchGrantChanged,
    SubagentSpawnRequested,
    SubagentSpawnDecided,
    SubagentStateChanged,
    AssistantTurnCompleted,
    TurnCancelled,
    SessionInterrupted,
    SessionResumed,
    GatewayIngressReceived,
    SkillContextAttached,
    SkillContextSkipped,
    SkillRecommendationViewed,
    SkillPreviewed,
    SkillAttachmentProposed,
    SkillAttachmentConfirmed,
    SkillAttachmentRejected,
    SkillAttachmentProposalExpired,
    SkillAttachmentProposalStale,
    SessionSkillAttached,
    SessionSkillDetached,
    SkillPromptIndexMeasured,
    SessionSkillStateRestored,
    PolicyDecisionRecorded,
    SandboxProfileSelected,
    ToolCallRequested,
    ToolCallStarted,
    ToolCallFailed,
    ToolCallCompleted,
    BudgetCharged,
    ApprovalRequired,
    ApprovalResolved,
    ApprovalRememberedDecisionApplied,
    ApprovalRememberedDecisionRejected,
    ApprovalTrustAutoApproved,
    BackgroundJobScheduled,
    BackgroundJobStarted,
    BackgroundJobCompleted,
    ProviderErrorClassified,
    ReactiveRetryAttemptRecorded,
    ProgramRunStarted,
    ProgramRunFinished,
    ProgramRunProgress,
    ProgramRunUnknown,
    ProgramReconcileRequired,
    ProgramRunRecovered,
    ProgramWakeupSuppressed,
    SkillReferenceRead,
    /// `native.shell.run` dispatch started. Contract: `handle_id`/`promoted_async`
    /// describe async capability (`wait_secs < timeout_secs`), not actual
    /// promotion; `ShellRunFinished` echoes `handle_id` and its
    /// `wakeup_disposition` (`"inline"` | `"notified"`) is authoritative for
    /// whether a background handle was registered.
    ShellRunStarted,
    ShellRunProgress,
    ShellRunFinished,
}

impl RuntimeEventKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::SessionStarted => "SessionStarted",
            Self::UserPromptSubmitted => "UserPromptSubmitted",
            Self::ChannelPromptEvidenceRecorded => "ChannelPromptEvidenceRecorded",
            Self::DraftFollowUpResumeCreated => "DraftFollowUpResumeCreated",
            Self::ModelRetryScheduled => "ModelRetryScheduled",
            Self::ProviderClientRebuilt => "ProviderClientRebuilt",
            Self::ModelFallbackSelected => "ModelFallbackSelected",
            Self::AssistantTurnInterrupted => "AssistantTurnInterrupted",
            Self::AssistantTurnFailed => "AssistantTurnFailed",
            Self::DraftFollowUpResumeBlocked => "DraftFollowUpResumeBlocked",
            Self::DraftFollowUpResumeApprovalEscalated => "DraftFollowUpResumeApprovalEscalated",
            Self::PromptGuardVerdictRecorded => "PromptGuardVerdictRecorded",
            Self::ModelCallStarted => "ModelCallStarted",
            Self::ModelCallCompleted => "ModelCallCompleted",
            Self::AssistantDelta => "AssistantDelta",
            Self::AssistantThinkingDelta => "AssistantThinkingDelta",
            Self::ProviderUsageRecorded => "ProviderUsageRecorded",
            Self::CalibrationObservationDegraded => "CalibrationObservationDegraded",
            Self::ProviderCostEstimated => "ProviderCostEstimated",
            Self::TaskStateChanged => "TaskStateChanged",
            Self::ExecutionTodoChanged => "ExecutionTodoChanged",
            Self::ContextSignalEmitted => "ContextSignalEmitted",
            Self::MemoryRecallShadowCompared => "MemoryRecallShadowCompared",
            Self::ContextFinalGuardEvaluated => "ContextFinalGuardEvaluated",
            Self::KnowledgeRetrievalCompleted => "KnowledgeRetrievalCompleted",
            Self::WebResearchGrantChanged => "WebResearchGrantChanged",
            Self::SubagentSpawnRequested => "subagent.spawn.requested",
            Self::SubagentSpawnDecided => "subagent.spawn.decided",
            Self::SubagentStateChanged => "subagent.state_changed",
            Self::AssistantTurnCompleted => "AssistantTurnCompleted",
            Self::TurnCancelled => "TurnCancelled",
            Self::SessionInterrupted => "SessionInterrupted",
            Self::SessionResumed => "SessionResumed",
            Self::GatewayIngressReceived => "GatewayIngressReceived",
            Self::SkillContextAttached => "SkillContextAttached",
            Self::SkillContextSkipped => "SkillContextSkipped",
            Self::SkillRecommendationViewed => "SkillRecommendationViewed",
            Self::SkillPreviewed => "SkillPreviewed",
            Self::SkillAttachmentProposed => "SkillAttachmentProposed",
            Self::SkillAttachmentConfirmed => "SkillAttachmentConfirmed",
            Self::SkillAttachmentRejected => "SkillAttachmentRejected",
            Self::SkillAttachmentProposalExpired => "SkillAttachmentProposalExpired",
            Self::SkillAttachmentProposalStale => "SkillAttachmentProposalStale",
            Self::SessionSkillAttached => "SessionSkillAttached",
            Self::SessionSkillDetached => "SessionSkillDetached",
            Self::SkillPromptIndexMeasured => "SkillPromptIndexMeasured",
            Self::SessionSkillStateRestored => "SessionSkillStateRestored",
            Self::PolicyDecisionRecorded => "PolicyDecisionRecorded",
            Self::SandboxProfileSelected => "SandboxProfileSelected",
            Self::ToolCallRequested => "ToolCallRequested",
            Self::ToolCallStarted => "ToolCallStarted",
            Self::ToolCallFailed => "ToolCallFailed",
            Self::ToolCallCompleted => "ToolCallCompleted",
            Self::BudgetCharged => "BudgetCharged",
            Self::ApprovalRequired => "ApprovalRequired",
            Self::ApprovalResolved => "ApprovalResolved",
            Self::ApprovalRememberedDecisionApplied => "ApprovalRememberedDecisionApplied",
            Self::ApprovalRememberedDecisionRejected => "ApprovalRememberedDecisionRejected",
            Self::ApprovalTrustAutoApproved => "approval.trust.auto_approved",
            Self::BackgroundJobScheduled => "BackgroundJobScheduled",
            Self::BackgroundJobStarted => "BackgroundJobStarted",
            Self::BackgroundJobCompleted => "BackgroundJobCompleted",
            Self::ProviderErrorClassified => "ProviderErrorClassified",
            Self::ReactiveRetryAttemptRecorded => "ReactiveRetryAttemptRecorded",
            Self::ProgramRunStarted => "program.run.started",
            Self::ProgramRunFinished => "program.run.finished",
            Self::ProgramRunProgress => "program.run.progress",
            Self::ProgramRunUnknown => "program.run.unknown",
            Self::ProgramReconcileRequired => "program.reconcile.required",
            Self::ProgramRunRecovered => "program.run.recovered",
            Self::ProgramWakeupSuppressed => "program.wakeup.suppressed",
            Self::SkillReferenceRead => "skill.reference.read",
            Self::ShellRunStarted => "shell.run.started",
            Self::ShellRunProgress => "shell.run.progress",
            Self::ShellRunFinished => "shell.run.finished",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContextFinalGuardEvaluatedPayload {
    pub task_id: String,
    pub model_call_id: String,
    pub attempt_id: String,
    pub provider: String,
    pub model: String,
    pub state: String,
    pub reason: String,
    pub estimated_input_units: u32,
    pub hard_input_limit_units: u32,
    pub remaining_reducible_stage_count: u32,
    pub degraded_stage_count: u32,
    pub provider_call_allowed: bool,
    #[serde(default)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub context_control_evidence_v2: Option<crate::ContextControlEvidenceWireV2>,
    #[serde(default)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub context_evidence_projection_degraded_reason:
        Option<crate::EvidenceProjectionDegradedReason>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KnowledgeRetrievalBackendEvidence {
    pub backend_id: crate::KnowledgeBackendId,
    pub adapter_kind: crate::KnowledgeAdapterKind,
    pub backend_request_id: Option<String>,
    pub state: crate::KnowledgeSearchState,
    pub reason_code: crate::KnowledgeReasonCode,
    pub latency_bucket: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KnowledgeRetrievalCompletedPayload {
    #[serde(default)]
    pub backend_diagnostics: Vec<KnowledgeRetrievalBackendEvidence>,
    #[serde(default)]
    pub rendered_bytes: u32,
    pub selected_backend_ids: Vec<String>,
    pub state: String,
    pub reason_codes: Vec<String>,
    pub ready_backend_count: u32,
    pub zero_match_backend_count: u32,
    pub degraded_backend_count: u32,
    pub blocked_backend_count: u32,
    pub timeout_backend_count: u32,
    pub candidate_count: u32,
    pub selected_hit_count: u32,
    pub citation_count: u32,
    pub latency_bucket: String,
    pub token_budget: u32,
    pub truncated: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UserPromptSubmittedPayload {
    #[serde(default)]
    pub turn_id: String,
    pub prompt_text: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChannelPromptEvidenceRecordedPayload {
    pub task_id: String,
    #[serde(default)]
    pub channel_trace_id: Option<String>,
    pub adapter_id: String,
    pub channel_kind: String,
    pub risk_class: String,
    pub external_message_id: String,
    pub external_thread_id: String,
    pub external_user_id: String,
    #[serde(default)]
    pub identity_binding_id: Option<String>,
    #[serde(default)]
    pub thread_binding_id: Option<String>,
    pub binding_state: String,
    #[serde(default)]
    pub attachment_skipped_reason: Option<String>,
    #[serde(default)]
    pub ingress_diagnostic_id: Option<String>,
    #[serde(default)]
    pub source_ingress_event_id: Option<String>,
    #[serde(default)]
    pub delivery_target: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DraftFollowUpResumeCreatedPayload {
    pub follow_up_task_id: String,
    pub goal_id: String,
    pub source_session_id: String,
    pub draft_task_id: String,
    pub trigger_kind: String,
    pub trigger_evidence: String,
    pub autonomy_decision_kind: String,
    #[serde(default)]
    pub delegation_scope_id: Option<String>,
    #[serde(default)]
    pub channel_adapter_id: Option<String>,
    #[serde(default)]
    pub external_thread_id: Option<String>,
    #[serde(default)]
    pub source_channel_message_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DraftFollowUpResumeBlockedPayload {
    pub follow_up_task_id: String,
    pub goal_id: String,
    pub source_session_id: String,
    pub autonomy_decision_kind: String,
    pub blocked_reason: String,
    pub trigger_evidence: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DraftFollowUpResumeApprovalEscalatedPayload {
    pub follow_up_task_id: String,
    pub goal_id: String,
    pub source_session_id: String,
    pub autonomy_decision_kind: String,
    pub approval_reason: String,
    pub trigger_evidence: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PromptGuardVerdictRecordedPayload {
    pub task_id: String,
    pub outcome: String,
    pub reason_code: String,
    pub source_kind: String,
    pub score: u8,
    pub detail: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelCallStartedPayload {
    pub task_id: String,
    pub provider: String,
    pub model: String,
    #[serde(default)]
    pub streaming_state: String,
    #[serde(default)]
    pub model_call_id: String,
    #[serde(default)]
    pub attempt_id: String,
    #[serde(default)]
    pub attempt_no: u32,
    #[serde(default)]
    pub provider_generation: u32,
    #[serde(default)]
    pub is_fallback: bool,
    #[serde(default)]
    pub streaming_unsupported_reason: Option<String>,
    #[serde(default)]
    pub tool_calls_state: String,
    #[serde(default)]
    pub tool_calls_unsupported_reason: Option<String>,
    #[serde(default)]
    pub max_context_units: Option<u32>,
    #[serde(default)]
    pub global_planner_shadow_state: String,
    #[serde(default)]
    pub global_planner_shadow_reason: Option<String>,
    #[serde(default)]
    pub global_planner_candidate_count: u32,
    #[serde(default)]
    pub global_planner_decision_count: u32,
    #[serde(default)]
    pub global_planner_estimated_input_units: Option<u32>,
    #[serde(default)]
    pub global_planner_rendered_input_units: Option<u32>,
    #[serde(default)]
    pub global_planner_estimate_drift_units: Option<i64>,
    #[serde(default)]
    pub global_planner_requires_reduction: bool,
    #[serde(default)]
    pub context_request_source: String,
    #[serde(default)]
    pub context_policy_source: String,
    #[serde(default)]
    pub context_policy_normalization_reason: Option<String>,
    #[serde(default)]
    pub global_planner_selected_candidate_count: u32,
    #[serde(default)]
    pub global_planner_dropped_candidate_count: u32,
    #[serde(default)]
    pub global_planner_planning_latency_micros: Option<u64>,
    #[serde(default)]
    pub calibration_configured_mode: Option<String>,
    #[serde(default)]
    pub calibration_production_path: Option<String>,
    #[serde(default)]
    pub calibration_reason: Option<String>,
    #[serde(default)]
    pub calibration_canary_bucket: Option<u16>,
    #[serde(default)]
    pub calibration_raw_estimated_input_units: Option<u32>,
    #[serde(default)]
    pub calibration_effective_estimated_input_units: Option<u32>,
    #[serde(default)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub context_control_evidence_v2: Option<crate::ContextControlEvidenceWireV2>,
    #[serde(default)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub context_evidence_projection_degraded_reason:
        Option<crate::EvidenceProjectionDegradedReason>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelCallCompletedPayload {
    pub task_id: String,
    pub outcome: String,
    pub output_text_len: usize,
    /// Fingerprints of model-issued inputs, before any local tool hooks or redaction.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tool_input_digests: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelRetryScheduledPayload {
    pub task_id: String,
    pub turn_id: String,
    pub model_call_id: String,
    pub next_attempt_no: u32,
    pub delay_ms: u64,
    pub category: String,
    pub remaining_total_attempts: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProviderClientRebuiltPayload {
    pub task_id: String,
    pub model_call_id: String,
    pub old_generation: u32,
    pub new_generation: u32,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelFallbackSelectedPayload {
    pub task_id: String,
    pub model_call_id: String,
    pub source_route: String,
    pub destination_route: String,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AssistantTurnInterruptedPayload {
    #[serde(default)]
    pub task_id: String,
    #[serde(default)]
    pub turn_id: String,
    #[serde(default)]
    pub category: String,
    #[serde(default)]
    pub display_message: String,
    #[serde(default)]
    pub partial_text: String,
    #[serde(default)]
    pub partial_output_preserved: bool,
    #[serde(default)]
    pub recovery_path: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AssistantTurnFailedPayload {
    #[serde(default)]
    pub task_id: String,
    #[serde(default)]
    pub turn_id: String,
    #[serde(default)]
    pub category: String,
    #[serde(default)]
    pub exhausted: bool,
    #[serde(default)]
    pub recovery_path: String,
    #[serde(default)]
    pub provider: String,
    #[serde(default)]
    pub model: String,
    #[serde(default)]
    pub display_message: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AssistantDeltaPayload {
    pub task_id: String,
    #[serde(default)]
    pub turn_id: String,
    pub delta_text: String,
    pub delta_index: u32,
    pub is_final_delta: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AssistantThinkingDeltaPayload {
    pub task_id: String,
    pub delta_text: String,
    pub delta_index: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProviderUsageRecordedPayload {
    pub task_id: String,
    pub provider: String,
    pub model: String,
    #[serde(default)]
    pub policy_digest: Option<String>,
    #[serde(default)]
    pub section_schema_revision: Option<u32>,
    #[serde(default)]
    pub input_tokens: Option<u32>,
    #[serde(default)]
    pub output_tokens: Option<u32>,
    #[serde(default)]
    pub total_tokens: Option<u32>,
    #[serde(default)]
    pub invocation_id: Option<String>,
    #[serde(default)]
    pub estimator_revision: Option<u16>,
    #[serde(default)]
    pub estimated_input_units: Option<u32>,
    #[serde(default)]
    pub observed_ratio_millis: Option<u32>,
    #[serde(default)]
    pub calibration_state: Option<String>,
    #[serde(default)]
    pub calibration_observation_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CalibrationObservationDegradedPayload {
    pub task_id: String,
    pub provider: String,
    pub model: String,
    pub estimator_revision: u16,
    pub observation_id: String,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProviderCostEstimatedPayload {
    pub task_id: String,
    pub provider: String,
    pub model: String,
    #[serde(default)]
    pub currency: String,
    #[serde(default)]
    pub input_microunits: Option<u64>,
    #[serde(default)]
    pub output_microunits: Option<u64>,
    #[serde(default)]
    pub total_microunits: Option<u64>,
    #[serde(default)]
    pub state: String,
    #[serde(default)]
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskStateChangedPayload {
    pub task_id: String,
    pub from_state: String,
    pub to_state: String,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContextSignalEmittedPayload {
    pub task_id: String,
    pub pressure_state: String,
    pub used_context_units: u32,
    #[serde(default)]
    pub current_estimated_input_units: u32,
    #[serde(default)]
    pub estimator_revision: u16,
    #[serde(default)]
    pub budget_envelope: Option<ContextBudgetEnvelope>,
    pub max_context_units: u32,
    pub note: String,
    #[serde(default)]
    pub pressure_source: String,
    #[serde(default)]
    pub pressure_source_legacy_alias: Option<String>,
    #[serde(default)]
    pub calibration_source: String,
    #[serde(default)]
    pub degraded_reason: Option<String>,
    #[serde(default)]
    pub context_policy_source: String,
    #[serde(default)]
    pub provider_window_clamped: bool,
    #[serde(default)]
    pub unsafe_provider_window_override: bool,
    #[serde(default)]
    pub memory_recall_summary: Option<String>,
    #[serde(default)]
    pub memory_recall_citations: Vec<MemoryRecallCitationPayload>,
    #[serde(default)]
    pub memory_recall_adapter_path: Option<String>,
    #[serde(default)]
    pub memory_recall_candidate_count: Option<u32>,
    #[serde(default)]
    pub memory_recall_scored_count: Option<u32>,
    #[serde(default)]
    pub memory_recall_post_min_score_count: Option<u32>,
    #[serde(default)]
    pub memory_recall_selected_count: Option<u32>,
    #[serde(default)]
    pub memory_recall_zero_match_bucket: Option<String>,
    #[serde(default)]
    pub memory_recall_degraded_reason: Option<String>,
    #[serde(default)]
    pub memory_recall_top_result_breakdown: Option<String>,
    #[serde(default)]
    pub memory_recall_vector_readiness_state: Option<String>,
    #[serde(default)]
    pub memory_recall_vector_policy_state: Option<String>,
    #[serde(default)]
    pub memory_recall_vector_degraded_reason: Option<String>,
    #[serde(default)]
    pub memory_recall_vector_candidate_count: Option<u32>,
    #[serde(default)]
    pub memory_recall_hybrid_selected_count: Option<u32>,
    #[serde(default)]
    pub memory_recall_index_state: Option<String>,
    #[serde(default)]
    pub tool_rule_projection_state: String,
    #[serde(default)]
    pub tool_rule_projection_count: u32,
    #[serde(default)]
    pub tool_rule_projection_rendered_chars: u32,
    #[serde(default)]
    pub tool_rule_projection_truncated: bool,
    #[serde(default)]
    pub tool_rule_projection_note: String,
    #[serde(default)]
    pub pressure_controller_decision: String,
    #[serde(default)]
    pub deterministic_compaction_attempted: bool,
    #[serde(default)]
    pub reduction_outcome: String,
    #[serde(default)]
    pub reduction_stage: String,
    #[serde(default)]
    pub reduction_bytes_freed: u64,
    #[serde(default)]
    pub reduction_invocation: String,
    #[serde(default)]
    pub effective_units_before: Option<u32>,
    #[serde(default)]
    pub effective_units_after: Option<u32>,
    #[serde(default)]
    pub reduction_apply_mode: String,
    #[serde(default)]
    pub reduction_apply_degraded_reason: Option<String>,
    #[serde(default)]
    pub reduction_applied_stages: Vec<String>,
    #[serde(default)]
    pub reduction_skipped_stages: Vec<String>,
    #[serde(default)]
    pub reduction_degraded_reasons: Vec<String>,
    #[serde(default)]
    pub reduction_stage_remeasure_count: u32,
    #[serde(default)]
    pub reduction_final_estimated_input_units: Option<u32>,
    #[serde(default)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub context_control_evidence_v2: Option<crate::ContextControlEvidenceWireV2>,
    #[serde(default)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub context_evidence_projection_degraded_reason:
        Option<crate::EvidenceProjectionDegradedReason>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MemoryRecallCitationPayload {
    pub memory_id: String,
    pub scope: String,
    pub score: u32,
    pub reason: String,
    pub matched_terms: Vec<String>,
    pub title: String,
    pub updated_at: String,
    #[serde(default)]
    pub degraded_reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AssistantTurnCompletedPayload {
    #[serde(default)]
    pub task_id: String,
    #[serde(default)]
    pub turn_id: String,
    pub assistant_text: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionInterruptedPayload {
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionResumedPayload {
    pub resumed_from: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GatewayIngressReceivedPayload {
    pub gateway_name: String,
    pub external_thread_id: String,
    pub session_id: String,
    pub task_id: String,
    pub binding_state: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillContextAttachedPayload {
    pub task_id: String,
    pub skill_name: String,
    #[serde(default)]
    pub skill_version_id: Option<String>,
    #[serde(default)]
    pub source: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub package_version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub manifest_sha256: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillContextSkippedPayload {
    pub task_id: String,
    pub skill_name: String,
    #[serde(default)]
    pub skill_version_id: Option<String>,
    #[serde(default)]
    pub source: Option<String>,
    pub reason_code: String,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillDiscoveryEventPayload {
    pub session_id: String,
    pub stable_skill_name: Option<String>,
    pub reason_codes: Vec<String>,
    pub candidate_count: u32,
    pub returned_count: u32,
    #[serde(default)]
    pub preview_output_bytes: u32,
    pub occurred_at_unix_secs: i64,
}

impl SkillDiscoveryEventPayload {
    pub fn new(
        session_id: SessionId,
        stable_skill_name: Option<SessionSkillName>,
        reason_codes: Vec<SessionSkillReasonCode>,
        candidate_count: u32,
        returned_count: u32,
        preview_output_bytes: u32,
        occurred_at: OffsetDateTime,
    ) -> Result<Self> {
        if reason_codes.is_empty() || reason_codes.len() > MAX_SESSION_SKILL_REASON_CODES {
            return Err(anyhow!("skill discovery reason codes are out of bounds"));
        }
        if reason_codes.iter().any(|reason| !reason.is_known()) {
            return Err(anyhow!("skill discovery reason codes must be known"));
        }
        if returned_count > candidate_count {
            return Err(anyhow!("returned skill count exceeds candidate count"));
        }
        if preview_output_bytes > 16 * 1024 {
            return Err(anyhow!("skill preview output bytes exceed the fixed bound"));
        }
        Ok(Self {
            session_id: session_id.0.to_string(),
            stable_skill_name: stable_skill_name.map(|name| name.as_str().to_owned()),
            reason_codes: reason_codes
                .into_iter()
                .map(|reason| reason.as_str().to_owned())
                .collect(),
            candidate_count,
            returned_count,
            preview_output_bytes,
            occurred_at_unix_secs: occurred_at.unix_timestamp(),
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillPromptIndexMeasuredPayload {
    pub session_id: String,
    pub entry_count: u32,
    pub rendered_bytes: u32,
    pub occurred_at_unix_secs: i64,
}

impl SkillPromptIndexMeasuredPayload {
    pub fn new(
        session_id: impl Into<String>,
        entry_count: u32,
        rendered_bytes: u32,
        occurred_at_unix_secs: i64,
    ) -> Result<Self> {
        if entry_count > 16 || rendered_bytes > 16 * 1024 {
            return Err(anyhow!(
                "skill prompt index measurement exceeds fixed bounds"
            ));
        }
        Ok(Self {
            session_id: session_id.into(),
            entry_count,
            rendered_bytes,
            occurred_at_unix_secs,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionSkillStateRestoredPayload {
    pub session_id: String,
    pub active_count: u32,
    pub revision: u64,
    pub occurred_at_unix_secs: i64,
}

impl SessionSkillStateRestoredPayload {
    pub fn new(
        session_id: impl Into<String>,
        active_count: u32,
        revision: u64,
        occurred_at_unix_secs: i64,
    ) -> Result<Self> {
        if active_count > 16 {
            return Err(anyhow!("restored session skill count exceeds fixed bounds"));
        }
        Ok(Self {
            session_id: session_id.into(),
            active_count,
            revision,
            occurred_at_unix_secs,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillProposalEventPayload {
    pub proposal_id: String,
    pub session_id: String,
    pub stable_skill_name: String,
    pub content_identity_digest: String,
    pub status: String,
    pub reason_codes: Vec<String>,
    pub created_at_unix_secs: i64,
    pub expires_at_unix_secs: i64,
    pub resolved_at_unix_secs: Option<i64>,
}

impl SkillProposalEventPayload {
    pub fn from_proposal(proposal: &SkillAttachmentProposal) -> Self {
        Self {
            proposal_id: proposal.proposal_id.0.to_string(),
            session_id: proposal.session_id.0.to_string(),
            stable_skill_name: proposal
                .skill_identity
                .stable_skill_name
                .as_str()
                .to_owned(),
            content_identity_digest: proposal.skill_identity.binding_digest(),
            status: proposal.status.as_str().to_owned(),
            reason_codes: proposal
                .reason_codes
                .iter()
                .map(|reason| reason.as_str().to_owned())
                .collect(),
            created_at_unix_secs: proposal.created_at.unix_timestamp(),
            expires_at_unix_secs: proposal.expires_at.unix_timestamp(),
            resolved_at_unix_secs: proposal.resolved_at.map(|value| value.unix_timestamp()),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionSkillMutationEventPayload {
    pub session_id: String,
    pub proposal_id: Option<String>,
    pub stable_skill_name: String,
    pub content_identity_digest: String,
    pub revision: u64,
    pub active_count: u32,
    pub source: String,
    pub reason_code: String,
    pub occurred_at_unix_secs: i64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub replaced_skills: Vec<String>,
}

impl SessionSkillMutationEventPayload {
    pub fn from_state(
        state: &SessionSkillState,
        attachment: &SessionSkillAttachment,
        reason_code: SessionSkillReasonCode,
        occurred_at: OffsetDateTime,
    ) -> Self {
        Self {
            session_id: state.session_id.0.to_string(),
            proposal_id: attachment
                .proposal_id
                .as_ref()
                .map(|proposal_id| proposal_id.0.to_string()),
            stable_skill_name: attachment
                .skill_identity
                .stable_skill_name
                .as_str()
                .to_owned(),
            content_identity_digest: attachment.skill_identity.binding_digest(),
            revision: state.revision,
            active_count: state.active_attachments.len() as u32,
            source: attachment.attached_by.as_str().to_owned(),
            reason_code: reason_code.as_str().to_owned(),
            occurred_at_unix_secs: occurred_at.unix_timestamp(),
            replaced_skills: Vec::new(),
        }
    }

    pub fn with_replaced_skills(mut self, replaced_skills: Vec<String>) -> Self {
        self.replaced_skills = replaced_skills;
        self
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PolicyDecisionRecordedPayload {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub actor_user_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin: Option<crate::ExecutionOrigin>,
    pub task_id: String,
    pub tool_name: String,
    pub outcome: String,
    pub reason: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub risk_class: Option<crate::ToolRiskClass>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approval_mode: Option<crate::ToolApprovalMode>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub policy_revision: Option<String>,
    #[serde(default)]
    pub tool_category: String,
    #[serde(default)]
    pub tool_scope: String,
    #[serde(default)]
    pub tool_permission_level: String,
    #[serde(default)]
    pub tool_toolset: String,
    #[serde(default)]
    pub tool_source: String,
    #[serde(default)]
    pub tool_availability: String,
    #[serde(default)]
    pub requires_approval_hint: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SandboxProfileSelectedPayload {
    pub task_id: String,
    pub tool_name: String,
    pub sandbox_profile_name: String,
    #[serde(default)]
    pub required_sandbox_capabilities: Vec<String>,
    #[serde(default)]
    pub tool_permission_level: String,
    #[serde(default)]
    pub tool_toolset: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolCallRequestedPayload {
    pub tool_call_id: String,
    /// Provider IDs are opaque and need not be UUIDs like the local record ID.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_tool_call_id: Option<String>,
    pub task_id: String,
    #[serde(default)]
    pub turn_id: String,
    pub tool_name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolCallStartedPayload {
    pub tool_call_id: String,
    pub task_id: String,
    #[serde(default)]
    pub turn_id: String,
    pub tool_name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolCallCompletedPayload {
    pub tool_call_id: String,
    pub task_id: String,
    #[serde(default)]
    pub turn_id: String,
    pub tool_name: String,
    pub outcome: String,
    pub output_json: String,
    #[serde(default)]
    pub output_projection_json: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BudgetChargedPayload {
    pub task_id: String,
    pub tool_name: String,
    pub tool_units: u32,
    pub consumed_tool_units: u32,
    #[serde(default)]
    pub tool_toolset: String,
    #[serde(default)]
    pub tool_source: String,
    #[serde(default)]
    pub default_compaction_rule: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApprovalRequiredPayload {
    pub approval_request_id: String,
    pub task_id: String,
    #[serde(default)]
    pub session_id: String,
    #[serde(default)]
    pub turn_id: String,
    #[serde(default)]
    pub tool_call_id: String,
    #[serde(default)]
    pub approval_state: String,
    #[serde(default)]
    pub expires_at: Option<String>,
    pub requested_action: String,
    pub reason: String,
    pub command: Option<String>,
    pub path: Option<String>,
    pub workspace_root: Option<String>,
    pub sandbox_profile_name: String,
    pub estimated_tool_units: u32,
    pub risk_reason: String,
    pub pattern_key: String,
    pub operator_explanation: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd_relative: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout_secs: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub classification: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub execpolicy_family: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub execpolicy_digest: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApprovalResolvedPayload {
    pub approval_request_id: String,
    pub task_id: String,
    #[serde(default)]
    pub session_id: String,
    #[serde(default)]
    pub turn_id: String,
    #[serde(default)]
    pub tool_call_id: String,
    #[serde(default)]
    pub approval_state: String,
    #[serde(default)]
    pub expires_at: Option<String>,
    pub decision: String,
    pub note: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effective_scope: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TurnCancelledPayload {
    pub session_id: String,
    pub task_id: String,
    pub turn_id: String,
    pub cancel_request_id: String,
    pub reason: String,
    pub quiesced_at: String,
    pub last_tool_call_id: Option<String>,
    pub terminal_outcome: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApprovalRememberedDecisionAppliedPayload {
    pub task_id: String,
    pub pattern_key: String,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApprovalRememberedDecisionRejectedPayload {
    pub task_id: String,
    pub pattern_key: String,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackgroundJobScheduledPayload {
    pub background_job_id: String,
    pub task_id: String,
    pub job_type: String,
    pub due_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackgroundJobStartedPayload {
    pub background_job_id: String,
    pub task_id: String,
    pub job_type: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackgroundJobCompletedPayload {
    pub background_job_id: String,
    pub outcome: String,
    pub output_json: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProviderErrorClassifiedPayload {
    pub task_id: String,
    #[serde(default)]
    pub turn_id: String,
    pub provider: String,
    pub model: String,
    pub category: String,
    pub message: String,
    #[serde(default)]
    pub operator_note: String,
    #[serde(default)]
    pub attempt_id: String,
    #[serde(default)]
    pub retryable: bool,
    #[serde(default)]
    pub fallback_allowed: bool,
    #[serde(default)]
    pub visible_output_committed: bool,
    #[serde(default)]
    pub recovery_disposition: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReactiveRetryAttemptRecordedPayload {
    pub task_id: String,
    pub retry_attempt_id: String,
    pub trigger_error: String,
    pub before_checkpoint_id: Option<String>,
    pub after_checkpoint_id: Option<String>,
    pub attempt_no: u32,
    pub result_state: String,
    pub input_units_before: u32,
    pub input_units_after: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShellRunStartedPayload {
    pub execution_id: String,
    /// Async-capable handle identity (`sh_<execution_id>`) for async-capable
    /// dispatches; `None` for pure synchronous runs. Whether a handle was
    /// actually registered is authoritative in
    /// [`ShellRunFinishedPayload::wakeup_disposition`] (`"notified"`) and the
    /// matching [`ShellRunFinishedPayload::handle_id`] echo.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub handle_id: Option<String>,
    pub command_preview: String,
    pub cwd_relative: String,
    /// Pinned vocabulary: `"read"`, `"write"`, or `"opaque"`.
    pub classification: String,
    pub timeout_secs: u64,
    /// `true` when the dispatch is async-capable (`wait_secs < timeout_secs`);
    /// the authoritative promotion result is `wakeup_disposition` on finished.
    pub promoted_async: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShellRunProgressPayload {
    pub execution_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub handle_id: Option<String>,
    pub stream: ProgramOutputStream,
    pub elapsed_ms: u64,
    pub line: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShellRunFinishedPayload {
    pub execution_id: String,
    /// Echoes [`ShellRunStartedPayload::handle_id`]: `Some` for async-capable
    /// runs (even when they completed inline with `wakeup_disposition = "inline"`),
    /// `None` for synchronous runs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub handle_id: Option<String>,
    pub status: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<i32>,
    pub elapsed_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub artifact_id: Option<String>,
    pub stdout_bytes: u64,
    pub stderr_bytes: u64,
    pub truncated: bool,
    pub wakeup_disposition: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuntimeEventRecord {
    pub event_id: RuntimeEventId,
    pub session_id: SessionId,
    pub sequence_no: i64,
    pub event_kind: RuntimeEventKind,
    pub payload_json: String,
    pub recorded_at: OffsetDateTime,
}

#[cfg(test)]
mod tests {
    use super::{
        KnowledgeRetrievalCompletedPayload, RuntimeEventKind, ShellRunFinishedPayload,
        ShellRunProgressPayload, ShellRunStartedPayload,
    };
    use crate::ProgramOutputStream;

    #[test]
    fn shell_run_event_kinds_and_payloads_roundtrip() {
        assert_eq!(
            RuntimeEventKind::ShellRunStarted.as_str(),
            "shell.run.started"
        );
        assert_eq!(
            RuntimeEventKind::ShellRunProgress.as_str(),
            "shell.run.progress"
        );
        assert_eq!(
            RuntimeEventKind::ShellRunFinished.as_str(),
            "shell.run.finished"
        );

        assert_eq!(
            serde_json::to_string(&ProgramOutputStream::Stdout).unwrap(),
            "\"stdout\""
        );
        assert_eq!(
            serde_json::to_string(&ProgramOutputStream::Stderr).unwrap(),
            "\"stderr\""
        );

        let started = ShellRunStartedPayload {
            execution_id: "exec-1".to_owned(),
            handle_id: Some("sh_exec-1".to_owned()),
            command_preview: "echo hello".to_owned(),
            cwd_relative: ".".to_owned(),
            classification: "read".to_owned(),
            timeout_secs: 120,
            promoted_async: false,
        };
        let encoded = serde_json::to_string(&started).unwrap();
        assert_eq!(
            serde_json::from_str::<ShellRunStartedPayload>(&encoded).unwrap(),
            started
        );

        let progress = ShellRunProgressPayload {
            execution_id: "exec-1".to_owned(),
            handle_id: Some("sh_exec-1".to_owned()),
            stream: ProgramOutputStream::Stdout,
            elapsed_ms: 42,
            line: "building".to_owned(),
        };
        let encoded = serde_json::to_string(&progress).unwrap();
        assert!(encoded.contains("\"stream\":\"stdout\""), "{encoded}");
        assert_eq!(
            serde_json::from_str::<ShellRunProgressPayload>(&encoded).unwrap(),
            progress
        );

        let stderr_progress = ShellRunProgressPayload {
            stream: ProgramOutputStream::Stderr,
            ..progress.clone()
        };
        let encoded = serde_json::to_string(&stderr_progress).unwrap();
        assert!(encoded.contains("\"stream\":\"stderr\""), "{encoded}");
        assert_eq!(
            serde_json::from_str::<ShellRunProgressPayload>(&encoded).unwrap(),
            stderr_progress
        );

        let finished = ShellRunFinishedPayload {
            execution_id: "exec-1".to_owned(),
            handle_id: None,
            status: "completed".to_owned(),
            exit_code: Some(0),
            elapsed_ms: 1_500,
            artifact_id: Some("artifact-1".to_owned()),
            stdout_bytes: 2_048,
            stderr_bytes: 64,
            truncated: false,
            wakeup_disposition: "inline".to_owned(),
        };
        let encoded = serde_json::to_string(&finished).unwrap();
        assert_eq!(
            serde_json::from_str::<ShellRunFinishedPayload>(&encoded).unwrap(),
            finished
        );
    }

    #[test]
    fn knowledge_retrieval_event_name_and_payload_round_trip() {
        assert_eq!(
            RuntimeEventKind::KnowledgeRetrievalCompleted.as_str(),
            "KnowledgeRetrievalCompleted"
        );
        let payload = KnowledgeRetrievalCompletedPayload {
            backend_diagnostics: Vec::new(),
            rendered_bytes: 0,
            selected_backend_ids: vec!["docs".to_owned()],
            state: "ready".to_owned(),
            reason_codes: vec!["search_ready".to_owned()],
            ready_backend_count: 1,
            zero_match_backend_count: 0,
            degraded_backend_count: 0,
            blocked_backend_count: 0,
            timeout_backend_count: 0,
            candidate_count: 2,
            selected_hit_count: 1,
            citation_count: 1,
            latency_bucket: "under_10_ms".to_owned(),
            token_budget: 1024,
            truncated: false,
        };
        let encoded = serde_json::to_string(&payload).unwrap();
        let decoded: KnowledgeRetrievalCompletedPayload = serde_json::from_str(&encoded).unwrap();
        assert_eq!(decoded, payload);
        let mut legacy: serde_json::Value = serde_json::from_str(&encoded).unwrap();
        legacy
            .as_object_mut()
            .unwrap()
            .remove("backend_diagnostics");
        legacy.as_object_mut().unwrap().remove("rendered_bytes");
        assert_eq!(
            serde_json::from_value::<KnowledgeRetrievalCompletedPayload>(legacy).unwrap(),
            payload
        );
    }

    #[test]
    fn skill_context_attached_payload_migrates_legacy_json_and_persists_version_fields() {
        let legacy = serde_json::json!({
            "task_id": "task-1",
            "skill_name": "skill.docs",
            "skill_version_id": null,
            "source": "session_confirmed"
        });
        let decoded: super::SkillContextAttachedPayload =
            serde_json::from_value(legacy).expect("legacy payload");
        assert_eq!(decoded.package_version, None);
        assert_eq!(decoded.manifest_sha256, None);

        let current = super::SkillContextAttachedPayload {
            task_id: "task-1".to_owned(),
            skill_name: "skill.docs".to_owned(),
            skill_version_id: None,
            source: Some("session_confirmed".to_owned()),
            package_version: Some("0.8.0".to_owned()),
            manifest_sha256: Some("sha256:abc".to_owned()),
        };
        let encoded = serde_json::to_string(&current).expect("encode");
        assert!(encoded.contains("\"package_version\":\"0.8.0\""));
        assert!(encoded.contains("\"manifest_sha256\":\"sha256:abc\""));
        let round_trip: super::SkillContextAttachedPayload =
            serde_json::from_str(&encoded).expect("round trip");
        assert_eq!(round_trip, current);
    }
}
