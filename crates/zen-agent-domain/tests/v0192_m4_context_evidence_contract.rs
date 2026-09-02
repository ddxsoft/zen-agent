use std::collections::BTreeMap;

use serde::Deserialize;
use zen_agent_domain::{
    CalibrationEstimateDecisionReason, CalibrationInvalidReason, CalibrationRuntimeDecisionReason,
    ContextBudgetDegradedReason, ContextDecisionReason, ContextPlanningPolicyNormalizationReason,
    FinalGuardReason, FrontierRuntimeResolutionReason, FrontierSkipReason, FrontierTerminalReason,
    RecallChannelDegradedReason, RecallDecisionReason, ReductionDegradedReason,
    ReductionSkipReason, ReductionStageId,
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

fn calibration_estimate_name(reason: CalibrationEstimateDecisionReason) -> &'static str {
    match reason {
        CalibrationEstimateDecisionReason::MissingState => "missing_state",
        CalibrationEstimateDecisionReason::PolicyRevisionMismatch => "policy_revision_mismatch",
        CalibrationEstimateDecisionReason::UnderSampleFloor => "under_sample_floor",
        CalibrationEstimateDecisionReason::Active => "active",
        CalibrationEstimateDecisionReason::ArithmeticOverflow => "arithmetic_overflow",
    }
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
            names([ContextBudgetDegradedReason::ProviderWindowMissingFallback.canonical_name()]),
        ),
        (
            "context_decision",
            names([
                ContextDecisionReason::RequiredCandidate.canonical_name(),
                ContextDecisionReason::ExplicitUnitCap.canonical_name(),
                ContextDecisionReason::ExplicitByteCap.canonical_name(),
                ContextDecisionReason::BudgetExhausted.canonical_name(),
                ContextDecisionReason::LowerPriority.canonical_name(),
                ContextDecisionReason::LowerRelevance.canonical_name(),
                ContextDecisionReason::MinimumAllocationUnsatisfied.canonical_name(),
                ContextDecisionReason::CriticalInputExceedsBudget.canonical_name(),
                ContextDecisionReason::ProviderWindowMissingFallback.canonical_name(),
            ]),
        ),
        (
            "context_planning_normalization",
            names([
                ContextPlanningPolicyNormalizationReason::PipelineRequiresPlanner.canonical_name(),
                ContextPlanningPolicyNormalizationReason::PlannerRequiresPipeline.canonical_name(),
            ]),
        ),
        (
            "reduction_stage",
            names([
                ReductionStageId::ToolProjectionReload.canonical_name(),
                ReductionStageId::Microcompact.canonical_name(),
                ReductionStageId::DeterministicAutocompact.canonical_name(),
                ReductionStageId::TranscriptLlmAutocompact.canonical_name(),
            ]),
        ),
        (
            "reduction_skip",
            names([
                ReductionSkipReason::BelowSoftTrigger.canonical_name(),
                ReductionSkipReason::DisabledByPolicy.canonical_name(),
                ReductionSkipReason::ReplayRangeCovered.canonical_name(),
                ReductionSkipReason::NoEligibleInput.canonical_name(),
                ReductionSkipReason::BreakerOpen.canonical_name(),
            ]),
        ),
        (
            "reduction_degraded",
            names([
                ReductionDegradedReason::StageFailedContinue.canonical_name(),
                ReductionDegradedReason::ProvisionalRequestView.canonical_name(),
                ReductionDegradedReason::RemeasureFailed.canonical_name(),
            ]),
        ),
        (
            "final_guard",
            names([
                FinalGuardReason::WithinHardLimit.canonical_name(),
                FinalGuardReason::ReductionStillAvailable.canonical_name(),
                FinalGuardReason::FinalHardLimitExceeded.canonical_name(),
                FinalGuardReason::EnvelopeInvalid.canonical_name(),
                FinalGuardReason::PipelineIncompleteAtProviderBoundary.canonical_name(),
            ]),
        ),
        (
            "frontier_runtime",
            names([
                FrontierRuntimeResolutionReason::ReleaseDefaultSelected.as_str(),
                FrontierRuntimeResolutionReason::ExplicitWorkspaceOverride.as_str(),
                FrontierRuntimeResolutionReason::KillSwitchEnabled.as_str(),
                FrontierRuntimeResolutionReason::MissingWorkspaceOverride.as_str(),
                FrontierRuntimeResolutionReason::MalformedWorkspaceOverride.as_str(),
                FrontierRuntimeResolutionReason::UnsupportedWorkspaceOverride.as_str(),
                FrontierRuntimeResolutionReason::PolicyStoreReadDegraded.as_str(),
                FrontierRuntimeResolutionReason::PromotionGateNotSatisfied.as_str(),
            ]),
        ),
        (
            "frontier_skip",
            names([
                FrontierSkipReason::NotTriggered.as_str(),
                FrontierSkipReason::ReplayAlreadyWithinTarget.as_str(),
                FrontierSkipReason::NoFoldablePrefix.as_str(),
                FrontierSkipReason::LegacyProjectionUnsafe.as_str(),
                FrontierSkipReason::SummarySchemaInvalid.as_str(),
                FrontierSkipReason::SummaryBudgetExceeded.as_str(),
                FrontierSkipReason::ProjectionBudgetExceeded.as_str(),
                FrontierSkipReason::SecretLikeContent.as_str(),
                FrontierSkipReason::NoMeasurableBenefit.as_str(),
            ]),
        ),
        (
            "frontier_terminal",
            names([
                FrontierTerminalReason::InvalidBaseIdentity.as_str(),
                FrontierTerminalReason::NonContiguousReplay.as_str(),
                FrontierTerminalReason::ProtectedFloorBeforeTarget.as_str(),
                FrontierTerminalReason::CandidateNotMonotonic.as_str(),
                FrontierTerminalReason::CheckpointDeltaMismatch.as_str(),
                FrontierTerminalReason::CandidateRerenderFailed.as_str(),
                FrontierTerminalReason::ProtectedMessageLost.as_str(),
            ]),
        ),
        (
            "recall_channel_degraded",
            names([
                RecallChannelDegradedReason::IoTimeout.as_str(),
                RecallChannelDegradedReason::IoFailure.as_str(),
                RecallChannelDegradedReason::PayloadLimitExceeded.as_str(),
                RecallChannelDegradedReason::ProviderNativePrefilter.as_str(),
                RecallChannelDegradedReason::Unsupported.as_str(),
            ]),
        ),
        (
            "recall_decision",
            names(RecallDecisionReason::ALL.map(RecallDecisionReason::as_str)),
        ),
        (
            "recall_runtime",
            names([
                "legacy_configured",
                "shadow_configured",
                "canary_selected",
                "canary_not_selected",
                "release_default",
                "kill_switch",
            ]),
        ),
        (
            "calibration_estimate",
            names(
                [
                    CalibrationEstimateDecisionReason::MissingState,
                    CalibrationEstimateDecisionReason::PolicyRevisionMismatch,
                    CalibrationEstimateDecisionReason::UnderSampleFloor,
                    CalibrationEstimateDecisionReason::Active,
                    CalibrationEstimateDecisionReason::ArithmeticOverflow,
                ]
                .map(calibration_estimate_name),
            ),
        ),
        (
            "calibration_runtime",
            names([
                CalibrationRuntimeDecisionReason::KillSwitch.canonical_name(),
                CalibrationRuntimeDecisionReason::DiagnosticsOnly.canonical_name(),
                CalibrationRuntimeDecisionReason::Shadow.canonical_name(),
                CalibrationRuntimeDecisionReason::CanaryNotSelected.canonical_name(),
                CalibrationRuntimeDecisionReason::CanarySelected.canonical_name(),
                CalibrationRuntimeDecisionReason::ReleaseDefault.canonical_name(),
                CalibrationRuntimeDecisionReason::MissingState.canonical_name(),
                CalibrationRuntimeDecisionReason::PolicyRevisionMismatch.canonical_name(),
                CalibrationRuntimeDecisionReason::UnderSampleFloor.canonical_name(),
                CalibrationRuntimeDecisionReason::StoreReadFailed.canonical_name(),
                CalibrationRuntimeDecisionReason::InvalidConfiguration.canonical_name(),
            ]),
        ),
        (
            "calibration_invalid",
            names([
                CalibrationInvalidReason::InvocationMismatch.canonical_name(),
                CalibrationInvalidReason::ProviderMismatch.canonical_name(),
                CalibrationInvalidReason::ModelMismatch.canonical_name(),
                CalibrationInvalidReason::ZeroEstimate.canonical_name(),
                CalibrationInvalidReason::ZeroActualUsage.canonical_name(),
                CalibrationInvalidReason::ArithmeticOverflow.canonical_name(),
                CalibrationInvalidReason::PolicyInvalid.canonical_name(),
            ]),
        ),
    ])
    .into_iter()
    .map(|(category, values)| (category.to_owned(), values))
    .collect();

    assert_eq!(catalog.categories, expected);
}

#[test]
#[ignore = "M4 Task 2 defines ContextControlEvidenceV2"]
fn context_control_evidence_v2_is_complete_and_typed() {
    panic!("M4 domain V2 contract is not implemented");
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
