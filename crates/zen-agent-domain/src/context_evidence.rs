use std::collections::BTreeSet;

use anyhow::{ensure, Context, Result};
use serde::{Deserialize, Serialize};

use crate::{
    CalibrationEstimateDecisionReason, CalibrationInvalidReason, CalibrationProductionPath,
    CalibrationRolloutMode, CalibrationRuntimeDecisionReason, ContextBudgetDegradedReason,
    ContextDecisionReason, ContextPlanningPolicyNormalizationReason, ContextPlanningRuntimeMode,
    ContextPolicySource, FinalGuardReason, FinalGuardState, FrontierMessageSelection,
    FrontierRuntimeMode, FrontierRuntimePolicySource, FrontierRuntimeResolutionReason,
    FrontierSkipReason, FrontierTerminalReason, RecallFusionReasonCount, RecallProductionPath,
    RecallRolloutMode, RecallRuntimeDecisionReason, ReductionApplyMode, ReductionDegradedReason,
    ReductionInvocationKind, ReductionSkipReason, ReductionStageId, SemanticCostState,
    SemanticFoldAttemptState, SemanticFoldFallbackReason, SemanticFoldRuntimeMode,
    SemanticOutboundEvidence, SemanticPolicyDecision,
};

pub const CONTEXT_CONTROL_EVIDENCE_SCHEMA_REVISION: u16 = 2;
pub const CONTEXT_CONTROL_EVIDENCE_SECTION_REVISION: u16 = 1;
pub const CONTEXT_EVIDENCE_IDENTIFIER_MAX_BYTES: usize = 128;
pub const CONTEXT_EVIDENCE_REASON_MAX_BYTES: usize = 64;
pub const CONTEXT_EVIDENCE_DETAIL_MAX_BYTES: usize = 256;
pub const CONTEXT_EVIDENCE_SECTION_MAX_BYTES: usize = 2_048;
pub const CONTEXT_EVIDENCE_ROOT_MAX_BYTES: usize = 8_192;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContextControlEvidenceV2 {
    pub schema_revision: u16,
    pub budget: BudgetEvidence,
    pub assembly: AssemblyEvidence,
    pub reduction: ReductionEvidence,
    pub frontier: FrontierEvidence,
    pub recall: RecallEvidence,
    pub calibration: CalibrationEvidence,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BudgetEvidence {
    pub section_schema_revision: u16,
    pub estimator_revision: u16,
    pub provider_window_units: u32,
    pub output_reserve_units: u32,
    pub protocol_overhead_units: u32,
    pub hard_input_limit_units: u32,
    pub raw_estimated_input_units: u32,
    pub effective_estimated_input_units: u32,
    pub pressure_state: EvidencePressureState,
    pub degraded_reason: Option<ContextBudgetDegradedReason>,
    pub final_guard: FinalGuardEvaluation,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContextDecisionReasonCount {
    pub reason: ContextDecisionReason,
    pub count: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AssemblyEvidence {
    pub section_schema_revision: u16,
    pub request_source: ContextPlanningRuntimeMode,
    pub policy_source: ContextPolicySource,
    pub normalization_reason: Option<ContextPlanningPolicyNormalizationReason>,
    pub candidate_count: u32,
    pub decision_count: u32,
    pub selected_candidate_count: u32,
    pub dropped_candidate_count: u32,
    pub decision_reason_counts: Vec<ContextDecisionReasonCount>,
    pub estimated_input_units: u32,
    pub rendered_input_units: u32,
    pub estimate_drift_units: i64,
    pub requires_reduction: bool,
    pub planning_latency_micros: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReductionEvidence {
    pub section_schema_revision: u16,
    pub invocation: ReductionInvocationKind,
    pub apply_mode: ReductionApplyMode,
    pub effective_units_before: u32,
    pub effective_units_after: u32,
    pub applied_stages: Vec<ReductionStageId>,
    pub skipped_reasons: Vec<ReductionSkipReason>,
    pub degraded_reasons: Vec<ReductionDegradedReason>,
    pub stage_remeasure_count: u32,
    pub final_estimated_input_units: u32,
    pub final_guard: FinalGuardEvaluation,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FrontierEvidence {
    pub section_schema_revision: u16,
    pub configured_mode: FrontierRuntimeMode,
    pub effective_mode: FrontierRuntimeMode,
    pub policy_source: FrontierRuntimePolicySource,
    pub resolution_reason: FrontierRuntimeResolutionReason,
    pub selection: FrontierMessageSelection,
    pub skip_reason: Option<FrontierSkipReason>,
    pub terminal_reason: Option<FrontierTerminalReason>,
    pub source_sequence_start: Option<i64>,
    pub source_sequence_end: Option<i64>,
    pub checkpoint_id: Option<String>,
    pub projection_through_sequence_no: Option<i64>,
    pub cas_count: u8,
    pub cas_outcome: FrontierCasOutcome,
    pub final_guard_required: bool,
    #[serde(default)]
    pub semantic_fold: SemanticFoldEvaluation,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SemanticFoldEvaluation {
    #[default]
    NotEvaluated,
    Evaluated {
        mode: SemanticFoldRuntimeMode,
        attempt_state: SemanticFoldAttemptState,
        fallback_reason: Option<SemanticFoldFallbackReason>,
        outbound: Option<SemanticOutboundEvidence>,
        summary_bytes: Option<u32>,
        summary_units: Option<u32>,
        input_tokens: Option<u64>,
        output_tokens: Option<u64>,
        total_tokens: Option<u64>,
        estimated_cost_micros: Option<u64>,
        cost_state: SemanticCostState,
        latency_micros: Option<u64>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecallEvidence {
    #[serde(default)]
    pub origin: RecallEvidenceOrigin,
    #[serde(default)]
    pub fusion_counts_observed: bool,
    #[serde(default)]
    pub active_channels: Vec<crate::RecallChannel>,
    #[serde(default)]
    pub execution_status: Option<crate::MemoryRecallExecutionStatus>,
    #[serde(default)]
    pub vector_gate: Option<String>,
    #[serde(default)]
    pub degraded_reason: Option<String>,
    #[serde(default)]
    pub shadow: Option<RecallShadowComparison>,
    pub section_schema_revision: u16,
    pub score_revision: u16,
    pub configured_mode: RecallRolloutMode,
    pub production_path: RecallProductionPath,
    pub runtime_reason: RecallRuntimeDecisionReason,
    pub channel_count: u32,
    pub raw_hit_count: u32,
    pub unique_identity_count: u32,
    pub merged_candidate_count: u32,
    pub scored_count: u32,
    pub post_gate_count: u32,
    pub selected_count: u32,
    pub reason_counts: Vec<RecallFusionReasonCount>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RecallEvidenceOrigin {
    #[default]
    LegacyProjectionUnknown,
    ActualExecution,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecallShadowComparison {
    pub production_only_count: u32,
    pub shadow_only_count: u32,
    pub rank_changed_count: u32,
    pub production_ranking_digest: String,
    pub shadow_ranking_digest: Option<String>,
    pub production_score_revision: u16,
    pub shadow_score_revision: Option<u16>,
    pub shadow_policy_digest: Option<String>,
    pub failure: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CalibrationEvidence {
    pub section_schema_revision: u16,
    pub estimator_revision: u16,
    pub policy_revision: u16,
    pub configured_mode: CalibrationRolloutMode,
    pub evaluation: CalibrationEvaluation,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CalibrationEvaluation {
    NotEvaluated,
    Evaluated {
        state: CalibrationAttemptState,
        provider_id: String,
        model_id: String,
        production_path: CalibrationProductionPath,
        runtime_reason: CalibrationRuntimeDecisionReason,
        estimate_reason: Option<CalibrationEstimateDecisionReason>,
        invalid_reason: Option<CalibrationInvalidReason>,
        raw_estimated_input_units: u32,
        effective_estimated_input_units: u32,
        effective_ratio_millis: Option<u32>,
        canary_bucket: Option<u16>,
    },
}

impl CalibrationEvaluation {
    pub const fn canonical_name(&self) -> &'static str {
        match self {
            Self::NotEvaluated => "not_evaluated",
            Self::Evaluated { .. } => "evaluated",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CalibrationAttemptState {
    Cold,
    Calibrated,
    Invalid,
}

impl CalibrationAttemptState {
    pub const ALL: [Self; 3] = [Self::Cold, Self::Calibrated, Self::Invalid];

    pub const fn canonical_name(self) -> &'static str {
        match self {
            Self::Cold => "cold",
            Self::Calibrated => "calibrated",
            Self::Invalid => "invalid",
        }
    }

    pub fn parse_canonical(value: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|candidate| candidate.canonical_name() == value)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FinalGuardEvaluation {
    NotEvaluated,
    Evaluated {
        state: FinalGuardState,
        reason: FinalGuardReason,
        provider_call_allowed: bool,
    },
}

impl FinalGuardEvaluation {
    pub const fn canonical_name(self) -> &'static str {
        match self {
            Self::NotEvaluated => "not_evaluated",
            Self::Evaluated { .. } => "evaluated",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FrontierCasOutcome {
    NotAttempted,
    ShadowBarrier,
    Advanced,
    Rejected,
    ConflictExhausted,
    NoCandidateAfterRecompute,
    BreakerOpen,
    StoreReadDegraded,
    StoreCommitDegraded,
}

impl FrontierCasOutcome {
    pub const ALL: [Self; 9] = [
        Self::NotAttempted,
        Self::ShadowBarrier,
        Self::Advanced,
        Self::Rejected,
        Self::ConflictExhausted,
        Self::NoCandidateAfterRecompute,
        Self::BreakerOpen,
        Self::StoreReadDegraded,
        Self::StoreCommitDegraded,
    ];

    pub const fn canonical_name(self) -> &'static str {
        match self {
            Self::NotAttempted => "not_attempted",
            Self::ShadowBarrier => "shadow_barrier",
            Self::Advanced => "advanced",
            Self::Rejected => "rejected",
            Self::ConflictExhausted => "conflict_exhausted",
            Self::NoCandidateAfterRecompute => "no_candidate_after_recompute",
            Self::BreakerOpen => "breaker_open",
            Self::StoreReadDegraded => "store_read_degraded",
            Self::StoreCommitDegraded => "store_commit_degraded",
        }
    }

    pub fn parse_canonical(value: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|candidate| candidate.canonical_name() == value)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EvidencePressureState {
    Ok,
    Warning,
    Critical,
}

impl EvidencePressureState {
    pub const ALL: [Self; 3] = [Self::Ok, Self::Warning, Self::Critical];

    pub const fn canonical_name(self) -> &'static str {
        match self {
            Self::Ok => "ok",
            Self::Warning => "warning",
            Self::Critical => "critical",
        }
    }

    pub fn parse_canonical(value: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|candidate| candidate.canonical_name() == value)
    }
}

impl ContextControlEvidenceV2 {
    pub fn validate(&self) -> Result<()> {
        ensure!(
            self.schema_revision == CONTEXT_CONTROL_EVIDENCE_SCHEMA_REVISION,
            "context evidence root revision must be 2"
        );
        for (name, revision) in [
            ("budget", self.budget.section_schema_revision),
            ("assembly", self.assembly.section_schema_revision),
            ("reduction", self.reduction.section_schema_revision),
            ("frontier", self.frontier.section_schema_revision),
            ("recall", self.recall.section_schema_revision),
            ("calibration", self.calibration.section_schema_revision),
        ] {
            ensure!(
                revision == CONTEXT_CONTROL_EVIDENCE_SECTION_REVISION
                    || (name == "recall" && revision == 2),
                "unsupported {name} evidence section revision"
            );
        }

        ensure!(
            self.recall.active_channels.len() <= 3,
            "too many recall channels"
        );
        if let Some(shadow) = &self.recall.shadow {
            validate_recall_shadow(shadow)?;
        }
        if self.recall.origin == RecallEvidenceOrigin::ActualExecution {
            ensure!(
                self.recall.section_schema_revision == 2,
                "actual recall evidence requires section 2"
            );
        }
        self.validate_assembly()?;
        self.validate_reduction()?;
        self.validate_frontier()?;
        validate_final_guard(self.budget.final_guard)?;
        self.validate_calibration()?;

        validate_section_size("budget", &self.budget)?;
        validate_section_size("assembly", &self.assembly)?;
        validate_section_size("reduction", &self.reduction)?;
        validate_section_size("frontier", &self.frontier)?;
        validate_section_size("recall", &self.recall)?;
        validate_section_size("calibration", &self.calibration)?;
        let root_size = serde_json::to_vec(self)
            .context("context evidence root encoding failed")?
            .len();
        ensure!(
            root_size <= CONTEXT_EVIDENCE_ROOT_MAX_BYTES,
            "context evidence root exceeds byte limit"
        );
        Ok(())
    }

    fn validate_assembly(&self) -> Result<()> {
        ensure!(
            self.assembly.selected_candidate_count + self.assembly.dropped_candidate_count
                == self.assembly.candidate_count,
            "assembly selected and dropped counts must conserve candidates"
        );
        ensure!(
            self.assembly.decision_count == self.assembly.candidate_count,
            "assembly decision count must equal candidate count"
        );
        let mut reasons = BTreeSet::new();
        let mut total = 0_u32;
        for count in &self.assembly.decision_reason_counts {
            ensure!(count.count > 0, "assembly reason count must be nonzero");
            ensure!(
                reasons.insert(count.reason.canonical_name()),
                "assembly decision reasons must be unique"
            );
            total = total
                .checked_add(count.count)
                .context("assembly decision reason total overflow")?;
        }
        ensure!(
            total == self.assembly.decision_count,
            "assembly decision reason counts must conserve decisions"
        );
        Ok(())
    }

    fn validate_reduction(&self) -> Result<()> {
        ensure!(
            self.reduction.effective_units_after <= self.reduction.effective_units_before,
            "reduction cannot increase effective units"
        );
        ensure!(
            self.reduction.final_estimated_input_units == self.reduction.effective_units_after,
            "reduction final estimate must equal effective units after"
        );
        validate_final_guard(self.reduction.final_guard)
    }

    fn validate_frontier(&self) -> Result<()> {
        ensure!(
            !(self.frontier.skip_reason.is_some() && self.frontier.terminal_reason.is_some()),
            "frontier skip and terminal reasons are mutually exclusive"
        );
        if self.frontier.skip_reason.is_some() || self.frontier.terminal_reason.is_some() {
            ensure!(
                self.frontier.selection == FrontierMessageSelection::PreFrontier,
                "frontier skip or terminal reason requires pre-frontier selection"
            );
        }
        ensure!(
            self.frontier.source_sequence_start.is_some()
                == self.frontier.source_sequence_end.is_some(),
            "frontier source range must be complete"
        );
        if let (Some(start), Some(end)) = (
            self.frontier.source_sequence_start,
            self.frontier.source_sequence_end,
        ) {
            ensure!(
                start >= 0 && end >= start,
                "frontier source range is invalid"
            );
        }
        if self.frontier.projection_through_sequence_no.is_some() {
            ensure!(
                self.frontier.source_sequence_end.is_some(),
                "frontier projection sequence requires a source range"
            );
        }
        if let Some(checkpoint_id) = &self.frontier.checkpoint_id {
            validate_identifier("frontier checkpoint id", checkpoint_id)?;
        }
        ensure!(
            self.frontier.final_guard_required,
            "frontier evidence must require the final guard"
        );
        let no_cas = matches!(
            self.frontier.cas_outcome,
            FrontierCasOutcome::NotAttempted
                | FrontierCasOutcome::ShadowBarrier
                | FrontierCasOutcome::BreakerOpen
                | FrontierCasOutcome::StoreReadDegraded
        );
        ensure!(
            (no_cas && self.frontier.cas_count == 0) || (!no_cas && self.frontier.cas_count > 0),
            "frontier CAS count and outcome are inconsistent"
        );
        if self.frontier.cas_outcome == FrontierCasOutcome::ShadowBarrier {
            ensure!(
                self.frontier.effective_mode == FrontierRuntimeMode::Shadow,
                "frontier shadow barrier requires shadow mode"
            );
        }
        if self.frontier.cas_outcome == FrontierCasOutcome::Advanced {
            ensure!(
                matches!(
                    self.frontier.selection,
                    FrontierMessageSelection::Committed
                        | FrontierMessageSelection::RecomputedCommitted
                ),
                "advanced frontier CAS requires a committed selection"
            );
        }
        validate_semantic_fold(&self.frontier.semantic_fold)?;
        Ok(())
    }

    fn validate_calibration(&self) -> Result<()> {
        let CalibrationEvaluation::Evaluated {
            state,
            provider_id,
            model_id,
            production_path,
            invalid_reason,
            raw_estimated_input_units,
            effective_estimated_input_units,
            effective_ratio_millis,
            canary_bucket,
            ..
        } = &self.calibration.evaluation
        else {
            return Ok(());
        };
        validate_identifier("calibration provider id", provider_id)?;
        validate_identifier("calibration model id", model_id)?;
        ensure!(
            effective_estimated_input_units >= raw_estimated_input_units,
            "calibration effective estimate cannot be below raw"
        );
        if let Some(ratio) = effective_ratio_millis {
            ensure!(*ratio >= 1_000, "calibration ratio must be at least 1000");
        }
        if let Some(bucket) = canary_bucket {
            ensure!(*bucket <= 9_999, "calibration canary bucket exceeds 9999");
        }
        match state {
            CalibrationAttemptState::Cold => {
                ensure!(
                    *production_path == CalibrationProductionPath::Cold,
                    "cold calibration state requires cold production path"
                );
                ensure!(
                    invalid_reason.is_none(),
                    "cold calibration state cannot carry invalid reason"
                );
            }
            CalibrationAttemptState::Calibrated => {
                ensure!(
                    *production_path == CalibrationProductionPath::Calibrated,
                    "calibrated state requires calibrated production path"
                );
                ensure!(
                    invalid_reason.is_none(),
                    "calibrated state cannot carry invalid reason"
                );
                ensure!(
                    effective_ratio_millis.is_some(),
                    "calibrated state requires effective ratio"
                );
            }
            CalibrationAttemptState::Invalid => {
                ensure!(
                    *production_path == CalibrationProductionPath::Cold,
                    "invalid calibration state must fail closed to cold"
                );
                ensure!(
                    invalid_reason.is_some(),
                    "invalid calibration state requires invalid reason"
                );
            }
        }
        Ok(())
    }
}

fn validate_semantic_fold(value: &SemanticFoldEvaluation) -> Result<()> {
    let SemanticFoldEvaluation::Evaluated {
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
    } = value
    else {
        return Ok(());
    };
    ensure!(
        *mode == SemanticFoldRuntimeMode::Canary,
        "semantic evidence requires canary mode"
    );
    if let Some(outbound) = outbound {
        outbound
            .validate()
            .map_err(|_| anyhow::anyhow!("invalid semantic outbound evidence"))?;
        ensure!(
            outbound.policy_decision() == SemanticPolicyDecision::Allow,
            "dispatched semantic evidence must be allowed"
        );
    }
    let usage_all = input_tokens.is_some() && output_tokens.is_some() && total_tokens.is_some();
    let usage_none = input_tokens.is_none() && output_tokens.is_none() && total_tokens.is_none();
    ensure!(
        usage_all || usage_none,
        "semantic usage must be complete or absent"
    );
    if let (Some(input), Some(output), Some(total)) = (input_tokens, output_tokens, total_tokens) {
        ensure!(
            input.checked_add(*output) == Some(*total),
            "semantic usage total is inconsistent"
        );
    }
    ensure!(
        summary_bytes.is_some() == summary_units.is_some(),
        "semantic summary measures must be complete"
    );
    match attempt_state {
        SemanticFoldAttemptState::NotEvaluated => {
            anyhow::bail!("evaluated semantic evidence cannot be not_evaluated")
        }
        SemanticFoldAttemptState::PreflightDenied => {
            ensure!(
                fallback_reason.is_some()
                    && outbound.is_none()
                    && usage_none
                    && latency_micros.is_none(),
                "semantic preflight denial carries dispatch evidence"
            );
        }
        SemanticFoldAttemptState::Succeeded => {
            ensure!(
                fallback_reason.is_none()
                    && outbound.is_some()
                    && summary_bytes.is_some()
                    && latency_micros.is_some(),
                "semantic success evidence is incomplete"
            );
        }
        SemanticFoldAttemptState::FellBack => {
            ensure!(
                fallback_reason.is_some(),
                "semantic fallback reason is required"
            );
        }
    }
    match cost_state {
        SemanticCostState::Estimated => ensure!(
            estimated_cost_micros.is_some() && usage_all,
            "estimated semantic cost is incomplete"
        ),
        _ => ensure!(
            estimated_cost_micros.is_none(),
            "non-estimated semantic cost cannot carry a value"
        ),
    }
    Ok(())
}

fn validate_identifier(label: &str, value: &str) -> Result<()> {
    ensure!(!value.is_empty(), "{label} must not be empty");
    ensure!(
        value.len() <= CONTEXT_EVIDENCE_IDENTIFIER_MAX_BYTES,
        "{label} exceeds byte limit"
    );
    Ok(())
}

fn validate_final_guard(guard: FinalGuardEvaluation) -> Result<()> {
    let FinalGuardEvaluation::Evaluated {
        state,
        reason,
        provider_call_allowed,
    } = guard
    else {
        return Ok(());
    };
    let consistent = match state {
        FinalGuardState::Safe => {
            reason == FinalGuardReason::WithinHardLimit && provider_call_allowed
        }
        FinalGuardState::ContinueReduction => {
            reason == FinalGuardReason::ReductionStillAvailable && !provider_call_allowed
        }
        FinalGuardState::ContextExhausted => {
            matches!(
                reason,
                FinalGuardReason::FinalHardLimitExceeded
                    | FinalGuardReason::EnvelopeInvalid
                    | FinalGuardReason::PipelineIncompleteAtProviderBoundary
            ) && !provider_call_allowed
        }
    };
    ensure!(
        consistent,
        "final guard state, reason, and allow result conflict"
    );
    Ok(())
}

fn validate_section_size(name: &str, value: &impl Serialize) -> Result<()> {
    let size = serde_json::to_vec(value)
        .with_context(|| format!("{name} evidence section encoding failed"))?
        .len();
    ensure!(
        size <= CONTEXT_EVIDENCE_SECTION_MAX_BYTES,
        "{name} evidence section exceeds byte limit"
    );
    Ok(())
}

pub(crate) fn validate_recall_shadow(shadow: &RecallShadowComparison) -> Result<()> {
    let valid_digest = |value: &str| {
        value.len() == 64
            && value
                .bytes()
                .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
    };
    ensure!(
        valid_digest(&shadow.production_ranking_digest),
        "invalid production digest"
    );
    for value in [&shadow.shadow_ranking_digest, &shadow.shadow_policy_digest]
        .into_iter()
        .flatten()
    {
        ensure!(valid_digest(value), "invalid shadow digest");
    }
    ensure!(
        matches!(
            shadow.failure.as_deref(),
            None | Some("timeout" | "execution_failed" | "evidence_write_failed")
        ),
        "invalid shadow failure"
    );
    ensure!(
        serde_json::to_vec(shadow)?.len() <= 1024,
        "shadow evidence exceeds compact limit"
    );
    Ok(())
}
