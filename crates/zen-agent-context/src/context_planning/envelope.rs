use zen_agent_domain::{
    resolve_context_budget_envelope, ChatCompletionRequest, ContextBudgetEnvelope,
    ContextBudgetEnvelopeError, ContextBudgetEnvelopeInput,
};
use zen_agent_ports::ModelRouteDescriptor;

use super::{
    candidate::ContextPlanningSeed,
    estimator::{ContextUnitEstimate, ContextUnitEstimator},
};

pub fn resolve_provider_request_envelope(
    seed: &ContextPlanningSeed,
    route: &ModelRouteDescriptor,
    request: &ChatCompletionRequest,
    estimator: &dyn ContextUnitEstimator,
) -> Result<ContextBudgetEnvelope, ContextBudgetEnvelopeError> {
    resolve_context_budget_envelope(provider_request_budget_input(
        seed,
        route,
        None,
        estimator.estimate_request(request, 0),
    ))
}

/// Keep the original resolver's policy for callers without a known output cap.
/// The schema estimate is diagnostic. Its allocation is part of the candidates.
#[doc(hidden)]
pub fn provider_request_budget_input(
    seed: &ContextPlanningSeed,
    route: &ModelRouteDescriptor,
    output_limit: Option<u32>,
    request_estimate: ContextUnitEstimate,
) -> ContextBudgetEnvelopeInput {
    ContextBudgetEnvelopeInput {
        provider_window_units: route.max_context_units,
        policy_max_context_units: seed.envelope_input.policy_max_context_units,
        requested_output_units: output_limit.unwrap_or(1_024),
        min_output_reserve_units: 512,
        tool_schema_reserve_units: request_estimate.tool_schema_units,
        protocol_overhead_units: 128,
        safety_margin_units: if output_limit.is_some() { 128 } else { 0 },
        missing_provider_safety_margin_units: 800,
        compaction_trigger_percent: seed.envelope_input.compaction_trigger_percent,
        hard_limit_percent: seed.envelope_input.hard_limit_percent,
        estimator_revision: request_estimate.estimator_revision,
    }
}
