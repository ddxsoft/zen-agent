use std::sync::Arc;

use crate::app::contracts::{
    AggregatedDiagnosticsReader, AutonomyDiagnosticsReader, ChannelDiagnosticsReader,
    ExtensionDiagnosticsReader, LearningDiagnosticsReader, LearningIntentDiagnostics,
    MemoryDiagnosticsReader, MemoryEvidenceDiagnosticsProjection, PromptContextDiagnosticsReader,
    RecurringTriggerDiagnostics, ScheduledAutomationDiagnostics,
    SessionActiveSkillDiagnosticsInput, SessionChannelDiagnosticsInput,
    SessionDiagnosticsBaseInput, SessionDiagnosticsReader, SessionLearningDiagnosticsInput,
    SessionMemoryPromptDiagnosticsInput, SessionMemorySourceOrderingDiagnosticsInput,
    SessionProjectionDiagnosticsInput, SessionProviderToolDiagnosticsInput,
    SessionRuntimeEventDiagnosticsInput, SessionSkillContextEventDiagnosticsInput,
    SessionTaskDiagnosticsInput, SessionToolEcosystemDiagnosticsInput,
    StewardshipDiagnosticsReader, TaskDiagnosticsReader, ToolCompactionDiagnostics,
    ToolDiagnosticsReader,
};
use crate::mcp::diagnostics::McpRuntimeDiagnosticsInput;
use crate::memory::diagnostics::{
    MemoryDepositionDiagnosticsSnapshot, MemoryOperatorDiagnosticsProjection,
};
use crate::session::snapshot::{
    build_context_stats_snapshot, resolve_latest_context_control_evidence, BudgetUsageAppSnapshot,
    SessionDiagnosticsSnapshot,
};
use crate::stewardship::{
    api::AggregatedDiagnosticsRequest, snapshot::AggregatedDiagnosticsSnapshot,
};
use crate::task::diagnostics::latest_draft_follow_up_resume;
use crate::task::snapshot::ToolDiagnosticsSnapshot;
use uuid::Uuid;
use zen_agent_domain::{
    ContextSignalEmittedPayload, MemoryEvidenceRetrievalScope, RuntimeEventKind,
    RuntimeEventRecord, SessionId, SessionRecord, StewardshipGoalId,
};

#[derive(Clone)]
pub(crate) struct DiagnosticsServiceDeps {
    pub team_enforced: bool,
    pub session_reader: Arc<dyn SessionDiagnosticsReader>,
    pub task_reader: Arc<dyn TaskDiagnosticsReader>,
    pub tool_reader: Arc<dyn ToolDiagnosticsReader>,
    pub memory_reader: Arc<dyn MemoryDiagnosticsReader>,
    pub learning_reader: Arc<dyn LearningDiagnosticsReader>,
    pub channel_reader: Arc<dyn ChannelDiagnosticsReader>,
    #[allow(dead_code)]
    pub extension_reader: Arc<dyn ExtensionDiagnosticsReader>,
    pub prompt_context_reader: Arc<dyn PromptContextDiagnosticsReader>,
    pub stewardship_reader: Arc<dyn StewardshipDiagnosticsReader>,
    pub autonomy_reader: Arc<dyn AutonomyDiagnosticsReader>,
}

#[derive(Clone)]
pub(crate) struct DiagnosticsService {
    deps: DiagnosticsServiceDeps,
}

impl DiagnosticsService {
    pub(crate) fn new(deps: DiagnosticsServiceDeps) -> Self {
        Self { deps }
    }

    pub(crate) const fn service_name(&self) -> &'static str {
        "diagnostics"
    }

    pub(crate) async fn inspect_tool_diagnostics(&self) -> anyhow::Result<ToolDiagnosticsSnapshot> {
        self.deps.tool_reader.inspect_tool_diagnostics().await
    }

    pub(crate) async fn inspect_tool_diagnostics_with_mcp_evidence(
        &self,
        mcp_evidence: McpRuntimeDiagnosticsInput,
    ) -> anyhow::Result<ToolDiagnosticsSnapshot> {
        self.deps
            .tool_reader
            .inspect_tool_diagnostics_with_mcp_evidence(mcp_evidence)
            .await
    }

    pub(crate) async fn inspect_session_diagnostics(
        &self,
        session_id: &str,
    ) -> anyhow::Result<SessionDiagnosticsSnapshot> {
        self.inspect_session(session_id, 0, 50).await
    }

    pub(crate) async fn inspect_session(
        &self,
        session_id: &str,
        after_sequence_no: i64,
        limit: usize,
    ) -> anyhow::Result<SessionDiagnosticsSnapshot> {
        let session_id_value = SessionId(Uuid::parse_str(session_id)?);
        let SessionDiagnosticsBaseInput {
            session,
            session_record,
            all_runtime_events,
            runtime_events,
            latest_runtime_sequence_no,
        } = self
            .read_session_diagnostics_base(session_id, after_sequence_no, limit)
            .await?;
        let task_diagnostics = self
            .read_session_task_diagnostics(
                session.latest_task_id.as_deref(),
                session.latest_approval_request_id.as_deref(),
                session.latest_background_job_id.as_deref(),
            )
            .await?;
        let budget_usage = self.read_session_budget_usage(session_id).await?;
        let runtime_event_diagnostics =
            self.inspect_session_runtime_event_diagnostics(&all_runtime_events);
        let latest_context_stats_payload = latest_context_signal_payload(&all_runtime_events);
        let context_guard_state = self
            .deps
            .session_reader
            .read_context_guard_state(&session_id_value)
            .await?;
        let context_stats = build_context_stats_snapshot(
            latest_context_stats_payload.as_ref(),
            context_guard_state.as_ref(),
        );
        let context_evidence = resolve_latest_context_control_evidence(&all_runtime_events);
        let provider_tool_diagnostics = self.inspect_session_provider_tool_diagnostics(
            &all_runtime_events,
            runtime_event_diagnostics
                .recovery_projection_state
                .as_deref(),
            runtime_event_diagnostics.memory_recall_state.as_deref(),
            runtime_event_diagnostics.memory_write_state.as_deref(),
        );
        let tool_compaction_diagnostics = self
            .inspect_tool_compaction_diagnostics(&all_runtime_events)
            .await
            .unwrap_or_else(|error| ToolCompactionDiagnostics {
                degraded_reason: Some(format!("tool_compaction_diagnostics_failed: {error}")),
                ..ToolCompactionDiagnostics::default()
            });
        let memory_evidence_diagnostics = self
            .inspect_memory_evidence_diagnostics(
                session.workspace_id.clone(),
                MemoryEvidenceRetrievalScope::Session,
                None,
                Some(session_id_value.clone()),
            )
            .await?;
        let memory_source_ordering = self
            .inspect_session_memory_source_ordering(&session_id_value)
            .await?;
        let memory_prompt_diagnostics = self
            .inspect_session_memory_prompt_diagnostics(
                &session_record,
                memory_source_ordering.active_goal_id.clone(),
                8,
            )
            .await?;
        let memory_operator_diagnostics = self
            .deps
            .memory_reader
            .inspect_memory_operator_diagnostics(&session.workspace_id, &session_id_value)
            .await
            .unwrap_or_else(|_| MemoryOperatorDiagnosticsProjection {
                deposition: MemoryDepositionDiagnosticsSnapshot::diagnostics_unavailable(),
                recall_tool: None,
            });
        let projection_diagnostics = self
            .inspect_session_projection_diagnostics(
                &session_id_value,
                Some(latest_runtime_sequence_no),
                &all_runtime_events,
            )
            .await?;
        let active_skill_diagnostics = self.inspect_session_active_skill_diagnostics().await?;
        let skill_context_event_diagnostics = self.inspect_session_skill_context_event_diagnostics(
            &all_runtime_events,
            active_skill_diagnostics.active_skill_version_count,
        );
        let latest_stuck_reason = self.inspect_session_stuck_reason(&task_diagnostics);
        let SessionTaskDiagnosticsInput {
            mut latest_task,
            latest_approval,
            mut latest_background_job,
        } = task_diagnostics;
        if let Some(task) = &mut latest_task {
            task.input_text = "[redacted]".to_owned();
        }
        if let Some(job) = &mut latest_background_job {
            job.payload_json = "{}".to_owned();
            job.output_json = None;
        }
        let learning_diagnostics = self
            .inspect_session_learning_diagnostics(&session_id_value, &session.workspace_id, 100)
            .await?;
        let channel_diagnostics = self
            .inspect_session_channel_diagnostics_with_events(&session_id_value, &all_runtime_events)
            .await?;
        let SessionToolEcosystemDiagnosticsInput {
            tool_diagnostics,
            local_ecosystem,
        } = self
            .inspect_session_tool_ecosystem_diagnostics(McpRuntimeDiagnosticsInput {
                latest_tool_invoke: provider_tool_diagnostics.latest_mcp_tool_invoke.clone(),
                ..McpRuntimeDiagnosticsInput::default()
            })
            .await
            .unwrap_or_default();

        Ok(SessionDiagnosticsSnapshot {
            session,
            latest_task,
            latest_approval,
            latest_background_job,
            tool_diagnostics,
            local_ecosystem,
            budget_usage,
            runtime_events,
            latest_runtime_sequence_no,
            latest_streaming_event_type: runtime_event_diagnostics.latest_streaming_event_type,
            latest_thinking_delta_count: Some(
                runtime_event_diagnostics.latest_thinking_delta_count,
            ),
            latest_thinking_event_summary: runtime_event_diagnostics.latest_thinking_event_summary,
            latest_provider_usage_summary: runtime_event_diagnostics.latest_provider_usage_summary,
            latest_provider_cost_summary: runtime_event_diagnostics.latest_provider_cost_summary,
            latest_context_pressure_state: runtime_event_diagnostics.latest_context_pressure_state,
            latest_context_used_units: runtime_event_diagnostics.latest_context_used_units,
            latest_context_current_estimated_input_units: runtime_event_diagnostics
                .latest_context_current_estimated_input_units,
            latest_context_estimator_revision: runtime_event_diagnostics
                .latest_context_estimator_revision,
            latest_context_budget_envelope: runtime_event_diagnostics
                .latest_context_budget_envelope,
            latest_context_max_units: runtime_event_diagnostics.latest_context_max_units,
            latest_context_pressure_source: runtime_event_diagnostics
                .latest_context_pressure_source,
            latest_context_calibration_source: runtime_event_diagnostics
                .latest_context_calibration_source,
            latest_context_degraded_reason: runtime_event_diagnostics
                .latest_context_degraded_reason,
            context_control_evidence_v2: context_evidence
                .as_ref()
                .filter(|evidence| evidence.degraded_reason.is_none())
                .map(|evidence| evidence.evidence.clone()),
            context_evidence_authority_source: context_evidence
                .as_ref()
                .map(|evidence| evidence.source),
            context_evidence_conflicts: context_evidence
                .as_ref()
                .map(|evidence| evidence.conflicts.clone())
                .unwrap_or_default(),
            context_evidence_degraded_reason: context_evidence
                .as_ref()
                .and_then(|evidence| evidence.degraded_reason),
            context_stats,
            memory_recall_state: runtime_event_diagnostics.memory_recall_state,
            memory_recall_count: runtime_event_diagnostics.memory_recall_count,
            latest_memory_recall_summary: runtime_event_diagnostics.latest_memory_recall_summary,
            memory_recall_citations: runtime_event_diagnostics.memory_recall_citations,
            memory_recall_adapter_path: runtime_event_diagnostics.memory_recall_adapter_path,
            memory_recall_candidate_count: runtime_event_diagnostics.memory_recall_candidate_count,
            memory_recall_scored_count: runtime_event_diagnostics.memory_recall_scored_count,
            memory_recall_post_min_score_count: runtime_event_diagnostics
                .memory_recall_post_min_score_count,
            memory_recall_selected_count: runtime_event_diagnostics.memory_recall_selected_count,
            memory_recall_zero_match_bucket: runtime_event_diagnostics
                .memory_recall_zero_match_bucket,
            memory_recall_degraded_reason: runtime_event_diagnostics.memory_recall_degraded_reason,
            memory_recall_top_result_breakdown: runtime_event_diagnostics
                .memory_recall_top_result_breakdown,
            memory_recall_vector_readiness_state: runtime_event_diagnostics
                .memory_recall_vector_readiness_state,
            memory_recall_vector_policy_state: runtime_event_diagnostics
                .memory_recall_vector_policy_state,
            memory_recall_vector_degraded_reason: runtime_event_diagnostics
                .memory_recall_vector_degraded_reason,
            memory_recall_vector_candidate_count: runtime_event_diagnostics
                .memory_recall_vector_candidate_count,
            memory_recall_hybrid_selected_count: runtime_event_diagnostics
                .memory_recall_hybrid_selected_count,
            memory_recall_index_state: runtime_event_diagnostics.memory_recall_index_state,
            working_memory_state: runtime_event_diagnostics.working_memory_state,
            working_memory_selected_count: runtime_event_diagnostics.working_memory_selected_count,
            working_memory_rendered_chars: runtime_event_diagnostics.working_memory_rendered_chars,
            working_memory_note: runtime_event_diagnostics.working_memory_note,
            tool_rule_projection_state: runtime_event_diagnostics.tool_rule_projection_state,
            tool_rule_projection_count: runtime_event_diagnostics.tool_rule_projection_count,
            tool_rule_projection_rendered_chars: runtime_event_diagnostics
                .tool_rule_projection_rendered_chars,
            tool_rule_projection_truncated: runtime_event_diagnostics
                .tool_rule_projection_truncated,
            tool_rule_projection_note: runtime_event_diagnostics.tool_rule_projection_note,
            memory_deposition: Some(memory_operator_diagnostics.deposition),
            memory_recall_tool: memory_operator_diagnostics.recall_tool,
            profile_context_state: runtime_event_diagnostics.profile_context_state,
            profile_context_count: runtime_event_diagnostics.profile_context_count,
            active_skill_version_count: Some(active_skill_diagnostics.active_skill_version_count),
            latest_active_skill_version_ids: skill_context_event_diagnostics
                .latest_active_skill_version_ids,
            latest_active_skill_content_hash: active_skill_diagnostics
                .latest_active_skill_content_hash,
            latest_active_skill_filesystem_provenance_kind: active_skill_diagnostics
                .latest_active_skill_filesystem_provenance_kind,
            latest_active_skill_filesystem_package_name: active_skill_diagnostics
                .latest_active_skill_filesystem_package_name,
            latest_active_skill_filesystem_package_path: active_skill_diagnostics
                .latest_active_skill_filesystem_package_path,
            latest_exported_skill_package_path: active_skill_diagnostics
                .latest_exported_skill_package_path,
            skill_context_state: skill_context_event_diagnostics.skill_context_state,
            memory_write_state: runtime_event_diagnostics.memory_write_state,
            recovery_projection_state: runtime_event_diagnostics.recovery_projection_state,
            latest_compression_summary: projection_diagnostics.latest_compression_summary,
            latest_checkpoint_id: projection_diagnostics.latest_checkpoint_id,
            latest_checkpoint_layer: projection_diagnostics.latest_checkpoint_layer,
            latest_checkpoint_trigger_reason: projection_diagnostics
                .latest_checkpoint_trigger_reason,
            latest_checkpoint_source_sequence_start: projection_diagnostics
                .latest_checkpoint_source_sequence_start,
            latest_checkpoint_source_sequence_end: projection_diagnostics
                .latest_checkpoint_source_sequence_end,
            latest_checkpoint_gap: projection_diagnostics.latest_checkpoint_gap,
            microcompact_available: Some(projection_diagnostics.microcompact_available),
            reactive_retry_available: Some(projection_diagnostics.reactive_retry_available),
            latest_retry_attempt_id: projection_diagnostics.latest_retry_attempt_id,
            latest_retry_state: projection_diagnostics.latest_retry_state,
            latest_retry_trigger_error: projection_diagnostics.latest_retry_trigger_error,
            latest_retry_input_units_before: projection_diagnostics.latest_retry_input_units_before,
            latest_retry_input_units_after: projection_diagnostics.latest_retry_input_units_after,
            llm_compaction_policy_enabled: Some(
                projection_diagnostics.llm_compaction_policy_enabled,
            ),
            llm_compaction_configured_mode: Some(
                projection_diagnostics.llm_compaction_configured_mode,
            ),
            llm_compaction_active_mode: Some(projection_diagnostics.llm_compaction_active_mode),
            llm_compaction_breaker_state: Some(projection_diagnostics.llm_compaction_breaker_state),
            llm_compaction_breaker_reason: projection_diagnostics.llm_compaction_breaker_reason,
            llm_compaction_consecutive_failures: Some(
                projection_diagnostics.llm_compaction_consecutive_failures,
            ),
            latest_llm_compaction_attempt_id: projection_diagnostics
                .latest_llm_compaction_attempt_id,
            latest_llm_compaction_attempt_layer: projection_diagnostics
                .latest_llm_compaction_attempt_layer,
            latest_llm_compaction_attempt_state: projection_diagnostics
                .latest_llm_compaction_attempt_state,
            latest_llm_compaction_provider: projection_diagnostics.latest_llm_compaction_provider,
            latest_llm_compaction_model: projection_diagnostics.latest_llm_compaction_model,
            latest_llm_compaction_input_units: projection_diagnostics
                .latest_llm_compaction_input_units,
            latest_llm_compaction_output_units: projection_diagnostics
                .latest_llm_compaction_output_units,
            latest_llm_compaction_fallback_reason: projection_diagnostics
                .latest_llm_compaction_fallback_reason,
            latest_llm_compaction_validation_failure: projection_diagnostics
                .latest_llm_compaction_validation_failure,
            latest_llm_compaction_cost_micros: projection_diagnostics
                .latest_llm_compaction_cost_micros,
            llm_compaction_deterministic_fallback_available: Some(
                projection_diagnostics.llm_compaction_deterministic_fallback_available,
            ),
            latest_provider_error_category: provider_tool_diagnostics
                .latest_provider_error_category,
            latest_provider_error_message: provider_tool_diagnostics.latest_provider_error_message,
            latest_provider_error_provider: provider_tool_diagnostics
                .latest_provider_error_provider,
            latest_provider_error_model: provider_tool_diagnostics.latest_provider_error_model,
            latest_provider_error_note: provider_tool_diagnostics.latest_provider_error_note,
            active_provider: provider_tool_diagnostics.active_provider,
            active_model: provider_tool_diagnostics.active_model,
            active_streaming_state: provider_tool_diagnostics.active_streaming_state,
            active_streaming_unsupported_reason: provider_tool_diagnostics
                .active_streaming_unsupported_reason,
            active_tool_calls_state: provider_tool_diagnostics.active_tool_calls_state,
            active_tool_calls_unsupported_reason: provider_tool_diagnostics
                .active_tool_calls_unsupported_reason,
            active_max_context_units: provider_tool_diagnostics.active_max_context_units,
            context_request_source: provider_tool_diagnostics.context_request_source,
            context_policy_source: provider_tool_diagnostics.context_policy_source,
            context_policy_normalization_reason: provider_tool_diagnostics
                .context_policy_normalization_reason,
            global_planner_selected_candidate_count: provider_tool_diagnostics
                .global_planner_selected_candidate_count,
            global_planner_dropped_candidate_count: provider_tool_diagnostics
                .global_planner_dropped_candidate_count,
            global_planner_planning_latency_micros: provider_tool_diagnostics
                .global_planner_planning_latency_micros,
            latest_policy_tool_category: provider_tool_diagnostics.latest_policy_tool_category,
            latest_policy_tool_scope: provider_tool_diagnostics.latest_policy_tool_scope,
            latest_policy_tool_permission_level: provider_tool_diagnostics
                .latest_policy_tool_permission_level,
            latest_policy_tool_toolset: provider_tool_diagnostics.latest_policy_tool_toolset,
            latest_policy_tool_source: provider_tool_diagnostics.latest_policy_tool_source,
            latest_policy_tool_availability: provider_tool_diagnostics
                .latest_policy_tool_availability,
            latest_policy_requires_approval_hint: provider_tool_diagnostics
                .latest_policy_requires_approval_hint,
            latest_sandbox_required_capabilities: provider_tool_diagnostics
                .latest_sandbox_required_capabilities,
            latest_sandbox_tool_permission_level: provider_tool_diagnostics
                .latest_sandbox_tool_permission_level,
            latest_sandbox_tool_toolset: provider_tool_diagnostics.latest_sandbox_tool_toolset,
            latest_budget_tool_toolset: provider_tool_diagnostics.latest_budget_tool_toolset,
            latest_budget_tool_source: provider_tool_diagnostics.latest_budget_tool_source,
            latest_budget_default_compaction_rule: provider_tool_diagnostics
                .latest_budget_default_compaction_rule,
            latest_tool_compaction_rule_id: tool_compaction_diagnostics.latest_rule_id,
            latest_tool_compaction_original_bytes: tool_compaction_diagnostics
                .latest_original_bytes,
            latest_tool_compaction_compacted_bytes: tool_compaction_diagnostics
                .latest_compacted_bytes,
            latest_tool_compaction_reason: tool_compaction_diagnostics.latest_reason,
            latest_tool_name: provider_tool_diagnostics.latest_tool_name,
            latest_tool_outcome: provider_tool_diagnostics.latest_tool_outcome,
            latest_tool_contract_kind: provider_tool_diagnostics.latest_tool_contract_kind,
            latest_tool_not_executed: provider_tool_diagnostics.latest_tool_not_executed,
            latest_tool_message: provider_tool_diagnostics.latest_tool_message,
            latest_failure_chain: provider_tool_diagnostics.latest_failure_chain,
            latest_stuck_reason,
            latest_recovery_path: provider_tool_diagnostics.latest_recovery_path,
            latest_replay_rebuild_source: provider_tool_diagnostics.latest_replay_rebuild_source,
            latest_experience_id: learning_diagnostics.latest_experience_id,
            latest_experience_outcome: learning_diagnostics.latest_experience_outcome,
            latest_experience_extraction_status: learning_diagnostics
                .latest_experience_extraction_status,
            latest_experience_summary: learning_diagnostics.latest_experience_summary,
            latest_skill_candidate_id: learning_diagnostics.latest_skill_candidate_id,
            latest_skill_candidate_state: learning_diagnostics.latest_skill_candidate_state,
            latest_skill_candidate_risk_label: learning_diagnostics
                .latest_skill_candidate_risk_label,
            latest_skill_candidate_summary: learning_diagnostics.latest_skill_candidate_summary,
            learning_intent_count: Some(learning_diagnostics.learning_intent_count),
            pending_learning_intent_count: Some(learning_diagnostics.pending_learning_intent_count),
            latest_learning_intent_kind: learning_diagnostics.latest_learning_intent_kind,
            latest_learning_intent_state: learning_diagnostics.latest_learning_intent_state,
            latest_learning_route_target: learning_diagnostics.latest_learning_route_target,
            learning_degraded_reason: learning_diagnostics.learning_degraded_reason,
            memory_evidence_chunk_count: Some(memory_evidence_diagnostics.chunk_count),
            memory_evidence_pending_review_count: Some(
                memory_evidence_diagnostics.pending_review_count,
            ),
            latest_memory_evidence_chunk_id: memory_evidence_diagnostics.latest_chunk_id,
            latest_memory_evidence_source_kind: memory_evidence_diagnostics.latest_source_kind,
            latest_memory_evidence_lifecycle_state: memory_evidence_diagnostics
                .latest_lifecycle_state,
            memory_evidence_prompt_summary_count: Some(
                memory_prompt_diagnostics.prompt_summary_count,
            ),
            memory_evidence_source_ordering: Some(memory_source_ordering.source_ordering),
            memory_evidence_degraded_reason: memory_evidence_diagnostics.degraded_reason,
            latest_channel_message_id: channel_diagnostics.latest_channel_message_id,
            latest_channel_user_id: channel_diagnostics.latest_channel_user_id,
            latest_channel_identity_binding_id: channel_diagnostics
                .latest_channel_identity_binding_id,
            latest_channel_thread_binding_id: channel_diagnostics.latest_channel_thread_binding_id,
            latest_channel_attachment_skipped_reason: channel_diagnostics
                .latest_channel_attachment_skipped_reason,
            latest_channel_ingress_diagnostic_id: channel_diagnostics
                .latest_channel_ingress_diagnostic_id,
            latest_channel_source_event_id: channel_diagnostics.latest_channel_source_event_id,
            latest_channel_adapter_id: channel_diagnostics.latest_channel_adapter_id,
            latest_channel_thread_id: channel_diagnostics.latest_channel_thread_id,
            latest_channel_delivery_state: channel_diagnostics.latest_channel_delivery_state,
        })
    }

    pub(crate) async fn inspect_aggregated_diagnostics<R>(
        &self,
        reader: &R,
        request: AggregatedDiagnosticsRequest,
    ) -> anyhow::Result<AggregatedDiagnosticsSnapshot>
    where
        R: AggregatedDiagnosticsReader + SessionDiagnosticsReader + ?Sized,
    {
        let scope_count = request
            .session_id
            .iter()
            .filter(|value| !value.is_empty())
            .count()
            + request
                .goal_id
                .iter()
                .filter(|value| !value.is_empty())
                .count()
            + request
                .channel_adapter_id
                .iter()
                .filter(|value| !value.is_empty())
                .count();
        if scope_count != 1 {
            return Err(anyhow::anyhow!(
                "exactly one of session_id, goal_id, or channel_adapter_id is required"
            ));
        }

        let limit = request.limit.clamp(1, 100);
        if let Some(session_id) = request.session_id.filter(|value| !value.is_empty()) {
            return self
                .inspect_aggregated_session_diagnostics(reader, session_id, limit)
                .await;
        }
        if let Some(goal_id) = request.goal_id.filter(|value| !value.is_empty()) {
            return self
                .inspect_aggregated_goal_diagnostics(goal_id, limit)
                .await;
        }

        let channel_adapter_id = request
            .channel_adapter_id
            .filter(|value| !value.is_empty())
            .expect("validated channel scope");
        let _ = (reader, limit);
        self.inspect_aggregated_channel_diagnostics(channel_adapter_id)
            .await
    }

    async fn inspect_aggregated_session_diagnostics<R>(
        &self,
        reader: &R,
        session_id: String,
        limit: usize,
    ) -> anyhow::Result<AggregatedDiagnosticsSnapshot>
    where
        R: SessionDiagnosticsReader + ?Sized,
    {
        let diagnostics = reader.inspect_session_diagnostics(&session_id).await?;
        let session_id_value = SessionId(Uuid::parse_str(&session_id)?);
        let session_diagnostics = self
            .deps
            .stewardship_reader
            .read_aggregated_session_diagnostics(&session_id_value, limit)
            .await?;
        let all_runtime_events = self
            .deps
            .session_reader
            .read_session_runtime_events(&session_id_value)
            .await?;
        let latest_draft = latest_draft_follow_up_resume(&all_runtime_events, None);
        let latest_autonomy_decision_kind = self
            .deps
            .autonomy_reader
            .inspect_latest_autonomy_decision_kind(&diagnostics.session.workspace_id)
            .await
            .ok()
            .flatten();
        let memory_evidence_diagnostics = self
            .deps
            .memory_reader
            .inspect_memory_evidence_diagnostics(
                diagnostics.session.workspace_id.clone(),
                MemoryEvidenceRetrievalScope::Session,
                None,
                Some(session_id_value),
            )
            .await?;
        let schedule_intent_diagnostics = match session_diagnostics.active_goal_id.as_ref() {
            Some(goal_id) => {
                self.deps
                    .stewardship_reader
                    .inspect_schedule_intent_diagnostics_for_goal(goal_id, limit)
                    .await?
            }
            None => {
                self.deps
                    .stewardship_reader
                    .inspect_schedule_intent_diagnostics_for_workspace(
                        &diagnostics.session.workspace_id,
                        limit,
                    )
                    .await?
            }
        };
        let recurring_trigger_diagnostics = match session_diagnostics.active_goal_id.as_ref() {
            Some(goal_id) => {
                self.deps
                    .stewardship_reader
                    .inspect_recurring_trigger_diagnostics_for_goal(goal_id, limit)
                    .await?
            }
            None => RecurringTriggerDiagnostics::default(),
        };
        let scheduled_automation_diagnostics = match session_diagnostics.active_goal_id.as_ref() {
            Some(goal_id) => {
                self.deps
                    .stewardship_reader
                    .inspect_scheduled_automation_diagnostics_for_goal(goal_id, limit)
                    .await?
            }
            None => ScheduledAutomationDiagnostics::default(),
        };
        let learning_intent_diagnostics =
            build_learning_intent_diagnostics_from_session(&diagnostics);
        let prompt_guard_diagnostics = self
            .deps
            .prompt_context_reader
            .inspect_prompt_guard_diagnostics(&all_runtime_events);
        let tool_compaction_diagnostics = self
            .deps
            .prompt_context_reader
            .inspect_tool_compaction_diagnostics(&all_runtime_events)
            .await
            .unwrap_or_else(|error| ToolCompactionDiagnostics {
                degraded_reason: Some(format!("tool_compaction_diagnostics_failed: {error}")),
                ..ToolCompactionDiagnostics::default()
            });
        let mut degraded_sections = Vec::new();
        if learning_intent_diagnostics.degraded_reason.is_some() {
            degraded_sections.push("learning".to_owned());
        }
        if prompt_guard_diagnostics.degraded_reason.is_some() {
            degraded_sections.push("prompt_guard".to_owned());
        }
        if tool_compaction_diagnostics.degraded_reason.is_some() {
            degraded_sections.push("tool_compaction".to_owned());
        }
        if recurring_trigger_diagnostics.degraded_reason.is_some() {
            degraded_sections.push("recurring_triggers".to_owned());
        }
        if scheduled_automation_diagnostics.degraded_reason.is_some() {
            degraded_sections.push("scheduled_automation".to_owned());
        }
        let (tool_registered_count, tool_visible_count, tool_conflict_count, toolsets) =
            diagnostics
                .tool_diagnostics
                .as_ref()
                .map(|tool_diagnostics| {
                    (
                        tool_diagnostics.registered_tool_count,
                        tool_diagnostics.visible_tool_count,
                        tool_diagnostics.conflict_count,
                        tool_diagnostics.toolsets.clone(),
                    )
                })
                .unwrap_or((0, 0, 0, Vec::new()));

        Ok(AggregatedDiagnosticsSnapshot {
            scope_kind: "SESSION".to_owned(),
            session_id: Some(session_id),
            goal_id: session_diagnostics
                .active_goal_id
                .as_ref()
                .map(|goal_id| goal_id.0.to_string()),
            channel_adapter_id: diagnostics.latest_channel_adapter_id.clone(),
            active_goal_id: session_diagnostics
                .active_goal_id
                .as_ref()
                .map(|goal_id| goal_id.0.to_string()),
            latest_task_id: diagnostics.latest_task.map(|task| task.task_id),
            latest_channel_adapter_id: diagnostics.latest_channel_adapter_id,
            latest_channel_thread_id: diagnostics.latest_channel_thread_id,
            latest_channel_message_id: diagnostics.latest_channel_message_id,
            latest_channel_delivery_state: diagnostics.latest_channel_delivery_state,
            latest_autonomy_decision_kind,
            latest_draft_status: latest_draft.as_ref().map(|draft| draft.status.clone()),
            latest_draft_task_id: latest_draft.map(|draft| draft.draft_task_id),
            follow_up_count: session_diagnostics.follow_up_count,
            ready_follow_up_count: session_diagnostics.ready_follow_up_count,
            watch_trigger_count: session_diagnostics.watch_trigger_count,
            goal_memory_link_count: session_diagnostics.goal_memory_links.len() as u32,
            memory_evidence_chunk_count: memory_evidence_diagnostics.chunk_count,
            memory_evidence_pending_review_count: memory_evidence_diagnostics.pending_review_count,
            latest_memory_evidence_chunk_id: memory_evidence_diagnostics.latest_chunk_id,
            latest_memory_evidence_source_kind: memory_evidence_diagnostics.latest_source_kind,
            latest_memory_evidence_lifecycle_state: memory_evidence_diagnostics
                .latest_lifecycle_state,
            memory_evidence_degraded_reason: memory_evidence_diagnostics.degraded_reason,
            learning_intent_count: learning_intent_diagnostics.count,
            pending_learning_intent_count: learning_intent_diagnostics.pending_count,
            latest_learning_intent_kind: learning_intent_diagnostics.latest_kind,
            latest_learning_intent_state: learning_intent_diagnostics.latest_state,
            latest_learning_route_target: learning_intent_diagnostics.latest_route_target,
            learning_degraded_reason: learning_intent_diagnostics.degraded_reason,
            latest_prompt_guard_verdict: prompt_guard_diagnostics.latest_verdict,
            latest_prompt_guard_reason_code: prompt_guard_diagnostics.latest_reason_code,
            latest_tool_compaction_rule_id: tool_compaction_diagnostics.latest_rule_id,
            latest_tool_compaction_original_bytes: tool_compaction_diagnostics
                .latest_original_bytes,
            latest_tool_compaction_compacted_bytes: tool_compaction_diagnostics
                .latest_compacted_bytes,
            latest_tool_compaction_reason: tool_compaction_diagnostics.latest_reason,
            tool_compaction_degraded_reason: tool_compaction_diagnostics.degraded_reason,
            tool_registered_count,
            tool_visible_count,
            tool_conflict_count,
            toolsets,
            schedule_intent_count: schedule_intent_diagnostics.count,
            pending_schedule_intent_count: schedule_intent_diagnostics.pending_count,
            latest_schedule_intent_id: schedule_intent_diagnostics.latest_id,
            latest_schedule_intent_state: schedule_intent_diagnostics.latest_state,
            latest_schedule_next_due_at: schedule_intent_diagnostics.latest_next_due_at,
            schedule_intent_degraded_reason: schedule_intent_diagnostics.degraded_reason,
            recurring_trigger_count: recurring_trigger_diagnostics.count,
            due_recurring_trigger_count: recurring_trigger_diagnostics.due_count,
            latest_recurring_trigger_id: recurring_trigger_diagnostics.latest_id,
            latest_recurring_next_due_at: recurring_trigger_diagnostics.latest_next_due_at,
            latest_recurring_last_fired_at: recurring_trigger_diagnostics.latest_last_fired_at,
            latest_scheduler_gate_policy: recurring_trigger_diagnostics.latest_gate_policy,
            latest_scheduler_gate_reason: recurring_trigger_diagnostics.latest_gate_reason,
            recurring_trigger_degraded_reason: recurring_trigger_diagnostics.degraded_reason,
            scheduled_automation_run_count: scheduled_automation_diagnostics.count,
            latest_scheduled_automation_run_id: scheduled_automation_diagnostics.latest_run_id,
            latest_scheduled_automation_state: scheduled_automation_diagnostics.latest_state,
            latest_scheduled_automation_kind: scheduled_automation_diagnostics.latest_kind,
            latest_scheduled_automation_autonomy_decision_kind: scheduled_automation_diagnostics
                .latest_autonomy_decision_kind,
            latest_scheduled_automation_delivery_attempt_id: scheduled_automation_diagnostics
                .latest_delivery_attempt_id,
            latest_scheduled_automation_tool_call_id: scheduled_automation_diagnostics
                .latest_tool_call_id,
            latest_scheduled_automation_approval_request_id: scheduled_automation_diagnostics
                .latest_approval_request_id,
            scheduled_automation_degraded_reason: scheduled_automation_diagnostics.degraded_reason,
            degraded_sections,
            goal_memory_links: session_diagnostics.goal_memory_links,
        })
    }

    async fn inspect_aggregated_channel_diagnostics(
        &self,
        channel_adapter_id: String,
    ) -> anyhow::Result<AggregatedDiagnosticsSnapshot> {
        let channel_diagnostics = self
            .deps
            .channel_reader
            .read_aggregated_channel_diagnostics(&channel_adapter_id)
            .await?;
        let tool_diagnostics = self.deps.tool_reader.inspect_tool_diagnostics().await.ok();
        let (tool_registered_count, tool_visible_count, tool_conflict_count, toolsets) =
            tool_diagnostics
                .as_ref()
                .map(|tool_diagnostics| {
                    (
                        tool_diagnostics.registered_tool_count,
                        tool_diagnostics.visible_tool_count,
                        tool_diagnostics.conflict_count,
                        tool_diagnostics.toolsets.clone(),
                    )
                })
                .unwrap_or((0, 0, 0, Vec::new()));

        Ok(AggregatedDiagnosticsSnapshot {
            scope_kind: "CHANNEL".to_owned(),
            session_id: None,
            goal_id: None,
            channel_adapter_id: Some(channel_diagnostics.channel_adapter_id.clone()),
            active_goal_id: None,
            latest_task_id: None,
            latest_channel_adapter_id: Some(channel_diagnostics.channel_adapter_id),
            latest_channel_thread_id: None,
            latest_channel_message_id: None,
            latest_channel_delivery_state: channel_diagnostics.latest_channel_delivery_state,
            latest_autonomy_decision_kind: None,
            latest_draft_status: None,
            latest_draft_task_id: None,
            follow_up_count: 0,
            ready_follow_up_count: 0,
            watch_trigger_count: 0,
            goal_memory_link_count: 0,
            memory_evidence_chunk_count: 0,
            memory_evidence_pending_review_count: 0,
            latest_memory_evidence_chunk_id: None,
            latest_memory_evidence_source_kind: None,
            latest_memory_evidence_lifecycle_state: None,
            memory_evidence_degraded_reason: None,
            learning_intent_count: 0,
            pending_learning_intent_count: 0,
            latest_learning_intent_kind: None,
            latest_learning_intent_state: None,
            latest_learning_route_target: None,
            learning_degraded_reason: None,
            latest_prompt_guard_verdict: None,
            latest_prompt_guard_reason_code: None,
            latest_tool_compaction_rule_id: None,
            latest_tool_compaction_original_bytes: None,
            latest_tool_compaction_compacted_bytes: None,
            latest_tool_compaction_reason: None,
            tool_compaction_degraded_reason: None,
            tool_registered_count,
            tool_visible_count,
            tool_conflict_count,
            toolsets,
            schedule_intent_count: 0,
            pending_schedule_intent_count: 0,
            latest_schedule_intent_id: None,
            latest_schedule_intent_state: None,
            latest_schedule_next_due_at: None,
            schedule_intent_degraded_reason: None,
            recurring_trigger_count: 0,
            due_recurring_trigger_count: 0,
            latest_recurring_trigger_id: None,
            latest_recurring_next_due_at: None,
            latest_recurring_last_fired_at: None,
            latest_scheduler_gate_policy: None,
            latest_scheduler_gate_reason: None,
            recurring_trigger_degraded_reason: None,
            scheduled_automation_run_count: 0,
            latest_scheduled_automation_run_id: None,
            latest_scheduled_automation_state: None,
            latest_scheduled_automation_kind: None,
            latest_scheduled_automation_autonomy_decision_kind: None,
            latest_scheduled_automation_delivery_attempt_id: None,
            latest_scheduled_automation_tool_call_id: None,
            latest_scheduled_automation_approval_request_id: None,
            scheduled_automation_degraded_reason: None,
            degraded_sections: Vec::new(),
            goal_memory_links: Vec::new(),
        })
    }

    async fn inspect_aggregated_goal_diagnostics(
        &self,
        goal_id: String,
        limit: usize,
    ) -> anyhow::Result<AggregatedDiagnosticsSnapshot> {
        let goal_id_value = StewardshipGoalId(Uuid::parse_str(&goal_id)?);
        let goal_diagnostics = self
            .deps
            .stewardship_reader
            .read_aggregated_goal_diagnostics(&goal_id_value, limit)
            .await?;
        let session_id = goal_diagnostics.session_id.clone();
        let goal_runtime_events = match session_id.as_ref() {
            Some(session_id) => {
                let session_id_value = SessionId(Uuid::parse_str(session_id)?);
                self.deps
                    .session_reader
                    .read_session_runtime_events(&session_id_value)
                    .await
                    .unwrap_or_default()
            }
            None => Vec::new(),
        };
        let memory_evidence_diagnostics = self
            .deps
            .memory_reader
            .inspect_memory_evidence_diagnostics(
                goal_diagnostics.workspace_id.clone(),
                MemoryEvidenceRetrievalScope::Goal,
                Some(goal_id.clone()),
                None,
            )
            .await?;
        let schedule_intent_diagnostics = self
            .deps
            .stewardship_reader
            .inspect_schedule_intent_diagnostics_for_goal(&goal_id_value, limit)
            .await?;
        let recurring_trigger_diagnostics = self
            .deps
            .stewardship_reader
            .inspect_recurring_trigger_diagnostics_for_goal(&goal_id_value, limit)
            .await?;
        let scheduled_automation_diagnostics = self
            .deps
            .stewardship_reader
            .inspect_scheduled_automation_diagnostics_for_goal(&goal_id_value, limit)
            .await?;
        let learning_intent_diagnostics = self
            .deps
            .learning_reader
            .inspect_learning_intent_diagnostics(&goal_diagnostics.workspace_id, limit)
            .await
            .unwrap_or_else(|error| LearningIntentDiagnostics {
                degraded_reason: Some(format!("learning_diagnostics_failed: {error}")),
                ..LearningIntentDiagnostics::default()
            });
        let prompt_guard_diagnostics = self
            .deps
            .prompt_context_reader
            .inspect_prompt_guard_diagnostics(&goal_runtime_events);
        let tool_compaction_diagnostics = self
            .deps
            .prompt_context_reader
            .inspect_tool_compaction_diagnostics(&goal_runtime_events)
            .await
            .unwrap_or_else(|error| ToolCompactionDiagnostics {
                degraded_reason: Some(format!("tool_compaction_diagnostics_failed: {error}")),
                ..ToolCompactionDiagnostics::default()
            });
        let mut degraded_sections = Vec::new();
        if learning_intent_diagnostics.degraded_reason.is_some() {
            degraded_sections.push("learning".to_owned());
        }
        if prompt_guard_diagnostics.degraded_reason.is_some() {
            degraded_sections.push("prompt_guard".to_owned());
        }
        if tool_compaction_diagnostics.degraded_reason.is_some() {
            degraded_sections.push("tool_compaction".to_owned());
        }
        if recurring_trigger_diagnostics.degraded_reason.is_some() {
            degraded_sections.push("recurring_triggers".to_owned());
        }
        if scheduled_automation_diagnostics.degraded_reason.is_some() {
            degraded_sections.push("scheduled_automation".to_owned());
        }
        let tool_diagnostics = self.deps.tool_reader.inspect_tool_diagnostics().await.ok();
        let (tool_registered_count, tool_visible_count, tool_conflict_count, toolsets) =
            tool_diagnostics
                .as_ref()
                .map(|tool_diagnostics| {
                    (
                        tool_diagnostics.registered_tool_count,
                        tool_diagnostics.visible_tool_count,
                        tool_diagnostics.conflict_count,
                        tool_diagnostics.toolsets.clone(),
                    )
                })
                .unwrap_or((0, 0, 0, Vec::new()));
        let goal_memory_link_count = goal_diagnostics.goal_memory_links.len() as u32;

        Ok(AggregatedDiagnosticsSnapshot {
            scope_kind: "GOAL".to_owned(),
            session_id,
            goal_id: Some(goal_id.clone()),
            channel_adapter_id: None,
            active_goal_id: Some(goal_id),
            latest_task_id: goal_diagnostics.latest_task_id,
            latest_channel_adapter_id: None,
            latest_channel_thread_id: None,
            latest_channel_message_id: None,
            latest_channel_delivery_state: None,
            latest_autonomy_decision_kind: None,
            latest_draft_status: None,
            latest_draft_task_id: None,
            follow_up_count: goal_diagnostics.follow_up_count,
            ready_follow_up_count: goal_diagnostics.ready_follow_up_count,
            watch_trigger_count: goal_diagnostics.watch_trigger_count,
            goal_memory_link_count,
            memory_evidence_chunk_count: memory_evidence_diagnostics.chunk_count,
            memory_evidence_pending_review_count: memory_evidence_diagnostics.pending_review_count,
            latest_memory_evidence_chunk_id: memory_evidence_diagnostics.latest_chunk_id,
            latest_memory_evidence_source_kind: memory_evidence_diagnostics.latest_source_kind,
            latest_memory_evidence_lifecycle_state: memory_evidence_diagnostics
                .latest_lifecycle_state,
            memory_evidence_degraded_reason: memory_evidence_diagnostics.degraded_reason,
            learning_intent_count: learning_intent_diagnostics.count,
            pending_learning_intent_count: learning_intent_diagnostics.pending_count,
            latest_learning_intent_kind: learning_intent_diagnostics.latest_kind,
            latest_learning_intent_state: learning_intent_diagnostics.latest_state,
            latest_learning_route_target: learning_intent_diagnostics.latest_route_target,
            learning_degraded_reason: learning_intent_diagnostics.degraded_reason,
            latest_prompt_guard_verdict: prompt_guard_diagnostics.latest_verdict,
            latest_prompt_guard_reason_code: prompt_guard_diagnostics.latest_reason_code,
            latest_tool_compaction_rule_id: tool_compaction_diagnostics.latest_rule_id,
            latest_tool_compaction_original_bytes: tool_compaction_diagnostics
                .latest_original_bytes,
            latest_tool_compaction_compacted_bytes: tool_compaction_diagnostics
                .latest_compacted_bytes,
            latest_tool_compaction_reason: tool_compaction_diagnostics.latest_reason,
            tool_compaction_degraded_reason: tool_compaction_diagnostics.degraded_reason,
            tool_registered_count,
            tool_visible_count,
            tool_conflict_count,
            toolsets,
            schedule_intent_count: schedule_intent_diagnostics.count,
            pending_schedule_intent_count: schedule_intent_diagnostics.pending_count,
            latest_schedule_intent_id: schedule_intent_diagnostics.latest_id,
            latest_schedule_intent_state: schedule_intent_diagnostics.latest_state,
            latest_schedule_next_due_at: schedule_intent_diagnostics.latest_next_due_at,
            schedule_intent_degraded_reason: schedule_intent_diagnostics.degraded_reason,
            recurring_trigger_count: recurring_trigger_diagnostics.count,
            due_recurring_trigger_count: recurring_trigger_diagnostics.due_count,
            latest_recurring_trigger_id: recurring_trigger_diagnostics.latest_id,
            latest_recurring_next_due_at: recurring_trigger_diagnostics.latest_next_due_at,
            latest_recurring_last_fired_at: recurring_trigger_diagnostics.latest_last_fired_at,
            latest_scheduler_gate_policy: recurring_trigger_diagnostics.latest_gate_policy,
            latest_scheduler_gate_reason: recurring_trigger_diagnostics.latest_gate_reason,
            recurring_trigger_degraded_reason: recurring_trigger_diagnostics.degraded_reason,
            scheduled_automation_run_count: scheduled_automation_diagnostics.count,
            latest_scheduled_automation_run_id: scheduled_automation_diagnostics.latest_run_id,
            latest_scheduled_automation_state: scheduled_automation_diagnostics.latest_state,
            latest_scheduled_automation_kind: scheduled_automation_diagnostics.latest_kind,
            latest_scheduled_automation_autonomy_decision_kind: scheduled_automation_diagnostics
                .latest_autonomy_decision_kind,
            latest_scheduled_automation_delivery_attempt_id: scheduled_automation_diagnostics
                .latest_delivery_attempt_id,
            latest_scheduled_automation_tool_call_id: scheduled_automation_diagnostics
                .latest_tool_call_id,
            latest_scheduled_automation_approval_request_id: scheduled_automation_diagnostics
                .latest_approval_request_id,
            scheduled_automation_degraded_reason: scheduled_automation_diagnostics.degraded_reason,
            degraded_sections,
            goal_memory_links: goal_diagnostics.goal_memory_links,
        })
    }

    pub(crate) async fn read_session_diagnostics_base(
        &self,
        session_id: &str,
        after_sequence_no: i64,
        limit: usize,
    ) -> anyhow::Result<SessionDiagnosticsBaseInput> {
        // This endpoint carries no authenticated Team actor.
        anyhow::ensure!(!self.deps.team_enforced, "session not found");
        self.deps
            .session_reader
            .read_session_diagnostics_base(session_id, after_sequence_no, limit)
            .await
    }

    pub(crate) async fn read_session_task_diagnostics(
        &self,
        latest_task_id: Option<&str>,
        latest_approval_request_id: Option<&str>,
        latest_background_job_id: Option<&str>,
    ) -> anyhow::Result<SessionTaskDiagnosticsInput> {
        self.deps
            .task_reader
            .read_session_task_diagnostics(
                latest_task_id,
                latest_approval_request_id,
                latest_background_job_id,
            )
            .await
    }

    pub(crate) fn inspect_session_stuck_reason(
        &self,
        task_diagnostics: &SessionTaskDiagnosticsInput,
    ) -> Option<String> {
        self.deps
            .task_reader
            .inspect_session_stuck_reason(task_diagnostics)
    }

    pub(crate) async fn read_session_budget_usage(
        &self,
        session_id: &str,
    ) -> anyhow::Result<BudgetUsageAppSnapshot> {
        self.deps
            .tool_reader
            .read_session_budget_usage(session_id)
            .await
    }

    pub(crate) async fn inspect_memory_evidence_diagnostics(
        &self,
        workspace_id: String,
        scope: MemoryEvidenceRetrievalScope,
        goal_id: Option<String>,
        session_id: Option<SessionId>,
    ) -> anyhow::Result<MemoryEvidenceDiagnosticsProjection> {
        self.deps
            .memory_reader
            .inspect_memory_evidence_diagnostics(workspace_id, scope, goal_id, session_id)
            .await
    }

    pub(crate) async fn inspect_session_memory_prompt_diagnostics(
        &self,
        session: &SessionRecord,
        active_goal_id: Option<StewardshipGoalId>,
        limit: usize,
    ) -> anyhow::Result<SessionMemoryPromptDiagnosticsInput> {
        self.deps
            .memory_reader
            .inspect_session_memory_prompt_diagnostics(session, active_goal_id, limit)
            .await
    }

    pub(crate) async fn inspect_session_memory_source_ordering(
        &self,
        session_id: &SessionId,
    ) -> anyhow::Result<SessionMemorySourceOrderingDiagnosticsInput> {
        self.deps
            .stewardship_reader
            .inspect_session_memory_source_ordering(session_id)
            .await
    }

    pub(crate) async fn inspect_session_learning_diagnostics(
        &self,
        session_id: &SessionId,
        workspace_id: &str,
        limit: usize,
    ) -> anyhow::Result<SessionLearningDiagnosticsInput> {
        self.deps
            .learning_reader
            .inspect_session_learning_diagnostics(session_id, workspace_id, limit)
            .await
    }

    pub(crate) async fn inspect_session_channel_diagnostics(
        &self,
        session_id: &SessionId,
    ) -> anyhow::Result<SessionChannelDiagnosticsInput> {
        self.deps
            .channel_reader
            .inspect_session_channel_diagnostics(session_id, &[])
            .await
    }

    pub(crate) async fn inspect_session_channel_diagnostics_with_events(
        &self,
        session_id: &SessionId,
        events: &[RuntimeEventRecord],
    ) -> anyhow::Result<SessionChannelDiagnosticsInput> {
        self.deps
            .channel_reader
            .inspect_session_channel_diagnostics(session_id, events)
            .await
    }

    pub(crate) async fn inspect_session_tool_ecosystem_diagnostics(
        &self,
        mcp_evidence: McpRuntimeDiagnosticsInput,
    ) -> anyhow::Result<SessionToolEcosystemDiagnosticsInput> {
        self.deps
            .tool_reader
            .inspect_session_tool_ecosystem_diagnostics(mcp_evidence)
            .await
    }

    pub(crate) async fn inspect_session_active_skill_diagnostics(
        &self,
    ) -> anyhow::Result<SessionActiveSkillDiagnosticsInput> {
        self.deps
            .learning_reader
            .inspect_session_active_skill_diagnostics()
            .await
    }

    pub(crate) async fn inspect_session_projection_diagnostics(
        &self,
        session_id: &SessionId,
        latest_runtime_sequence_no: Option<i64>,
        events: &[RuntimeEventRecord],
    ) -> anyhow::Result<SessionProjectionDiagnosticsInput> {
        self.deps
            .prompt_context_reader
            .inspect_session_projection_diagnostics(session_id, latest_runtime_sequence_no, events)
            .await
    }

    pub(crate) fn inspect_session_runtime_event_diagnostics(
        &self,
        events: &[RuntimeEventRecord],
    ) -> SessionRuntimeEventDiagnosticsInput {
        self.deps
            .prompt_context_reader
            .inspect_session_runtime_event_diagnostics(events)
    }

    pub(crate) fn inspect_session_provider_tool_diagnostics(
        &self,
        events: &[RuntimeEventRecord],
        recovery_projection_state: Option<&str>,
        memory_recall_state: Option<&str>,
        memory_write_state: Option<&str>,
    ) -> SessionProviderToolDiagnosticsInput {
        self.deps
            .prompt_context_reader
            .inspect_session_provider_tool_diagnostics(
                events,
                recovery_projection_state,
                memory_recall_state,
                memory_write_state,
            )
    }

    pub(crate) fn inspect_session_skill_context_event_diagnostics(
        &self,
        events: &[RuntimeEventRecord],
        active_skill_version_count: u32,
    ) -> SessionSkillContextEventDiagnosticsInput {
        self.deps
            .learning_reader
            .inspect_session_skill_context_event_diagnostics(events, active_skill_version_count)
    }

    pub(crate) async fn inspect_tool_compaction_diagnostics(
        &self,
        events: &[RuntimeEventRecord],
    ) -> anyhow::Result<ToolCompactionDiagnostics> {
        self.deps
            .prompt_context_reader
            .inspect_tool_compaction_diagnostics(events)
            .await
    }
}

fn latest_context_signal_payload(
    events: &[RuntimeEventRecord],
) -> Option<ContextSignalEmittedPayload> {
    events
        .iter()
        .rev()
        .filter(|event| event.event_kind == RuntimeEventKind::ContextSignalEmitted)
        .find_map(|event| {
            let mut value = serde_json::from_str::<serde_json::Value>(&event.payload_json).ok()?;
            if let Some(object) = value.as_object_mut() {
                object.remove("context_control_evidence_v2");
                object.remove("context_evidence_projection_degraded_reason");
            }
            serde_json::from_value::<ContextSignalEmittedPayload>(value).ok()
        })
}

fn build_learning_intent_diagnostics_from_session(
    snapshot: &SessionDiagnosticsSnapshot,
) -> LearningIntentDiagnostics {
    LearningIntentDiagnostics {
        count: snapshot.learning_intent_count.unwrap_or_default(),
        pending_count: snapshot.pending_learning_intent_count.unwrap_or_default(),
        latest_kind: snapshot.latest_learning_intent_kind.clone(),
        latest_state: snapshot.latest_learning_intent_state.clone(),
        latest_route_target: snapshot.latest_learning_route_target.clone(),
        degraded_reason: snapshot.learning_degraded_reason.clone(),
    }
}

#[cfg(test)]
impl DiagnosticsService {
    pub(crate) fn with_tool_reader_for_test(&self, reader: Arc<dyn ToolDiagnosticsReader>) -> Self {
        let mut deps = self.deps.clone();
        deps.tool_reader = reader;
        Self::new(deps)
    }
}
