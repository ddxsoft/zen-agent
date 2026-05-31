use anyhow::Result;
use std::sync::Arc;
use std::time::Duration;
use taiyi_llm_adapters::{AnthropicDriver, AnthropicDriverConfig};
use zen_agent_domain::{
    ChatCompletionOutcome, ChatCompletionRequest, ModelMessage, ModelToolCall,
    NormalizedProviderError, ToolInputSchema, ToolSpec,
};
use zen_agent_llm_bridge::model::{TaiyiChatModel, TaiyiChatModelMetadata};

mod support;

use support::{HttpResponseSpec, TestHttpServer};

#[tokio::test]
async fn anthropic_bridge_matches_request_headers_and_text_response_shape() -> Result<()> {
    let server = TestHttpServer::spawn(vec![HttpResponseSpec::json(
        200,
        r#"{
          "id":"msg_1",
          "type":"message",
          "role":"assistant",
          "content":[{"type":"text","text":"done"}],
          "stop_reason":"end_turn"
        }"#,
    )])
    .await?;
    let model = anthropic_model(server.base_url());

    let result = zen_agent_ports::ChatModelPort::complete(
        &model,
        ChatCompletionRequest {
            messages: vec![
                ModelMessage::system("system prompt"),
                ModelMessage::user("hello"),
            ],
            tools: vec![echo_tool()],
        },
    )
    .await?;

    assert_eq!(final_text(result), "done");
    let requests = server.requests().await;
    assert_eq!(requests[0].path, "/v1/messages");
    assert_eq!(requests[0].header("x-api-key"), Some("sk-ant-test-secret"));
    assert_eq!(requests[0].header("anthropic-version"), Some("2023-06-01"));
    let body: serde_json::Value = serde_json::from_slice(&requests[0].body)?;
    assert_eq!(body["model"], "claude-sonnet-4-5");
    assert_eq!(body["system"], "system prompt");
    assert_eq!(body["messages"][0]["role"], "user");
    assert_eq!(body["messages"][0]["content"][0]["type"], "text");
    assert_eq!(body["tools"][0]["name"], "native.echo");
    assert_eq!(body["tools"][0]["input_schema"]["type"], "object");
    Ok(())
}

#[tokio::test]
async fn anthropic_bridge_matches_tool_use_and_tool_replay_shape() -> Result<()> {
    let tool_server = TestHttpServer::spawn(vec![HttpResponseSpec::json(
        200,
        r#"{
          "id":"msg_tool",
          "type":"message",
          "role":"assistant",
          "content":[{"type":"tool_use","id":"toolu_1","name":"native.echo","input":{"text":"hello"}}],
          "stop_reason":"tool_use"
        }"#,
    )])
    .await?;
    let tool_result = zen_agent_ports::ChatModelPort::complete(
        &anthropic_model(tool_server.base_url()),
        ChatCompletionRequest {
            messages: vec![ModelMessage::user("hello")],
            tools: vec![echo_tool()],
        },
    )
    .await?;
    match tool_result.outcome {
        ChatCompletionOutcome::ToolCalls { tool_calls } => {
            assert_eq!(tool_calls[0].tool_call_id, "toolu_1");
            assert_eq!(tool_calls[0].tool_name, "native.echo");
            assert_eq!(tool_calls[0].arguments_json, r#"{"text":"hello"}"#);
        }
        other => panic!("unexpected outcome: {other:?}"),
    }

    let replay_server = TestHttpServer::spawn(vec![HttpResponseSpec::json(
        200,
        r#"{
          "id":"msg_2",
          "type":"message",
          "role":"assistant",
          "content":[{"type":"text","text":"tool-finished: hello"}],
          "stop_reason":"end_turn"
        }"#,
    )])
    .await?;
    let replay_result = zen_agent_ports::ChatModelPort::complete(
        &anthropic_model(replay_server.base_url()),
        ChatCompletionRequest {
            messages: vec![
                ModelMessage::user("hello"),
                ModelMessage::assistant_tool_calls(vec![ModelToolCall {
                    tool_call_id: "toolu_1".to_owned(),
                    tool_name: "native.echo".to_owned(),
                    arguments_json: r#"{"text":"hello"}"#.to_owned(),
                }]),
                ModelMessage::tool("toolu_1", Some("native.echo".to_owned()), "hello"),
            ],
            tools: vec![echo_tool()],
        },
    )
    .await?;
    assert_eq!(final_text(replay_result), "tool-finished: hello");
    let requests = replay_server.requests().await;
    let body: serde_json::Value = serde_json::from_slice(&requests[0].body)?;
    assert_eq!(body["messages"][1]["role"], "assistant");
    assert_eq!(
        body["messages"][1]["content"][0],
        serde_json::json!({
            "type": "tool_use",
            "id": "toolu_1",
            "name": "native.echo",
            "input": {"text": "hello"}
        })
    );
    assert_eq!(body["messages"][2]["role"], "user");
    assert_eq!(
        body["messages"][2]["content"][0],
        serde_json::json!({
            "type": "tool_result",
            "tool_use_id": "toolu_1",
            "content": "hello"
        })
    );
    Ok(())
}

#[tokio::test]
async fn anthropic_bridge_matches_status_timeout_and_schema_error_categories() -> Result<()> {
    for (status, body, expected_category) in [
        (401, r#"{"error":{"message":"bad auth"}}"#, "auth_rejected"),
        (
            429,
            r#"{"error":{"message":"too many requests"}}"#,
            "rate_limited",
        ),
        (
            400,
            r#"{"error":{"message":"prompt is too long for this model"}}"#,
            "prompt_too_long",
        ),
    ] {
        let server = TestHttpServer::spawn(vec![HttpResponseSpec::json(status, body)]).await?;
        let error = zen_agent_ports::ChatModelPort::complete(
            &anthropic_model(server.base_url()),
            simple_request(),
        )
        .await
        .expect_err("provider status should fail");
        assert_eq!(normalized(&error).category, expected_category);
    }

    let schema_server = TestHttpServer::spawn(vec![HttpResponseSpec::json(
        200,
        r#"{"id":"msg_1","type":"message","role":"assistant"}"#,
    )])
    .await?;
    let schema_error = zen_agent_ports::ChatModelPort::complete(
        &anthropic_model(schema_server.base_url()),
        simple_request(),
    )
    .await
    .expect_err("schema should fail");
    assert_eq!(normalized(&schema_error).category, "schema_mismatch");

    let timeout_server = TestHttpServer::spawn(vec![HttpResponseSpec::delayed_json(
        200,
        r#"{"content":[{"type":"text","text":"late"}]}"#,
        Duration::from_millis(150),
    )])
    .await?;
    let timeout_error = zen_agent_ports::ChatModelPort::complete(
        &anthropic_model_with_timeout(timeout_server.base_url(), 25),
        simple_request(),
    )
    .await
    .expect_err("timeout should fail");
    assert_eq!(normalized(&timeout_error).category, "timeout");
    Ok(())
}

fn anthropic_model(base_url: String) -> TaiyiChatModel {
    anthropic_model_with_timeout(base_url, 5_000)
}

fn anthropic_model_with_timeout(base_url: String, timeout_ms: u64) -> TaiyiChatModel {
    TaiyiChatModel::from_driver(
        Arc::new(AnthropicDriver::new(AnthropicDriverConfig {
            provider_id: "anthropic".to_owned(),
            base_url,
            model: "claude-sonnet-4-5".to_owned(),
            api_key: Some("sk-ant-test-secret".to_owned()),
            anthropic_version: "2023-06-01".to_owned(),
            timeout_ms,
            response_excerpt_chars: 4096,
        })),
        TaiyiChatModelMetadata::new("anthropic", "claude-sonnet-4-5"),
    )
}

fn final_text(result: zen_agent_domain::ChatCompletionResult) -> String {
    match result.outcome {
        ChatCompletionOutcome::FinalAssistantMessage { assistant_message } => {
            assistant_message.content
        }
        other => panic!("unexpected outcome: {other:?}"),
    }
}

fn simple_request() -> ChatCompletionRequest {
    ChatCompletionRequest {
        messages: vec![ModelMessage::user("hello")],
        tools: vec![],
    }
}

fn echo_tool() -> ToolSpec {
    ToolSpec::native(
        "native.echo",
        "Echo text",
        ToolInputSchema::object(vec![("text".to_owned(), "string".to_owned())]),
    )
}

fn normalized(error: &anyhow::Error) -> &NormalizedProviderError {
    error
        .downcast_ref::<NormalizedProviderError>()
        .expect("normalized provider error")
}
