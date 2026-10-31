use std::collections::BTreeMap;

use serde::Deserialize;
use zen_agent_domain::{
    AssemblyEvidence, BudgetEvidence, CalibrationAttemptState, CalibrationEstimateDecisionReason,
    CalibrationEvaluation, CalibrationEvidence, CalibrationInvalidReason,
    CalibrationProductionPath, CalibrationRolloutMode, CalibrationRuntimeDecisionReason,
    ContextBudgetDegradedReason, ContextControlEvidenceV2, ContextDecisionReason,
    ContextDecisionReasonCount, ContextPlanningPolicyNormalizationReason,
    ContextPlanningRuntimeMode, ContextPolicySource, EvidencePressureState, FinalGuardEvaluation,
    FinalGuardReason, FinalGuardState, FrontierCasOutcome, FrontierEvidence,
    FrontierMessageSelection, FrontierRuntimeMode, FrontierRuntimePolicySource,
    FrontierRuntimeResolutionReason, FrontierSkipReason, FrontierTerminalReason,
    RecallChannelDegradedReason, RecallDecisionReason, RecallEvidence, RecallFusionReasonCount,
    RecallProductionPath, RecallRolloutMode, RecallRuntimeDecisionReason, ReductionApplyMode,
    ReductionDegradedReason, ReductionEvidence, ReductionInvocationKind, ReductionSkipReason,
    ReductionStageId, SemanticCostState, SemanticFoldAttemptState, SemanticFoldFallbackReason,
    CONTEXT_CONTROL_EVIDENCE_SCHEMA_REVISION, CONTEXT_CONTROL_EVIDENCE_SECTION_REVISION,
};

#[derive(Debug, Deserialize)]
struct ReasonCatalog {
    schema_revision: u16,
    evidence_schema_revision: u16,
    section_schema_revision: u16,
    categories: BTreeMap<String, Vec<String>>,
}

#[derive(Debug, Deserialize)]
struct SafetyCase {
    class: String,
    input: String,
    max_bytes: usize,
    expected_output: String,
    expected_redacted: bool,
}

fn catalog() -> ReasonCatalog {
    serde_json::from_str(include_str!(
        "fixtures/v0192_m4_context_evidence_reason_catalog.json"
    ))
    .expect("valid M4 reason catalog")
}

fn names(values: impl IntoIterator<Item = &'static str>) -> Vec<String> {
    values.into_iter().map(str::to_owned).collect()
}

#[test]
fn reason_catalog_matches_pre_m4_enums() {
    let catalog = catalog();
    assert_eq!(catalog.schema_revision, 1);
    assert_eq!(catalog.evidence_schema_revision, 2);
    assert_eq!(catalog.section_schema_revision, 1);

    for (category, listed) in &catalog.categories {
        let mut sorted = listed.clone();
        sorted.sort();
        assert!(
            sorted.windows(2).all(|pair| pair[0] != pair[1]),
            "duplicate reason in category {category}"
        );
    }

    let expected: BTreeMap<String, Vec<String>> = BTreeMap::from([
        (
            "context_budget_degraded",
            names(
                ContextBudgetDegradedReason::ALL.map(ContextBudgetDegradedReason::canonical_name),
            ),
        ),
        (
            "context_decision",
            names(ContextDecisionReason::ALL.map(ContextDecisionReason::canonical_name)),
        ),
        (
            "context_planning_normalization",
            names(
                ContextPlanningPolicyNormalizationReason::ALL
                    .map(ContextPlanningPolicyNormalizationReason::canonical_name),
            ),
        ),
        (
            "reduction_stage",
            names(ReductionStageId::ALL.map(ReductionStageId::canonical_name)),
        ),
        (
            "reduction_skip",
            names(ReductionSkipReason::ALL.map(ReductionSkipReason::canonical_name)),
        ),
        (
            "reduction_degraded",
            names(ReductionDegradedReason::ALL.map(ReductionDegradedReason::canonical_name)),
        ),
        (
            "final_guard",
            names(FinalGuardReason::ALL.map(FinalGuardReason::canonical_name)),
        ),
        (
            "frontier_runtime",
            names(
                FrontierRuntimeResolutionReason::ALL.map(FrontierRuntimeResolutionReason::as_str),
            ),
        ),
        (
            "frontier_skip",
            names(FrontierSkipReason::ALL.map(FrontierSkipReason::as_str)),
        ),
        (
            "frontier_terminal",
            names(FrontierTerminalReason::ALL.map(FrontierTerminalReason::as_str)),
        ),
        (
            "recall_channel_degraded",
            names(
                RecallChannelDegradedReason::ALL
                    .into_iter()
                    .filter(|r| {
                        !matches!(
                            r,
                            // This catalog freezes v0.19.2; additive reasons are
                            // covered by the exhaustive canonical round-trip below.
                            RecallChannelDegradedReason::FtsDisabled
                                | RecallChannelDegradedReason::FtsIndexNotReady
                                | RecallChannelDegradedReason::SemanticDisabled
                                | RecallChannelDegradedReason::SemanticModelNotReady
                                | RecallChannelDegradedReason::SemanticIdentityMismatch
                                | RecallChannelDegradedReason::SemanticIndexIncomplete
                                | RecallChannelDegradedReason::SemanticCapacityExceeded
                                | RecallChannelDegradedReason::SemanticCancelled
                                | RecallChannelDegradedReason::SemanticIndexCorrupt
                                | RecallChannelDegradedReason::SemanticPrivacyDenied
                        )
                    })
                    .map(RecallChannelDegradedReason::as_str),
            ),
        ),
        (
            "recall_decision",
            names(
                RecallDecisionReason::ALL
                    .into_iter()
                    .filter(|r| *r != RecallDecisionReason::VectorSourceChanged)
                    .map(RecallDecisionReason::as_str),
            ),
        ),
        (
            "recall_runtime",
            names(
                RecallRuntimeDecisionReason::ALL.map(RecallRuntimeDecisionReason::canonical_name),
            ),
        ),
        (
            "calibration_estimate",
            names(
                CalibrationEstimateDecisionReason::ALL
                    .map(CalibrationEstimateDecisionReason::canonical_name),
            ),
        ),
        (
            "calibration_runtime",
            names(
                CalibrationRuntimeDecisionReason::ALL
                    .map(CalibrationRuntimeDecisionReason::canonical_name),
            ),
        ),
        (
            "calibration_invalid",
            names(CalibrationInvalidReason::ALL.map(CalibrationInvalidReason::canonical_name)),
        ),
        (
            "semantic_attempt",
            names(SemanticFoldAttemptState::ALL.map(SemanticFoldAttemptState::as_str)),
        ),
        (
            "semantic_fallback",
            names(SemanticFoldFallbackReason::ALL.map(SemanticFoldFallbackReason::as_str)),
        ),
        (
            "semantic_cost",
            names(SemanticCostState::ALL.map(SemanticCostState::as_str)),
        ),
    ])
    .into_iter()
    .map(|(category, values)| (category.to_owned(), values))
    .collect();

    assert_eq!(catalog.categories, expected);
}

fn complete_evidence() -> ContextControlEvidenceV2 {
    ContextControlEvidenceV2 {
        schema_revision: CONTEXT_CONTROL_EVIDENCE_SCHEMA_REVISION,
        budget: BudgetEvidence {
            section_schema_revision: CONTEXT_CONTROL_EVIDENCE_SECTION_REVISION,
            estimator_revision: 1,
            provider_window_units: 8_000,
            output_reserve_units: 1_000,
            protocol_overhead_units: 256,
            hard_input_limit_units: 6_278,
            raw_estimated_input_units: 640,
            effective_estimated_input_units: 640,
            pressure_state: EvidencePressureState::Ok,
            degraded_reason: None,
            final_guard: FinalGuardEvaluation::NotEvaluated,
        },
        assembly: AssemblyEvidence {
            section_schema_revision: CONTEXT_CONTROL_EVIDENCE_SECTION_REVISION,
            request_source: ContextPlanningRuntimeMode::Planned,
            policy_source: ContextPolicySource::ReleaseDefault,
            normalization_reason: None,
            candidate_count: 5,
            decision_count: 5,
            selected_candidate_count: 3,
            dropped_candidate_count: 2,
            decision_reason_counts: vec![
                ContextDecisionReasonCount {
                    reason: ContextDecisionReason::RequiredCandidate,
                    count: 3,
                },
                ContextDecisionReasonCount {
                    reason: ContextDecisionReason::LowerRelevance,
                    count: 2,
                },
            ],
            estimated_input_units: 640,
            rendered_input_units: 640,
            estimate_drift_units: 0,
            requires_reduction: false,
            planning_latency_micros: 17,
        },
        reduction: ReductionEvidence {
            section_schema_revision: CONTEXT_CONTROL_EVIDENCE_SECTION_REVISION,
            invocation: ReductionInvocationKind::SubmitPrompt,
            apply_mode: ReductionApplyMode::NoApply,
            effective_units_before: 640,
            effective_units_after: 640,
            applied_stages: Vec::new(),
            skipped_reasons: vec![ReductionSkipReason::BelowSoftTrigger],
            degraded_reasons: Vec::new(),
            stage_remeasure_count: 0,
            final_estimated_input_units: 640,
            final_guard: FinalGuardEvaluation::NotEvaluated,
        },
        frontier: FrontierEvidence {
            section_schema_revision: CONTEXT_CONTROL_EVIDENCE_SECTION_REVISION,
            configured_mode: FrontierRuntimeMode::Bounded,
            effective_mode: FrontierRuntimeMode::Bounded,
            policy_source: FrontierRuntimePolicySource::ReleaseDefault,
            resolution_reason: FrontierRuntimeResolutionReason::ReleaseDefaultSelected,
            selection: FrontierMessageSelection::PreFrontier,
            skip_reason: Some(FrontierSkipReason::NotTriggered),
            terminal_reason: None,
            source_sequence_start: None,
            source_sequence_end: None,
            checkpoint_id: None,
            projection_through_sequence_no: None,
            cas_count: 0,
            cas_outcome: FrontierCasOutcome::NotAttempted,
            final_guard_required: true,
            semantic_fold: zen_agent_domain::SemanticFoldEvaluation::NotEvaluated,
        },
        recall: RecallEvidence {
            origin: zen_agent_domain::RecallEvidenceOrigin::LegacyProjectionUnknown,
            fusion_counts_observed: false,
            active_channels: Vec::new(),
            execution_status: None,
            vector_gate: None,
            degraded_reason: None,
            shadow: None,
            section_schema_revision: CONTEXT_CONTROL_EVIDENCE_SECTION_REVISION,
            score_revision: 1,
            configured_mode: RecallRolloutMode::ReleaseDefault,
            production_path: RecallProductionPath::Normalized,
            runtime_reason: RecallRuntimeDecisionReason::ReleaseDefault,
            channel_count: 2,
            raw_hit_count: 5,
            unique_identity_count: 4,
            merged_candidate_count: 1,
            scored_count: 4,
            post_gate_count: 3,
            selected_count: 2,
            reason_counts: vec![RecallFusionReasonCount {
                reason: RecallDecisionReason::Selected,
                count: 2,
            }],
        },
        calibration: CalibrationEvidence {
            section_schema_revision: CONTEXT_CONTROL_EVIDENCE_SECTION_REVISION,
            estimator_revision: 1,
            policy_revision: 1,
            configured_mode: CalibrationRolloutMode::ReleaseDefault,
            evaluation: CalibrationEvaluation::NotEvaluated,
        },
    }
}

#[test]
fn context_control_evidence_v2_is_complete_and_typed() {
    let evidence = complete_evidence();
    evidence.validate().expect("complete V2 evidence validates");
    let encoded = serde_json::to_string(&evidence).expect("V2 evidence serializes");
    assert_eq!(evidence.schema_revision, 2);
    assert_eq!(evidence.budget.section_schema_revision, 1);
    assert_eq!(evidence.assembly.section_schema_revision, 1);
    assert_eq!(evidence.reduction.section_schema_revision, 1);
    assert_eq!(evidence.frontier.section_schema_revision, 1);
    assert_eq!(evidence.recall.section_schema_revision, 1);
    assert_eq!(evidence.calibration.section_schema_revision, 1);
    assert!(!encoded.contains("prompt"));
    assert!(!encoded.contains("payload"));
    assert!(!encoded.contains("credential"));
}

fn assert_canonical_round_trip<T>(
    values: &[T],
    canonical_name: impl Fn(T) -> &'static str,
    parse: impl Fn(&str) -> Option<T>,
) where
    T: Copy + std::fmt::Debug + PartialEq,
{
    for value in values {
        let name = canonical_name(*value);
        assert_eq!(parse(name), Some(*value));
        assert_eq!(parse(&name.to_ascii_uppercase()), None);
        assert_eq!(parse(&format!(" {name}")), None);
    }
}

#[test]
fn canonical_reason_and_stage_parsers_are_exhaustive_and_strict() {
    assert_canonical_round_trip(
        &ContextBudgetDegradedReason::ALL,
        ContextBudgetDegradedReason::canonical_name,
        ContextBudgetDegradedReason::parse_canonical,
    );
    assert_canonical_round_trip(
        &ContextDecisionReason::ALL,
        ContextDecisionReason::canonical_name,
        ContextDecisionReason::parse_canonical,
    );
    assert_canonical_round_trip(
        &ContextPlanningPolicyNormalizationReason::ALL,
        ContextPlanningPolicyNormalizationReason::canonical_name,
        ContextPlanningPolicyNormalizationReason::parse_canonical,
    );
    assert_canonical_round_trip(
        &ReductionStageId::ALL,
        ReductionStageId::canonical_name,
        ReductionStageId::parse_canonical,
    );
    assert_canonical_round_trip(
        &ReductionSkipReason::ALL,
        ReductionSkipReason::canonical_name,
        ReductionSkipReason::parse_canonical,
    );
    assert_canonical_round_trip(
        &ReductionDegradedReason::ALL,
        ReductionDegradedReason::canonical_name,
        ReductionDegradedReason::parse_canonical,
    );
    assert_canonical_round_trip(
        &FinalGuardReason::ALL,
        FinalGuardReason::canonical_name,
        FinalGuardReason::parse_canonical,
    );
    assert_canonical_round_trip(
        &FrontierRuntimeResolutionReason::ALL,
        FrontierRuntimeResolutionReason::as_str,
        FrontierRuntimeResolutionReason::parse_canonical,
    );
    assert_canonical_round_trip(
        &FrontierSkipReason::ALL,
        FrontierSkipReason::as_str,
        FrontierSkipReason::parse_canonical,
    );
    assert_canonical_round_trip(
        &FrontierTerminalReason::ALL,
        FrontierTerminalReason::as_str,
        FrontierTerminalReason::parse_canonical,
    );
    assert_canonical_round_trip(
        &RecallChannelDegradedReason::ALL,
        RecallChannelDegradedReason::as_str,
        RecallChannelDegradedReason::parse_canonical,
    );
    assert_canonical_round_trip(
        &RecallDecisionReason::ALL,
        RecallDecisionReason::as_str,
        RecallDecisionReason::parse_canonical,
    );
    assert_canonical_round_trip(
        &RecallRuntimeDecisionReason::ALL,
        RecallRuntimeDecisionReason::canonical_name,
        RecallRuntimeDecisionReason::parse_canonical,
    );
    assert_canonical_round_trip(
        &CalibrationEstimateDecisionReason::ALL,
        CalibrationEstimateDecisionReason::canonical_name,
        CalibrationEstimateDecisionReason::parse_canonical,
    );
    assert_canonical_round_trip(
        &CalibrationRuntimeDecisionReason::ALL,
        CalibrationRuntimeDecisionReason::canonical_name,
        CalibrationRuntimeDecisionReason::parse_canonical,
    );
    assert_canonical_round_trip(
        &CalibrationInvalidReason::ALL,
        CalibrationInvalidReason::canonical_name,
        CalibrationInvalidReason::parse_canonical,
    );
    assert_canonical_round_trip(
        &EvidencePressureState::ALL,
        EvidencePressureState::canonical_name,
        EvidencePressureState::parse_canonical,
    );
}

fn assert_invalid(
    mut evidence: ContextControlEvidenceV2,
    mutate: impl FnOnce(&mut ContextControlEvidenceV2),
    expected: &str,
) {
    mutate(&mut evidence);
    let error = evidence.validate().expect_err("mutated evidence must fail");
    assert!(
        error.to_string().contains(expected),
        "expected error containing {expected:?}, got {error:#}"
    );
}

fn evaluated_calibration(provider_id: String) -> CalibrationEvaluation {
    CalibrationEvaluation::Evaluated {
        state: CalibrationAttemptState::Calibrated,
        provider_id,
        model_id: "model-a".to_owned(),
        production_path: CalibrationProductionPath::Calibrated,
        runtime_reason: CalibrationRuntimeDecisionReason::ReleaseDefault,
        estimate_reason: Some(CalibrationEstimateDecisionReason::Active),
        invalid_reason: None,
        raw_estimated_input_units: 640,
        effective_estimated_input_units: 810,
        effective_ratio_millis: Some(1_266),
        canary_bucket: Some(9_999),
    }
}

#[test]
fn context_evidence_validation_rejects_revision_count_frontier_guard_and_calibration_errors() {
    assert_invalid(
        complete_evidence(),
        |value| value.schema_revision = 1,
        "root revision",
    );
    assert_invalid(
        complete_evidence(),
        |value| value.recall.section_schema_revision = 3,
        "recall evidence section revision",
    );
    assert_invalid(
        complete_evidence(),
        |value| value.assembly.decision_reason_counts[0].count = 0,
        "reason count must be nonzero",
    );
    assert_invalid(
        complete_evidence(),
        |value| {
            value
                .assembly
                .decision_reason_counts
                .push(value.assembly.decision_reason_counts[0].clone());
        },
        "decision reasons must be unique",
    );
    assert_invalid(
        complete_evidence(),
        |value| value.assembly.decision_reason_counts[0].count = 2,
        "reason counts must conserve decisions",
    );
    assert_invalid(
        complete_evidence(),
        |value| value.frontier.terminal_reason = Some(FrontierTerminalReason::InvalidBaseIdentity),
        "mutually exclusive",
    );
    assert_invalid(
        complete_evidence(),
        |value| value.frontier.cas_count = 1,
        "CAS count and outcome",
    );
    assert_invalid(
        complete_evidence(),
        |value| value.frontier.cas_outcome = FrontierCasOutcome::ShadowBarrier,
        "shadow barrier requires shadow mode",
    );
    assert_invalid(
        complete_evidence(),
        |value| {
            value.frontier.source_sequence_start = Some(5);
            value.frontier.source_sequence_end = Some(4);
        },
        "source range is invalid",
    );
    assert_invalid(
        complete_evidence(),
        |value| value.frontier.checkpoint_id = Some(String::new()),
        "checkpoint id must not be empty",
    );
    assert_invalid(
        complete_evidence(),
        |value| {
            value.budget.final_guard = FinalGuardEvaluation::Evaluated {
                state: FinalGuardState::Safe,
                reason: FinalGuardReason::WithinHardLimit,
                provider_call_allowed: false,
            };
        },
        "final guard state",
    );
    assert_invalid(
        complete_evidence(),
        |value| value.calibration.evaluation = evaluated_calibration("界".repeat(43)),
        "provider id exceeds byte limit",
    );
    assert_invalid(
        complete_evidence(),
        |value| value.calibration.evaluation = evaluated_calibration(String::new()),
        "provider id must not be empty",
    );
    assert_invalid(
        complete_evidence(),
        |value| {
            value.calibration.evaluation = evaluated_calibration("provider-a".to_owned());
            let CalibrationEvaluation::Evaluated {
                raw_estimated_input_units,
                effective_estimated_input_units,
                ..
            } = &mut value.calibration.evaluation
            else {
                unreachable!()
            };
            *raw_estimated_input_units = 811;
            *effective_estimated_input_units = 810;
        },
        "effective estimate cannot be below raw",
    );
    assert_invalid(
        complete_evidence(),
        |value| {
            value.calibration.evaluation = evaluated_calibration("provider-a".to_owned());
            let CalibrationEvaluation::Evaluated {
                effective_ratio_millis,
                ..
            } = &mut value.calibration.evaluation
            else {
                unreachable!()
            };
            *effective_ratio_millis = Some(999);
        },
        "ratio must be at least 1000",
    );
    assert_invalid(
        complete_evidence(),
        |value| {
            value.calibration.evaluation = evaluated_calibration("provider-a".to_owned());
            let CalibrationEvaluation::Evaluated { canary_bucket, .. } =
                &mut value.calibration.evaluation
            else {
                unreachable!()
            };
            *canary_bucket = Some(10_000);
        },
        "canary bucket",
    );
    assert_invalid(
        complete_evidence(),
        |value| value.reduction.applied_stages = vec![ReductionStageId::Microcompact; 300],
        "reduction evidence section exceeds byte limit",
    );
}

#[test]
fn evaluated_states_and_all_frontier_cas_outcomes_validate() {
    let exact_identifier = format!("{}ab", "界".repeat(42));
    assert_eq!(exact_identifier.len(), 128);

    let mut calibrated = complete_evidence();
    calibrated.calibration.evaluation = evaluated_calibration(exact_identifier);
    calibrated.budget.final_guard = FinalGuardEvaluation::Evaluated {
        state: FinalGuardState::Safe,
        reason: FinalGuardReason::WithinHardLimit,
        provider_call_allowed: true,
    };
    calibrated.reduction.final_guard = FinalGuardEvaluation::Evaluated {
        state: FinalGuardState::ContextExhausted,
        reason: FinalGuardReason::FinalHardLimitExceeded,
        provider_call_allowed: false,
    };
    calibrated.validate().expect("evaluated states validate");

    for outcome in FrontierCasOutcome::ALL {
        let mut evidence = complete_evidence();
        evidence.frontier.cas_outcome = outcome;
        match outcome {
            FrontierCasOutcome::NotAttempted
            | FrontierCasOutcome::BreakerOpen
            | FrontierCasOutcome::StoreReadDegraded => {}
            FrontierCasOutcome::ShadowBarrier => {
                evidence.frontier.effective_mode = FrontierRuntimeMode::Shadow;
            }
            FrontierCasOutcome::Advanced => {
                evidence.frontier.cas_count = 1;
                evidence.frontier.selection = FrontierMessageSelection::Committed;
                evidence.frontier.skip_reason = None;
                evidence.frontier.source_sequence_start = Some(1);
                evidence.frontier.source_sequence_end = Some(9);
            }
            _ => evidence.frontier.cas_count = 1,
        }
        evidence.validate().unwrap_or_else(|error| {
            panic!("{} must validate: {error:#}", outcome.canonical_name())
        });
    }
}

#[test]
fn sanitizer_corpus_and_oversized_inputs_are_frozen() {
    let cases: Vec<SafetyCase> = serde_json::from_str(include_str!(
        "../../../scripts/fixtures/v0192-m4-context-evidence-safety-corpus.json"
    ))
    .expect("valid M4 sanitizer corpus");
    assert_eq!(cases.len(), 12);
    assert_eq!(cases[0].class, "ascii");
    assert_eq!(cases[0].input, "bounded evidence");
    assert_eq!(cases[0].expected_output, "bounded evidence");
    assert!(!cases[0].expected_redacted);
    assert_eq!(cases[1].max_bytes, 10);
    assert_eq!(cases[1].expected_output, "界界…");
    assert_eq!(
        cases.iter().filter(|case| case.expected_redacted).count(),
        7
    );

    let oversized_identifier = "界".repeat(50);
    let oversized_detail = "界".repeat(100);
    assert_eq!(oversized_identifier.len(), 150);
    assert_eq!(oversized_detail.len(), 300);
    assert!(oversized_identifier.is_char_boundary(126));
    assert!(oversized_detail.is_char_boundary(255));
}

#[test]
fn v0201_historical_recall_origin_is_unknown_and_section_two_round_trips() {
    let mut evidence = complete_evidence();
    let mut old = serde_json::to_value(&evidence).unwrap();
    for key in [
        "origin",
        "fusion_counts_observed",
        "active_channels",
        "execution_status",
        "vector_gate",
        "degraded_reason",
        "shadow",
    ] {
        old["recall"].as_object_mut().unwrap().remove(key);
    }
    let decoded: zen_agent_domain::ContextControlEvidenceV2 = serde_json::from_value(old).unwrap();
    assert_eq!(
        decoded.recall.origin,
        zen_agent_domain::RecallEvidenceOrigin::LegacyProjectionUnknown
    );
    assert!(!decoded.recall.fusion_counts_observed);
    evidence.recall.section_schema_revision = 2;
    evidence.recall.origin = zen_agent_domain::RecallEvidenceOrigin::ActualExecution;
    evidence.recall.score_revision = 3;
    evidence.validate().unwrap();
    let wire = zen_agent_domain::try_project_context_evidence(&evidence).unwrap();
    let decoded: zen_agent_domain::ContextControlEvidenceWireV2 =
        serde_json::from_slice(&serde_json::to_vec(&wire).unwrap()).unwrap();
    assert_eq!(
        decoded.recall.unwrap().origin.as_deref(),
        Some("actual_execution")
    );
    evidence.recall.section_schema_revision = 3;
    assert!(evidence.validate().is_err());
}
