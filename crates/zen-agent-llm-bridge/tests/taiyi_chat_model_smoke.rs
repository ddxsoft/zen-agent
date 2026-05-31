use std::sync::Arc;

use taiyi_llm_adapters::StaticDriver;
use taiyi_llm_core::LlmFailureKind;
use zen_agent_domain::{
    ChatCompletionOutcome, ChatCompletionRequest, ModelMessage, NormalizedProviderError,
};
use zen_agent_llm_bridge::model::{TaiyiChatModel, TaiyiChatModelMetadata};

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
