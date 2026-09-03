use std::{
    sync::{Arc, Mutex},
    time::Duration,
};

use anyhow::Result;
use async_trait::async_trait;
use zen_agent_domain::{
    ChatCompletionOutcome, ChatCompletionRequest, ChatCompletionResult, ModelMessage,
    ModelToolCall, SemanticCostState, SemanticRenderOutput, SemanticRouteIdentity,
};
use zen_agent_ports::{
    ChatCompletionWithUsage, ChatModelPort, ModelAttemptContext, ModelRouteDescriptor,
    NormalizedProviderUsage, SemanticRenderPortOutcome, SemanticRendererPort,
};

struct RecordingModel {
    result: ChatCompletionWithUsage,
    calls: Mutex<usize>,
    route: ModelRouteDescriptor,
}

#[async_trait]
impl ChatModelPort for RecordingModel {
    async fn complete(&self, _request: ChatCompletionRequest) -> Result<ChatCompletionResult> {
        unreachable!("semantic renderer must use complete_attempt_with_usage")
    }
    async fn complete_attempt_with_usage(
        &self,
        _request: ChatCompletionRequest,
        _attempt: &ModelAttemptContext,
    ) -> Result<ChatCompletionWithUsage> {
        *self.calls.lock().unwrap() += 1;
        Ok(self.result.clone())
    }
    fn primary_route(&self) -> ModelRouteDescriptor {
        self.route.clone()
    }
}

fn route() -> ModelRouteDescriptor {
    ModelRouteDescriptor {
        route_id: "primary".into(),
        provider: "provider-a".into(),
        model: "model-a".into(),
        supports_tools: true,
        supports_streaming: true,
        max_context_units: Some(4096),
        request_timeout: Duration::from_secs(3),
        stream_idle_timeout: Duration::from_secs(3),
    }
}

fn identity() -> SemanticRouteIdentity {
    SemanticRouteIdentity {
        route_id: "primary".into(),
        provider_id: "provider-a".into(),
        model_id: "model-a".into(),
        data_processing_policy_id: "policy-a".into(),
        data_processing_policy_revision: 1,
    }
}

fn request() -> ChatCompletionRequest {
    ChatCompletionRequest {
        messages: vec![ModelMessage::system("contract"), ModelMessage::user("safe")],
        tools: vec![],
    }
}

#[tokio::test]
async fn renderer_uses_usage_api_and_strictly_decodes_output() {
    let model = Arc::new(RecordingModel {
        result: ChatCompletionWithUsage {
            completion: ChatCompletionResult {
                outcome: ChatCompletionOutcome::FinalAssistantMessage {
                    assistant_message: ModelMessage::assistant(
                        serde_json::to_string(&SemanticRenderOutput {
                            schema_revision: 1,
                            summary: "safe summary".into(),
                        })
                        .unwrap(),
                    ),
                },
            },
            usage: Some(NormalizedProviderUsage {
                input_tokens: Some(10),
                output_tokens: Some(5),
                total_tokens: Some(15),
            }),
        },
        calls: Mutex::new(0),
        route: route(),
    });
    let renderer = zen_agent_app::ChatModelSemanticRenderer::new(model.clone());
    let attempt = ModelAttemptContext::for_route("turn", "call", 1, 1, None, &route());
    let rendered = renderer
        .render(request(), &identity(), &attempt)
        .await
        .unwrap();
    assert!(matches!(
        rendered.outcome,
        SemanticRenderPortOutcome::Output(_)
    ));
    assert_eq!(rendered.usage.unwrap().total_tokens, Some(15));
    assert_eq!(*model.calls.lock().unwrap(), 1);
}

#[tokio::test]
async fn route_drift_is_rejected_before_provider_call() {
    let model = Arc::new(RecordingModel {
        result: ChatCompletionWithUsage {
            completion: ChatCompletionResult {
                outcome: ChatCompletionOutcome::FinalAssistantMessage {
                    assistant_message: ModelMessage::assistant("{}"),
                },
            },
            usage: None,
        },
        calls: Mutex::new(0),
        route: route(),
    });
    let renderer = zen_agent_app::ChatModelSemanticRenderer::new(model.clone());
    let mut drifted = route();
    drifted.model = "model-b".into();
    let attempt = ModelAttemptContext::for_route("turn", "call", 1, 1, None, &drifted);
    assert!(renderer
        .render(request(), &identity(), &attempt)
        .await
        .is_err());
    assert_eq!(*model.calls.lock().unwrap(), 0);
}

#[tokio::test]
async fn malformed_output_and_tool_calls_are_typed() {
    for (completion, expected_tool) in [
        (
            ChatCompletionResult {
                outcome: ChatCompletionOutcome::FinalAssistantMessage {
                    assistant_message: ModelMessage::assistant("not-json"),
                },
            },
            false,
        ),
        (
            ChatCompletionResult {
                outcome: ChatCompletionOutcome::ToolCalls {
                    tool_calls: vec![ModelToolCall {
                        tool_call_id: "id".into(),
                        tool_name: "forbidden".into(),
                        arguments_json: "{}".into(),
                    }],
                },
            },
            true,
        ),
    ] {
        let model = Arc::new(RecordingModel {
            result: ChatCompletionWithUsage {
                completion,
                usage: None,
            },
            calls: Mutex::new(0),
            route: route(),
        });
        let renderer = zen_agent_app::ChatModelSemanticRenderer::new(model);
        let attempt = ModelAttemptContext::for_route("turn", "call", 1, 1, None, &route());
        let outcome = renderer
            .render(request(), &identity(), &attempt)
            .await
            .unwrap()
            .outcome;
        assert_eq!(
            matches!(outcome, SemanticRenderPortOutcome::UnexpectedToolCall),
            expected_tool
        );
        assert_eq!(
            matches!(outcome, SemanticRenderPortOutcome::InvalidSchema),
            !expected_tool
        );
    }
}

#[test]
fn usage_cost_and_latency_are_normalized_without_controlling_selection() {
    let result = zen_agent_ports::SemanticRenderPortResult {
        outcome: SemanticRenderPortOutcome::InvalidSchema,
        usage: Some(NormalizedProviderUsage {
            input_tokens: Some(10),
            output_tokens: Some(5),
            total_tokens: Some(15),
        }),
        latency_micros: 42,
    };
    let estimator: zen_agent_app::ProviderCostEstimatorForTest =
        Arc::new(|request| zen_agent_app::ProviderCostEstimateForTest {
            currency: "USD".into(),
            input_microunits: Some(u64::from(request.input_tokens.unwrap())),
            output_microunits: Some(u64::from(request.output_tokens.unwrap())),
            total_microunits: Some(15),
            state: "estimated".into(),
            reason: "catalog".into(),
        });
    let telemetry =
        zen_agent_app::semantic_attempt_telemetry_for_test(&result, &route(), Some(&estimator));
    assert_eq!(telemetry.input_tokens, 10);
    assert_eq!(telemetry.output_tokens, 5);
    assert_eq!(telemetry.total_tokens, 15);
    assert_eq!(telemetry.latency_micros, 42);
    assert_eq!(telemetry.estimated_cost_micros, Some(15));
    assert_eq!(telemetry.cost_state, SemanticCostState::Estimated);

    let missing = zen_agent_app::semantic_attempt_telemetry_for_test(
        &zen_agent_ports::SemanticRenderPortResult {
            outcome: SemanticRenderPortOutcome::InvalidSchema,
            usage: None,
            latency_micros: 1,
        },
        &route(),
        Some(&estimator),
    );
    assert_eq!(missing.cost_state, SemanticCostState::MissingUsage);
}
