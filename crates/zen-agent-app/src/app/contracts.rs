#![allow(dead_code)]

use anyhow::Result;
use async_trait::async_trait;
use time::OffsetDateTime;
use zen_agent_domain::{
    AutonomyLevel, ChannelDeliverySourceEvidence, ContextGuardState,
    ExecutableSourceLifecycleEvidence, GoalMemoryLinkKind, LearningIntent, LocalEcosystemSnapshot,
    LocalExecutableSourceSnapshot, MemoryEvidenceChunkId, MemoryEvidenceRetrievalScope,
    MemoryEvidenceSourceKind, MemoryQualitySnapshot, MemoryRecallCitationPayload, RuntimeEventKind,
    RuntimeEventRecord, SessionId, SessionRecord, StewardshipGoal, StewardshipGoalId, TaskId,
    TaskRecord,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ChannelDeliverySourceAuthorization {
    pub scheduler_allowed: bool,
    pub autonomy_allowed: bool,
    pub delegation_allowed: bool,
}

#[async_trait]
pub(crate) trait ChannelDeliverySourceAuthorizationPort: Send + Sync {
    async fn inspect_channel_delivery_source(
        &self,
        evidence: &ChannelDeliverySourceEvidence,
        now: OffsetDateTime,
    ) -> Result<ChannelDeliverySourceAuthorization>;
}
use super::core_types::{
    ApprovedToolContinuationInput, ExecuteToolCallInput, PolicyToolApprovalOutcome,
    PolicyToolApprovalRequest, PreparedBackgroundPromptSubmit, PreparedInlinePromptSubmit,
    PreparedModelCompletionAttempt, PreparedModelCompletionAttemptResult,
    PreparedModelCompletionContinuation, PreparedModelPromptContext, PreparedPromptGuardInput,
    PreparedPromptGuardOutcome, PreparedPromptSubmit, PreparedSubmitEvidenceInput,
    PreparedSubmitEvidenceOutcome, PreparedSubmitPromptContextInput,
    PreparedSubmitPromptContextOutcome, PreparedSubmitSessionInput, PreparedSubmitSessionOutcome,
    PreparedSubmitSkillContextInput, PreparedSubmitUserPromptInput, PromptContextSourceData,
    PromptContextSourceRequest, PromptExecutionMode, RegisteredToolExecutionResult,
    RuntimeTaskTransitionOutcome, TaskExecutionState, TaskTransitionInput,
    TaskTransitionRecommendation, ToolCallExecutionOutcome, ToolCallFailureOutcome,
    ToolTaskTransitionIntent,
};
use crate::mcp::diagnostics::McpRuntimeDiagnosticsInput;
use crate::mcp::snapshot::McpToolInvokeOutcomeSnapshot;
use crate::memory::diagnostics::MemoryOperatorDiagnosticsProjection;
use crate::memory::workflow::on_demand_recall::{
    MemoryOnDemandRecallInput, MemoryOnDemandRecallProjection,
};
use crate::readiness::{
    snapshot::ReadinessCheckSnapshot,
    workflow::{PromptContextReadinessInput, ProviderReadinessInput},
};
use crate::session::workflow::skill_attachment::SkillAttachmentResolution;
use crate::session::{
    api::SubmitPromptResult,
    snapshot::{
        BudgetUsageAppSnapshot, RuntimeEventDeltaSnapshot, SessionDiagnosticsSnapshot,
        SessionRuntimeSnapshot,
    },
};
use crate::stewardship::snapshot::{AggregatedDiagnosticsSnapshot, GoalMemoryLinkSnapshot};
use crate::task::snapshot::{
    ApprovalRequestSnapshot, BackgroundJobSnapshot, TaskRuntimeSnapshot, ToolDiagnosticsSnapshot,
};
use crate::task::workflow::visible_tools::VisibleToolResolution;

use super::services::model_call_start::ModelCallStartRuntimePort;

#[async_trait]
pub(crate) trait RuntimeEventJournal: Send + Sync {
    async fn archivist_latest_sequence(&self, session_id: &SessionId) -> Result<i64>;
    async fn archivist_metrics(
        &self,
        session_id: &SessionId,
        after: i64,
        through: i64,
    ) -> Result<zen_agent_domain::MemoryArchivistWindowMetrics>;
    async fn archivist_page(
        &self,
        session_id: &SessionId,
        after: i64,
        through: i64,
        limit: usize,
    ) -> Result<Vec<RuntimeEventRecord>>;
    async fn archivist_verdicts(
        &self,
        session_id: &SessionId,
        task_ids: &[String],
        through: i64,
    ) -> Result<Vec<RuntimeEventRecord>>;

    async fn append(
        &self,
        session_id: &SessionId,
        next_sequence_no: &mut i64,
        event_kind: RuntimeEventKind,
        payload_json: String,
    ) -> Result<RuntimeEventRecord>;

    async fn list(&self, session_id: &SessionId) -> Result<Vec<RuntimeEventRecord>>;
}

#[async_trait]
pub(crate) trait SessionRuntimeReader: Send + Sync {
    async fn get_session(&self, session_id: &SessionId) -> Result<Option<SessionRecord>>;
}

#[async_trait]
pub(crate) trait MemorySessionReader: Send + Sync {
    async fn get_memory_session(&self, session_id: &SessionId) -> Result<Option<SessionRecord>>;
    async fn authorize_memory_session(
        &self,
        session_id: &SessionId,
        actor: Option<&zen_agent_domain::ActorContext>,
    ) -> Result<SessionRecord>;
    fn local_memory_profile_enabled(&self) -> bool;
}

pub(crate) struct TrustedModelRecallContext {
    session: SessionRecord,
    actor: Option<zen_agent_domain::ActorContext>,
}
impl TrustedModelRecallContext {
    pub(crate) fn after_authorization(
        session: SessionRecord,
        actor: Option<zen_agent_domain::ActorContext>,
        local_dev: bool,
    ) -> Result<Self> {
        anyhow::ensure!(
            if session.owner_id == zen_agent_domain::UserId::local_single_user() {
                local_dev && actor.is_none()
            } else {
                actor
                    .as_ref()
                    .is_some_and(|a| a.user_id() == session.owner_id && a.on_behalf_of().is_none())
            },
            "team.retrieval.denied"
        );
        Ok(Self { session, actor })
    }
    pub(crate) fn session(&self) -> &SessionRecord {
        &self.session
    }
    pub(crate) fn actor(&self) -> Option<&zen_agent_domain::ActorContext> {
        self.actor.as_ref()
    }
}

#[async_trait]
pub(crate) trait MemoryGoalReader: Send + Sync {
    async fn get_memory_goal(&self, goal_id: &StewardshipGoalId)
        -> Result<Option<StewardshipGoal>>;
}

#[async_trait]
pub(crate) trait MemoryGoalLinkRecorder: Send + Sync {
    async fn record_memory_evidence_chunk_link(
        &self,
        goal_id: StewardshipGoalId,
        chunk_id: &MemoryEvidenceChunkId,
        source_description: String,
        dedupe_key: String,
        confidence: u8,
    ) -> Result<GoalMemoryLinkSnapshot>;
}

#[async_trait]
pub(crate) trait MemoryRecallToolRuntime: Send + Sync {
    async fn recall_memory_for_model(
        &self,
        context: TrustedModelRecallContext,
        args: crate::memory::workflow::on_demand_recall::ModelMemoryRecallArgs,
    ) -> Result<zen_agent_domain::MemoryRecallOutcome>;
    async fn recall_memory_on_demand(
        &self,
        input: MemoryOnDemandRecallInput,
    ) -> Result<MemoryOnDemandRecallProjection>;
}

#[async_trait]
pub(crate) trait SkillDiscoveryToolRuntime: Send + Sync {
    async fn recommend_skills_for_session(
        &self,
        input: crate::SessionSkillRecommendationRequest,
    ) -> anyhow::Result<crate::SkillRecommendationExecution>;

    async fn preview_skill_for_session(
        &self,
        input: crate::PreviewSkillForSessionRequest,
    ) -> Result<crate::SkillPreviewExecution, crate::SkillPreviewServiceError>;

    async fn read_skill_reference_for_session(
        &self,
        input: crate::ReadSkillReferenceRequest,
    ) -> Result<crate::SkillReferenceReadExecution, crate::SkillReferenceReadError>;

    async fn dynamic_skill_tool_availability(
        &self,
    ) -> anyhow::Result<std::collections::BTreeMap<String, zen_agent_domain::ToolAvailability>>
    {
        Ok(std::collections::BTreeMap::new())
    }
}

#[async_trait]
pub(crate) trait LearningTaskReader: Send + Sync {
    async fn get_learning_task(&self, task_id: &TaskId) -> Result<Option<TaskRecord>>;
    async fn get_learning_session_owner(
        &self,
        session_id: &SessionId,
    ) -> Result<Option<zen_agent_domain::UserId>>;
}

#[async_trait]
pub(crate) trait LearningMemoryEvidenceRecorder: Send + Sync {
    #[allow(clippy::too_many_arguments)]
    async fn record_learning_memory_evidence(
        &self,
        workspace_id: &str,
        source_text: &str,
        source_kind: MemoryEvidenceSourceKind,
        source_identity: String,
        source_session_id: Option<SessionId>,
        source_task_id: Option<TaskId>,
        source_goal_id: Option<String>,
        score: u8,
    ) -> Result<()>;
}

#[async_trait]
pub(crate) trait LearningGoalLinkRecorder: Send + Sync {
    async fn record_learning_intent_goal_link(&self, intent: &LearningIntent) -> Result<()>;
}

#[async_trait]
pub(crate) trait LearningTerminalProjectionPort: Send + Sync {
    async fn active_goal_for_terminal_projection(
        &self,
        session_id: &SessionId,
    ) -> Result<Option<StewardshipGoal>>;

    async fn record_terminal_projection_goal_link(
        &self,
        goal_id: StewardshipGoalId,
        kind: GoalMemoryLinkKind,
        source_id: String,
        source_description: String,
        dedupe_key: String,
        confidence: u8,
    ) -> Result<()>;
}

#[async_trait]
pub(crate) trait ReadinessSessionReader: Send + Sync {
    async fn resolve_readiness_session(
        &self,
        session_id: Option<&str>,
    ) -> Result<ReadinessSessionResolution>;
}

pub(crate) trait ReadinessProviderReader: Send + Sync {
    fn requested_tool_name(&self, prompt_text: Option<&str>) -> Option<String>;

    fn provider_readiness_input(
        &self,
        tool_prompt_requested: bool,
    ) -> (ProviderReadinessInput, bool);
}

#[async_trait]
pub(crate) trait ReadinessToolReader: Send + Sync {
    async fn inspect_tool_diagnostics(&self) -> Result<ToolDiagnosticsSnapshot>;

    fn inspect_tool_readiness_checks(
        &self,
        tool_diagnostics: &ToolDiagnosticsSnapshot,
        requested_tool_name: Option<String>,
    ) -> Vec<ReadinessCheckSnapshot>;

    async fn inspect_policy_sandbox_budget_readiness_check(
        &self,
        session_id: Option<&str>,
        requested_tool_name: Option<String>,
        tool_diagnostics: &ToolDiagnosticsSnapshot,
    ) -> Result<ReadinessCheckSnapshot>;
}

#[async_trait]
pub(crate) trait ReadinessExtensionReader: Send + Sync {
    async fn inspect_extension_readiness_checks(&self) -> Result<Vec<ReadinessCheckSnapshot>>;

    async fn inspect_static_external_readiness_checks(&self)
        -> Result<Vec<ReadinessCheckSnapshot>>;
}

#[async_trait]
pub(crate) trait ReadinessSkillReader: Send + Sync {
    async fn inspect_skill_readiness_with_resolution(
        &self,
        workspace_id: &str,
        skill_names: &[String],
    ) -> Result<(ReadinessCheckSnapshot, SkillAttachmentResolution)>;
}

#[async_trait]
pub(crate) trait ReadinessLearningReader: Send + Sync {
    async fn inspect_learning_readiness_checks(&self) -> Result<Vec<ReadinessCheckSnapshot>>;
}

#[async_trait]
pub(crate) trait ReadinessPromptContextReader: Send + Sync {
    async fn estimate_prompt_context_readiness_input(
        &self,
        session: Option<&SessionRecord>,
        workspace_id: &str,
        prompt_text: Option<&str>,
        skill_resolution: &SkillAttachmentResolution,
        frontier_policy: Option<zen_agent_domain::ResolvedFrontierRuntimePolicy>,
    ) -> Result<PromptContextReadinessInput>;

    fn inspect_prompt_context_readiness_check(
        &self,
        input: PromptContextReadinessInput,
    ) -> ReadinessCheckSnapshot;

    async fn inspect_llm_compaction_readiness_check(
        &self,
        session_id: Option<&SessionId>,
        provider_capable: bool,
    ) -> Result<ReadinessCheckSnapshot>;
}

pub(crate) struct ReadinessSessionResolution {
    pub session: Option<SessionRecord>,
    pub workspace_id: String,
    pub session_found: Option<bool>,
}

pub(crate) struct SessionDiagnosticsBaseInput {
    pub session: SessionRuntimeSnapshot,
    pub session_record: SessionRecord,
    pub all_runtime_events: Vec<RuntimeEventRecord>,
    pub runtime_events: Vec<RuntimeEventDeltaSnapshot>,
    pub latest_runtime_sequence_no: i64,
}

#[async_trait]
pub(crate) trait SessionDiagnosticsReader: Send + Sync {
    async fn read_session_diagnostics_base(
        &self,
        session_id: &str,
        after_sequence_no: i64,
        limit: usize,
    ) -> Result<SessionDiagnosticsBaseInput> {
        let _ = (session_id, after_sequence_no, limit);
        Err(anyhow::anyhow!(
            "session diagnostics base reader is not configured"
        ))
    }

    async fn inspect_session_diagnostics(
        &self,
        session_id: &str,
    ) -> Result<SessionDiagnosticsSnapshot> {
        let _ = session_id;
        Err(anyhow::anyhow!(
            "session diagnostics reader is not configured"
        ))
    }

    async fn read_session_runtime_events(
        &self,
        session_id: &SessionId,
    ) -> Result<Vec<RuntimeEventRecord>> {
        let _ = session_id;
        Err(anyhow::anyhow!(
            "session runtime event diagnostics reader is not configured"
        ))
    }

    async fn read_context_guard_state(
        &self,
        session_id: &SessionId,
    ) -> Result<Option<ContextGuardState>> {
        let _ = session_id;
        Ok(None)
    }
}

#[async_trait]
pub(crate) trait AggregatedDiagnosticsReader: Send + Sync {
    async fn inspect_aggregated_diagnostics_for_session(
        &self,
        session_id: String,
        limit: usize,
    ) -> Result<AggregatedDiagnosticsSnapshot>;

    async fn inspect_aggregated_diagnostics_for_goal(
        &self,
        goal_id: String,
        limit: usize,
    ) -> Result<AggregatedDiagnosticsSnapshot> {
        let _ = (goal_id, limit);
        Err(anyhow::anyhow!(
            "goal aggregated diagnostics are owned by DiagnosticsService"
        ))
    }

    async fn inspect_aggregated_diagnostics_for_channel(
        &self,
        channel_adapter_id: String,
        limit: usize,
    ) -> Result<AggregatedDiagnosticsSnapshot> {
        let _ = (channel_adapter_id, limit);
        Err(anyhow::anyhow!(
            "channel aggregated diagnostics are owned by DiagnosticsService"
        ))
    }
}

pub(crate) struct AggregatedChannelDiagnosticsInput {
    pub channel_adapter_id: String,
    pub latest_channel_delivery_state: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct SessionChannelDiagnosticsInput {
    pub latest_channel_adapter_id: Option<String>,
    pub latest_channel_thread_id: Option<String>,
    pub latest_channel_delivery_state: Option<String>,
    pub latest_channel_message_id: Option<String>,
    pub latest_channel_user_id: Option<String>,
    pub latest_channel_identity_binding_id: Option<String>,
    pub latest_channel_thread_binding_id: Option<String>,
    pub latest_channel_attachment_skipped_reason: Option<String>,
    pub latest_channel_ingress_diagnostic_id: Option<String>,
    pub latest_channel_source_event_id: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct SessionTaskDiagnosticsInput {
    pub latest_task: Option<TaskRuntimeSnapshot>,
    pub latest_approval: Option<ApprovalRequestSnapshot>,
    pub latest_background_job: Option<BackgroundJobSnapshot>,
}

#[async_trait]
pub(crate) trait TaskDiagnosticsReader: Send + Sync {
    async fn read_session_task_diagnostics(
        &self,
        latest_task_id: Option<&str>,
        latest_approval_request_id: Option<&str>,
        latest_background_job_id: Option<&str>,
    ) -> Result<SessionTaskDiagnosticsInput>;

    fn inspect_session_stuck_reason(
        &self,
        task_diagnostics: &SessionTaskDiagnosticsInput,
    ) -> Option<String>;
}

#[async_trait]
pub(crate) trait ToolDiagnosticsReader: Send + Sync {
    async fn read_session_budget_usage(&self, session_id: &str) -> Result<BudgetUsageAppSnapshot>;

    async fn inspect_tool_diagnostics(&self) -> Result<ToolDiagnosticsSnapshot>;

    async fn inspect_tool_diagnostics_with_mcp_evidence(
        &self,
        mcp_evidence: McpRuntimeDiagnosticsInput,
    ) -> Result<ToolDiagnosticsSnapshot>;

    async fn inspect_session_tool_ecosystem_diagnostics(
        &self,
        mcp_evidence: McpRuntimeDiagnosticsInput,
    ) -> Result<SessionToolEcosystemDiagnosticsInput>;
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct SessionToolEcosystemDiagnosticsInput {
    pub tool_diagnostics: Option<ToolDiagnosticsSnapshot>,
    pub local_ecosystem: Option<LocalEcosystemSnapshot>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct ToolCompactionDiagnostics {
    pub latest_rule_id: Option<String>,
    pub latest_original_bytes: Option<u32>,
    pub latest_compacted_bytes: Option<u32>,
    pub latest_reason: Option<String>,
    pub degraded_reason: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct PromptGuardDiagnostics {
    pub latest_verdict: Option<String>,
    pub latest_reason_code: Option<String>,
    pub degraded_reason: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct SessionProjectionDiagnosticsInput {
    pub latest_compression_summary: Option<String>,
    pub latest_checkpoint_id: Option<String>,
    pub latest_checkpoint_layer: Option<String>,
    pub latest_checkpoint_trigger_reason: Option<String>,
    pub latest_checkpoint_source_sequence_start: Option<i64>,
    pub latest_checkpoint_source_sequence_end: Option<i64>,
    pub latest_checkpoint_gap: Option<i64>,
    pub microcompact_available: bool,
    pub reactive_retry_available: bool,
    pub latest_retry_attempt_id: Option<String>,
    pub latest_retry_state: Option<String>,
    pub latest_retry_trigger_error: Option<String>,
    pub latest_retry_input_units_before: Option<u32>,
    pub latest_retry_input_units_after: Option<u32>,
    pub llm_compaction_policy_enabled: bool,
    pub llm_compaction_configured_mode: String,
    pub llm_compaction_active_mode: String,
    pub llm_compaction_breaker_state: String,
    pub llm_compaction_breaker_reason: Option<String>,
    pub llm_compaction_consecutive_failures: u32,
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
    pub llm_compaction_deterministic_fallback_available: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct SessionRuntimeEventDiagnosticsInput {
    pub latest_streaming_event_type: Option<String>,
    pub latest_thinking_delta_count: u32,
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
    pub memory_recall_state: Option<String>,
    pub memory_recall_count: Option<u32>,
    pub latest_memory_recall_summary: Option<String>,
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
    pub working_memory_state: Option<String>,
    pub working_memory_selected_count: Option<u32>,
    pub working_memory_rendered_chars: Option<u32>,
    pub working_memory_note: Option<String>,
    pub tool_rule_projection_state: Option<String>,
    pub tool_rule_projection_count: Option<u32>,
    pub tool_rule_projection_rendered_chars: Option<u32>,
    pub tool_rule_projection_truncated: Option<bool>,
    pub tool_rule_projection_note: Option<String>,
    pub profile_context_state: Option<String>,
    pub profile_context_count: Option<u32>,
    pub memory_write_state: Option<String>,
    pub recovery_projection_state: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct SessionProviderToolDiagnosticsInput {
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
    pub latest_tool_name: Option<String>,
    pub latest_tool_outcome: Option<String>,
    pub latest_tool_contract_kind: Option<String>,
    pub latest_tool_not_executed: Option<bool>,
    pub latest_tool_message: Option<String>,
    pub latest_failure_chain: Option<String>,
    pub latest_recovery_path: Option<String>,
    pub latest_replay_rebuild_source: Option<String>,
    pub latest_mcp_tool_invoke: Option<McpToolInvokeOutcomeSnapshot>,
}

#[async_trait]
pub(crate) trait PromptContextDiagnosticsReader: Send + Sync {
    async fn inspect_session_projection_diagnostics(
        &self,
        session_id: &SessionId,
        latest_runtime_sequence_no: Option<i64>,
        events: &[RuntimeEventRecord],
    ) -> Result<SessionProjectionDiagnosticsInput>;

    async fn inspect_tool_compaction_diagnostics(
        &self,
        events: &[RuntimeEventRecord],
    ) -> Result<ToolCompactionDiagnostics>;

    fn inspect_prompt_guard_diagnostics(
        &self,
        events: &[RuntimeEventRecord],
    ) -> PromptGuardDiagnostics;

    fn inspect_session_runtime_event_diagnostics(
        &self,
        events: &[RuntimeEventRecord],
    ) -> SessionRuntimeEventDiagnosticsInput;

    fn inspect_session_provider_tool_diagnostics(
        &self,
        events: &[RuntimeEventRecord],
        recovery_projection_state: Option<&str>,
        memory_recall_state: Option<&str>,
        memory_write_state: Option<&str>,
    ) -> SessionProviderToolDiagnosticsInput;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct MemoryEvidenceDiagnosticsProjection {
    pub chunk_count: u32,
    pub pending_review_count: u32,
    pub latest_chunk_id: Option<String>,
    pub latest_source_kind: Option<String>,
    pub latest_lifecycle_state: Option<String>,
    pub degraded_reason: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct SessionMemoryPromptDiagnosticsInput {
    pub prompt_summary_count: u32,
}

#[async_trait]
pub(crate) trait MemoryDiagnosticsReader: Send + Sync {
    async fn inspect_memory_operator_diagnostics(
        &self,
        workspace_id: &str,
        session_id: &SessionId,
    ) -> Result<MemoryOperatorDiagnosticsProjection>;

    async fn inspect_memory_evidence_diagnostics(
        &self,
        workspace_id: String,
        scope: MemoryEvidenceRetrievalScope,
        goal_id: Option<String>,
        session_id: Option<SessionId>,
    ) -> Result<MemoryEvidenceDiagnosticsProjection>;

    async fn inspect_session_memory_prompt_diagnostics(
        &self,
        session: &SessionRecord,
        active_goal_id: Option<StewardshipGoalId>,
        limit: usize,
    ) -> Result<SessionMemoryPromptDiagnosticsInput>;

    async fn inspect_memory_quality(&self, workspace_id: &str) -> Result<MemoryQualitySnapshot>;
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct LearningIntentDiagnostics {
    pub count: u32,
    pub pending_count: u32,
    pub latest_kind: Option<String>,
    pub latest_state: Option<String>,
    pub latest_route_target: Option<String>,
    pub degraded_reason: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct SessionLearningDiagnosticsInput {
    pub latest_experience_id: Option<String>,
    pub latest_experience_outcome: Option<String>,
    pub latest_experience_extraction_status: Option<String>,
    pub latest_experience_summary: Option<String>,
    pub latest_skill_candidate_id: Option<String>,
    pub latest_skill_candidate_state: Option<String>,
    pub latest_skill_candidate_risk_label: Option<String>,
    pub latest_skill_candidate_summary: Option<String>,
    pub learning_intent_count: u32,
    pub pending_learning_intent_count: u32,
    pub latest_learning_intent_kind: Option<String>,
    pub latest_learning_intent_state: Option<String>,
    pub latest_learning_route_target: Option<String>,
    pub learning_degraded_reason: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct SessionActiveSkillDiagnosticsInput {
    pub active_skill_version_count: u32,
    pub latest_active_skill_content_hash: Option<String>,
    pub latest_active_skill_filesystem_provenance_kind: Option<String>,
    pub latest_active_skill_filesystem_package_name: Option<String>,
    pub latest_active_skill_filesystem_package_path: Option<String>,
    pub latest_exported_skill_package_path: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct SessionSkillContextEventDiagnosticsInput {
    pub latest_active_skill_version_ids: Vec<String>,
    pub skill_context_state: Option<String>,
}

#[async_trait]
pub(crate) trait LearningDiagnosticsReader: Send + Sync {
    async fn inspect_learning_intent_diagnostics(
        &self,
        workspace_id: &str,
        limit: usize,
    ) -> Result<LearningIntentDiagnostics>;

    async fn inspect_session_learning_diagnostics(
        &self,
        session_id: &SessionId,
        workspace_id: &str,
        limit: usize,
    ) -> Result<SessionLearningDiagnosticsInput>;

    async fn inspect_session_active_skill_diagnostics(
        &self,
    ) -> Result<SessionActiveSkillDiagnosticsInput>;

    fn inspect_session_skill_context_event_diagnostics(
        &self,
        events: &[RuntimeEventRecord],
        active_skill_version_count: u32,
    ) -> SessionSkillContextEventDiagnosticsInput;
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct ScheduleIntentDiagnostics {
    pub count: u32,
    pub pending_count: u32,
    pub latest_id: Option<String>,
    pub latest_state: Option<String>,
    pub latest_next_due_at: Option<String>,
    pub degraded_reason: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct RecurringTriggerDiagnostics {
    pub count: u32,
    pub due_count: u32,
    pub latest_id: Option<String>,
    pub latest_next_due_at: Option<String>,
    pub latest_last_fired_at: Option<String>,
    pub latest_gate_policy: Option<String>,
    pub latest_gate_reason: Option<String>,
    pub degraded_reason: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct ScheduledAutomationDiagnostics {
    pub count: u32,
    pub latest_run_id: Option<String>,
    pub latest_state: Option<String>,
    pub latest_kind: Option<String>,
    pub latest_autonomy_decision_kind: Option<String>,
    pub latest_delivery_attempt_id: Option<String>,
    pub latest_tool_call_id: Option<String>,
    pub latest_approval_request_id: Option<String>,
    pub degraded_reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct AggregatedGoalDiagnosticsInput {
    pub workspace_id: String,
    pub session_id: Option<String>,
    pub follow_up_count: u32,
    pub ready_follow_up_count: u32,
    pub watch_trigger_count: u32,
    pub goal_memory_links: Vec<GoalMemoryLinkSnapshot>,
    pub latest_task_id: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct AggregatedSessionDiagnosticsInput {
    pub active_goal_id: Option<StewardshipGoalId>,
    pub follow_up_count: u32,
    pub ready_follow_up_count: u32,
    pub watch_trigger_count: u32,
    pub goal_memory_links: Vec<GoalMemoryLinkSnapshot>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct SessionMemorySourceOrderingDiagnosticsInput {
    pub active_goal_id: Option<StewardshipGoalId>,
    pub source_ordering: String,
}

#[async_trait]
pub(crate) trait StewardshipDiagnosticsReader: Send + Sync {
    async fn read_aggregated_session_diagnostics(
        &self,
        session_id: &SessionId,
        limit: usize,
    ) -> Result<AggregatedSessionDiagnosticsInput>;

    async fn read_aggregated_goal_diagnostics(
        &self,
        goal_id: &StewardshipGoalId,
        limit: usize,
    ) -> Result<AggregatedGoalDiagnosticsInput>;

    async fn inspect_session_memory_source_ordering(
        &self,
        session_id: &SessionId,
    ) -> Result<SessionMemorySourceOrderingDiagnosticsInput>;

    async fn inspect_schedule_intent_diagnostics_for_workspace(
        &self,
        workspace_id: &str,
        limit: usize,
    ) -> Result<ScheduleIntentDiagnostics>;

    async fn inspect_schedule_intent_diagnostics_for_goal(
        &self,
        goal_id: &StewardshipGoalId,
        limit: usize,
    ) -> Result<ScheduleIntentDiagnostics>;

    async fn inspect_recurring_trigger_diagnostics_for_goal(
        &self,
        goal_id: &StewardshipGoalId,
        limit: usize,
    ) -> Result<RecurringTriggerDiagnostics>;

    async fn inspect_scheduled_automation_diagnostics_for_goal(
        &self,
        goal_id: &StewardshipGoalId,
        limit: usize,
    ) -> Result<ScheduledAutomationDiagnostics>;
}

#[async_trait]
pub(crate) trait AutonomyDiagnosticsReader: Send + Sync {
    async fn inspect_latest_autonomy_decision_kind(
        &self,
        workspace_id: &str,
    ) -> Result<Option<String>>;
}

#[async_trait]
pub(crate) trait ChannelDiagnosticsReader: Send + Sync {
    async fn inspect_session_channel_diagnostics(
        &self,
        session_id: &SessionId,
        events: &[RuntimeEventRecord],
    ) -> Result<SessionChannelDiagnosticsInput>;

    async fn read_aggregated_channel_diagnostics(
        &self,
        channel_adapter_id: &str,
    ) -> Result<AggregatedChannelDiagnosticsInput>;
}

pub(crate) trait ExtensionDiagnosticsReader: Send + Sync {}

#[async_trait]
pub(crate) trait ToolDiagnosticsEvidenceReader: Send + Sync {
    async fn inspect_tool_diagnostics_evidence(
        &self,
        mcp_evidence: McpRuntimeDiagnosticsInput,
    ) -> Result<(
        McpRuntimeDiagnosticsInput,
        Vec<LocalExecutableSourceSnapshot>,
        Vec<ExecutableSourceLifecycleEvidence>,
    )>;
}

#[async_trait]
pub(crate) trait McpCatalogRegistryReader: Send + Sync {
    fn mcp_catalog_projection_enabled(&self) -> bool;

    async fn project_current_mcp_registry_tools(
        &self,
    ) -> Result<crate::mcp::catalog_projection::McpSnapshotRegistryProjection>;

    async fn trusted_stdio_configs(
        &self,
        _workspace: &zen_agent_domain::WorkspaceId,
    ) -> Result<Vec<(crate::mcp::operator::McpOperatorConfigInput, String)>> {
        Ok(vec![])
    }

    async fn trusted_remote_configs(
        &self,
        _workspace: &zen_agent_domain::WorkspaceId,
    ) -> Result<Vec<(crate::mcp::operator::McpOperatorConfigInput, String)>> {
        Ok(vec![])
    }

    async fn mcp_operator_config_for_runtime(
        &self,
        _server_id: &str,
    ) -> Result<Option<crate::mcp::operator::McpOperatorConfigInput>> {
        Ok(None)
    }

    async fn mcp_server_enabled_for_runtime(
        &self,
        config: &crate::mcp::operator::McpOperatorConfigInput,
    ) -> Result<bool>;

    async fn mcp_stdio_trust_policy_for_runtime(
        &self,
        _server_id: &str,
    ) -> Result<Option<zen_agent_domain::ExternalSourceTrustPolicy>> {
        Ok(None)
    }

    async fn record_approved_stdio_catalog_snapshot(
        &self,
        _config: &crate::mcp::operator::McpOperatorConfigInput,
        _raw_tools: Vec<zen_agent_ports::McpToolDescriptor>,
    ) -> Result<()> {
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ChannelSessionInterruptOutcome {
    pub lifecycle_state: String,
    pub changed: bool,
}

#[async_trait]
pub(crate) trait ChannelControlSessionPort: Send + Sync {
    async fn interrupt_channel_session(
        &self,
        session_id: &SessionId,
    ) -> Result<ChannelSessionInterruptOutcome>;
}

#[async_trait]
pub(crate) trait ChannelSessionResolver: Send + Sync {
    async fn resolve_channel_actor(
        &self,
        _identity: &zen_agent_domain::ExternalIdentity,
    ) -> Result<zen_agent_domain::ActorContext> {
        anyhow::bail!("team.channel.not_configured")
    }
    async fn create_channel_session_for_actor(
        &self,
        _actor: &zen_agent_domain::ActorContext,
    ) -> Result<SessionRecord> {
        anyhow::bail!("team.channel.not_configured")
    }
    async fn get_channel_session_for_actor(
        &self,
        actor: &zen_agent_domain::ActorContext,
        session_id: &SessionId,
    ) -> Result<Option<SessionRecord>> {
        let session = self.get_channel_session(session_id).await?;
        anyhow::ensure!(
            session
                .as_ref()
                .is_none_or(|session| session.owner_id == actor.user_id()),
            "team.channel.session_not_found"
        );
        Ok(session)
    }

    async fn create_channel_session(&self) -> Result<SessionRecord>;

    async fn get_channel_session(&self, session_id: &SessionId) -> Result<Option<SessionRecord>>;
}

#[async_trait]
pub(crate) trait ChannelTaskReader: Send + Sync {
    async fn get_channel_task(&self, task_id: &TaskId) -> Result<Option<TaskRecord>>;
    async fn latest_channel_task_for_session(
        &self,
        session_id: &SessionId,
    ) -> Result<Option<TaskRecord>>;
}

#[async_trait]
pub(crate) trait StewardshipSessionReader: Send + Sync {
    async fn create_stewardship_session(&self) -> Result<SessionRecord>;

    async fn get_stewardship_session(
        &self,
        session_id: &SessionId,
    ) -> Result<Option<SessionRecord>>;
}

#[async_trait]
pub(crate) trait StewardshipChannelReader: Send + Sync {
    async fn stewardship_channel_exists(&self, adapter_id: &str) -> Result<bool>;
}

#[async_trait]
pub(crate) trait StewardshipAutonomyReader: Send + Sync {
    async fn get_stewardship_autonomy_level(&self, workspace_id: &str) -> Result<AutonomyLevel>;
}

#[async_trait]
pub(crate) trait TaskCommands: Send + Sync {
    async fn create_prompt_task(
        &self,
        session: &SessionRecord,
        prompt_text: String,
        reserved_task_id: Option<TaskId>,
        turn_id: String,
        subagent_preset: Option<zen_agent_domain::SubagentPreset>,
    ) -> Result<TaskExecutionState>;

    async fn transition(&self, input: TaskTransitionInput) -> Result<TaskExecutionState>;

    async fn apply_task_transition(
        &self,
        task: TaskRecord,
        next: zen_agent_domain::TaskLifecycleState,
        reason: String,
    ) -> Result<TaskExecutionState>;

    async fn apply_runtime_transition(
        &self,
        session_id: &SessionId,
        task: TaskRecord,
        next: zen_agent_domain::TaskLifecycleState,
        reason: String,
        next_sequence_no: i64,
    ) -> Result<RuntimeTaskTransitionOutcome>;

    async fn mark_tool_requested(&self, task: TaskRecord) -> Result<TaskExecutionState>;

    async fn mark_tool_requested_with_runtime_event(
        &self,
        session_id: &SessionId,
        task: TaskRecord,
        next_sequence_no: i64,
    ) -> Result<RuntimeTaskTransitionOutcome>;

    async fn mark_tool_failed(
        &self,
        session_id: &SessionId,
        task: TaskRecord,
        reason: String,
        next_sequence_no: i64,
    ) -> Result<RuntimeTaskTransitionOutcome>;

    async fn mark_task_failed(
        &self,
        task: TaskRecord,
        reason: String,
    ) -> Result<TaskExecutionState>;
}

#[async_trait]
pub(crate) trait ApprovalCommands: Send + Sync {
    async fn request_policy_tool_approval(
        &self,
        input: PolicyToolApprovalRequest,
    ) -> Result<PolicyToolApprovalOutcome>;

    async fn request_scoped_process_approval(
        &self,
        input: crate::app::core_types::ScopedProcessApprovalRequest,
    ) -> Result<PolicyToolApprovalOutcome>;
}

#[async_trait]
pub(crate) trait ModelTurnGateway: Send + Sync {
    async fn load_prompt_context(
        &self,
        input: PromptContextSourceRequest,
    ) -> Result<PromptContextSourceData>;
}

#[async_trait]
pub(crate) trait ToolRuntime: Send + Sync {
    async fn visible_tools(&self, mode: PromptExecutionMode) -> Result<VisibleToolResolution>;

    async fn execute(&self, input: ExecuteToolCallInput) -> Result<ToolCallExecutionOutcome>;

    async fn execute_approved(
        &self,
        input: ApprovedToolContinuationInput,
    ) -> Result<RegisteredToolExecutionResult>;
}

#[async_trait]
pub(crate) trait PromptContextSources: Send + Sync {
    async fn load(&self, input: PromptContextSourceRequest) -> Result<PromptContextSourceData>;
}

#[async_trait]
pub(crate) trait PromptSubmitExecutor: ModelCallStartRuntimePort + Sync {
    fn ensure_research_workflow_available(&self) -> Result<()>;
    fn ensure_subagents_available(&self) -> Result<()>;
    fn ensure_parallel_research_available(&self) -> Result<()> {
        anyhow::bail!("subagent.disabled")
    }
    async fn start_parallel_research_root(
        &self,
        _session: &SessionRecord,
        _task: &TaskRecord,
    ) -> Result<()> {
        anyhow::bail!("subagent.research_unavailable")
    }
    async fn start_research_run(&self, session: &SessionRecord, task: &TaskRecord) -> Result<()>;

    fn register_foreground_turn(
        &self,
        session_id: &SessionId,
        turn_id: &str,
        task_id: &TaskId,
    ) -> Result<crate::session::cancellation::TurnExecutionContext>;

    fn abandon_foreground_turn(&self, context: &crate::session::cancellation::TurnExecutionContext);

    async fn bind_history_ingress(
        &self,
        context: &crate::session::cancellation::TurnExecutionContext,
        session: &SessionRecord,
        ingress: &crate::session::api::TrustedIngressContext,
    ) {
        context.bind_history_ingress(session, ingress).await;
    }

    async fn fail_prompt_continuation(
        &self,
        prepared: PreparedPromptSubmit,
        reason: &str,
    ) -> Result<()>;

    fn persist_foreground_terminal(
        &self,
        context: &crate::session::cancellation::TurnExecutionContext,
        last_sequence_no: u64,
    ) -> Result<()>;

    async fn apply_foreground_tool_failure(
        &self,
        failure: ToolCallFailureOutcome,
        turn_context: crate::session::cancellation::TurnExecutionContext,
        fallback_task: TaskRecord,
    ) -> Result<()>;

    async fn prepare_submit_session(
        &self,
        input: PreparedSubmitSessionInput,
    ) -> Result<PreparedSubmitSessionOutcome>;

    async fn resolve_submit_skill_attachments(
        &self,
        session: &SessionRecord,
        skill_names: &[String],
    ) -> Result<SkillAttachmentResolution>;

    async fn load_submit_prompt_context(
        &self,
        input: PreparedSubmitPromptContextInput,
    ) -> Result<PreparedSubmitPromptContextOutcome>;

    async fn create_submit_prompt_task(
        &self,
        session: &SessionRecord,
        prompt_text: String,
        reserved_task_id: Option<TaskId>,
        turn_id: String,
        subagent_preset: Option<zen_agent_domain::SubagentPreset>,
    ) -> Result<TaskRecord>;

    async fn evaluate_prepared_submit_guard(
        &self,
        input: PreparedPromptGuardInput,
    ) -> Result<PreparedPromptGuardOutcome>;

    async fn record_submit_user_prompt(&self, input: PreparedSubmitUserPromptInput) -> Result<i64>;

    async fn record_submit_evidence(
        &self,
        input: PreparedSubmitEvidenceInput,
    ) -> Result<PreparedSubmitEvidenceOutcome>;

    async fn record_submit_skill_context(
        &self,
        input: PreparedSubmitSkillContextInput,
    ) -> Result<i64>;

    async fn prepare_inline_submit_task(
        &self,
        input: TaskTransitionInput,
    ) -> Result<TaskExecutionState>;

    async fn register_background_prompt(
        &self,
        input: PreparedBackgroundPromptSubmit,
    ) -> Result<SubmitPromptResult>;

    async fn execute_tool_prompt(
        &self,
        input: PreparedInlinePromptSubmit,
        tool_prompt: crate::task::workflow::tool_calls::ParsedToolPrompt,
    ) -> Result<SubmitPromptResult>;

    async fn reject_retired_tool_alias(
        &self,
        input: PreparedInlinePromptSubmit,
    ) -> Result<SubmitPromptResult>;

    async fn request_prompt_approval(
        &self,
        input: PreparedInlinePromptSubmit,
        requested_action: String,
    ) -> Result<SubmitPromptResult>;

    async fn prepare_model_prompt(
        &self,
        input: PreparedInlinePromptSubmit,
    ) -> Result<PreparedModelPromptContext>;

    async fn emit_model_context_signal(
        &self,
        input: &PreparedModelPromptContext,
        next_sequence_no: &mut i64,
    ) -> Result<()>;

    async fn emit_knowledge_retrieval_signal(
        &self,
        input: &PreparedModelPromptContext,
        next_sequence_no: &mut i64,
    ) -> Result<()>;

    async fn abort_model_prompt_if_knowledge_blocked(
        &self,
        input: &PreparedModelPromptContext,
        next_sequence_no: &mut i64,
    ) -> Result<Option<SubmitPromptResult>>;

    async fn abort_model_prompt_if_context_exhausted(
        &self,
        input: &PreparedModelPromptContext,
        next_sequence_no: &mut i64,
    ) -> Result<Option<SubmitPromptResult>>;

    async fn append_inline_execution_started(
        &self,
        input: &PreparedModelPromptContext,
        next_sequence_no: &mut i64,
    ) -> Result<()>;

    async fn execute_tool_call(
        &self,
        input: ExecuteToolCallInput,
    ) -> Result<ToolCallExecutionOutcome>;

    async fn execute_approved_tool_call(
        &self,
        input: ApprovedToolContinuationInput,
    ) -> Result<RegisteredToolExecutionResult>;

    async fn observe_terminal_task(&self, task: &TaskRecord) -> Result<()>;

    async fn apply_recommended_tool_transition(
        &self,
        session_id: &SessionId,
        task: TaskRecord,
        recommendation: TaskTransitionRecommendation,
        next_sequence_no: i64,
    ) -> Result<RuntimeTaskTransitionOutcome>;

    async fn apply_tool_transition_intent(
        &self,
        intent: ToolTaskTransitionIntent,
    ) -> Result<TaskExecutionState>;

    async fn execute_model_completion_with_reactive_retry(
        &self,
        input: PreparedModelCompletionAttempt,
    ) -> Result<PreparedModelCompletionAttemptResult>;

    async fn continue_model_completion_after_attempt(
        &self,
        input: PreparedModelCompletionContinuation,
    ) -> Result<SubmitPromptResult>;
}

#[async_trait]
pub(crate) trait RuntimeSideEffects: Send + Sync {
    async fn on_user_prompt_submitted(&self);

    async fn on_compaction_checkpoint(&self);

    async fn on_pre_tool_use(&self);

    async fn on_post_tool_use(&self);

    async fn on_assistant_turn_completed(&self);

    async fn on_prompt_completed(&self);
}

#[async_trait]
pub(crate) trait CoreRuntimeObservers: Send + Sync {
    async fn user_prompt_submitted(&self);

    async fn assistant_turn_completed(&self);

    async fn post_tool_use(&self);

    async fn compaction_checkpoint(&self);

    async fn task_terminal(&self, task: &TaskRecord) -> Result<()>;
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::{
        ApprovalCommands, CoreRuntimeObservers, ModelTurnGateway, PromptContextSources,
        RuntimeEventJournal, RuntimeSideEffects, SessionRuntimeReader, TaskCommands, ToolRuntime,
    };

    #[test]
    fn core_runtime_contracts_are_object_safe() {
        fn accepts_contracts(
            _journal: Option<Arc<dyn RuntimeEventJournal>>,
            _sessions: Option<Arc<dyn SessionRuntimeReader>>,
            _task_commands: Option<Arc<dyn TaskCommands>>,
            _approval_commands: Option<Arc<dyn ApprovalCommands>>,
            _turns: Option<Arc<dyn ModelTurnGateway>>,
            _tools: Option<Arc<dyn ToolRuntime>>,
            _context: Option<Arc<dyn PromptContextSources>>,
            _side_effects: Option<Arc<dyn RuntimeSideEffects>>,
            _observers: Option<Arc<dyn CoreRuntimeObservers>>,
        ) {
        }

        accepts_contracts(None, None, None, None, None, None, None, None, None);
    }
}

#[cfg(test)]
mod channel_control_contract_tests {
    use super::{ChannelControlSessionPort, ChannelSessionInterruptOutcome};
    use anyhow::Result;
    use async_trait::async_trait;
    use uuid::Uuid;
    use zen_agent_domain::SessionId;

    struct StubControlSessions;

    #[async_trait]
    impl ChannelControlSessionPort for StubControlSessions {
        async fn interrupt_channel_session(
            &self,
            _session_id: &SessionId,
        ) -> Result<ChannelSessionInterruptOutcome> {
            Ok(ChannelSessionInterruptOutcome {
                lifecycle_state: "INTERRUPTED".to_owned(),
                changed: false,
            })
        }
    }

    #[tokio::test]
    async fn channel_control_session_port_shape_is_focused() -> Result<()> {
        let outcome = StubControlSessions
            .interrupt_channel_session(&SessionId(Uuid::new_v4()))
            .await?;
        assert_eq!(outcome.lifecycle_state, "INTERRUPTED");
        assert!(!outcome.changed);
        Ok(())
    }
}
