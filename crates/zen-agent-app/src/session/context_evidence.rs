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
        context_planning::preparation::{PreparedProviderAttempt, RejectedAttemptMeasurement},
        reduction::guard::FinalGuardDecision,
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
pub(crate) struct RecallEvidenceSource(pub Option<RecallEvidence>);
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

/// The reduction pipeline completes before provider preparation. Its stage
/// counts remain available even when optional diagnostics cannot be built.
#[derive(Debug, Clone, Default)]
pub(crate) struct AttemptEvidenceBase {
    pub(crate) baseline: Option<super::context_attempt::AttemptBaseline>,
    pub(crate) drops: std::collections::BTreeMap<String, u32>,
    pub(crate) pending_frontier:
        Option<std::sync::Arc<crate::app::frontier_rollout::PendingFrontier>>,
    pub control: Option<ContextControlEvidenceV2>,
    pub reduction: crate::session::reduction::AppliedSubmitPromptReduction,
}

fn pressure_drops(trace: &PromptAssemblyTrace) -> std::collections::BTreeMap<String, u32> {
    let mut counts = std::collections::BTreeMap::new();
    for drop in &trace.dropped_sections {
        if zen_agent_domain::context_drop_reason(&drop.reason_code) {
            *counts.entry(drop.reason_code.clone()).or_default() += 1;
        }
    }
    counts
}

impl AttemptEvidenceBase {
    pub(crate) fn from_trace(trace: &mut PromptAssemblyTrace) -> Self {
        let source = source_from_prompt_trace(trace);
        let control = build_context_evidence(&source).ok();
        trace.context_evidence_source = Some(source);
        Self {
            control,
            baseline: trace.attempt_baseline.take(),
            drops: pressure_drops(trace),
            pending_frontier: trace.pending_frontier.take(),
            reduction: trace.applied_reduction,
        }
    }

    pub(crate) fn replace_reduction(&mut self, trace: &PromptAssemblyTrace) {
        self.baseline = trace.attempt_baseline.clone();
        self.drops = pressure_drops(trace);
        self.pending_frontier = trace.pending_frontier.clone();
        self.reduction = trace.applied_reduction;
        if let Some(control) = &mut self.control {
            // A tool recheck has its own policy and fold/CAS decisions, even
            // when it retains the same checkpoint in the rendered request.
            let source = source_from_prompt_trace(trace);
            control.reduction = source.reduction.0;
            control.frontier = source.frontier.0;
        }
    }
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
        recall: source
            .recall
            .0
            .clone()
            .context("recall evidence unavailable")?,
        calibration: source.calibration.0.clone(),
    };
    evidence.validate()?;
    Ok(evidence)
}

pub(crate) fn build_context_evidence_projection(
    source: &ContextEvidenceSource,
) -> zen_agent_domain::ContextEvidenceProjectionOutcome {
    if source.recall.0.is_none() {
        return zen_agent_domain::ContextEvidenceProjectionOutcome {
            evidence: None,
            degraded_reason: Some(
                zen_agent_domain::EvidenceProjectionDegradedReason::RecallEvidenceUnavailable,
            ),
        };
    }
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

fn reduction_from_trace(trace: &PromptAssemblyTrace) -> ReductionEvidence {
    use zen_agent_domain::{ReductionApplyMode, ReductionInvocationKind, ReductionSkipReason};

    ReductionEvidence {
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
            .filter_map(|value| zen_agent_domain::ReductionDegradedReason::parse_canonical(value))
            .collect(),
        stage_remeasure_count: trace.reduction_stage_remeasure_count,
        final_estimated_input_units: trace
            .reduction_final_estimated_input_units
            .unwrap_or(trace.current_estimated_input_units),
        final_guard: FinalGuardEvaluation::NotEvaluated,
    }
}

pub(crate) fn source_from_prompt_trace(trace: &PromptAssemblyTrace) -> ContextEvidenceSource {
    use zen_agent_domain::{
        CalibrationRolloutMode, ContextPolicySource, FrontierMessageSelection, FrontierRuntimeMode,
        FrontierRuntimePolicySource, FrontierRuntimeResolutionReason, FrontierSkipReason,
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
            degraded_reason: envelope.and_then(|value| value.degraded_reason),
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
        reduction: ReductionEvidenceSource(reduction_from_trace(trace)),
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
        recall: RecallEvidenceSource(trace.recall_evidence.clone()),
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
    configured_mode: zen_agent_domain::CalibrationRolloutMode,
) -> Result<ContextControlEvidenceV2> {
    let mut evidence = base.clone();
    evidence.budget.estimator_revision = planning.raw_estimate.estimator_revision;
    evidence.budget.provider_window_units = planning.envelope.provider_window_units;
    evidence.budget.output_reserve_units = planning.envelope.output_reserve_units;
    evidence.budget.degraded_reason = planning.envelope.degraded_reason;
    evidence.budget.protocol_overhead_units = planning.envelope.protocol_overhead_units;
    evidence.budget.hard_input_limit_units = planning.envelope.hard_input_limit_units;
    evidence.budget.raw_estimated_input_units = planning.raw_estimate.total_input_units;
    // Shadow comparison belongs to the calibration section only. The budget
    // reports the estimate that actually determined the dispatch decision.
    evidence.budget.effective_estimated_input_units = planning.estimate.total_input_units;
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
    evidence.calibration.configured_mode = configured_mode;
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

/// Present only what was actually measured. Old flat records used two zeros
/// for preparation failures, while a valid envelope always has a positive limit.
pub(crate) fn final_guard_evidence(
    state: &str,
    reason: &str,
    allowed: bool,
    measurement: Option<(u32, u32)>,
) -> zen_agent_domain::ContextControlEvidenceWireV2 {
    use zen_agent_domain::{
        BudgetEvidenceWire, ContextControlEvidenceWireV2, ReductionEvidenceWire,
    };
    let revision = Some(CONTEXT_CONTROL_EVIDENCE_SECTION_REVISION);
    let measured = measurement.is_some();
    let evaluation = if measured {
        "evaluated"
    } else {
        "not_evaluated"
    };
    let estimate = measurement.map(|(estimate, _)| estimate);
    ContextControlEvidenceWireV2 {
        schema_revision: CONTEXT_CONTROL_EVIDENCE_SCHEMA_REVISION,
        budget: Some(BudgetEvidenceWire {
            section_schema_revision: revision,
            hard_input_limit_units: measurement.map(|(_, limit)| limit),
            effective_estimated_input_units: estimate,
            final_guard_evaluation: Some(evaluation.to_owned()),
            final_guard_state: measured.then(|| state.to_owned()),
            final_guard_reason: measured.then(|| reason.to_owned()),
            provider_call_allowed: measured.then_some(allowed),
            ..Default::default()
        }),
        reduction: Some(ReductionEvidenceWire {
            section_schema_revision: revision,
            effective_units_after: estimate,
            final_estimated_input_units: estimate,
            final_guard_evaluation: Some(evaluation.to_owned()),
            final_guard_state: measured.then(|| state.to_owned()),
            final_guard_reason: measured.then(|| reason.to_owned()),
            provider_call_allowed: measured.then_some(allowed),
            ..Default::default()
        }),
        ..Default::default()
    }
}

pub(crate) fn blocked_attempt_evidence(
    state: &str,
    reason: &str,
    measured: Option<&RejectedAttemptMeasurement>,
) -> zen_agent_domain::ContextControlEvidenceWireV2 {
    let Some(measured) = measured else {
        return final_guard_evidence(state, reason, false, None);
    };
    measured_guard_evidence(
        measured.guard,
        &measured.envelope,
        measured.raw_input_units,
        measured.output_limit,
    )
}

fn measured_guard_evidence(
    guard: FinalGuardDecision,
    envelope: &zen_agent_domain::ContextBudgetEnvelope,
    raw_input_units: u32,
    output_limit: Option<u32>,
) -> zen_agent_domain::ContextControlEvidenceWireV2 {
    let mut evidence = final_guard_evidence(
        guard.state.canonical_name(),
        guard.reason.canonical_name(),
        guard.state == FinalGuardState::Safe,
        Some((guard.estimated_input_units, guard.hard_input_limit_units)),
    );
    if let Some(budget) = &mut evidence.budget {
        budget.estimator_revision = Some(envelope.estimator_revision);
        budget.provider_window_units = Some(envelope.provider_window_units);
        budget.protocol_overhead_units = Some(envelope.protocol_overhead_units);
        budget.output_reserve_units = Some(envelope.output_reserve_units);
        budget.degraded_reason = envelope
            .degraded_reason
            .map(|r| r.canonical_name().to_owned());
        budget.raw_estimated_input_units = Some(raw_input_units);
        budget.record_output_limit(output_limit);
    }
    evidence
}

pub(crate) fn project_for_provider_attempt(
    base: Option<&ContextControlEvidenceV2>,
    route: &ModelRouteDescriptor,
    planning: &PreparedProviderAttempt,
    calibration: &ResolvedAttemptCalibration,
    configured_mode: zen_agent_domain::CalibrationRolloutMode,
    reused_range: Option<zen_agent_domain::SourceSequenceRange>,
) -> zen_agent_domain::ContextEvidenceProjectionOutcome {
    let Some(base) = base else {
        // A resumed turn may have no assembly or recall trace. Its final
        // provider request still has an independently measured guard decision.
        return zen_agent_domain::ContextEvidenceProjectionOutcome {
            evidence: Some(measured_guard_evidence(
                planning.guard_decision,
                &planning.envelope,
                planning.raw_estimate.total_input_units,
                planning.output_limit(),
            )),
            degraded_reason: None,
        };
    };
    let projection = for_provider_attempt(base, route, planning, calibration, configured_mode)
        .and_then(|mut value| {
            // Only restore provenance verified against this final request.
            // Keep it local to this attempt so another retry can drop it.
            if value.reduction.invocation
                == zen_agent_domain::ReductionInvocationKind::ToolLoopRecheck
                && value.frontier.cas_count == 0
            {
                if let Some(range) = reused_range {
                    value.frontier.source_sequence_start = Some(range.start);
                    value.frontier.source_sequence_end = Some(range.end);
                    value.frontier.projection_through_sequence_no = Some(range.end);
                }
            }
            zen_agent_domain::ContextControlEvidenceWireV2::try_for_provider_attempt(
                &value,
                planning.output_limit(),
            )
            .map_err(Into::into)
        });
    match projection {
        Ok(evidence) => zen_agent_domain::ContextEvidenceProjectionOutcome {
            evidence: Some(evidence),
            degraded_reason: None,
        },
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

#[cfg(test)]
mod reliability_tests {
    #[test]
    fn v0201_untyped_summary_does_not_generate_recall_evidence() {
        let mut trace =
            crate::session::workflow::submit_prompt::build_prompt_pressure_trace_for_messages(
                &[],
                Default::default(),
            );
        trace.memory_recall_candidate_count = Some(50);
        trace.memory_recall_scored_count = Some(40);
        let source = super::source_from_prompt_trace(&trace);
        let projection = super::build_context_evidence_projection(&source);
        assert!(projection.evidence.is_none());
        assert_eq!(
            projection.degraded_reason,
            Some(zen_agent_domain::EvidenceProjectionDegradedReason::RecallEvidenceUnavailable)
        );
    }
}
