use super::extract_semantic_render_input;
use crate::session::context_planning::estimator::{
    CharFallbackContextUnitEstimator, ContextUnitEstimator,
};
use crate::session::reduction::{evaluate_final_hard_limit, FinalGuardInput};
use zen_agent_domain::{
    resolve_context_budget_envelope, resolve_semantic_fold_runtime, ChatCompletionRequest,
    ContextBudgetEnvelopeInput, FinalGuardState, ModelMessage, SemanticDataClass,
    SemanticFoldFallbackReason, SemanticFoldPolicy, SemanticFoldRuntimeInput,
    SemanticFoldRuntimeMode, SemanticOutboundEvidence, SemanticPolicyDecision, SemanticRenderInput,
    SemanticRouteIdentity, SourceSequenceRange,
};
use zen_agent_ports::{ModelAttemptContext, ModelRouteDescriptor};

const SEMANTIC_SYSTEM_CONTRACT: &str = "Output only one outer JSON object with exactly schema_revision and summary. The summary value MUST be one plain-text JSON string. For every stable_key in the input, preserve its corresponding fact or reference and include the exact marker [fact:<stable_key>] in summary. Start summary with the first input marker and include every remaining marker in the same string. Never put { or } inside summary and never make summary an object or array. Correct: {\"schema_revision\":1,\"summary\":\"[fact:example.key] plain-text fact or reference\"}. Wrong: {\"schema_revision\":1,\"summary\":{\"example.key\":\"fact\"}}. Replace example.key with every input stable_key. Do not call tools.";

#[derive(Debug, Clone)]
pub struct PreparedSemanticRequest {
    pub request: ChatCompletionRequest,
    pub route: ModelRouteDescriptor,
    pub route_identity: SemanticRouteIdentity,
    pub input: SemanticRenderInput,
    pub outbound_evidence: SemanticOutboundEvidence,
    pub estimated_input_units: u32,
}

pub fn prepare_semantic_request(
    runtime: SemanticFoldRuntimeInput<'_>,
    route: ModelRouteDescriptor,
    selected_range: SourceSequenceRange,
    seeds: &[zen_agent_domain::FrontierFactSeed],
    policy: &SemanticFoldPolicy,
) -> Result<PreparedSemanticRequest, SemanticFoldFallbackReason> {
    let decision = resolve_semantic_fold_runtime(runtime);
    if decision.effective_mode != SemanticFoldRuntimeMode::Canary {
        return Err(decision
            .fallback_reason
            .unwrap_or(SemanticFoldFallbackReason::Disabled));
    }
    if route.route_id != runtime.route_id
        || route.provider != runtime.provider_id
        || route.model != runtime.model_id
    {
        return Err(SemanticFoldFallbackReason::RouteDrift);
    }
    let input = extract_semantic_render_input(selected_range, seeds, policy)?;
    let input_json = serde_json::to_string(&input)
        .map_err(|_| SemanticFoldFallbackReason::SanitizerUncertain)?;
    if input_json.len() > policy.outbound_input_max_bytes {
        return Err(SemanticFoldFallbackReason::InputOversize);
    }
    let request = ChatCompletionRequest {
        messages: vec![
            ModelMessage::system(SEMANTIC_SYSTEM_CONTRACT),
            ModelMessage::user(input_json),
        ],
        tools: vec![],
    };
    let estimate = CharFallbackContextUnitEstimator.estimate_request(&request, 0);
    if estimate.total_input_units > policy.outbound_input_max_units {
        return Err(SemanticFoldFallbackReason::InputUnitsExceeded);
    }
    let Some(route_max) = route.max_context_units else {
        return Err(SemanticFoldFallbackReason::FinalGuardBlocked);
    };
    let envelope = resolve_context_budget_envelope(ContextBudgetEnvelopeInput {
        provider_window_units: Some(route_max),
        policy_max_context_units: Some(route_max),
        requested_output_units: policy.semantic_response_reserve_units,
        min_output_reserve_units: policy.semantic_response_reserve_units,
        tool_schema_reserve_units: 0,
        protocol_overhead_units: 0,
        safety_margin_units: 0,
        missing_provider_safety_margin_units: 0,
        compaction_trigger_percent: 80,
        hard_limit_percent: 100,
        estimator_revision: estimate.estimator_revision,
    })
    .map_err(|_| SemanticFoldFallbackReason::FinalGuardBlocked)?;
    let guard = evaluate_final_hard_limit(FinalGuardInput {
        estimate: &estimate,
        envelope: &envelope,
        remaining_reducible_stage_count: 0,
        degraded_stage_count: 0,
    });
    if guard.state != FinalGuardState::Safe {
        return Err(SemanticFoldFallbackReason::FinalGuardBlocked);
    }
    let has_facts = input.goal.is_some()
        || !input.constraints.is_empty()
        || !input.decisions.is_empty()
        || !input.completed_work.is_empty()
        || !input.remaining_work.is_empty()
        || !input.material_outcomes.is_empty()
        || !input.errors_and_risks.is_empty();
    let mut classes = Vec::new();
    if has_facts {
        classes.push(SemanticDataClass::ShareableFact);
    }
    if !input.durable_references.is_empty() {
        classes.push(SemanticDataClass::DurableReference);
    }
    let policy_revision = runtime
        .policy_revision
        .ok_or(SemanticFoldFallbackReason::PolicyMissing)?;
    let outbound_evidence = SemanticOutboundEvidence::from_preflight(
        &input,
        &classes,
        SemanticPolicyDecision::Allow,
        policy_revision,
    )
    .map_err(|_| SemanticFoldFallbackReason::SanitizerUncertain)?;
    Ok(PreparedSemanticRequest {
        request,
        route: route.clone(),
        route_identity: SemanticRouteIdentity {
            route_id: route.route_id.clone(),
            provider_id: route.provider.clone(),
            model_id: route.model.clone(),
            data_processing_policy_id: runtime
                .policy_id
                .ok_or(SemanticFoldFallbackReason::PolicyMissing)?
                .to_owned(),
            data_processing_policy_revision: policy_revision,
        },
        input,
        outbound_evidence,
        estimated_input_units: estimate.total_input_units,
    })
}

pub fn validate_semantic_dispatch_binding(
    prepared: &PreparedSemanticRequest,
    renderer_route: &ModelRouteDescriptor,
    attempt: &ModelAttemptContext,
) -> Result<(), SemanticFoldFallbackReason> {
    let identity = &prepared.route_identity;
    let exact = attempt.fallback_route_index.is_none()
        && prepared.request.tools.is_empty()
        && prepared.route == *renderer_route
        && identity.route_id == renderer_route.route_id
        && identity.provider_id == renderer_route.provider
        && identity.model_id == renderer_route.model
        && attempt.route == *renderer_route
        && attempt.route.route_id == identity.route_id
        && attempt.route.provider == identity.provider_id
        && attempt.route.model == identity.model_id
        && identity.data_processing_policy_revision == 1
        && !identity.data_processing_policy_id.trim().is_empty();
    if exact {
        Ok(())
    } else {
        Err(SemanticFoldFallbackReason::RouteDrift)
    }
}
