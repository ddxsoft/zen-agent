use zen_agent_domain::{
    ChatCompletionRequest, ContextBudgetEnvelope, ContextBudgetEnvelopeError, ContextCandidateId,
    ContextDecisionReason, ContextPlanningError, PromptAssemblyPlan,
};

use super::renderer::ContextPlanRemeasurement;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ContextPlanningShadowState {
    Disabled,
    PlannedMatch,
    PlannedDiverged,
    PlannerRejected,
    RenderFailed,
    EnvelopeInvalid,
}

impl ContextPlanningShadowState {
    pub(crate) fn canonical_name(self) -> &'static str {
        match self {
            Self::Disabled => "disabled",
            Self::PlannedMatch => "planned_match",
            Self::PlannedDiverged => "planned_diverged",
            Self::PlannerRejected => "planner_rejected",
            Self::RenderFailed => "render_failed",
            Self::EnvelopeInvalid => "envelope_invalid",
        }
    }
}

pub(crate) struct ContextPlanningShadowTrace {
    pub state: ContextPlanningShadowState,
    #[allow(dead_code)]
    pub plan: Option<PromptAssemblyPlan>,
    pub remeasurement: Option<ContextPlanRemeasurement>,
    #[allow(dead_code)]
    pub legacy_estimated_input_units: u32,
    pub shadow_estimated_input_units: Option<u32>,
    pub selected_candidate_count: u32,
    pub decision_count: u32,
    pub requires_reduction: bool,
    pub reason: Option<String>,
    pub planning_latency_micros: Option<u64>,
}

impl ContextPlanningShadowTrace {
    pub(crate) fn disabled(legacy_estimated_input_units: u32) -> Self {
        Self {
            state: ContextPlanningShadowState::Disabled,
            plan: None,
            remeasurement: None,
            legacy_estimated_input_units,
            shadow_estimated_input_units: None,
            selected_candidate_count: 0,
            decision_count: 0,
            requires_reduction: false,
            reason: None,
            planning_latency_micros: None,
        }
    }

    pub(crate) fn envelope_invalid(
        legacy_estimated_input_units: u32,
        error: &ContextBudgetEnvelopeError,
    ) -> Self {
        Self::degraded(
            ContextPlanningShadowState::EnvelopeInvalid,
            legacy_estimated_input_units,
            envelope_error_reason(error),
        )
    }

    pub(crate) fn planner_rejected(
        legacy_estimated_input_units: u32,
        error: &ContextPlanningError,
    ) -> Self {
        let mut trace = Self::degraded(
            ContextPlanningShadowState::PlannerRejected,
            legacy_estimated_input_units,
            planner_error_reason(error),
        );
        trace.requires_reduction = matches!(
            error,
            ContextPlanningError::CriticalInputExceedsBudget { .. }
        );
        trace
    }

    pub(crate) fn render_failed(legacy_estimated_input_units: u32) -> Self {
        Self::degraded(
            ContextPlanningShadowState::RenderFailed,
            legacy_estimated_input_units,
            "render_failed",
        )
    }

    fn degraded(
        state: ContextPlanningShadowState,
        legacy_estimated_input_units: u32,
        reason: &str,
    ) -> Self {
        Self {
            state,
            plan: None,
            remeasurement: None,
            legacy_estimated_input_units,
            shadow_estimated_input_units: None,
            selected_candidate_count: 0,
            decision_count: 0,
            requires_reduction: false,
            reason: Some(reason.to_owned()),
            planning_latency_micros: None,
        }
    }

    pub(crate) fn planned(
        plan: PromptAssemblyPlan,
        remeasurement: ContextPlanRemeasurement,
        shadow_request: &ChatCompletionRequest,
        legacy_request: &ChatCompletionRequest,
        legacy_estimated_input_units: u32,
        all_candidate_ids: &[ContextCandidateId],
        envelope: &ContextBudgetEnvelope,
    ) -> Self {
        let mut selected_ids = plan
            .selected
            .iter()
            .map(|item| item.candidate_id.clone())
            .collect::<Vec<_>>();
        selected_ids.sort();
        let mut legacy_ids = all_candidate_ids.to_vec();
        legacy_ids.sort();
        let diverged = shadow_request != legacy_request
            || selected_ids != legacy_ids
            || remeasurement.rendered_input_units != legacy_estimated_input_units;
        let reason = if diverged {
            "legacy_shadow_divergence"
        } else if envelope.degraded_reason.is_some() {
            ContextDecisionReason::ProviderWindowMissingFallback.canonical_name()
        } else {
            plan.decisions
                .first()
                .map(|decision| decision.reason.canonical_name())
                .unwrap_or(ContextDecisionReason::RequiredCandidate.canonical_name())
        };
        Self {
            state: if diverged {
                ContextPlanningShadowState::PlannedDiverged
            } else {
                ContextPlanningShadowState::PlannedMatch
            },
            shadow_estimated_input_units: Some(plan.estimated_input_units),
            selected_candidate_count: saturating_u32(plan.selected.len()),
            decision_count: saturating_u32(plan.decisions.len()),
            requires_reduction: plan.requires_reduction || remeasurement.exceeds_hard_input_limit,
            reason: Some(reason.to_owned()),
            planning_latency_micros: None,
            plan: Some(plan),
            remeasurement: Some(remeasurement),
            legacy_estimated_input_units,
        }
    }
}

fn saturating_u32(value: usize) -> u32 {
    u32::try_from(value).unwrap_or(u32::MAX)
}

fn planner_error_reason(error: &ContextPlanningError) -> &'static str {
    match error {
        ContextPlanningError::CriticalInputExceedsBudget { .. } => {
            ContextDecisionReason::CriticalInputExceedsBudget.canonical_name()
        }
        ContextPlanningError::InvalidRequiredCandidate { .. } => "invalid_required_candidate",
        ContextPlanningError::DuplicateCandidateId { .. } => "duplicate_candidate_id",
        ContextPlanningError::UnsupportedEstimatorRevision { .. } => {
            "unsupported_estimator_revision"
        }
        ContextPlanningError::ArithmeticOverflow => "arithmetic_overflow",
    }
}

fn envelope_error_reason(error: &ContextBudgetEnvelopeError) -> &'static str {
    match error {
        ContextBudgetEnvelopeError::InvalidPercentOrder { .. } => "invalid_percent_order",
        ContextBudgetEnvelopeError::ProviderWindowIsZero => "provider_window_is_zero",
        ContextBudgetEnvelopeError::OutputReserveExceedsWindow { .. } => {
            "output_reserve_exceeds_window"
        }
        ContextBudgetEnvelopeError::InsufficientInputCapacity => "insufficient_input_capacity",
        ContextBudgetEnvelopeError::ArithmeticOverflow => "arithmetic_overflow",
    }
}

#[cfg(test)]
mod tests {
    use super::ContextPlanningShadowState;
    use zen_agent_domain::ContextDecisionReason;

    #[test]
    fn context_planning_shadow_states_and_reasons_are_canonical_and_complete() {
        assert_eq!(
            [
                ContextPlanningShadowState::Disabled.canonical_name(),
                ContextPlanningShadowState::PlannedMatch.canonical_name(),
                ContextPlanningShadowState::PlannedDiverged.canonical_name(),
                ContextPlanningShadowState::PlannerRejected.canonical_name(),
                ContextPlanningShadowState::RenderFailed.canonical_name(),
                ContextPlanningShadowState::EnvelopeInvalid.canonical_name(),
            ],
            [
                "disabled",
                "planned_match",
                "planned_diverged",
                "planner_rejected",
                "render_failed",
                "envelope_invalid",
            ]
        );
        let reasons = [
            ContextDecisionReason::RequiredCandidate.canonical_name(),
            ContextDecisionReason::ExplicitUnitCap.canonical_name(),
            ContextDecisionReason::ExplicitByteCap.canonical_name(),
            ContextDecisionReason::BudgetExhausted.canonical_name(),
            ContextDecisionReason::LowerPriority.canonical_name(),
            ContextDecisionReason::LowerRelevance.canonical_name(),
            ContextDecisionReason::MinimumAllocationUnsatisfied.canonical_name(),
            ContextDecisionReason::CriticalInputExceedsBudget.canonical_name(),
            ContextDecisionReason::ProviderWindowMissingFallback.canonical_name(),
            "legacy_shadow_divergence",
        ];
        for expected in [
            "required_candidate",
            "explicit_unit_cap",
            "explicit_byte_cap",
            "budget_exhausted",
            "lower_priority",
            "lower_relevance",
            "minimum_allocation_unsatisfied",
            "critical_input_exceeds_budget",
            "provider_window_missing_fallback",
            "legacy_shadow_divergence",
        ] {
            assert!(
                reasons.contains(&expected),
                "missing canonical reason {expected}"
            );
        }
    }
}
