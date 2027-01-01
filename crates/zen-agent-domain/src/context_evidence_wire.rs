use std::fmt;

use serde::{Deserialize, Serialize};

use crate::{
    CalibrationEvaluation, ContextControlEvidenceV2, ContextEvidenceProjectionErrorKind::*,
    FinalGuardEvaluation, SemanticFoldEvaluation, CONTEXT_CONTROL_EVIDENCE_SCHEMA_REVISION,
    CONTEXT_CONTROL_EVIDENCE_SECTION_REVISION, CONTEXT_EVIDENCE_DETAIL_MAX_BYTES,
    CONTEXT_EVIDENCE_IDENTIFIER_MAX_BYTES, CONTEXT_EVIDENCE_REASON_MAX_BYTES,
    CONTEXT_EVIDENCE_ROOT_MAX_BYTES, CONTEXT_EVIDENCE_SECTION_MAX_BYTES,
};

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ContextControlEvidenceWireV2 {
    pub schema_revision: u16,
    pub budget: Option<BudgetEvidenceWire>,
    pub assembly: Option<AssemblyEvidenceWire>,
    pub reduction: Option<ReductionEvidenceWire>,
    pub frontier: Option<FrontierEvidenceWire>,
    pub recall: Option<RecallEvidenceWire>,
    pub calibration: Option<CalibrationEvidenceWire>,
}

macro_rules! wire_struct {
    ($name:ident { $($(#[$attr:meta])* $field:ident : $ty:ty),* $(,)? }) => {
        #[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
        #[serde(default)]
        pub struct $name { $($(#[$attr])* pub $field: $ty,)* }
    };
}

wire_struct!(BudgetEvidenceWire {
    section_schema_revision: Option<u16>, estimator_revision: Option<u16>,
    provider_window_units: Option<u32>, output_reserve_units: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    output_reserve_source: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    output_limit_units: Option<u32>,
    protocol_overhead_units: Option<u32>, hard_input_limit_units: Option<u32>,
    raw_estimated_input_units: Option<u32>, effective_estimated_input_units: Option<u32>,
    pressure_state: Option<String>, degraded_reason: Option<String>,
    final_guard_evaluation: Option<String>, final_guard_state: Option<String>,
    final_guard_reason: Option<String>, provider_call_allowed: Option<bool>
});

impl BudgetEvidenceWire {
    /// Only an actual attempt can distinguish an unknown limit from a known
    /// cap of the same size. Historical events do not have this information.
    pub fn record_output_limit(&mut self, limit: Option<u32>) {
        self.output_limit_units = limit;
        self.output_reserve_source = self.reserve_basis().map(str::to_owned);
    }

    fn reserve_basis(&self) -> Option<&'static str> {
        match (self.output_reserve_units?, self.output_limit_units) {
            (0, _) | (_, Some(0)) => None,
            (_, None) => Some("unknown_limit_default"),
            (reserve, Some(cap)) if reserve > cap => Some("minimum_reserve"),
            (reserve, Some(cap)) if reserve == cap => Some("effective_limit"),
            _ => None,
        }
    }
}

wire_struct!(ContextDecisionReasonCountWire { reason: Option<String>, count: Option<u32> });
wire_struct!(AssemblyEvidenceWire {
    section_schema_revision: Option<u16>, request_source: Option<String>,
    policy_source: Option<String>, normalization_reason: Option<String>,
    candidate_count: Option<u32>, decision_count: Option<u32>,
    selected_candidate_count: Option<u32>, dropped_candidate_count: Option<u32>,
    decision_reason_counts: Vec<ContextDecisionReasonCountWire>,
    estimated_input_units: Option<u32>, rendered_input_units: Option<u32>,
    estimate_drift_units: Option<i64>, requires_reduction: Option<bool>,
    planning_latency_micros: Option<u64>
});
wire_struct!(ReductionEvidenceWire {
    section_schema_revision: Option<u16>, invocation: Option<String>, apply_mode: Option<String>,
    effective_units_before: Option<u32>, effective_units_after: Option<u32>,
    applied_stages: Vec<String>, skipped_reasons: Vec<String>, degraded_reasons: Vec<String>,
    stage_remeasure_count: Option<u32>, final_estimated_input_units: Option<u32>,
    final_guard_evaluation: Option<String>, final_guard_state: Option<String>,
    final_guard_reason: Option<String>, provider_call_allowed: Option<bool>
});
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct FrontierEvidenceWire {
    pub section_schema_revision: Option<u16>,
    pub configured_mode: Option<String>,
    pub effective_mode: Option<String>,
    pub policy_source: Option<String>,
    pub resolution_reason: Option<String>,
    pub selection: Option<String>,
    pub skip_reason: Option<String>,
    pub terminal_reason: Option<String>,
    pub source_sequence_start: Option<i64>,
    pub source_sequence_end: Option<i64>,
    pub checkpoint_id: Option<String>,
    pub projection_through_sequence_no: Option<i64>,
    pub cas_count: Option<u8>,
    pub cas_outcome: Option<String>,
    pub final_guard_required: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_semantic_fold_optional"
    )]
    pub semantic_fold: Option<SemanticFoldEvidenceWire>,
}
wire_struct!(SemanticFoldEvidenceWire {
    evaluation: Option<String>, mode: Option<String>, attempt_state: Option<String>,
    fallback_reason: Option<String>, outbound_digest_sha256: Option<String>,
    outbound_policy_decision: Option<String>, outbound_policy_revision: Option<u16>,
    outbound_data_classes: Vec<String>,
    summary_bytes: Option<u32>, summary_units: Option<u32>, input_tokens: Option<u64>,
    output_tokens: Option<u64>, total_tokens: Option<u64>, estimated_cost_micros: Option<u64>,
    cost_state: Option<String>, latency_micros: Option<u64>
});

fn deserialize_semantic_fold_optional<'de, D>(
    deserializer: D,
) -> Result<Option<SemanticFoldEvidenceWire>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let raw = Option::<serde_json::Value>::deserialize(deserializer)?;
    Ok(raw.map(|value| {
        serde_json::from_value(value).unwrap_or_else(|_| SemanticFoldEvidenceWire {
            evaluation: Some("unknown".to_owned()),
            ..Default::default()
        })
    }))
}
wire_struct!(RecallFusionReasonCountWire { reason: Option<String>, count: Option<u32> });
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct RecallEvidenceWire {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub origin: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fusion_counts_observed: Option<bool>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub active_channels: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub execution_status: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub vector_gate: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub degraded_reason: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shadow: Option<crate::RecallShadowComparison>,
    pub section_schema_revision: Option<u16>,
    pub score_revision: Option<u16>,
    pub configured_mode: Option<String>,
    pub production_path: Option<String>,
    pub runtime_reason: Option<String>,
    pub channel_count: Option<u32>,
    pub raw_hit_count: Option<u32>,
    pub unique_identity_count: Option<u32>,
    pub merged_candidate_count: Option<u32>,
    pub scored_count: Option<u32>,
    pub post_gate_count: Option<u32>,
    pub selected_count: Option<u32>,
    pub reason_counts: Vec<RecallFusionReasonCountWire>,
}

wire_struct!(CalibrationEvidenceWire {
    section_schema_revision: Option<u16>, evaluation: Option<String>, state: Option<String>,
    provider_id: Option<String>, model_id: Option<String>, estimator_revision: Option<u16>,
    policy_revision: Option<u16>, configured_mode: Option<String>, production_path: Option<String>,
    runtime_reason: Option<String>, estimate_reason: Option<String>, invalid_reason: Option<String>,
    raw_estimated_input_units: Option<u32>, effective_estimated_input_units: Option<u32>,
    effective_ratio_millis: Option<u32>, canary_bucket: Option<u16>
});

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WireReason {
    Known(String),
    Unknown,
}

impl WireReason {
    pub fn parse(category: ContextEvidenceReasonCategory, value: &str) -> Self {
        if category.contains(value) {
            Self::Known(value.to_owned())
        } else {
            Self::Unknown
        }
    }
    pub fn canonical_name(&self) -> &str {
        match self {
            Self::Known(value) => value,
            Self::Unknown => "unknown",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContextEvidenceReasonCategory {
    ContextBudgetDegraded,
    ContextDecision,
    ContextPlanningNormalization,
    ReductionStage,
    ReductionSkip,
    ReductionDegraded,
    FinalGuard,
    FrontierRuntime,
    FrontierSkip,
    FrontierTerminal,
    RecallChannelDegraded,
    RecallDecision,
    RecallRuntime,
    CalibrationEstimate,
    CalibrationRuntime,
    CalibrationInvalid,
    SemanticAttempt,
    SemanticFallback,
    SemanticCost,
}

impl ContextEvidenceReasonCategory {
    fn contains(self, value: &str) -> bool {
        use crate::*;
        match self {
            Self::ContextBudgetDegraded => {
                ContextBudgetDegradedReason::parse_canonical(value).is_some()
            }
            Self::ContextDecision => ContextDecisionReason::parse_canonical(value).is_some(),
            Self::ContextPlanningNormalization => {
                ContextPlanningPolicyNormalizationReason::parse_canonical(value).is_some()
            }
            Self::ReductionStage => ReductionStageId::parse_canonical(value).is_some(),
            Self::ReductionSkip => ReductionSkipReason::parse_canonical(value).is_some(),
            Self::ReductionDegraded => ReductionDegradedReason::parse_canonical(value).is_some(),
            Self::FinalGuard => FinalGuardReason::parse_canonical(value).is_some(),
            Self::FrontierRuntime => {
                FrontierRuntimeResolutionReason::parse_canonical(value).is_some()
            }
            Self::FrontierSkip => FrontierSkipReason::parse_canonical(value).is_some(),
            Self::FrontierTerminal => FrontierTerminalReason::parse_canonical(value).is_some(),
            Self::RecallChannelDegraded => {
                RecallChannelDegradedReason::parse_canonical(value).is_some()
            }
            Self::RecallDecision => RecallDecisionReason::parse_canonical(value).is_some(),
            Self::RecallRuntime => RecallRuntimeDecisionReason::parse_canonical(value).is_some(),
            Self::CalibrationEstimate => {
                CalibrationEstimateDecisionReason::parse_canonical(value).is_some()
            }
            Self::CalibrationRuntime => {
                CalibrationRuntimeDecisionReason::parse_canonical(value).is_some()
            }
            Self::CalibrationInvalid => CalibrationInvalidReason::parse_canonical(value).is_some(),
            Self::SemanticAttempt => SemanticFoldAttemptState::parse_canonical(value).is_some(),
            Self::SemanticFallback => SemanticFoldFallbackReason::parse_canonical(value).is_some(),
            Self::SemanticCost => SemanticCostState::parse_canonical(value).is_some(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EvidenceAuthoritySource {
    V2Section,
    LegacyFlatFallback,
    MixedSectionFallback,
}
impl EvidenceAuthoritySource {
    pub const fn canonical_name(self) -> &'static str {
        match self {
            Self::V2Section => "v2_section",
            Self::LegacyFlatFallback => "legacy_flat_fallback",
            Self::MixedSectionFallback => "mixed_section_fallback",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ContextEvidenceSection {
    Budget,
    Assembly,
    Reduction,
    Frontier,
    Recall,
    Calibration,
}
impl ContextEvidenceSection {
    pub const fn canonical_name(self) -> &'static str {
        match self {
            Self::Budget => "budget",
            Self::Assembly => "assembly",
            Self::Reduction => "reduction",
            Self::Frontier => "frontier",
            Self::Recall => "recall",
            Self::Calibration => "calibration",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum EvidenceProjectionDegradedReason {
    #[serde(rename = "context_evidence_projection_degraded")]
    ProjectionFailed,
    #[serde(rename = "recall_evidence_unavailable")]
    RecallEvidenceUnavailable,
}
impl EvidenceProjectionDegradedReason {
    pub const fn canonical_name(self) -> &'static str {
        match self {
            Self::ProjectionFailed => "context_evidence_projection_degraded",
            Self::RecallEvidenceUnavailable => "recall_evidence_unavailable",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EvidenceContractConflict {
    pub section: ContextEvidenceSection,
    pub schema_revision: u16,
    pub v2_reason: String,
    pub legacy_reason: String,
    pub reason: String,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedContextControlEvidence {
    pub evidence: ContextControlEvidenceWireV2,
    pub source: EvidenceAuthoritySource,
    pub conflicts: Vec<EvidenceContractConflict>,
    pub degraded_reason: Option<EvidenceProjectionDegradedReason>,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SanitizedEvidenceText {
    pub value: String,
    pub was_truncated: bool,
    pub was_redacted: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContextEvidenceProjectionErrorKind {
    InvalidRevision,
    InvalidIdentifier,
    InvalidRange,
    SectionTooLarge,
    RootTooLarge,
    SerializationFailed,
}
impl ContextEvidenceProjectionErrorKind {
    fn canonical_name(self) -> &'static str {
        match self {
            InvalidRevision => "invalid_revision",
            InvalidIdentifier => "invalid_identifier",
            InvalidRange => "invalid_range",
            SectionTooLarge => "section_too_large",
            RootTooLarge => "root_too_large",
            SerializationFailed => "serialization_failed",
        }
    }
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContextEvidenceProjectionError {
    pub kind: ContextEvidenceProjectionErrorKind,
}
impl fmt::Display for ContextEvidenceProjectionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "context evidence projection failed: {}",
            self.kind.canonical_name()
        )
    }
}
impl std::error::Error for ContextEvidenceProjectionError {}
impl From<ContextEvidenceProjectionErrorKind> for ContextEvidenceProjectionError {
    fn from(kind: ContextEvidenceProjectionErrorKind) -> Self {
        Self { kind }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[allow(clippy::large_enum_variant)] // Frozen M4 wire payload stays inline.
pub enum PersistedWireEvidenceV2 {
    Missing,
    Valid(ContextControlEvidenceWireV2),
    Malformed(ContextEvidenceProjectionErrorKind),
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContextEvidenceProjectionOutcome {
    pub evidence: Option<ContextControlEvidenceWireV2>,
    pub degraded_reason: Option<EvidenceProjectionDegradedReason>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct LegacyContextEvidenceFlat {
    pub budget: Option<BudgetEvidenceWire>,
    pub assembly: Option<AssemblyEvidenceWire>,
    pub reduction: Option<ReductionEvidenceWire>,
    pub frontier: Option<FrontierEvidenceWire>,
    pub recall: Option<RecallEvidenceWire>,
    pub calibration: Option<CalibrationEvidenceWire>,
}

pub fn sanitize_context_evidence_identifier(
    value: &str,
) -> Result<SanitizedEvidenceText, ContextEvidenceProjectionError> {
    sanitize_bounded(value, CONTEXT_EVIDENCE_IDENTIFIER_MAX_BYTES, false, true)
}
pub fn sanitize_context_evidence_reason(
    value: &str,
) -> Result<SanitizedEvidenceText, ContextEvidenceProjectionError> {
    sanitize_bounded(value, CONTEXT_EVIDENCE_REASON_MAX_BYTES, false, true)
}
pub fn sanitize_context_evidence_detail(
    value: &str,
    max_bytes: usize,
) -> Result<SanitizedEvidenceText, ContextEvidenceProjectionError> {
    sanitize_bounded(
        value,
        max_bytes.min(CONTEXT_EVIDENCE_DETAIL_MAX_BYTES),
        true,
        false,
    )
}

fn sanitize_bounded(
    value: &str,
    max_bytes: usize,
    redact: bool,
    reject_changes: bool,
) -> Result<SanitizedEvidenceText, ContextEvidenceProjectionError> {
    if max_bytes == 0 {
        return Err(InvalidIdentifier.into());
    }
    let normalized = value
        .chars()
        .map(|ch| if ch.is_control() { ' ' } else { ch })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let lower = normalized.to_ascii_lowercase();
    let secret = [
        "bearer ",
        "api_key=",
        "api-key=",
        "begin private key",
        "credential=",
        "raw payload=",
        "raw tool output",
        "provider response",
    ]
    .iter()
    .any(|pattern| lower.contains(pattern));
    if redact && secret {
        return Ok(SanitizedEvidenceText {
            value: "redacted".to_owned(),
            was_truncated: false,
            was_redacted: true,
        });
    }
    if reject_changes
        && (normalized != value || secret || normalized.is_empty() || normalized.len() > max_bytes)
    {
        return Err(InvalidIdentifier.into());
    }
    let (output, was_truncated) = truncate_utf8(&normalized, max_bytes);
    Ok(SanitizedEvidenceText {
        value: output,
        was_truncated,
        was_redacted: false,
    })
}

fn truncate_utf8(value: &str, max_bytes: usize) -> (String, bool) {
    if value.len() <= max_bytes {
        return (value.to_owned(), false);
    }
    let ellipsis = "…";
    let suffix = if ellipsis.len() <= max_bytes {
        ellipsis
    } else {
        ""
    };
    let content_max = max_bytes.saturating_sub(suffix.len());
    let mut end = content_max.min(value.len());
    while end > 0 && !value.is_char_boundary(end) {
        end -= 1;
    }
    (format!("{}{}", &value[..end], suffix), true)
}

pub fn try_project_context_evidence(
    value: &ContextControlEvidenceV2,
) -> Result<ContextControlEvidenceWireV2, ContextEvidenceProjectionError> {
    project_with_budget(value, project_budget_wire(&value.budget))
}

impl ContextControlEvidenceWireV2 {
    pub fn try_for_provider_attempt(
        value: &ContextControlEvidenceV2,
        limit: Option<u32>,
    ) -> Result<Self, ContextEvidenceProjectionError> {
        let mut budget = project_budget_wire(&value.budget);
        budget.record_output_limit(limit);
        project_with_budget(value, budget)
    }
}

fn project_with_budget(
    value: &ContextControlEvidenceV2,
    budget: BudgetEvidenceWire,
) -> Result<ContextControlEvidenceWireV2, ContextEvidenceProjectionError> {
    if value.schema_revision != CONTEXT_CONTROL_EVIDENCE_SCHEMA_REVISION {
        return Err(InvalidRevision.into());
    }
    value
        .validate()
        .map_err(|_| ContextEvidenceProjectionError::from(InvalidRange))?;
    let wire = ContextControlEvidenceWireV2 {
        schema_revision: value.schema_revision,
        budget: Some(budget),
        assembly: Some(project_assembly_wire(&value.assembly)),
        reduction: Some(project_reduction_wire(&value.reduction)),
        frontier: Some(project_frontier_wire(&value.frontier)),
        recall: Some(project_recall_wire(&value.recall)),
        calibration: Some(project_calibration_wire(&value.calibration)),
    };
    sanitize_and_validate_wire_v2(wire)
}

fn project_final_guard_wire(
    guard: FinalGuardEvaluation,
) -> (Option<String>, Option<String>, Option<String>, Option<bool>) {
    match guard {
        FinalGuardEvaluation::NotEvaluated => (Some("not_evaluated".to_owned()), None, None, None),
        FinalGuardEvaluation::Evaluated {
            state,
            reason,
            provider_call_allowed,
        } => (
            Some("evaluated".to_owned()),
            Some(state.canonical_name().to_owned()),
            Some(reason.canonical_name().to_owned()),
            Some(provider_call_allowed),
        ),
    }
}

fn project_budget_wire(budget: &crate::BudgetEvidence) -> BudgetEvidenceWire {
    let (final_guard_evaluation, final_guard_state, final_guard_reason, provider_call_allowed) =
        project_final_guard_wire(budget.final_guard);
    BudgetEvidenceWire {
        section_schema_revision: Some(budget.section_schema_revision),
        estimator_revision: Some(budget.estimator_revision),
        provider_window_units: Some(budget.provider_window_units),
        output_reserve_units: Some(budget.output_reserve_units),
        output_reserve_source: None,
        output_limit_units: None,
        protocol_overhead_units: Some(budget.protocol_overhead_units),
        hard_input_limit_units: Some(budget.hard_input_limit_units),
        raw_estimated_input_units: Some(budget.raw_estimated_input_units),
        effective_estimated_input_units: Some(budget.effective_estimated_input_units),
        pressure_state: Some(budget.pressure_state.canonical_name().to_owned()),
        degraded_reason: budget
            .degraded_reason
            .map(|reason| reason.canonical_name().to_owned()),
        final_guard_evaluation,
        final_guard_state,
        final_guard_reason,
        provider_call_allowed,
    }
}

fn project_assembly_wire(assembly: &crate::AssemblyEvidence) -> AssemblyEvidenceWire {
    AssemblyEvidenceWire {
        section_schema_revision: Some(assembly.section_schema_revision),
        request_source: Some(assembly.request_source.canonical_name().to_owned()),
        policy_source: Some(assembly.policy_source.canonical_name().to_owned()),
        normalization_reason: assembly
            .normalization_reason
            .map(|reason| reason.canonical_name().to_owned()),
        candidate_count: Some(assembly.candidate_count),
        decision_count: Some(assembly.decision_count),
        selected_candidate_count: Some(assembly.selected_candidate_count),
        dropped_candidate_count: Some(assembly.dropped_candidate_count),
        decision_reason_counts: assembly
            .decision_reason_counts
            .iter()
            .map(|entry| ContextDecisionReasonCountWire {
                reason: Some(entry.reason.canonical_name().to_owned()),
                count: Some(entry.count),
            })
            .collect(),
        estimated_input_units: Some(assembly.estimated_input_units),
        rendered_input_units: Some(assembly.rendered_input_units),
        estimate_drift_units: Some(assembly.estimate_drift_units),
        requires_reduction: Some(assembly.requires_reduction),
        planning_latency_micros: Some(assembly.planning_latency_micros),
    }
}

fn project_reduction_wire(reduction: &crate::ReductionEvidence) -> ReductionEvidenceWire {
    let (final_guard_evaluation, final_guard_state, final_guard_reason, provider_call_allowed) =
        project_final_guard_wire(reduction.final_guard);
    ReductionEvidenceWire {
        section_schema_revision: Some(reduction.section_schema_revision),
        invocation: Some(reduction.invocation.as_str().to_owned()),
        apply_mode: Some(reduction.apply_mode.canonical_name().to_owned()),
        effective_units_before: Some(reduction.effective_units_before),
        effective_units_after: Some(reduction.effective_units_after),
        applied_stages: reduction
            .applied_stages
            .iter()
            .map(|item| item.canonical_name().to_owned())
            .collect(),
        skipped_reasons: reduction
            .skipped_reasons
            .iter()
            .map(|item| item.canonical_name().to_owned())
            .collect(),
        degraded_reasons: reduction
            .degraded_reasons
            .iter()
            .map(|item| item.canonical_name().to_owned())
            .collect(),
        stage_remeasure_count: Some(reduction.stage_remeasure_count),
        final_estimated_input_units: Some(reduction.final_estimated_input_units),
        final_guard_evaluation,
        final_guard_state,
        final_guard_reason,
        provider_call_allowed,
    }
}

fn project_semantic_fold_wire(
    semantic_fold: &SemanticFoldEvaluation,
) -> Option<SemanticFoldEvidenceWire> {
    match semantic_fold {
        SemanticFoldEvaluation::NotEvaluated => None,
        SemanticFoldEvaluation::Evaluated {
            mode,
            attempt_state,
            fallback_reason,
            outbound,
            summary_bytes,
            summary_units,
            input_tokens,
            output_tokens,
            total_tokens,
            estimated_cost_micros,
            cost_state,
            latency_micros,
        } => Some(SemanticFoldEvidenceWire {
            evaluation: Some("evaluated".to_owned()),
            mode: Some(mode.as_str().to_owned()),
            attempt_state: Some(attempt_state.as_str().to_owned()),
            fallback_reason: fallback_reason.map(|reason| reason.as_str().to_owned()),
            outbound_digest_sha256: outbound
                .as_ref()
                .map(|evidence| evidence.content_digest_sha256().to_owned()),
            outbound_policy_decision: outbound
                .as_ref()
                .map(|evidence| evidence.policy_decision().as_str().to_owned()),
            outbound_policy_revision: outbound.as_ref().map(|evidence| evidence.policy_revision()),
            outbound_data_classes: outbound
                .as_ref()
                .map(|evidence| {
                    evidence
                        .data_classes()
                        .iter()
                        .map(|class| class.as_str().to_owned())
                        .collect()
                })
                .unwrap_or_default(),
            summary_bytes: *summary_bytes,
            summary_units: *summary_units,
            input_tokens: *input_tokens,
            output_tokens: *output_tokens,
            total_tokens: *total_tokens,
            estimated_cost_micros: *estimated_cost_micros,
            cost_state: Some(cost_state.as_str().to_owned()),
            latency_micros: *latency_micros,
        }),
    }
}

fn project_frontier_wire(frontier: &crate::FrontierEvidence) -> FrontierEvidenceWire {
    FrontierEvidenceWire {
        section_schema_revision: Some(frontier.section_schema_revision),
        configured_mode: Some(frontier.configured_mode.as_str().to_owned()),
        effective_mode: Some(frontier.effective_mode.as_str().to_owned()),
        policy_source: Some(frontier.policy_source.as_str().to_owned()),
        resolution_reason: Some(frontier.resolution_reason.as_str().to_owned()),
        selection: Some(frontier.selection.as_str().to_owned()),
        skip_reason: frontier
            .skip_reason
            .map(|reason| reason.as_str().to_owned()),
        terminal_reason: frontier
            .terminal_reason
            .map(|reason| reason.as_str().to_owned()),
        source_sequence_start: frontier.source_sequence_start,
        source_sequence_end: frontier.source_sequence_end,
        checkpoint_id: frontier.checkpoint_id.clone(),
        projection_through_sequence_no: frontier.projection_through_sequence_no,
        cas_count: Some(frontier.cas_count),
        cas_outcome: Some(frontier.cas_outcome.canonical_name().to_owned()),
        final_guard_required: Some(frontier.final_guard_required),
        semantic_fold: project_semantic_fold_wire(&frontier.semantic_fold),
    }
}

fn project_recall_wire(recall: &crate::RecallEvidence) -> RecallEvidenceWire {
    RecallEvidenceWire {
        origin: Some(
            match recall.origin {
                crate::RecallEvidenceOrigin::ActualExecution => "actual_execution",
                crate::RecallEvidenceOrigin::LegacyProjectionUnknown => {
                    "legacy_projection_unknown"
                }
            }
            .into(),
        ),
        fusion_counts_observed: Some(recall.fusion_counts_observed),
        active_channels: recall
            .active_channels
            .iter()
            .map(|c| c.as_str().to_owned())
            .collect(),
        execution_status: recall.execution_status.map(|s| {
            serde_json::to_value(s)
                .expect("status")
                .as_str()
                .expect("status name")
                .to_owned()
        }),
        vector_gate: recall.vector_gate.clone(),
        degraded_reason: recall.degraded_reason.clone(),
        shadow: recall.shadow.clone(),
        section_schema_revision: Some(recall.section_schema_revision),
        score_revision: Some(recall.score_revision),
        configured_mode: Some(recall_mode(recall.configured_mode)),
        production_path: Some(recall.production_path.canonical_name().to_owned()),
        runtime_reason: Some(recall.runtime_reason.canonical_name().to_owned()),
        channel_count: Some(recall.channel_count),
        raw_hit_count: Some(recall.raw_hit_count),
        unique_identity_count: Some(recall.unique_identity_count),
        merged_candidate_count: Some(recall.merged_candidate_count),
        scored_count: Some(recall.scored_count),
        post_gate_count: Some(recall.post_gate_count),
        selected_count: Some(recall.selected_count),
        reason_counts: recall
            .reason_counts
            .iter()
            .map(|entry| RecallFusionReasonCountWire {
                reason: Some(entry.reason.as_str().to_owned()),
                count: Some(entry.count),
            })
            .collect(),
    }
}

fn project_calibration_wire(calibration: &crate::CalibrationEvidence) -> CalibrationEvidenceWire {
    let base_configured_mode = Some(calibration.configured_mode.canonical_name().to_owned());
    match &calibration.evaluation {
        CalibrationEvaluation::NotEvaluated => CalibrationEvidenceWire {
            section_schema_revision: Some(calibration.section_schema_revision),
            evaluation: Some("not_evaluated".to_owned()),
            estimator_revision: Some(calibration.estimator_revision),
            policy_revision: Some(calibration.policy_revision),
            configured_mode: base_configured_mode,
            ..Default::default()
        },
        CalibrationEvaluation::Evaluated {
            state,
            provider_id,
            model_id,
            production_path,
            runtime_reason,
            estimate_reason,
            invalid_reason,
            raw_estimated_input_units,
            effective_estimated_input_units,
            effective_ratio_millis,
            canary_bucket,
        } => CalibrationEvidenceWire {
            section_schema_revision: Some(calibration.section_schema_revision),
            evaluation: Some("evaluated".to_owned()),
            state: Some(state.canonical_name().to_owned()),
            provider_id: Some(provider_id.clone()),
            model_id: Some(model_id.clone()),
            estimator_revision: Some(calibration.estimator_revision),
            policy_revision: Some(calibration.policy_revision),
            configured_mode: base_configured_mode,
            production_path: Some(
                match production_path {
                    crate::CalibrationProductionPath::Cold => "cold",
                    crate::CalibrationProductionPath::Calibrated => "calibrated",
                }
                .to_owned(),
            ),
            runtime_reason: Some(runtime_reason.canonical_name().to_owned()),
            estimate_reason: estimate_reason.map(|reason| reason.canonical_name().to_owned()),
            invalid_reason: invalid_reason.map(|reason| reason.canonical_name().to_owned()),
            raw_estimated_input_units: Some(*raw_estimated_input_units),
            effective_estimated_input_units: Some(*effective_estimated_input_units),
            effective_ratio_millis: *effective_ratio_millis,
            canary_bucket: *canary_bucket,
        },
    }
}

fn recall_mode(value: crate::RecallRolloutMode) -> String {
    match value {
        crate::RecallRolloutMode::Legacy => "legacy",
        crate::RecallRolloutMode::Shadow => "shadow",
        crate::RecallRolloutMode::Canary => "canary",
        crate::RecallRolloutMode::ReleaseDefault => "release_default",
    }
    .to_owned()
}

pub fn project_context_evidence_outcome(
    value: &ContextControlEvidenceV2,
) -> ContextEvidenceProjectionOutcome {
    match try_project_context_evidence(value) {
        Ok(evidence) => ContextEvidenceProjectionOutcome {
            evidence: Some(evidence),
            degraded_reason: None,
        },
        Err(_) => ContextEvidenceProjectionOutcome {
            evidence: None,
            degraded_reason: Some(EvidenceProjectionDegradedReason::ProjectionFailed),
        },
    }
}

pub fn sanitize_and_validate_wire_v2(
    mut value: ContextControlEvidenceWireV2,
) -> Result<ContextControlEvidenceWireV2, ContextEvidenceProjectionError> {
    if value.schema_revision != CONTEXT_CONTROL_EVIDENCE_SCHEMA_REVISION {
        return Err(InvalidRevision.into());
    }
    macro_rules! revision {
        ($section:expr) => {
            if let Some(revision) = $section.section_schema_revision {
                if revision != CONTEXT_CONTROL_EVIDENCE_SECTION_REVISION {
                    return Err(InvalidRevision.into());
                }
            }
        };
    }
    if let Some(section) = &mut value.budget {
        revision!(section);
        sanitize_option(&mut section.pressure_state, false)?;
        // A missing or inconsistent marker must not create a provider limit.
        if section.output_reserve_source.is_none()
            || section.output_reserve_source.as_deref() != section.reserve_basis()
        {
            section.output_reserve_source = None;
            section.output_limit_units = None;
        }
        sanitize_option(&mut section.degraded_reason, false)?;
        sanitize_option(&mut section.final_guard_evaluation, false)?;
        sanitize_option(&mut section.final_guard_state, false)?;
        sanitize_option(&mut section.final_guard_reason, false)?;
        validate_guard_wire(
            &section.final_guard_evaluation,
            &section.final_guard_state,
            &section.final_guard_reason,
            section.provider_call_allowed,
        )?;
    }
    if let Some(section) = &mut value.assembly {
        revision!(section);
        sanitize_option(&mut section.request_source, false)?;
        sanitize_option(&mut section.policy_source, false)?;
        sanitize_option(&mut section.normalization_reason, false)?;
        for entry in &mut section.decision_reason_counts {
            sanitize_option(&mut entry.reason, false)?;
        }
    }
    if let Some(section) = &mut value.reduction {
        revision!(section);
        sanitize_option(&mut section.invocation, false)?;
        sanitize_option(&mut section.apply_mode, false)?;
        sanitize_vec(&mut section.applied_stages)?;
        sanitize_vec(&mut section.skipped_reasons)?;
        sanitize_vec(&mut section.degraded_reasons)?;
        sanitize_option(&mut section.final_guard_evaluation, false)?;
        sanitize_option(&mut section.final_guard_state, false)?;
        sanitize_option(&mut section.final_guard_reason, false)?;
        validate_guard_wire(
            &section.final_guard_evaluation,
            &section.final_guard_state,
            &section.final_guard_reason,
            section.provider_call_allowed,
        )?;
    }
    if let Some(section) = &mut value.frontier {
        revision!(section);
        sanitize_option(&mut section.configured_mode, false)?;
        sanitize_option(&mut section.effective_mode, false)?;
        sanitize_option(&mut section.policy_source, false)?;
        sanitize_option(&mut section.resolution_reason, false)?;
        sanitize_option(&mut section.selection, false)?;
        sanitize_option(&mut section.skip_reason, false)?;
        sanitize_option(&mut section.terminal_reason, false)?;
        sanitize_option(&mut section.checkpoint_id, true)?;
        if section.source_sequence_start.is_some() != section.source_sequence_end.is_some() {
            return Err(InvalidRange.into());
        }
        if let (Some(start), Some(end)) =
            (section.source_sequence_start, section.source_sequence_end)
        {
            if start < 0 || end < start {
                return Err(InvalidRange.into());
            }
        }
        if let Some(semantic) = &mut section.semantic_fold {
            sanitize_semantic_fold_wire(semantic);
        }
    }
    if let Some(section) = &mut value.recall {
        if section
            .section_schema_revision
            .is_some_and(|r| r != 1 && r != 2)
        {
            return Err(InvalidRevision.into());
        }
        sanitize_option(&mut section.origin, false)?;
        sanitize_option(&mut section.execution_status, false)?;
        sanitize_option(&mut section.vector_gate, false)?;
        sanitize_option(&mut section.degraded_reason, false)?;
        sanitize_vec(&mut section.active_channels)?;
        if section.active_channels.len() > 3 {
            return Err(InvalidRange.into());
        }
        if let Some(shadow) = &section.shadow {
            crate::context_evidence::validate_recall_shadow(shadow)
                .map_err(|_| ContextEvidenceProjectionError::from(InvalidRange))?;
        }
        sanitize_option(&mut section.configured_mode, false)?;
        sanitize_option(&mut section.production_path, false)?;
        sanitize_option(&mut section.runtime_reason, false)?;
        for entry in &mut section.reason_counts {
            sanitize_option(&mut entry.reason, false)?;
        }
    }
    if let Some(section) = &mut value.calibration {
        revision!(section);
        sanitize_option(&mut section.evaluation, false)?;
        sanitize_option(&mut section.state, false)?;
        sanitize_option(&mut section.provider_id, true)?;
        sanitize_option(&mut section.model_id, true)?;
        sanitize_option(&mut section.configured_mode, false)?;
        sanitize_option(&mut section.production_path, false)?;
        sanitize_option(&mut section.runtime_reason, false)?;
        sanitize_option(&mut section.estimate_reason, false)?;
        sanitize_option(&mut section.invalid_reason, false)?;
        if section.canary_bucket.is_some_and(|bucket| bucket > 9_999) {
            return Err(InvalidRange.into());
        }
        match section.evaluation.as_deref() {
            Some("not_evaluated") => {
                if section.state.is_some()
                    || section.provider_id.is_some()
                    || section.model_id.is_some()
                    || section.production_path.is_some()
                    || section.runtime_reason.is_some()
                    || section.raw_estimated_input_units.is_some()
                    || section.effective_estimated_input_units.is_some()
                {
                    return Err(InvalidRange.into());
                }
            }
            Some("evaluated") => {
                if section.state.is_none()
                    || section.provider_id.is_none()
                    || section.model_id.is_none()
                    || section.production_path.is_none()
                    || section.runtime_reason.is_none()
                    || section.raw_estimated_input_units.is_none()
                    || section.effective_estimated_input_units.is_none()
                {
                    return Err(InvalidRange.into());
                }
            }
            Some(_) => return Err(InvalidRange.into()),
            None => {}
        }
    }
    validate_sizes(&value)?;
    Ok(value)
}

fn sanitize_semantic_fold_wire(value: &mut SemanticFoldEvidenceWire) {
    fn bound_known(candidate: &mut Option<String>, is_known: impl Fn(&str) -> bool) {
        if candidate.as_deref().is_some_and(|raw| !is_known(raw)) {
            *candidate = Some("unknown".to_owned());
        }
    }
    bound_known(&mut value.evaluation, |raw| {
        matches!(raw, "evaluated" | "not_evaluated")
    });
    bound_known(&mut value.mode, |raw| {
        crate::SemanticFoldRuntimeMode::parse_canonical(raw).is_some()
    });
    bound_known(&mut value.attempt_state, |raw| {
        crate::SemanticFoldAttemptState::parse_canonical(raw).is_some()
    });
    bound_known(&mut value.fallback_reason, |raw| {
        crate::SemanticFoldFallbackReason::parse_canonical(raw).is_some()
    });
    bound_known(&mut value.cost_state, |raw| {
        crate::SemanticCostState::parse_canonical(raw).is_some()
    });
    bound_known(&mut value.outbound_policy_decision, |raw| {
        crate::SemanticPolicyDecision::parse_canonical(raw).is_some()
    });
    for class in &mut value.outbound_data_classes {
        if crate::SemanticDataClass::parse_canonical(class).is_none() {
            *class = "unknown".to_owned();
        }
    }
    if value
        .outbound_digest_sha256
        .as_deref()
        .is_some_and(|digest| {
            digest.len() != 64 || !digest.bytes().all(|byte| byte.is_ascii_hexdigit())
        })
    {
        value.outbound_digest_sha256 = None;
    } else if let Some(digest) = &mut value.outbound_digest_sha256 {
        digest.make_ascii_lowercase();
    }
    if value.evaluation.is_none() {
        *value = SemanticFoldEvidenceWire {
            evaluation: Some("not_evaluated".to_owned()),
            ..Default::default()
        };
    }
}

fn sanitize_option(
    value: &mut Option<String>,
    identifier: bool,
) -> Result<(), ContextEvidenceProjectionError> {
    if let Some(raw) = value {
        let sanitized = if identifier {
            sanitize_context_evidence_identifier(raw)?
        } else {
            sanitize_context_evidence_reason(raw)?
        };
        *raw = sanitized.value;
    }
    Ok(())
}
fn sanitize_vec(values: &mut [String]) -> Result<(), ContextEvidenceProjectionError> {
    for value in values {
        *value = sanitize_context_evidence_reason(value)?.value;
    }
    Ok(())
}

fn validate_guard_wire(
    evaluation: &Option<String>,
    state: &Option<String>,
    reason: &Option<String>,
    allowed: Option<bool>,
) -> Result<(), ContextEvidenceProjectionError> {
    match evaluation.as_deref() {
        Some("not_evaluated") => {
            if state.is_some() || reason.is_some() || allowed.is_some() {
                return Err(InvalidRange.into());
            }
        }
        Some("evaluated") => {
            if state.is_none() || reason.is_none() || allowed.is_none() {
                return Err(InvalidRange.into());
            }
        }
        Some(_) => return Err(InvalidRange.into()),
        None => {}
    }
    Ok(())
}

fn validate_sizes(
    value: &ContextControlEvidenceWireV2,
) -> Result<(), ContextEvidenceProjectionError> {
    macro_rules! size {
        ($section:expr) => {
            if let Some(section) = $section {
                if serde_json::to_vec(section)
                    .map_err(|_| ContextEvidenceProjectionError::from(SerializationFailed))?
                    .len()
                    > CONTEXT_EVIDENCE_SECTION_MAX_BYTES
                {
                    return Err(SectionTooLarge.into());
                }
            }
        };
    }
    size!(&value.budget);
    size!(&value.assembly);
    size!(&value.reduction);
    size!(&value.frontier);
    size!(&value.recall);
    size!(&value.calibration);
    if serde_json::to_vec(value)
        .map_err(|_| ContextEvidenceProjectionError::from(SerializationFailed))?
        .len()
        > CONTEXT_EVIDENCE_ROOT_MAX_BYTES
    {
        return Err(RootTooLarge.into());
    }
    Ok(())
}

pub fn parse_persisted_wire_v2(value: Option<&serde_json::Value>) -> PersistedWireEvidenceV2 {
    let Some(value) = value else {
        return PersistedWireEvidenceV2::Missing;
    };
    match serde_json::from_value::<ContextControlEvidenceWireV2>(value.clone()) {
        Ok(wire) => match sanitize_and_validate_wire_v2(wire) {
            Ok(wire) => PersistedWireEvidenceV2::Valid(wire),
            Err(error) => PersistedWireEvidenceV2::Malformed(error.kind),
        },
        Err(_) => PersistedWireEvidenceV2::Malformed(SerializationFailed),
    }
}

pub fn reconcile_context_evidence(
    persisted: PersistedWireEvidenceV2,
    mut legacy: LegacyContextEvidenceFlat,
) -> ResolvedContextControlEvidence {
    if let Some(pressure) = legacy
        .budget
        .as_mut()
        .and_then(|budget| budget.pressure_state.as_mut())
    {
        if let Some(normalized) = legacy_pressure_state(pressure) {
            *pressure = normalized.to_owned();
        }
    }
    let (mut evidence, degraded) = match persisted {
        PersistedWireEvidenceV2::Valid(value) => match sanitize_and_validate_wire_v2(value) {
            Ok(value) => (value, None),
            Err(_) => (
                ContextControlEvidenceWireV2 {
                    schema_revision: CONTEXT_CONTROL_EVIDENCE_SCHEMA_REVISION,
                    ..Default::default()
                },
                Some(EvidenceProjectionDegradedReason::ProjectionFailed),
            ),
        },
        PersistedWireEvidenceV2::Missing => (
            ContextControlEvidenceWireV2 {
                schema_revision: CONTEXT_CONTROL_EVIDENCE_SCHEMA_REVISION,
                ..Default::default()
            },
            None,
        ),
        PersistedWireEvidenceV2::Malformed(_) => (
            ContextControlEvidenceWireV2 {
                schema_revision: CONTEXT_CONTROL_EVIDENCE_SCHEMA_REVISION,
                ..Default::default()
            },
            Some(EvidenceProjectionDegradedReason::ProjectionFailed),
        ),
    };
    let mut v2_count = 0;
    let mut legacy_count = 0;
    let mut conflicts = Vec::new();
    macro_rules! merge {
        ($field:ident, $section:expr) => {{
            let legacy_value = legacy.$field;
            if evidence.$field.is_some() {
                v2_count += 1;
                if let Some(legacy_value) = legacy_value {
                    if section_values_conflict(evidence.$field.as_ref(), &legacy_value) {
                        conflicts.push(EvidenceContractConflict {
                            section: $section,
                            schema_revision: evidence.schema_revision,
                            v2_reason: section_reason(&evidence.$field),
                            legacy_reason: section_reason(&Some(legacy_value)),
                            reason: "evidence_contract_conflict".to_owned(),
                        });
                    }
                }
            } else if legacy_value.is_some() {
                evidence.$field = legacy_value;
                legacy_count += 1;
            }
        }};
    }
    merge!(budget, ContextEvidenceSection::Budget);
    merge!(assembly, ContextEvidenceSection::Assembly);
    merge!(reduction, ContextEvidenceSection::Reduction);
    merge!(frontier, ContextEvidenceSection::Frontier);
    merge!(recall, ContextEvidenceSection::Recall);
    merge!(calibration, ContextEvidenceSection::Calibration);
    conflicts.sort_by_key(|item| item.section);
    conflicts.dedup_by_key(|item| item.section);
    let source = if v2_count > 0 && legacy_count > 0 {
        EvidenceAuthoritySource::MixedSectionFallback
    } else if v2_count > 0 {
        EvidenceAuthoritySource::V2Section
    } else {
        EvidenceAuthoritySource::LegacyFlatFallback
    };
    ResolvedContextControlEvidence {
        evidence,
        source,
        conflicts,
        degraded_reason: degraded,
    }
}

fn section_values_conflict<T: Serialize>(v2: Option<&T>, legacy: &T) -> bool {
    let Some(v2) = v2 else {
        return true;
    };
    let Ok(v2) = serde_json::to_value(v2) else {
        return true;
    };
    let Ok(mut legacy) = serde_json::to_value(legacy) else {
        return true;
    };
    // Historical flat fields did not observe fusion or rollout; unknown values
    // cannot contradict a current execution with an independently observed section.
    if legacy.get("origin").and_then(serde_json::Value::as_str) == Some("legacy_projection_unknown")
    {
        if let Some(fields) = legacy.as_object_mut() {
            for key in [
                "origin",
                "fusion_counts_observed",
                "section_schema_revision",
                "production_path",
                "raw_hit_count",
                "unique_identity_count",
                "merged_candidate_count",
            ] {
                fields.remove(key);
            }
        }
    }
    !json_contains_legacy_subset(&v2, &legacy)
}

fn json_contains_legacy_subset(v2: &serde_json::Value, legacy: &serde_json::Value) -> bool {
    match legacy {
        serde_json::Value::Null => true,
        serde_json::Value::Array(items) if items.is_empty() => true,
        serde_json::Value::Object(fields) => fields.iter().all(|(key, legacy_value)| {
            legacy_value.is_null()
                || matches!(legacy_value, serde_json::Value::Array(items) if items.is_empty())
                || v2
                    .get(key)
                    .is_some_and(|v2_value| json_contains_legacy_subset(v2_value, legacy_value))
        }),
        _ => v2 == legacy,
    }
}

fn section_reason<T: Serialize>(value: &Option<T>) -> String {
    value
        .as_ref()
        .and_then(|section| serde_json::to_value(section).ok())
        .and_then(|value| {
            [
                "runtime_reason",
                "resolution_reason",
                "final_guard_reason",
                "pressure_state",
            ]
            .iter()
            .find_map(|key| {
                value
                    .get(key)
                    .and_then(|item| item.as_str())
                    .map(str::to_owned)
            })
        })
        .unwrap_or_else(|| "none".to_owned())
}

fn legacy_pressure_state(value: &str) -> Option<&'static str> {
    match value {
        "OK" | "ok" => Some("ok"),
        "WARNING" | "warning" => Some("warning"),
        "CRITICAL" | "critical" => Some("critical"),
        _ => None,
    }
}
