use std::time::Duration;

use anyhow::Result;
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_domain::{
    FrontierCandidateDraft, FrontierFactSeed, SemanticFoldAttemptState, SemanticFoldBreakerReason,
    SemanticFoldBreakerRecord, SemanticFoldFallbackReason, SemanticFoldPolicy,
    SemanticFoldRuntimeConfig, SemanticOutboundEvidence,
};
use zen_agent_ports::{
    ContextProjectionStorePort, ModelAttemptContext, SemanticRenderPortOutcome,
    SemanticRendererPort,
};

use crate::app::core_types::ProviderCostEstimator;
use crate::session::workflow::frontier::FrontierSemanticRebuildContext;

use super::{
    apply_semantic_breaker_observation, assemble_semantic_candidate, plan_semantic_breaker_attempt,
    prepare_semantic_request, semantic_attempt_telemetry, SemanticAttemptTelemetry,
    SemanticBreakerObservation, SemanticCandidateAssembly,
};

#[derive(Debug, Default)]
pub struct SemanticAttemptRegistry {
    reserved: bool,
}

impl SemanticAttemptRegistry {
    fn reserve(&mut self) -> bool {
        if self.reserved {
            false
        } else {
            self.reserved = true;
            true
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SemanticFoldExecutionResult {
    pub selected_draft: FrontierCandidateDraft,
    pub attempt_state: SemanticFoldAttemptState,
    pub fallback_reason: Option<SemanticFoldFallbackReason>,
    pub outbound: Option<SemanticOutboundEvidence>,
    pub telemetry: Option<SemanticAttemptTelemetry>,
    pub semantic_provider_call_count: u8,
}

#[allow(clippy::too_many_arguments)]
pub async fn execute_semantic_fold(
    config: &SemanticFoldRuntimeConfig,
    renderer: Option<&dyn SemanticRendererPort>,
    store: &dyn ContextProjectionStorePort,
    provider_cost_estimator: Option<&ProviderCostEstimator>,
    workspace_id: &str,
    invocation_id: &str,
    rebuild: &FrontierSemanticRebuildContext,
    deterministic: FrontierCandidateDraft,
    facts: &[FrontierFactSeed],
    registry: &mut SemanticAttemptRegistry,
) -> Result<SemanticFoldExecutionResult> {
    execute_semantic_fold_with_owner(
        config,
        renderer,
        store,
        provider_cost_estimator,
        workspace_id,
        invocation_id,
        rebuild,
        deterministic,
        facts,
        registry,
        None,
    )
    .await
}

#[allow(clippy::too_many_arguments)]
pub(crate) async fn execute_semantic_fold_with_owner(
    config: &SemanticFoldRuntimeConfig,
    renderer: Option<&dyn SemanticRendererPort>,
    store: &dyn ContextProjectionStorePort,
    provider_cost_estimator: Option<&ProviderCostEstimator>,
    workspace_id: &str,
    invocation_id: &str,
    rebuild: &FrontierSemanticRebuildContext,
    deterministic: FrontierCandidateDraft,
    facts: &[FrontierFactSeed],
    registry: &mut SemanticAttemptRegistry,
    token_owner: Option<zen_agent_domain::UserId>,
) -> Result<SemanticFoldExecutionResult> {
    anyhow::ensure!(
        rebuild.verifies(&deterministic) && rebuild.base.session_workspace().1 == workspace_id,
        "frontier authority mismatch"
    );
    let fallback = |reason, state, outbound, telemetry, call_count| SemanticFoldExecutionResult {
        selected_draft: deterministic.clone(),
        attempt_state: state,
        fallback_reason: Some(reason),
        outbound,
        telemetry,
        semantic_provider_call_count: call_count,
    };
    if !config.enabled || config.kill_switch {
        return Ok(fallback(
            SemanticFoldFallbackReason::Disabled,
            SemanticFoldAttemptState::NotEvaluated,
            None,
            None,
            0,
        ));
    }
    let Some(renderer) = renderer else {
        return Ok(fallback(
            SemanticFoldFallbackReason::Disabled,
            SemanticFoldAttemptState::NotEvaluated,
            None,
            None,
            0,
        ));
    };
    if facts != rebuild.selected_facts() {
        return Ok(fallback(
            SemanticFoldFallbackReason::CandidateInvalid,
            SemanticFoldAttemptState::NotEvaluated,
            None,
            None,
            0,
        ));
    }
    let route = renderer.route();
    let allowlisted = config.route_allowlist.iter().find(|allowed| {
        allowed.route_id == route.route_id
            && allowed.provider_id == route.provider
            && allowed.model_id == route.model
    });
    // Preserve the configured primary policy identity even when the renderer route drifts so
    // runtime resolution can report the route violation instead of masking it as policy_missing.
    let configured_policy = allowlisted.or_else(|| config.route_allowlist.first());
    let prepared = match prepare_semantic_request(
        zen_agent_domain::SemanticFoldRuntimeInput {
            globally_enabled: config.enabled,
            kill_switch: config.kill_switch,
            workspace_id,
            workspace_allowlist: &config.workspace_allowlist,
            route_id: &route.route_id,
            provider_id: &route.provider,
            model_id: &route.model,
            route_allowlist: &config.route_allowlist,
            policy_id: configured_policy.map(|entry| entry.data_processing_policy_id.as_str()),
            policy_revision: configured_policy.map(|entry| entry.data_processing_policy_revision),
            fallback_route_index: None,
        },
        route.clone(),
        rebuild.selected_range,
        facts,
        &SemanticFoldPolicy::v0192_canary(),
    ) {
        Ok(prepared) => prepared,
        Err(reason) => {
            return Ok(fallback(
                reason,
                SemanticFoldAttemptState::PreflightDenied,
                None,
                None,
                0,
            ));
        }
    };
    let now = OffsetDateTime::now_utc();
    let identity = SemanticFoldBreakerRecord::new(
        workspace_id,
        &route.route_id,
        &route.provider,
        &route.model,
        &prepared.route_identity.data_processing_policy_id,
        prepared.route_identity.data_processing_policy_revision,
        true,
        now,
    );
    let current = match store
        .get_semantic_fold_breaker(
            workspace_id,
            &route.route_id,
            &route.provider,
            &route.model,
            &prepared.route_identity.data_processing_policy_id,
            prepared.route_identity.data_processing_policy_revision,
        )
        .await
    {
        Ok(current) => current,
        Err(_) => {
            return Ok(fallback(
                SemanticFoldFallbackReason::BreakerStoreReadFailed,
                SemanticFoldAttemptState::FellBack,
                None,
                None,
                0,
            ));
        }
    };
    let breaker =
        plan_semantic_breaker_attempt(&SemanticFoldPolicy::v0192_canary(), current, identity, now)?;
    if !breaker.permitted {
        return Ok(fallback(
            SemanticFoldFallbackReason::BreakerOpen,
            SemanticFoldAttemptState::FellBack,
            None,
            None,
            0,
        ));
    }
    if !registry.reserve() {
        return Ok(fallback(
            SemanticFoldFallbackReason::DuplicateCandidate,
            SemanticFoldAttemptState::FellBack,
            None,
            None,
            0,
        ));
    }
    let mut attempt = ModelAttemptContext::for_route(
        invocation_id,
        format!("semantic-{}", Uuid::new_v4()),
        1,
        1,
        None,
        &route,
    );
    attempt.token_owner = token_owner;
    let rendered = tokio::time::timeout(
        Duration::from_millis(SemanticFoldPolicy::v0192_canary().timeout_ms),
        renderer.render(prepared.request, &prepared.route_identity, &attempt),
    )
    .await;
    let outbound = Some(prepared.outbound_evidence);
    let (observation, reason, result, telemetry) = match rendered {
        Err(_) => (
            SemanticBreakerObservation::Failure(SemanticFoldBreakerReason::Timeout),
            Some(SemanticFoldFallbackReason::Timeout),
            None,
            None,
        ),
        Ok(Err(_)) => (
            SemanticBreakerObservation::Failure(SemanticFoldBreakerReason::ProviderFailure),
            Some(SemanticFoldFallbackReason::ProviderFailure),
            None,
            None,
        ),
        Ok(Ok(result)) => {
            let telemetry = Some(semantic_attempt_telemetry(
                &result,
                &route,
                provider_cost_estimator,
            ));
            match &result.outcome {
                SemanticRenderPortOutcome::UnexpectedToolCall => (
                    SemanticBreakerObservation::Failure(
                        SemanticFoldBreakerReason::UnexpectedToolCall,
                    ),
                    Some(SemanticFoldFallbackReason::UnexpectedToolCall),
                    Some(result),
                    telemetry,
                ),
                SemanticRenderPortOutcome::InvalidSchema => (
                    SemanticBreakerObservation::Failure(SemanticFoldBreakerReason::UnsafeOutput),
                    Some(SemanticFoldFallbackReason::InvalidSchema),
                    Some(result),
                    telemetry,
                ),
                SemanticRenderPortOutcome::Output(_) => (
                    SemanticBreakerObservation::Success,
                    None,
                    Some(result),
                    telemetry,
                ),
            }
        }
    };
    let mut selected = deterministic.clone();
    let mut attempt_state = SemanticFoldAttemptState::FellBack;
    let mut final_reason = reason;
    let mut final_observation = observation;
    if let Some(result) = result {
        if let SemanticRenderPortOutcome::Output(output) = result.outcome {
            match assemble_semantic_candidate(
                rebuild,
                deterministic.clone(),
                &prepared.input,
                output,
            )? {
                SemanticCandidateAssembly::Accepted(candidate) => {
                    selected = candidate;
                    attempt_state = SemanticFoldAttemptState::Succeeded;
                }
                SemanticCandidateAssembly::Fallback { reason, .. } => {
                    final_observation = match reason {
                        SemanticFoldFallbackReason::OutputOversize => {
                            SemanticBreakerObservation::Failure(
                                SemanticFoldBreakerReason::OutputOversize,
                            )
                        }
                        SemanticFoldFallbackReason::NoMeasurableBenefit => {
                            SemanticBreakerObservation::NoMeasurableBenefit
                        }
                        _ => SemanticBreakerObservation::Failure(
                            SemanticFoldBreakerReason::UnsafeOutput,
                        ),
                    };
                    final_reason = Some(reason);
                }
            }
        }
    }
    let updated = apply_semantic_breaker_observation(
        &SemanticFoldPolicy::v0192_canary(),
        &breaker.breaker,
        final_observation,
        OffsetDateTime::now_utc(),
    )?;
    if store.upsert_semantic_fold_breaker(updated).await.is_err() {
        return Ok(fallback(
            SemanticFoldFallbackReason::BreakerStoreWriteFailed,
            SemanticFoldAttemptState::FellBack,
            outbound,
            telemetry,
            1,
        ));
    }
    Ok(SemanticFoldExecutionResult {
        selected_draft: selected,
        attempt_state,
        fallback_reason: final_reason,
        outbound,
        telemetry,
        semantic_provider_call_count: 1,
    })
}
