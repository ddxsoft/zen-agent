use anyhow::{Context, Result};
use zen_agent_domain::{
    AssemblyEvidence, BudgetEvidence, CalibrationAttemptState, CalibrationEstimateDecisionReason,
    CalibrationEvaluation, CalibrationEvidence, CalibrationProductionPath,
    ContextControlEvidenceV2, ContextDecisionReasonCount, ContextPlanningRuntimeMode,
    EvidencePressureState, FinalGuardEvaluation, FinalGuardState, FrontierCasOutcome,
    FrontierEvidence, RecallEvidence, ReductionEvidence, SemanticCostState,
    SemanticFoldAttemptState, SemanticFoldEvaluation, SemanticFoldRuntimeMode,
    CONTEXT_CONTROL_EVIDENCE_SCHEMA_REVISION, CONTEXT_CONTROL_EVIDENCE_SECTION_REVISION,
};
use zen_agent_ports::ModelRouteDescriptor;

use crate::{
    app::calibration_rollout::{AttemptCalibration, ResolvedAttemptCalibration},
    session::{
        context_planning::preparation::PreparedProviderAttempt,
        workflow::submit_prompt::PromptAssemblyTrace,
    },
};

pub fn semantic_fold_evaluation_from_execution_result(
    result: &crate::SemanticFoldExecutionResult,
) -> SemanticFoldEvaluation {
    if result.attempt_state == SemanticFoldAttemptState::NotEvaluated {
        return SemanticFoldEvaluation::NotEvaluated;
    }
    let telemetry = result.telemetry.as_ref();
    let usage_known = telemetry.is_some_and(|telemetry| {
        !matches!(
            telemetry.cost_state,
            SemanticCostState::MissingUsage | SemanticCostState::Overflow
        )
    });
    let succeeded = result.attempt_state == SemanticFoldAttemptState::Succeeded;
    SemanticFoldEvaluation::Evaluated {
        mode: SemanticFoldRuntimeMode::Canary,
        attempt_state: result.attempt_state,
        fallback_reason: result.fallback_reason,
        outbound: result.outbound.clone(),
        summary_bytes: succeeded
            .then(|| u32::try_from(result.selected_draft.evidence.summary_bytes).ok())
            .flatten(),
        summary_units: succeeded.then_some(result.selected_draft.evidence.summary_units),
        input_tokens: usage_known
            .then(|| telemetry.map(|item| item.input_tokens))
            .flatten(),
        output_tokens: usage_known
            .then(|| telemetry.map(|item| item.output_tokens))
            .flatten(),
        total_tokens: usage_known
            .then(|| telemetry.map(|item| item.total_tokens))
            .flatten(),
        estimated_cost_micros: telemetry.and_then(|item| item.estimated_cost_micros),
        cost_state: telemetry.map_or(SemanticCostState::MissingUsage, |item| item.cost_state),
        latency_micros: telemetry.map(|item| item.latency_micros),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct BudgetEvidenceSource(pub BudgetEvidence);
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct AssemblyEvidenceSource(pub AssemblyEvidence);
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ReductionEvidenceSource(pub ReductionEvidence);
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FrontierEvidenceSource(pub FrontierEvidence);
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RecallEvidenceSource(pub RecallEvidence);
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CalibrationEvidenceSource(pub CalibrationEvidence);

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ContextEvidenceSource {
    pub budget: BudgetEvidenceSource,
    pub assembly: AssemblyEvidenceSource,
    pub reduction: ReductionEvidenceSource,
    pub frontier: FrontierEvidenceSource,
    pub recall: RecallEvidenceSource,
    pub calibration: CalibrationEvidenceSource,
}

pub(crate) fn build_context_evidence(
    source: &ContextEvidenceSource,
) -> Result<ContextControlEvidenceV2> {
    let evidence = ContextControlEvidenceV2 {
        schema_revision: CONTEXT_CONTROL_EVIDENCE_SCHEMA_REVISION,
        budget: source.budget.0.clone(),
        assembly: source.assembly.0.clone(),
        reduction: source.reduction.0.clone(),
        frontier: source.frontier.0.clone(),
        recall: source.recall.0.clone(),
        calibration: source.calibration.0.clone(),
    };
    evidence.validate()?;
    Ok(evidence)
}

pub(crate) fn build_context_evidence_projection(
    source: &ContextEvidenceSource,
) -> zen_agent_domain::ContextEvidenceProjectionOutcome {
    match build_context_evidence(source) {
        Ok(evidence) => match zen_agent_domain::try_project_context_evidence(&evidence) {
            Ok(wire) => zen_agent_domain::ContextEvidenceProjectionOutcome {
                evidence: Some(wire),
                degraded_reason: None,
            },
            Err(error) => {
                eprintln!("M4 context evidence wire projection diagnostic: {error}");
                zen_agent_domain::ContextEvidenceProjectionOutcome {
                    evidence: None,
                    degraded_reason: Some(
                        zen_agent_domain::EvidenceProjectionDegradedReason::ProjectionFailed,
                    ),
                }
            }
        },
        Err(_) => zen_agent_domain::ContextEvidenceProjectionOutcome {
            evidence: None,
            degraded_reason: Some(
                zen_agent_domain::EvidenceProjectionDegradedReason::ProjectionFailed,
            ),
        },
    }
}

pub(crate) fn source_from_prompt_trace(trace: &PromptAssemblyTrace) -> ContextEvidenceSource {
    use zen_agent_domain::{
        CalibrationRolloutMode, ContextPolicySource, FrontierMessageSelection, FrontierRuntimeMode,
        FrontierRuntimePolicySource, FrontierRuntimeResolutionReason, FrontierSkipReason,
        RecallDecisionReason, RecallFusionReasonCount, RecallProductionPath, RecallRolloutMode,
        RecallRuntimeDecisionReason, ReductionApplyMode, ReductionInvocationKind,
        ReductionSkipReason,
    };

    let envelope = trace.budget_envelope.as_ref();
    let pressure_state = match trace.pressure_state.as_str() {
        "CRITICAL" | "critical" => EvidencePressureState::Critical,
        "WARNING" | "warning" => EvidencePressureState::Warning,
        _ => EvidencePressureState::Ok,
    };
    let policy_source = match trace.context_policy_source.as_str() {
        "workspace_override" => ContextPolicySource::WorkspaceOverride,
        "provider_metadata" => ContextPolicySource::ProviderMetadata,
        "degraded" => ContextPolicySource::Degraded,
        _ => ContextPolicySource::ReleaseDefault,
    };
    let frontier_mode = |value: &str| match value {
        "shadow" => FrontierRuntimeMode::Shadow,
        "bounded" => FrontierRuntimeMode::Bounded,
        _ => FrontierRuntimeMode::Legacy,
    };
    let frontier_source = match trace.frontier_policy_source.as_str() {
        "workspace_override" => FrontierRuntimePolicySource::WorkspaceOverride,
        "kill_switch" => FrontierRuntimePolicySource::KillSwitch,
        "fail_closed" => FrontierRuntimePolicySource::FailClosed,
        _ => FrontierRuntimePolicySource::ReleaseDefault,
    };
    let frontier_reason =
        FrontierRuntimeResolutionReason::parse_canonical(&trace.frontier_resolution_reason)
            .unwrap_or(FrontierRuntimeResolutionReason::ReleaseDefaultSelected);
    let selection = match trace.frontier_selection.as_str() {
        "committed" => FrontierMessageSelection::Committed,
        "recomputed_committed" => FrontierMessageSelection::RecomputedCommitted,
        "ephemeral" => FrontierMessageSelection::Ephemeral,
        "pre_frontier" => FrontierMessageSelection::PreFrontier,
        _ => FrontierMessageSelection::Legacy,
    };
    let recall_selected = trace.memory_recall_selected_count.unwrap_or(0);
    let recall_reason_counts = if recall_selected == 0 {
        Vec::new()
    } else {
        vec![RecallFusionReasonCount {
            reason: RecallDecisionReason::Selected,
            count: recall_selected,
        }]
    };

    ContextEvidenceSource {
        budget: BudgetEvidenceSource(BudgetEvidence {
            section_schema_revision: CONTEXT_CONTROL_EVIDENCE_SECTION_REVISION,
            estimator_revision: trace.estimator_revision,
            provider_window_units: envelope
                .map(|value| value.provider_window_units)
                .unwrap_or(trace.max_context_units),
            output_reserve_units: envelope
                .map(|value| value.output_reserve_units)
                .unwrap_or(0),
            protocol_overhead_units: envelope
                .map(|value| value.protocol_overhead_units)
                .unwrap_or(0),
            hard_input_limit_units: envelope
                .map(|value| value.hard_input_limit_units)
                .unwrap_or(trace.max_context_units),
            raw_estimated_input_units: trace.current_estimated_input_units,
            effective_estimated_input_units: trace.current_estimated_input_units,
            pressure_state,
            degraded_reason: None,
            final_guard: FinalGuardEvaluation::NotEvaluated,
        }),
        assembly: AssemblyEvidenceSource(AssemblyEvidence {
            section_schema_revision: CONTEXT_CONTROL_EVIDENCE_SECTION_REVISION,
            request_source: ContextPlanningRuntimeMode::Legacy,
            policy_source,
            normalization_reason: None,
            candidate_count: 0,
            decision_count: 0,
            selected_candidate_count: 0,
            dropped_candidate_count: 0,
            decision_reason_counts: Vec::new(),
            estimated_input_units: trace.current_estimated_input_units,
            rendered_input_units: trace.current_estimated_input_units,
            estimate_drift_units: 0,
            requires_reduction: false,
            planning_latency_micros: 0,
        }),
        reduction: ReductionEvidenceSource(ReductionEvidence {
            section_schema_revision: CONTEXT_CONTROL_EVIDENCE_SECTION_REVISION,
            invocation: if trace.reduction_invocation == "tool_loop_recheck" {
                ReductionInvocationKind::ToolLoopRecheck
            } else {
                ReductionInvocationKind::SubmitPrompt
            },
            apply_mode: match trace.reduction_apply_mode.as_str() {
                "in_place_mutate" => ReductionApplyMode::InPlaceMutate,
                "projection_reload" => ReductionApplyMode::ProjectionReload,
                _ => ReductionApplyMode::NoApply,
            },
            effective_units_before: trace
                .effective_units_before
                .unwrap_or(trace.current_estimated_input_units),
            effective_units_after: trace
                .effective_units_after
                .unwrap_or(trace.current_estimated_input_units),
            applied_stages: trace
                .reduction_applied_stages
                .iter()
                .filter_map(|value| zen_agent_domain::ReductionStageId::parse_canonical(value))
                .collect(),
            skipped_reasons: trace
                .reduction_skipped_stages
                .iter()
                .filter_map(|value| ReductionSkipReason::parse_canonical(value))
                .collect(),
            degraded_reasons: trace
                .reduction_degraded_reasons
                .iter()
                .filter_map(|value| {
                    zen_agent_domain::ReductionDegradedReason::parse_canonical(value)
                })
                .collect(),
            stage_remeasure_count: trace.reduction_stage_remeasure_count,
            final_estimated_input_units: trace
                .reduction_final_estimated_input_units
                .unwrap_or(trace.current_estimated_input_units),
            final_guard: FinalGuardEvaluation::NotEvaluated,
        }),
        frontier: FrontierEvidenceSource(FrontierEvidence {
            section_schema_revision: CONTEXT_CONTROL_EVIDENCE_SECTION_REVISION,
            configured_mode: frontier_mode(&trace.frontier_configured_mode),
            effective_mode: frontier_mode(&trace.frontier_effective_mode),
            policy_source: frontier_source,
            resolution_reason: frontier_reason,
            selection,
            skip_reason: if selection == FrontierMessageSelection::PreFrontier {
                Some(FrontierSkipReason::NotTriggered)
            } else {
                None
            },
            terminal_reason: None,
            source_sequence_start: trace.checkpoint_source_range.map(|range| range.0),
            source_sequence_end: trace.checkpoint_source_range.map(|range| range.1),
            checkpoint_id: None,
            projection_through_sequence_no: trace.projection_through_sequence_no,
            cas_count: trace.frontier_cas_count,
            cas_outcome: if trace.frontier_cas_count > 0 {
                FrontierCasOutcome::Advanced
            } else if frontier_mode(&trace.frontier_effective_mode) == FrontierRuntimeMode::Shadow {
                FrontierCasOutcome::ShadowBarrier
            } else {
                FrontierCasOutcome::NotAttempted
            },
            final_guard_required: trace.frontier_final_guard_required,
            semantic_fold: trace.semantic_fold_evaluation.clone(),
        }),
        recall: RecallEvidenceSource(RecallEvidence {
            section_schema_revision: CONTEXT_CONTROL_EVIDENCE_SECTION_REVISION,
            score_revision: 1,
            configured_mode: RecallRolloutMode::ReleaseDefault,
            production_path: if trace.memory_recall_candidate_count.is_some() {
                RecallProductionPath::Normalized
            } else {
                RecallProductionPath::Legacy
            },
            runtime_reason: RecallRuntimeDecisionReason::ReleaseDefault,
            channel_count: u32::from(trace.memory_recall_candidate_count.is_some()),
            raw_hit_count: trace.memory_recall_candidate_count.unwrap_or(0),
            unique_identity_count: trace.memory_recall_scored_count.unwrap_or(0),
            merged_candidate_count: trace
                .memory_recall_candidate_count
                .unwrap_or(0)
                .saturating_sub(trace.memory_recall_scored_count.unwrap_or(0)),
            scored_count: trace.memory_recall_scored_count.unwrap_or(0),
            post_gate_count: trace.memory_recall_post_min_score_count.unwrap_or(0),
            selected_count: recall_selected,
            reason_counts: recall_reason_counts,
        }),
        calibration: CalibrationEvidenceSource(CalibrationEvidence {
            section_schema_revision: CONTEXT_CONTROL_EVIDENCE_SECTION_REVISION,
            estimator_revision: trace.estimator_revision,
            policy_revision: 1,
            configured_mode: CalibrationRolloutMode::ReleaseDefault,
            evaluation: CalibrationEvaluation::NotEvaluated,
        }),
    }
}

pub(crate) fn for_provider_attempt(
    base: &ContextControlEvidenceV2,
    route: &ModelRouteDescriptor,
    planning: &PreparedProviderAttempt,
    calibration: &ResolvedAttemptCalibration,
) -> Result<ContextControlEvidenceV2> {
    let mut evidence = base.clone();
    evidence.budget.estimator_revision = planning.raw_estimate.estimator_revision;
    evidence.budget.provider_window_units = planning.envelope.provider_window_units;
    evidence.budget.output_reserve_units = planning.envelope.output_reserve_units;
    evidence.budget.protocol_overhead_units = planning.envelope.protocol_overhead_units;
    evidence.budget.hard_input_limit_units = planning.envelope.hard_input_limit_units;
    evidence.budget.raw_estimated_input_units = planning.raw_estimate.total_input_units;
    evidence.budget.effective_estimated_input_units =
        planning.calibration_effective_estimate.total_input_units;
    evidence.budget.pressure_state = if planning.guard_decision.state == FinalGuardState::Safe {
        EvidencePressureState::Ok
    } else {
        EvidencePressureState::Critical
    };
    let provider_call_allowed = planning.guard_decision.state == FinalGuardState::Safe;
    let guard = FinalGuardEvaluation::Evaluated {
        state: planning.guard_decision.state,
        reason: planning.guard_decision.reason,
        provider_call_allowed,
    };
    evidence.budget.final_guard = guard;

    if let Some(plan) = &planning.shadow_trace.plan {
        let mut final_decisions = std::collections::BTreeMap::new();
        for decision in &plan.decisions {
            final_decisions.insert(decision.candidate_id.clone(), decision.reason);
        }
        for selected in &plan.selected {
            final_decisions
                .entry(selected.candidate_id.clone())
                .or_insert(zen_agent_domain::ContextDecisionReason::RequiredCandidate);
        }
        let mut reason_counts: Vec<ContextDecisionReasonCount> = Vec::new();
        for reason in final_decisions.values() {
            if let Some(entry) = reason_counts
                .iter_mut()
                .find(|entry| entry.reason == *reason)
            {
                entry.count += 1;
            } else {
                reason_counts.push(ContextDecisionReasonCount {
                    reason: *reason,
                    count: 1,
                });
            }
        }
        let candidate_count = final_decisions.len() as u32;
        evidence.assembly.candidate_count = candidate_count;
        evidence.assembly.decision_count = candidate_count;
        evidence.assembly.selected_candidate_count = plan.selected.len() as u32;
        evidence.assembly.dropped_candidate_count = evidence
            .assembly
            .candidate_count
            .saturating_sub(evidence.assembly.selected_candidate_count);
        evidence.assembly.decision_reason_counts = reason_counts;
        evidence.assembly.estimated_input_units = plan.estimated_input_units;
    }
    evidence.assembly.request_source = planning.request_source;
    evidence.assembly.policy_source = planning.policy_source;
    evidence.assembly.normalization_reason = planning.normalization_reason;
    if let Some(remeasurement) = &planning.shadow_trace.remeasurement {
        evidence.assembly.rendered_input_units = remeasurement.rendered_input_units;
        evidence.assembly.estimate_drift_units = remeasurement.drift_units;
    } else {
        evidence.assembly.rendered_input_units = planning.estimate.total_input_units;
        evidence.assembly.estimate_drift_units = 0;
    }
    evidence.assembly.requires_reduction = planning.shadow_trace.requires_reduction;
    evidence.assembly.planning_latency_micros =
        planning.shadow_trace.planning_latency_micros.unwrap_or(0);

    evidence.reduction.effective_units_before = planning.raw_estimate.total_input_units;
    evidence.reduction.effective_units_after = planning.estimate.total_input_units;
    evidence.reduction.final_estimated_input_units = planning.estimate.total_input_units;
    evidence.reduction.final_guard = guard;

    let (state, estimate_reason, effective_ratio_millis) = match calibration.attempt {
        AttemptCalibration::Cold { reason } => (
            CalibrationAttemptState::Cold,
            Some(match reason {
                zen_agent_domain::CalibrationRuntimeDecisionReason::PolicyRevisionMismatch => {
                    CalibrationEstimateDecisionReason::PolicyRevisionMismatch
                }
                zen_agent_domain::CalibrationRuntimeDecisionReason::UnderSampleFloor => {
                    CalibrationEstimateDecisionReason::UnderSampleFloor
                }
                _ => CalibrationEstimateDecisionReason::MissingState,
            }),
            None,
        ),
        AttemptCalibration::Shadow {
            effective_ratio_millis,
        }
        | AttemptCalibration::Production {
            effective_ratio_millis,
        } => (
            match calibration.decision.effective_production {
                CalibrationProductionPath::Cold => CalibrationAttemptState::Cold,
                CalibrationProductionPath::Calibrated => CalibrationAttemptState::Calibrated,
            },
            Some(CalibrationEstimateDecisionReason::Active),
            Some(effective_ratio_millis),
        ),
    };
    evidence.calibration.evaluation = CalibrationEvaluation::Evaluated {
        state,
        provider_id: route.provider.clone(),
        model_id: route.model.clone(),
        production_path: calibration.decision.effective_production,
        runtime_reason: calibration.decision.reason,
        estimate_reason,
        invalid_reason: None,
        raw_estimated_input_units: planning.raw_estimate.total_input_units,
        effective_estimated_input_units: planning.calibration_effective_estimate.total_input_units,
        effective_ratio_millis,
        canary_bucket: calibration.decision.canary_bucket,
    };
    evidence
        .validate()
        .context("provider-attempt context evidence is invalid")?;
    Ok(evidence)
}

pub(crate) fn project_for_provider_attempt(
    base: Option<&ContextControlEvidenceV2>,
    route: &ModelRouteDescriptor,
    planning: &PreparedProviderAttempt,
    calibration: &ResolvedAttemptCalibration,
) -> zen_agent_domain::ContextEvidenceProjectionOutcome {
    let Some(base) = base else {
        return zen_agent_domain::ContextEvidenceProjectionOutcome {
            evidence: None,
            degraded_reason: None,
        };
    };
    match for_provider_attempt(base, route, planning, calibration) {
        Ok(evidence) => zen_agent_domain::project_context_evidence_outcome(&evidence),
        Err(error) => {
            eprintln!("M4 context evidence attempt projection diagnostic: {error:#}");
            zen_agent_domain::ContextEvidenceProjectionOutcome {
                evidence: None,
                degraded_reason: Some(
                    zen_agent_domain::EvidenceProjectionDegradedReason::ProjectionFailed,
                ),
            }
        }
    }
}
