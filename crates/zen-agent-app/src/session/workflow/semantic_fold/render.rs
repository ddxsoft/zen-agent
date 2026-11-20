use std::{sync::Arc, time::Instant};

use anyhow::{anyhow, Result};
use async_trait::async_trait;
use zen_agent_domain::{
    ChatCompletionOutcome, SemanticCostState, SemanticRenderOutput, SemanticRouteIdentity,
};
use zen_agent_ports::{
    ChatModelPort, ModelAttemptContext, ModelRouteDescriptor, SemanticRenderPortOutcome,
    SemanticRenderPortResult, SemanticRendererPort,
};

use crate::app::core_types::{ProviderCostEstimateRequest, ProviderCostEstimator};

pub struct ChatModelSemanticRenderer {
    model: Arc<dyn ChatModelPort>,
    route: ModelRouteDescriptor,
}

impl ChatModelSemanticRenderer {
    pub fn new(model: Arc<dyn ChatModelPort>) -> Self {
        let route = model.primary_route();
        Self { model, route }
    }
}

#[async_trait]
impl SemanticRendererPort for ChatModelSemanticRenderer {
    fn route(&self) -> ModelRouteDescriptor {
        self.route.clone()
    }

    async fn render(
        &self,
        request: zen_agent_domain::ChatCompletionRequest,
        expected_route: &SemanticRouteIdentity,
        attempt: &ModelAttemptContext,
    ) -> Result<SemanticRenderPortResult> {
        if !request.tools.is_empty()
            || attempt.fallback_route_index.is_some()
            || attempt.route != self.route
            || expected_route.route_id != self.route.route_id
            || expected_route.provider_id != self.route.provider
            || expected_route.model_id != self.route.model
            || expected_route.data_processing_policy_revision != 1
            || expected_route.data_processing_policy_id.trim().is_empty()
        {
            return Err(anyhow!("route_drift"));
        }
        let started = Instant::now();
        let completed = self
            .model
            .complete_attempt_with_usage(request, attempt)
            .await?;
        let latency_micros = u64::try_from(started.elapsed().as_micros()).unwrap_or(u64::MAX);
        let outcome = match completed.completion.outcome {
            ChatCompletionOutcome::ToolCalls { .. } => {
                SemanticRenderPortOutcome::UnexpectedToolCall
            }
            ChatCompletionOutcome::FinalAssistantMessage { assistant_message } => {
                match serde_json::from_str::<SemanticRenderOutput>(&assistant_message.content) {
                    Ok(output) if output.validate_shape().is_ok() => {
                        SemanticRenderPortOutcome::Output(output)
                    }
                    _ => SemanticRenderPortOutcome::InvalidSchema,
                }
            }
        };
        Ok(SemanticRenderPortResult {
            outcome,
            usage: completed.usage,
            latency_micros,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SemanticAttemptTelemetry {
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub total_tokens: u64,
    pub latency_micros: u64,
    pub estimated_cost_micros: Option<u64>,
    pub cost_state: SemanticCostState,
    pub cost_currency: Option<String>,
}

pub fn semantic_attempt_telemetry(
    result: &SemanticRenderPortResult,
    route: &ModelRouteDescriptor,
    estimator: Option<&ProviderCostEstimator>,
) -> SemanticAttemptTelemetry {
    let Some(usage) = result.usage.as_ref() else {
        return telemetry_without_cost(result.latency_micros, SemanticCostState::MissingUsage);
    };
    let (Some(input), Some(output), Some(total)) =
        (usage.input_tokens, usage.output_tokens, usage.total_tokens)
    else {
        return telemetry_without_cost(result.latency_micros, SemanticCostState::MissingUsage);
    };
    let Some(expected_total) = input.checked_add(output) else {
        return telemetry_without_cost(result.latency_micros, SemanticCostState::Overflow);
    };
    if expected_total != total {
        return telemetry_without_cost(result.latency_micros, SemanticCostState::MissingUsage);
    }
    let Some(estimator) = estimator else {
        return SemanticAttemptTelemetry {
            input_tokens: u64::from(input),
            output_tokens: u64::from(output),
            total_tokens: u64::from(total),
            latency_micros: result.latency_micros,
            estimated_cost_micros: None,
            cost_state: SemanticCostState::UnknownRate,
            cost_currency: None,
        };
    };
    let cost = estimator(ProviderCostEstimateRequest {
        provider: route.provider.clone(),
        model: route.model.clone(),
        input_tokens: Some(input),
        output_tokens: Some(output),
        total_tokens: Some(total),
    });
    let (cost_state, estimated_cost_micros) = if cost.currency != "USD" {
        (SemanticCostState::UnsupportedCurrency, None)
    } else if cost.state != "estimated" {
        (SemanticCostState::UnknownRate, None)
    } else if let (Some(input_cost), Some(output_cost), Some(total_cost)) = (
        cost.input_microunits,
        cost.output_microunits,
        cost.total_microunits,
    ) {
        match input_cost.checked_add(output_cost) {
            Some(expected) if expected == total_cost => {
                (SemanticCostState::Estimated, Some(total_cost))
            }
            Some(_) => (SemanticCostState::UnknownRate, None),
            None => (SemanticCostState::Overflow, None),
        }
    } else {
        (SemanticCostState::UnknownRate, None)
    };
    SemanticAttemptTelemetry {
        input_tokens: u64::from(input),
        output_tokens: u64::from(output),
        total_tokens: u64::from(total),
        latency_micros: result.latency_micros,
        estimated_cost_micros,
        cost_state,
        cost_currency: Some(cost.currency),
    }
}

fn telemetry_without_cost(
    latency_micros: u64,
    cost_state: SemanticCostState,
) -> SemanticAttemptTelemetry {
    SemanticAttemptTelemetry {
        input_tokens: 0,
        output_tokens: 0,
        total_tokens: 0,
        latency_micros,
        estimated_cost_micros: None,
        cost_state,
        cost_currency: None,
    }
}

#[cfg(test)]
mod tests {
    use super::super::preflight::{prepare_semantic_request, PreparedSemanticRequest};
    use super::super::test_support::{facts, route, runtime};
    use super::ChatModelSemanticRenderer;
    use async_trait::async_trait;
    use std::sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    };
    use zen_agent_domain::{
        ChatCompletionRequest, ChatCompletionResult, SemanticFoldFallbackReason,
        SemanticFoldPolicy, SemanticRouteAllowlistEntry, SourceSequenceRange,
    };
    use zen_agent_ports::{
        ChatModelPort, ModelAttemptContext, ModelRouteDescriptor, SemanticRendererPort,
    };

    struct DeniedBindingModel {
        calls: AtomicUsize,
        route: ModelRouteDescriptor,
    }

    #[async_trait]
    impl ChatModelPort for DeniedBindingModel {
        async fn complete(
            &self,
            _request: ChatCompletionRequest,
        ) -> anyhow::Result<ChatCompletionResult> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            anyhow::bail!("unexpected semantic provider dispatch")
        }

        fn primary_route(&self) -> ModelRouteDescriptor {
            self.route.clone()
        }
    }

    async fn assert_render_binding(
        prepared: &PreparedSemanticRequest,
        renderer_route: &ModelRouteDescriptor,
        attempt: &ModelAttemptContext,
    ) -> Result<(), SemanticFoldFallbackReason> {
        let model = Arc::new(DeniedBindingModel {
            calls: AtomicUsize::new(0),
            route: renderer_route.clone(),
        });
        let renderer = ChatModelSemanticRenderer::new(model.clone());
        let result = renderer
            .render(prepared.request.clone(), &prepared.route_identity, attempt)
            .await;
        assert_eq!(
            model.calls.load(Ordering::SeqCst),
            0,
            "binding drift must never invoke the model"
        );
        let error = result.expect_err("binding drift must reject at the real renderer");
        assert_eq!(
            error.to_string(),
            "route_drift",
            "unrelated provider errors do not count as binding rejection"
        );
        Err(SemanticFoldFallbackReason::RouteDrift)
    }

    #[tokio::test]
    async fn preflight_and_dispatch_binding_fail_closed_before_call() {
        let workspaces = vec!["workspace-a".to_owned()];
        let routes = vec![SemanticRouteAllowlistEntry {
            route_id: "primary".into(),
            provider_id: "provider-a".into(),
            model_id: "model-a".into(),
            data_processing_policy_id: "policy-a".into(),
            data_processing_policy_revision: 1,
        }];
        let mut missing_max = route();
        missing_max.max_context_units = None;
        assert_eq!(
            prepare_semantic_request(
                runtime(&workspaces, &routes),
                missing_max,
                SourceSequenceRange::new(1, 2).unwrap(),
                &facts(),
                &SemanticFoldPolicy::v0192_canary(),
            )
            .unwrap_err(),
            SemanticFoldFallbackReason::FinalGuardBlocked
        );

        let prepared = prepare_semantic_request(
            runtime(&workspaces, &routes),
            route(),
            SourceSequenceRange::new(1, 2).unwrap(),
            &facts(),
            &SemanticFoldPolicy::v0192_canary(),
        )
        .unwrap();
        let mut drifted = route();
        drifted.model = "model-b".into();
        let drifted_attempt = ModelAttemptContext::for_route("turn", "call", 1, 1, None, &drifted);
        assert_eq!(
            assert_render_binding(&prepared, &drifted, &drifted_attempt).await,
            Err(SemanticFoldFallbackReason::RouteDrift)
        );
        let fallback_attempt =
            ModelAttemptContext::for_route("turn", "call", 1, 1, Some(0), &route());
        assert_eq!(
            assert_render_binding(&prepared, &route(), &fallback_attempt).await,
            Err(SemanticFoldFallbackReason::RouteDrift)
        );

        let mut tools_tampered = prepared.clone();
        tools_tampered
            .request
            .tools
            .push(zen_agent_domain::ToolSpec::native(
                "forbidden",
                "must remain empty",
                zen_agent_domain::ToolInputSchema::object(vec![]),
            ));
        let primary_attempt = ModelAttemptContext::for_route("turn", "call", 1, 1, None, &route());
        assert_eq!(
            assert_render_binding(&tools_tampered, &route(), &primary_attempt,).await,
            Err(SemanticFoldFallbackReason::RouteDrift)
        );
    }
}
