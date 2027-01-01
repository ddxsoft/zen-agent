use std::{
    pin::Pin,
    sync::{Arc, Mutex},
};

use async_trait::async_trait;
use taiyi_llm_adapters::StaticDriver;
use taiyi_llm_core::{
    LlmContentBlock, LlmDriver, LlmError, LlmFailureKind, LlmFinishReason, LlmRequest, LlmResponse,
    LlmStreamEvent, LlmUsage,
};
use tokio_stream::{Stream, StreamExt};
use zen_agent_domain::{
    ChatCompletionOutcome, ChatCompletionRequest, ChatModelStreamEvent, ModelMessage,
    NormalizedProviderError, ProviderApiFormat,
};
use zen_agent_llm_bridge::config::{
    provider_status_to_runtime_config, ZenAgentFallbackRouteInput, ZenAgentProviderStatusInput,
};
use zen_agent_llm_bridge::model::{TaiyiChatModel, TaiyiChatModelMetadata};

#[tokio::test]
async fn complete_attempt_with_usage_preserves_driver_usage() {
    let model = TaiyiChatModel::from_driver(
        Arc::new(UsageDriver),
        TaiyiChatModelMetadata::new("static", "static-test"),
    );
    let route = zen_agent_ports::ModelRouteDescriptor::from_metadata(
        zen_agent_ports::ChatModelPort::capability_metadata(&model),
    );
    let attempt =
        zen_agent_ports::ModelAttemptContext::for_route("turn", "call", 1, 1, None, &route);

    let completed = zen_agent_ports::ChatModelPort::complete_attempt_with_usage(
        &model,
        ChatCompletionRequest {
            messages: vec![ModelMessage::user("hello")],
            tools: vec![],
        },
        &attempt,
    )
    .await
    .expect("usage-bearing completion should succeed");

    assert_eq!(
        completed.usage,
        Some(zen_agent_ports::NormalizedProviderUsage {
            input_tokens: Some(11),
            output_tokens: Some(7),
            total_tokens: Some(18),
        })
    );
}

#[tokio::test]
async fn final_assistant_message_path_returns_chat_result() {
    let model = TaiyiChatModel::from_driver(
        Arc::new(StaticDriver::from_text("done")),
        TaiyiChatModelMetadata::new("static", "static-test"),
    );

    let result = zen_agent_ports::ChatModelPort::complete(
        &model,
        ChatCompletionRequest {
            messages: vec![ModelMessage::user("hello")],
            tools: vec![],
        },
    )
    .await
    .expect("static text should complete");

    match result.outcome {
        ChatCompletionOutcome::FinalAssistantMessage { assistant_message } => {
            assert_eq!(assistant_message.content, "done");
        }
        other => panic!("unexpected outcome: {other:?}"),
    }
}

#[tokio::test]
async fn tool_call_path_returns_chat_result() {
    let model = TaiyiChatModel::from_driver(
        Arc::new(StaticDriver::from_tool_call(
            "call_1",
            "native.echo",
            serde_json::json!({"text": "hello"}),
        )),
        TaiyiChatModelMetadata::new("static", "static-test"),
    );

    let result = zen_agent_ports::ChatModelPort::complete(
        &model,
        ChatCompletionRequest {
            messages: vec![ModelMessage::user("hello")],
            tools: vec![],
        },
    )
    .await
    .expect("static tool call should complete");

    match result.outcome {
        ChatCompletionOutcome::ToolCalls { tool_calls } => {
            assert_eq!(tool_calls[0].tool_call_id, "call_1");
            assert_eq!(tool_calls[0].tool_name, "native.echo");
            assert_eq!(tool_calls[0].arguments_json, r#"{"text":"hello"}"#);
        }
        other => panic!("unexpected outcome: {other:?}"),
    }
}

#[tokio::test]
async fn taiyi_errors_are_normalized_provider_errors() {
    let model = TaiyiChatModel::from_driver(
        Arc::new(StaticDriver::from_error(LlmFailureKind::AuthMissing)),
        TaiyiChatModelMetadata::new("static", "static-test"),
    );

    let error = zen_agent_ports::ChatModelPort::complete(
        &model,
        ChatCompletionRequest {
            messages: vec![ModelMessage::user("hello")],
            tools: vec![],
        },
    )
    .await
    .expect_err("static error should map");

    let normalized = error
        .downcast_ref::<NormalizedProviderError>()
        .expect("normalized provider error");
    assert_eq!(normalized.category, "auth_missing");
}

#[tokio::test]
async fn stream_path_projects_taiyi_events_to_chat_model_events() {
    let model = TaiyiChatModel::from_driver(
        Arc::new(StreamingDriver::new(vec![
            Ok(LlmStreamEvent::MessageStart),
            Ok(LlmStreamEvent::TextDelta("hel".to_owned())),
            Ok(LlmStreamEvent::ThinkingDelta("hidden reasoning".to_owned())),
            Ok(LlmStreamEvent::ToolCallStart {
                id: "call-1".to_owned(),
                name: "native.echo".to_owned(),
            }),
            Ok(LlmStreamEvent::ToolCallArgumentsDelta {
                id: "call-1".to_owned(),
                delta: "{\"text\"".to_owned(),
            }),
            Ok(LlmStreamEvent::ToolCallEnd {
                id: "call-1".to_owned(),
            }),
            Ok(LlmStreamEvent::Usage(LlmUsage {
                input_tokens: Some(4),
                output_tokens: Some(2),
                total_tokens: Some(6),
                ..Default::default()
            })),
            Ok(LlmStreamEvent::MessageEnd {
                finish_reason: Some(LlmFinishReason::Stop),
            }),
        ])),
        TaiyiChatModelMetadata::new("static", "static-test").with_streaming(true, None),
    );

    let events = zen_agent_ports::ChatModelPort::stream(
        &model,
        ChatCompletionRequest {
            messages: vec![ModelMessage::user("hello")],
            tools: vec![],
        },
    )
    .await
    .expect("stream should construct")
    .collect::<Vec<_>>()
    .await
    .into_iter()
    .collect::<anyhow::Result<Vec<_>>>()
    .expect("stream events should project");

    assert_eq!(
        events,
        vec![
            ChatModelStreamEvent::MessageStarted,
            ChatModelStreamEvent::AssistantTextDelta {
                delta: "hel".to_owned(),
            },
            ChatModelStreamEvent::ThinkingDelta {
                delta: "hidden reasoning".to_owned(),
            },
            ChatModelStreamEvent::ToolCallStarted {
                id: "call-1".to_owned(),
                name: "native.echo".to_owned(),
            },
            ChatModelStreamEvent::ToolCallArgumentsDelta {
                id: "call-1".to_owned(),
                delta: "{\"text\"".to_owned(),
            },
            ChatModelStreamEvent::ToolCallEnded {
                id: "call-1".to_owned(),
            },
            ChatModelStreamEvent::Usage {
                input_tokens: Some(4),
                output_tokens: Some(2),
                total_tokens: Some(6),
            },
            ChatModelStreamEvent::MessageEnded {
                finish_reason: Some("stop".to_owned()),
            },
        ]
    );
}

#[tokio::test]
async fn stream_errors_are_normalized_provider_errors() {
    let model = TaiyiChatModel::from_driver(
        Arc::new(StreamingDriver::new(vec![Err(LlmError::provider(
            LlmFailureKind::AuthMissing,
            Some("static".to_owned()),
            Some("static-test".to_owned()),
            None,
            Some("missing api key".to_owned()),
            None,
        ))])),
        TaiyiChatModelMetadata::new("static", "static-test").with_streaming(true, None),
    );

    let mut stream = zen_agent_ports::ChatModelPort::stream(
        &model,
        ChatCompletionRequest {
            messages: vec![ModelMessage::user("hello")],
            tools: vec![],
        },
    )
    .await
    .expect("stream should construct");
    let error = stream
        .next()
        .await
        .expect("stream should yield error")
        .expect_err("provider error should map");
    let normalized = error
        .downcast_ref::<NormalizedProviderError>()
        .expect("normalized provider error");
    assert_eq!(normalized.category, "auth_missing");
}

#[test]
fn capability_metadata_delegates_from_bridge_config() {
    let metadata = TaiyiChatModelMetadata::new("openai", "gpt-test")
        .with_tools(false, Some("model_unsupported".to_owned()))
        .with_streaming(true, None)
        .with_max_context_units(Some(128_000));
    let model = TaiyiChatModel::from_driver(Arc::new(StaticDriver::from_text("ok")), metadata);

    let capability = zen_agent_ports::ChatModelPort::capability_metadata(&model);
    assert_eq!(capability.provider, "openai");
    assert_eq!(capability.model, "gpt-test");
    assert_eq!(capability.tool_calls_state, "unsupported");
    assert_eq!(
        capability.tool_calls_unsupported_reason.as_deref(),
        Some("model_unsupported")
    );
    assert_eq!(capability.streaming_state, "supported");
    assert_eq!(capability.max_context_units, Some(128_000));
}

#[tokio::test]
async fn runtime_projection_constructor_uses_fallback_profiles() {
    let mut input = ready_status();
    std::env::set_var("ZEN_AGENT_TEST_OPENAI_API_KEY", "test-key");
    input.base_url = Some("http://127.0.0.1:9/v1".to_owned());
    input.credential_env_names = vec!["ZEN_AGENT_TEST_OPENAI_API_KEY".to_owned()];
    input.fallback_routes = vec![ZenAgentFallbackRouteInput {
        profile_id: "fallback-static".to_owned(),
        provider_id: "static".to_owned(),
        api_format: ProviderApiFormat::Stub,
        base_url: None,
        api_version: None,
        credential_env_names: Vec::new(),
        model: "static-test".to_owned(),
        supports_tools: false,
        supports_streaming: false,
    }];
    let projection = provider_status_to_runtime_config(&input)
        .expect("fallback runtime projection should build");

    let model = TaiyiChatModel::from_runtime_projection(
        projection,
        TaiyiChatModelMetadata::new("openai", "gpt-test")
            .with_tools(true, None)
            .with_streaming(true, None),
    )
    .expect("fallback projection should construct model");

    let result = zen_agent_ports::ChatModelPort::complete(
        &model,
        ChatCompletionRequest {
            messages: vec![ModelMessage::user("hello")],
            tools: vec![],
        },
    )
    .await
    .expect("fallback static route should complete");

    match result.outcome {
        ChatCompletionOutcome::FinalAssistantMessage { assistant_message } => {
            assert_eq!(assistant_message.content, "static response");
        }
        other => panic!("unexpected outcome: {other:?}"),
    }
}

fn ready_status() -> ZenAgentProviderStatusInput {
    ZenAgentProviderStatusInput {
        profile_id: "profile-openai".to_owned(),
        provider_id: "openai".to_owned(),
        api_format: ProviderApiFormat::OpenAiCompatible,
        base_url: Some("https://api.example.test/v1".to_owned()),
        api_version: Some("2023-06-01".to_owned()),
        credential_ref: Some("main-provider-key".to_owned()),
        credential_env_names: vec!["OPENAI_API_KEY".to_owned()],
        active_model: "gpt-test".to_owned(),
        supports_tools: true,
        supports_streaming: true,
        max_context_units: Some(128_000),
        readiness_state: "ready".to_owned(),
        trust_state: "trusted".to_owned(),
        fallback_routes: Vec::new(),
    }
}

struct StreamingDriver {
    events: Mutex<Option<Vec<Result<LlmStreamEvent, LlmError>>>>,
}

struct UsageDriver;

#[async_trait]
impl LlmDriver for UsageDriver {
    async fn complete(&self, _req: LlmRequest) -> Result<LlmResponse, LlmError> {
        Ok(LlmResponse {
            message: taiyi_llm_core::LlmAssistantMessage {
                content: vec![LlmContentBlock::Text("done".to_owned())],
                tool_calls: Vec::new(),
            },
            usage: Some(LlmUsage {
                input_tokens: Some(11),
                output_tokens: Some(7),
                total_tokens: Some(18),
                ..Default::default()
            }),
            finish_reason: Some(LlmFinishReason::Stop),
            raw_provider_response: None,
        })
    }

    fn stream(
        &self,
        _req: LlmRequest,
    ) -> Pin<Box<dyn Stream<Item = Result<LlmStreamEvent, LlmError>> + Send + 'static>> {
        Box::pin(tokio_stream::empty())
    }
}

impl StreamingDriver {
    fn new(events: Vec<Result<LlmStreamEvent, LlmError>>) -> Self {
        Self {
            events: Mutex::new(Some(events)),
        }
    }
}

#[async_trait]
impl LlmDriver for StreamingDriver {
    async fn complete(&self, _req: LlmRequest) -> Result<LlmResponse, LlmError> {
        Err(LlmError::unsupported("complete unused in stream test"))
    }

    fn stream(
        &self,
        _req: LlmRequest,
    ) -> Pin<Box<dyn Stream<Item = Result<LlmStreamEvent, LlmError>> + Send + 'static>> {
        let events = self
            .events
            .lock()
            .expect("stream events mutex poisoned")
            .take()
            .expect("stream already consumed");
        Box::pin(tokio_stream::iter(events))
    }
}
