use crate::memory::diagnostics::{
    MemoryDepositionDiagnosticsSnapshot, MemoryRecallCitationSnapshot,
    MemoryRecallToolDiagnosticsSnapshot,
};
use crate::task::snapshot::{
    ApprovalRequestSnapshot, BackgroundJobSnapshot, TaskRuntimeSnapshot, ToolDiagnosticsSnapshot,
};
use zen_agent_domain::{
    ContextGuardState, ContextSignalEmittedPayload, LocalEcosystemSnapshot, RuntimeEventRecord,
};

#[derive(Debug, Clone)]
pub(crate) struct ParsedContextEvidenceEvent {
    attempt_id: Option<String>,
    pub legacy: zen_agent_domain::LegacyContextEvidenceFlat,
    pub persisted_v2: zen_agent_domain::PersistedWireEvidenceV2,
    pub degraded_reason: Option<zen_agent_domain::EvidenceProjectionDegradedReason>,
}

#[derive(serde::Deserialize, Default)]
#[serde(default)]
struct LegacyContextSignal {
    pressure_state: String,
    current_estimated_input_units: u32,
    estimator_revision: u16,
    budget_envelope: Option<zen_agent_domain::ContextBudgetEnvelope>,
    max_context_units: u32,
    degraded_reason: Option<String>,
    context_policy_source: String,
    memory_recall_candidate_count: Option<u32>,
    memory_recall_scored_count: Option<u32>,
    memory_recall_post_min_score_count: Option<u32>,
    memory_recall_selected_count: Option<u32>,
    reduction_invocation: String,
    effective_units_before: Option<u32>,
    effective_units_after: Option<u32>,
    reduction_apply_mode: String,
    reduction_applied_stages: Vec<String>,
    reduction_skipped_stages: Vec<String>,
    reduction_degraded_reasons: Vec<String>,
    reduction_stage_remeasure_count: u32,
    reduction_final_estimated_input_units: Option<u32>,
}

#[derive(serde::Deserialize, Default)]
#[serde(default)]
struct LegacyModelCallStarted {
    provider: String,
    model: String,
    context_request_source: String,
    context_policy_source: String,
    context_policy_normalization_reason: Option<String>,
    global_planner_candidate_count: u32,
    global_planner_decision_count: u32,
    global_planner_estimated_input_units: Option<u32>,
    global_planner_rendered_input_units: Option<u32>,
    global_planner_estimate_drift_units: Option<i64>,
    global_planner_requires_reduction: bool,
    global_planner_selected_candidate_count: u32,
    global_planner_dropped_candidate_count: u32,
    global_planner_planning_latency_micros: Option<u64>,
    calibration_configured_mode: Option<String>,
    calibration_production_path: Option<String>,
    calibration_reason: Option<String>,
    calibration_canary_bucket: Option<u16>,
    calibration_raw_estimated_input_units: Option<u32>,
    calibration_effective_estimated_input_units: Option<u32>,
}

#[derive(serde::Deserialize, Default)]
#[serde(default)]
struct LegacyFinalGuard {
    state: String,
    reason: String,
    estimated_input_units: Option<u32>,
    hard_input_limit_units: Option<u32>,
    provider_call_allowed: bool,
}

pub(crate) fn parse_context_evidence_event(
    event: &RuntimeEventRecord,
) -> Option<ParsedContextEvidenceEvent> {
    use zen_agent_domain::*;
    let value: serde_json::Value = serde_json::from_str(&event.payload_json).ok()?;
    let mut legacy = LegacyContextEvidenceFlat::default();
    match event.event_kind {
        RuntimeEventKind::ContextSignalEmitted => {
            let flat: LegacyContextSignal = serde_json::from_str(&event.payload_json).ok()?;
            let envelope = flat.budget_envelope.as_ref();
            legacy.budget = Some(BudgetEvidenceWire {
                section_schema_revision: Some(CONTEXT_CONTROL_EVIDENCE_SECTION_REVISION),
                estimator_revision: Some(flat.estimator_revision),
                provider_window_units: Some(
                    envelope.map_or(flat.max_context_units, |item| item.provider_window_units),
                ),
                output_reserve_units: envelope.map(|item| item.output_reserve_units),
                protocol_overhead_units: envelope.map(|item| item.protocol_overhead_units),
                hard_input_limit_units: envelope.map(|item| item.hard_input_limit_units),
                raw_estimated_input_units: Some(flat.current_estimated_input_units),
                effective_estimated_input_units: Some(flat.current_estimated_input_units),
                pressure_state: Some(flat.pressure_state),
                degraded_reason: flat.degraded_reason,
                final_guard_evaluation: Some("not_evaluated".to_owned()),
                ..Default::default()
            });
            legacy.reduction = Some(ReductionEvidenceWire {
                section_schema_revision: Some(CONTEXT_CONTROL_EVIDENCE_SECTION_REVISION),
                invocation: nonempty(flat.reduction_invocation),
                apply_mode: nonempty(flat.reduction_apply_mode),
                effective_units_before: flat.effective_units_before,
                effective_units_after: flat.effective_units_after,
                applied_stages: flat.reduction_applied_stages,
                skipped_reasons: flat.reduction_skipped_stages,
                degraded_reasons: flat.reduction_degraded_reasons,
                stage_remeasure_count: Some(flat.reduction_stage_remeasure_count),
                final_estimated_input_units: flat.reduction_final_estimated_input_units,
                final_guard_evaluation: Some("not_evaluated".to_owned()),
                ..Default::default()
            });
            legacy.recall = Some(RecallEvidenceWire {
                section_schema_revision: Some(CONTEXT_CONTROL_EVIDENCE_SECTION_REVISION),
                origin: Some("legacy_projection_unknown".into()),
                fusion_counts_observed: Some(false),
                raw_hit_count: Some(0),
                unique_identity_count: Some(0),
                merged_candidate_count: Some(0),
                scored_count: flat.memory_recall_scored_count,
                post_gate_count: flat.memory_recall_post_min_score_count,
                selected_count: flat.memory_recall_selected_count,
                ..Default::default()
            });
            legacy.assembly = Some(AssemblyEvidenceWire {
                section_schema_revision: Some(CONTEXT_CONTROL_EVIDENCE_SECTION_REVISION),
                policy_source: nonempty(flat.context_policy_source),
                ..Default::default()
            });
        }
        RuntimeEventKind::ModelCallStarted => {
            let flat: LegacyModelCallStarted = serde_json::from_str(&event.payload_json).ok()?;
            legacy.assembly = Some(AssemblyEvidenceWire {
                section_schema_revision: Some(CONTEXT_CONTROL_EVIDENCE_SECTION_REVISION),
                request_source: nonempty(flat.context_request_source),
                policy_source: nonempty(flat.context_policy_source),
                normalization_reason: flat.context_policy_normalization_reason,
                candidate_count: Some(flat.global_planner_candidate_count),
                decision_count: Some(if flat.global_planner_decision_count == 0 {
                    flat.global_planner_candidate_count
                } else {
                    flat.global_planner_decision_count
                }),
                selected_candidate_count: Some(flat.global_planner_selected_candidate_count),
                dropped_candidate_count: Some(flat.global_planner_dropped_candidate_count),
                estimated_input_units: flat.global_planner_estimated_input_units,
                rendered_input_units: flat.global_planner_rendered_input_units,
                estimate_drift_units: flat.global_planner_estimate_drift_units,
                requires_reduction: Some(flat.global_planner_requires_reduction),
                planning_latency_micros: flat.global_planner_planning_latency_micros,
                ..Default::default()
            });
            if flat.calibration_configured_mode.is_some()
                || flat.calibration_reason.is_some()
                || flat.calibration_production_path.is_some()
            {
                let state = flat.calibration_production_path.as_deref().map(|path| {
                    if path == "calibrated" {
                        "calibrated"
                    } else {
                        "cold"
                    }
                    .to_owned()
                });
                legacy.calibration = Some(CalibrationEvidenceWire {
                    section_schema_revision: Some(CONTEXT_CONTROL_EVIDENCE_SECTION_REVISION),
                    evaluation: Some("evaluated".to_owned()),
                    state,
                    provider_id: nonempty(flat.provider),
                    model_id: nonempty(flat.model),
                    configured_mode: flat.calibration_configured_mode,
                    production_path: flat.calibration_production_path,
                    runtime_reason: flat.calibration_reason,
                    raw_estimated_input_units: flat.calibration_raw_estimated_input_units,
                    effective_estimated_input_units: flat
                        .calibration_effective_estimated_input_units,
                    canary_bucket: flat.calibration_canary_bucket,
                    ..Default::default()
                });
            }
        }
        RuntimeEventKind::ContextFinalGuardEvaluated => {
            let flat: LegacyFinalGuard = serde_json::from_str(&event.payload_json).ok()?;
            let measurement = flat
                .estimated_input_units
                .zip(flat.hard_input_limit_units)
                .filter(|&(_, limit)| limit > 0 && flat.reason != "envelope_invalid");
            let wire = crate::session::context_evidence::final_guard_evidence(
                &flat.state,
                &flat.reason,
                flat.provider_call_allowed,
                measurement,
            );
            legacy.budget = wire.budget;
            legacy.reduction = wire.reduction;
        }
        _ => return None,
    }
    let nested = value
        .get("context_control_evidence_v2")
        .filter(|item| !item.is_null());
    let mut persisted_v2 = parse_persisted_wire_v2(nested);
    if let PersistedWireEvidenceV2::Valid(wire) = &mut persisted_v2 {
        normalize_unknown_reasons(wire);
        // Earlier V2 guards sometimes omitted one of the measured fields.
        // Only the flat guard in this very event can fill that gap.
        if event.event_kind == RuntimeEventKind::ContextFinalGuardEvaluated {
            if let (Some(budget), Some(flat)) = (&mut wire.budget, &legacy.budget) {
                if budget.final_guard_evaluation.as_deref() == Some("evaluated")
                    && budget.provider_call_allowed == flat.provider_call_allowed
                {
                    budget.hard_input_limit_units = budget
                        .hard_input_limit_units
                        .filter(|limit| *limit > 0)
                        .or(flat.hard_input_limit_units);
                    budget.effective_estimated_input_units = budget
                        .effective_estimated_input_units
                        .or(flat.effective_estimated_input_units);
                }
            }
        }
    }
    let degraded_reason = match value.get("context_evidence_projection_degraded_reason") {
        None | Some(serde_json::Value::Null) => None,
        Some(serde_json::Value::String(value))
            if value == EvidenceProjectionDegradedReason::ProjectionFailed.canonical_name() =>
        {
            Some(EvidenceProjectionDegradedReason::ProjectionFailed)
        }
        Some(_) => {
            persisted_v2 = PersistedWireEvidenceV2::Malformed(
                ContextEvidenceProjectionErrorKind::SerializationFailed,
            );
            Some(EvidenceProjectionDegradedReason::ProjectionFailed)
        }
    };
    if degraded_reason.is_some() {
        persisted_v2 = PersistedWireEvidenceV2::Malformed(
            ContextEvidenceProjectionErrorKind::SerializationFailed,
        );
    }
    Some(ParsedContextEvidenceEvent {
        attempt_id: value
            .get("attempt_id")
            .and_then(serde_json::Value::as_str)
            .filter(|id| !id.is_empty())
            .map(str::to_owned),
        legacy,
        persisted_v2,
        degraded_reason,
    })
}

fn normalize_reason_vec(
    values: &mut [String],
    category: zen_agent_domain::ContextEvidenceReasonCategory,
) {
    for reason in values {
        *reason = zen_agent_domain::WireReason::parse(category, reason)
            .canonical_name()
            .to_owned();
    }
}

fn normalize_unknown_reasons(wire: &mut zen_agent_domain::ContextControlEvidenceWireV2) {
    use zen_agent_domain::{ContextEvidenceReasonCategory as Category, WireReason};
    let normalize = |value: &mut Option<String>, category| {
        if let Some(raw) = value {
            *raw = WireReason::parse(category, raw).canonical_name().to_owned();
        }
    };
    if let Some(section) = &mut wire.budget {
        normalize(
            &mut section.degraded_reason,
            Category::ContextBudgetDegraded,
        );
        normalize(&mut section.final_guard_reason, Category::FinalGuard);
    }
    if let Some(section) = &mut wire.assembly {
        normalize(
            &mut section.normalization_reason,
            Category::ContextPlanningNormalization,
        );
        for count in &mut section.decision_reason_counts {
            normalize(&mut count.reason, Category::ContextDecision);
        }
    }
    if let Some(section) = &mut wire.reduction {
        normalize_reason_vec(&mut section.applied_stages, Category::ReductionStage);
        normalize_reason_vec(&mut section.skipped_reasons, Category::ReductionSkip);
        normalize_reason_vec(&mut section.degraded_reasons, Category::ReductionDegraded);
        normalize(&mut section.final_guard_reason, Category::FinalGuard);
    }
    if let Some(section) = &mut wire.frontier {
        normalize(&mut section.resolution_reason, Category::FrontierRuntime);
        normalize(&mut section.skip_reason, Category::FrontierSkip);
        normalize(&mut section.terminal_reason, Category::FrontierTerminal);
    }
    if let Some(section) = &mut wire.recall {
        normalize(&mut section.runtime_reason, Category::RecallRuntime);
        for count in &mut section.reason_counts {
            normalize(&mut count.reason, Category::RecallDecision);
        }
    }
    if let Some(section) = &mut wire.calibration {
        normalize(&mut section.runtime_reason, Category::CalibrationRuntime);
        normalize(&mut section.estimate_reason, Category::CalibrationEstimate);
        normalize(&mut section.invalid_reason, Category::CalibrationInvalid);
    }
}

fn nonempty(value: String) -> Option<String> {
    (!value.is_empty()).then_some(value)
}

pub(crate) fn resolve_latest_context_control_evidence(
    events: &[RuntimeEventRecord],
) -> Option<zen_agent_domain::ResolvedContextControlEvidence> {
    use zen_agent_domain::*;
    let parsed = events
        .iter()
        .filter_map(|event| parse_context_evidence_event(event).map(|parsed| (event, parsed)))
        .collect::<Vec<_>>();
    if parsed.is_empty() {
        return None;
    }
    // A local refusal may be the only record of an attempt. Health and
    // calibration data from a preceding success do not describe it.
    let refused = parsed.last().filter(|(event, item)| {
        event.event_kind == RuntimeEventKind::ContextFinalGuardEvaluated
            && item.legacy.budget.as_ref().is_some_and(|budget| {
                budget.provider_call_allowed == Some(false)
                    || budget.final_guard_evaluation.as_deref() == Some("not_evaluated")
            })
    });
    if let Some((_, guard)) = refused {
        let mut legacy = guard.legacy.clone();
        if let Some(id) = &guard.attempt_id {
            if let Some((_, start)) = parsed.iter().rev().find(|(event, item)| {
                event.event_kind == RuntimeEventKind::ModelCallStarted
                    && item.attempt_id.as_ref() == Some(id)
            }) {
                legacy.assembly = start.legacy.assembly.clone();
                legacy.calibration = start.legacy.calibration.clone();
            }
        }
        let mut resolved = reconcile_context_evidence(guard.persisted_v2.clone(), legacy);
        resolved.degraded_reason = guard.degraded_reason.or(resolved.degraded_reason);
        return Some(resolved);
    }
    let mut legacy = LegacyContextEvidenceFlat::default();
    for (_, item) in &parsed {
        merge_legacy(&mut legacy, item.legacy.clone());
    }
    let is_attempt = |event: &RuntimeEventRecord| {
        matches!(
            event.event_kind,
            RuntimeEventKind::ModelCallStarted | RuntimeEventKind::ContextFinalGuardEvaluated
        )
    };
    let is_context =
        |event: &RuntimeEventRecord| event.event_kind == RuntimeEventKind::ContextSignalEmitted;
    let valid = |item: &&(&RuntimeEventRecord, ParsedContextEvidenceEvent)| {
        matches!(item.1.persisted_v2, PersistedWireEvidenceV2::Valid(_))
    };
    let degraded = |item: &&(&RuntimeEventRecord, ParsedContextEvidenceEvent)| {
        !matches!(item.1.persisted_v2, PersistedWireEvidenceV2::Missing)
            || item.1.degraded_reason.is_some()
    };
    let selected = parsed
        .iter()
        .rev()
        .filter(|item| is_attempt(item.0))
        .find(valid)
        .or_else(|| {
            parsed
                .iter()
                .rev()
                .filter(|item| is_context(item.0))
                .find(valid)
        })
        .or_else(|| {
            parsed
                .iter()
                .rev()
                .filter(|item| is_attempt(item.0))
                .find(degraded)
        })
        .or_else(|| {
            parsed
                .iter()
                .rev()
                .filter(|item| is_context(item.0))
                .find(degraded)
        });
    let persisted = selected
        .map(|(_, item)| item.persisted_v2.clone())
        .unwrap_or(PersistedWireEvidenceV2::Missing);
    let explicit_degraded = selected.and_then(|(_, item)| item.degraded_reason);
    let mut resolved = reconcile_context_evidence(persisted, legacy);
    if explicit_degraded.is_some() {
        resolved.degraded_reason = explicit_degraded;
    }
    Some(resolved)
}

fn merge_legacy(
    target: &mut zen_agent_domain::LegacyContextEvidenceFlat,
    incoming: zen_agent_domain::LegacyContextEvidenceFlat,
) {
    macro_rules! replace {
        ($field:ident) => {
            if incoming.$field.is_some() {
                target.$field = incoming.$field;
            }
        };
    }
    replace!(budget);
    replace!(assembly);
    replace!(reduction);
    replace!(frontier);
    replace!(recall);
    replace!(calibration);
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

/// Public events and diagnostics never expose private approval bindings or
/// source receipts. Retain unknown public fields for forward compatibility.
pub(crate) fn strip_private_replay_data(
    kind: &zen_agent_domain::RuntimeEventKind,
    payload: &mut String,
) -> anyhow::Result<()> {
    use zen_agent_domain::RuntimeEventKind;
    let key = match kind {
        RuntimeEventKind::ModelCallCompleted => "approval_resume",
        RuntimeEventKind::KnowledgeRetrievalCompleted => "replay_sources",
        _ => return Ok(()),
    };
    let mut value: serde_json::Value = serde_json::from_str(payload)?;
    if value
        .as_object_mut()
        .is_some_and(|object| object.remove(key).is_some())
    {
        *payload = serde_json::to_string(&value)?;
    }
    Ok(())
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
    pub context_control_evidence_v2: Option<zen_agent_domain::ContextControlEvidenceWireV2>,
    pub context_evidence_authority_source: Option<zen_agent_domain::EvidenceAuthoritySource>,
    pub context_evidence_conflicts: Vec<zen_agent_domain::EvidenceContractConflict>,
    pub context_evidence_degraded_reason:
        Option<zen_agent_domain::EvidenceProjectionDegradedReason>,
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
pub use zen_agent_runtime_query::{
    SessionListItemSnapshot, SessionListSnapshot, SessionRuntimeSnapshot,
};

#[cfg(test)]
mod t5_wire_snapshot_tests {
    use serde_json::json;
    use time::OffsetDateTime;
    use uuid::Uuid;
    use zen_agent_domain::{
        EvidenceAuthoritySource, EvidenceProjectionDegradedReason, RuntimeEventId,
        RuntimeEventKind, RuntimeEventRecord, SessionId,
    };

    use super::resolve_latest_context_control_evidence;

    fn make_event(kind: RuntimeEventKind, payload: serde_json::Value) -> RuntimeEventRecord {
        RuntimeEventRecord {
            event_id: RuntimeEventId(Uuid::new_v4()),
            session_id: SessionId(Uuid::new_v4()),
            sequence_no: 1,
            event_kind: kind,
            payload_json: payload.to_string(),
            recorded_at: OffsetDateTime::UNIX_EPOCH,
        }
    }

    #[test]
    fn unavailable_legacy_guard_does_not_become_a_zero_measurement() {
        let previous = make_event(
            RuntimeEventKind::ContextFinalGuardEvaluated,
            json!({
                "state": "safe",
                "reason": "within_hard_limit",
                "estimated_input_units": 200,
                "hard_input_limit_units": 5401,
                "provider_call_allowed": true,
                "context_control_evidence_v2": {
                    "schema_revision": 2,
                    "budget": {
                        "section_schema_revision": 1,
                        "final_guard_evaluation": "evaluated",
                        "final_guard_state": "safe",
                        "final_guard_reason": "within_hard_limit",
                        "provider_call_allowed": true,
                        "effective_estimated_input_units": 200
                    }
                }
            }),
        );
        let old_start = make_event(
            RuntimeEventKind::ModelCallStarted,
            json!({
                "attempt_id": "first",
                "global_planner_candidate_count": 7,
                "calibration_production_path": "calibrated",
                "calibration_effective_estimated_input_units": 200
            }),
        );
        let unavailable = make_event(
            RuntimeEventKind::ContextFinalGuardEvaluated,
            json!({
                "state": "context_exhausted",
                "reason": "envelope_invalid",
                "estimated_input_units": 0,
                "hard_input_limit_units": 0,
                "provider_call_allowed": false
            }),
        );
        let resolved = resolve_latest_context_control_evidence(&[
            old_start.clone(),
            previous.clone(),
            unavailable,
        ])
        .unwrap();
        assert!(resolved.evidence.calibration.is_none());
        assert!(resolved.evidence.assembly.is_none());
        let budget = resolved.evidence.budget.unwrap();
        assert_eq!(
            budget.final_guard_evaluation.as_deref(),
            Some("not_evaluated")
        );
        assert_eq!(budget.hard_input_limit_units, None);
        assert_eq!(budget.effective_estimated_input_units, None);
        assert_eq!(
            resolved
                .evidence
                .reduction
                .unwrap()
                .final_estimated_input_units,
            None
        );
        let measured = make_event(
            RuntimeEventKind::ContextFinalGuardEvaluated,
            json!({
                "state": "context_exhausted",
                "reason": "final_hard_limit_exceeded",
                "estimated_input_units": 5402,
                "hard_input_limit_units": 5401,
                "provider_call_allowed": false,
                "context_control_evidence_v2": {"schema_revision": 999}
            }),
        );
        let mut partial = measured.clone();
        let mut payload: serde_json::Value = serde_json::from_str(&partial.payload_json).unwrap();
        payload["attempt_id"] = json!("second");
        payload["context_control_evidence_v2"] = json!({
            "schema_revision": 2,
            "budget": {
                "final_guard_evaluation": "evaluated",
                "final_guard_state": "context_exhausted",
                "final_guard_reason": "final_hard_limit_exceeded",
                "provider_call_allowed": false,
                "effective_estimated_input_units": 5402
            }
        });
        partial.payload_json = payload.to_string();
        let exact = resolve_latest_context_control_evidence(&[old_start, partial]).unwrap();
        assert!(exact.evidence.calibration.is_none());
        assert!(exact.evidence.assembly.is_none());
        assert_eq!(
            exact.evidence.budget.unwrap().hard_input_limit_units,
            Some(5401)
        );

        let resolved = resolve_latest_context_control_evidence(&[previous, measured]).unwrap();
        assert_eq!(
            resolved.degraded_reason,
            Some(EvidenceProjectionDegradedReason::ProjectionFailed)
        );
        let budget = resolved.evidence.budget.unwrap();
        assert_eq!(budget.final_guard_evaluation.as_deref(), Some("evaluated"));
        assert_eq!(budget.hard_input_limit_units, Some(5401));
        assert_eq!(budget.effective_estimated_input_units, Some(5402));
        assert_eq!(budget.provider_call_allowed, Some(false));
    }

    #[test]
    fn persisted_semantic_fold_and_unknown_reasons_reconcile_without_panicking() {
        let valid_with_semantic = make_event(
            RuntimeEventKind::ContextSignalEmitted,
            json!({
                "pressure_state": "OK",
                "current_estimated_input_units": 320,
                "estimator_revision": 1,
                "max_context_units": 8000,
                "context_policy_source": "release_default",
                "context_control_evidence_v2": {
                    "schema_revision": 2,
                    "budget": {
                        "section_schema_revision": 1,
                        "pressure_state": "ok",
                        "final_guard_evaluation": "not_evaluated"
                    },
                    "reduction": {
                        "section_schema_revision": 1,
                        "applied_stages": ["microcompact", "future_stage_v9"],
                        "skipped_reasons": ["below_soft_trigger", "future_skip_v9"],
                        "degraded_reasons": ["future_degraded_v9"],
                        "final_guard_evaluation": "not_evaluated"
                    },
                    "frontier": {
                        "section_schema_revision": 1,
                        "selection": "committed",
                        "semantic_fold": {
                            "evaluation": "evaluated",
                            "mode": "canary",
                            "attempt_state": "future_attempt_v9",
                            "fallback_reason": "future_fallback_v9",
                            "cost_state": "estimated"
                        }
                    }
                }
            }),
        );
        let resolved =
            resolve_latest_context_control_evidence(&[valid_with_semantic]).expect("resolved");
        assert_eq!(
            resolved.source,
            EvidenceAuthoritySource::MixedSectionFallback
        );
        assert_eq!(resolved.degraded_reason, None);
        let reduction = resolved.evidence.reduction.expect("reduction");
        assert_eq!(reduction.applied_stages, vec!["microcompact", "unknown"]);
        assert_eq!(
            reduction.skipped_reasons,
            vec!["below_soft_trigger", "unknown"]
        );
        assert_eq!(reduction.degraded_reasons, vec!["unknown"]);
        let semantic = resolved
            .evidence
            .frontier
            .expect("frontier")
            .semantic_fold
            .expect("semantic fold");
        assert_eq!(semantic.attempt_state.as_deref(), Some("unknown"));
        assert_eq!(semantic.fallback_reason.as_deref(), Some("unknown"));
        assert_eq!(semantic.cost_state.as_deref(), Some("estimated"));

        // Malformed persisted V2 must degrade cleanly to legacy flat fields.
        let malformed_v2 = make_event(
            RuntimeEventKind::ContextSignalEmitted,
            json!({
                "pressure_state": "WARNING",
                "current_estimated_input_units": 6400,
                "estimator_revision": 1,
                "max_context_units": 8000,
                "context_control_evidence_v2": {
                    "schema_revision": 99
                }
            }),
        );
        let fallback =
            resolve_latest_context_control_evidence(&[malformed_v2]).expect("legacy fallback");
        assert_eq!(fallback.source, EvidenceAuthoritySource::LegacyFlatFallback);
        assert_eq!(
            fallback.degraded_reason,
            Some(EvidenceProjectionDegradedReason::ProjectionFailed)
        );
        assert_eq!(
            fallback
                .evidence
                .budget
                .and_then(|budget| budget.pressure_state)
                .as_deref(),
            Some("warning")
        );
    }

    #[test]
    fn snapshot_and_context_evidence_share_clean_wire_mapping_helpers() {
        let snapshot_src = include_str!("snapshot.rs").replace("\r\n", "\n");
        let snapshot_prod = snapshot_src
            .split("#[cfg(test)]\nmod t5_wire_snapshot_tests")
            .next()
            .expect("snapshot production source");
        assert!(
            snapshot_prod.contains("fn normalize_reason_vec("),
            "snapshot.rs must share normalize_reason_vec across reduction reason lists"
        );
        let evidence_src = include_str!("context_evidence.rs").replace("\r\n", "\n");
        assert!(
            evidence_src.contains("zen_agent_domain::try_project_context_evidence("),
            "context_evidence.rs must project domain evidence through the Wire sanitizer boundary"
        );
    }
}
