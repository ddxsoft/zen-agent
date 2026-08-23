use zen_agent_domain::{
    resolve_context_budget_envelope, ChatCompletionRequest, ContextBudgetEnvelope,
    ContextBudgetEnvelopeError, ContextBudgetEnvelopeInput,
};
use zen_agent_ports::ModelRouteDescriptor;

use super::{candidate::ContextPlanningSeed, estimator::ContextUnitEstimator};

pub(crate) fn resolve_provider_request_envelope(
    seed: &ContextPlanningSeed,
    route: &ModelRouteDescriptor,
    request: &ChatCompletionRequest,
    estimator: &dyn ContextUnitEstimator,
) -> Result<ContextBudgetEnvelope, ContextBudgetEnvelopeError> {
    let request_estimate = estimator.estimate_request(request, 0);
    resolve_context_budget_envelope(ContextBudgetEnvelopeInput {
        provider_window_units: route.max_context_units,
        policy_max_context_units: seed.envelope_input.policy_max_context_units,
        requested_output_units: 1_024,
        min_output_reserve_units: 512,
        tool_schema_reserve_units: request_estimate.tool_schema_units,
        protocol_overhead_units: 128,
        safety_margin_units: 0,
        missing_provider_safety_margin_units: 800,
        compaction_trigger_percent: seed.envelope_input.compaction_trigger_percent,
        hard_limit_percent: seed.envelope_input.hard_limit_percent,
        estimator_revision: estimator.revision(),
    })
}
