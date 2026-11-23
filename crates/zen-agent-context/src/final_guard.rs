use zen_agent_domain::{ContextBudgetEnvelope, FinalGuardReason, FinalGuardState};

use crate::context_planning::estimator::ContextUnitEstimate;

#[derive(Debug, Clone, Copy)]
pub struct FinalGuardInput<'a> {
    pub estimate: &'a ContextUnitEstimate,
    pub envelope: &'a ContextBudgetEnvelope,
    pub remaining_reducible_stage_count: u32,
    pub degraded_stage_count: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FinalGuardDecision {
    pub state: FinalGuardState,
    pub reason: FinalGuardReason,
    pub estimated_input_units: u32,
    pub hard_input_limit_units: u32,
    pub remaining_reducible_stage_count: u32,
    pub degraded_stage_count: u32,
}

pub fn evaluate_final_hard_limit(input: FinalGuardInput<'_>) -> FinalGuardDecision {
    let (state, reason) =
        if input.estimate.total_input_units <= input.envelope.hard_input_limit_units {
            (FinalGuardState::Safe, FinalGuardReason::WithinHardLimit)
        } else if input.remaining_reducible_stage_count > 0 {
            (
                FinalGuardState::ContinueReduction,
                FinalGuardReason::ReductionStillAvailable,
            )
        } else {
            (
                FinalGuardState::ContextExhausted,
                FinalGuardReason::FinalHardLimitExceeded,
            )
        };

    FinalGuardDecision {
        state,
        reason,
        estimated_input_units: input.estimate.total_input_units,
        hard_input_limit_units: input.envelope.hard_input_limit_units,
        remaining_reducible_stage_count: input.remaining_reducible_stage_count,
        degraded_stage_count: input.degraded_stage_count,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FinalGuardTestOutcome {
    pub state: String,
    pub reason: String,
    pub estimated_input_units: u32,
    pub hard_input_limit_units: u32,
    pub remaining_reducible_stage_count: u32,
    pub degraded_stage_count: u32,
}

pub fn evaluate_final_hard_limit_for_test(
    estimated_input_units: u32,
    envelope: ContextBudgetEnvelope,
    remaining_reducible_stage_count: u32,
    degraded_stage_count: u32,
) -> FinalGuardTestOutcome {
    let estimate = ContextUnitEstimate {
        estimator_revision: envelope.estimator_revision,
        message_units: estimated_input_units,
        tool_schema_units: 0,
        protocol_overhead_units: 0,
        total_input_units: estimated_input_units,
    };
    let decision = evaluate_final_hard_limit(FinalGuardInput {
        estimate: &estimate,
        envelope: &envelope,
        remaining_reducible_stage_count,
        degraded_stage_count,
    });
    FinalGuardTestOutcome {
        state: decision.state.canonical_name().to_owned(),
        reason: decision.reason.canonical_name().to_owned(),
        estimated_input_units: decision.estimated_input_units,
        hard_input_limit_units: decision.hard_input_limit_units,
        remaining_reducible_stage_count: decision.remaining_reducible_stage_count,
        degraded_stage_count: decision.degraded_stage_count,
    }
}
