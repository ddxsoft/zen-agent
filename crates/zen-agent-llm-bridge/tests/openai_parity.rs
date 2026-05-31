use anyhow::Result;
use std::sync::Arc;
use std::time::Duration;
use taiyi_llm_adapters::{OpenAiCompatibleDriver, OpenAiCompatibleDriverConfig};
use zen_agent_domain::{
    ChatCompletionOutcome, ChatCompletionRequest, ModelMessage, ModelToolCall,
    NormalizedProviderError, ToolInputSchema, ToolSpec,
};
use zen_agent_llm_bridge::model::{TaiyiChatModel, TaiyiChatModelMetadata};

mod support;

use support::{HttpResponseSpec, TestHttpServer};

#[tokio::test]
async fn openai_bridge_matches_legacy_request_and_text_response_shape() -> Result<()> {
    let server = TestHttpServer::spawn(vec![HttpResponseSpec::json(
        200,
        r#"{"choices":[{"message":{"role":"assistant","content":"real-echo: hello"}}]}"#,
    )])
    .await?;
    let model = openai_model(server.base_url_with_path("/v1"));

    let result = zen_agent_ports::ChatModelPort::complete(
        &model,
        ChatCompletionRequest {
            messages: vec![ModelMessage::system("system"), ModelMessage::user("hello")],
            tools: vec![ToolSpec::native(
                "native.echo",
                "Echoes text",
                ToolInputSchema::object(vec![
                    ("text".to_owned(), "string".to_owned()),
                    ("mystery".to_owned(), "mystery".to_owned()),
                ]),
            )],
        },
    )
    .await?;

    match result.outcome {
        ChatCompletionOutcome::FinalAssistantMessage { assistant_message } => {
            assert_eq!(assistant_message.content, "real-echo: hello");
        }
        other => panic!("unexpected outcome: {other:?}"),
    }

    let requests = server.requests().await;
    let body: serde_json::Value = serde_json::from_slice(&requests[0].body)?;
    assert_eq!(body["model"], "gpt-4.1-mini");
    assert_eq!(body["messages"][0]["role"], "system");
    assert_eq!(body["messages"][1]["role"], "user");
    assert_eq!(body["tools"][0]["type"], "function");
    assert_eq!(body["tools"][0]["function"]["name"], "native.echo");
    assert_eq!(
        body["tools"][0]["function"]["parameters"]["properties"]["mystery"]["type"],
        "string"
    );
    assert_eq!(
        body["tools"][0]["function"]["parameters"]["additionalProperties"],
        false
    );
    Ok(())
}

#[tokio::test]
async fn openai_bridge_matches_tool_call_and_tool_replay_shape() -> Result<()> {
    let server = TestHttpServer::spawn(vec![
        HttpResponseSpec::json(
            200,
            r#"{"choices":[{"message":{"role":"assistant","content":null,"tool_calls":[{"id":"call_1","type":"function","function":{"name":"native.echo","arguments":"{\"text\":\"hello\"}"}}]}}]}"#,
        ),
        HttpResponseSpec::json(
            200,
            r#"{"choices":[{"message":{"role":"assistant","content":"tool-finished: hello"}}]}"#,
        ),
    ])
    .await?;
    let model = openai_model(server.base_url_with_path("/v1"));

    let first = zen_agent_ports::ChatModelPort::complete(
        &model,
        ChatCompletionRequest {
            messages: vec![ModelMessage::user("hello")],
            tools: vec![echo_tool()],
        },
    )
    .await?;
    match first.outcome {
        ChatCompletionOutcome::ToolCalls { tool_calls } => {
            assert_eq!(tool_calls[0].tool_call_id, "call_1");
            assert_eq!(tool_calls[0].tool_name, "native.echo");
        }
        other => panic!("unexpected outcome: {other:?}"),
    }

    let second = zen_agent_ports::ChatModelPort::complete(
        &model,
        ChatCompletionRequest {
            messages: vec![
                ModelMessage::user("hello"),
                ModelMessage::assistant_tool_calls(vec![ModelToolCall {
                    tool_call_id: "call_1".to_owned(),
                    tool_name: "native.echo".to_owned(),
                    arguments_json: r#"{"text":"hello"}"#.to_owned(),
                }]),
                ModelMessage::tool("call_1", Some("native.echo".to_owned()), "hello"),
            ],
            tools: vec![echo_tool()],
        },
    )
    .await?;
    match second.outcome {
        ChatCompletionOutcome::FinalAssistantMessage { assistant_message } => {
            assert_eq!(assistant_message.content, "tool-finished: hello");
        }
        other => panic!("unexpected outcome: {other:?}"),
    }

    let requests = server.requests().await;
    let second_body: serde_json::Value = serde_json::from_slice(&requests[1].body)?;
    assert_eq!(second_body["messages"][1]["role"], "assistant");
    assert_eq!(second_body["messages"][1]["tool_calls"][0]["id"], "call_1");
    assert_eq!(second_body["messages"][2]["role"], "tool");
    assert_eq!(second_body["messages"][2]["tool_call_id"], "call_1");
    Ok(())
}

#[tokio::test]
async fn openai_bridge_matches_auth_rate_limit_timeout_and_schema_error_categories() -> Result<()> {
    for (status, body, expected_category) in [
        (401, r#"{"error":"bad auth"}"#, "auth_rejected"),
        (429, r#"{"error":"quota"}"#, "rate_limited"),
    ] {
        let server = TestHttpServer::spawn(vec![HttpResponseSpec::json(status, body)]).await?;
        let error = zen_agent_ports::ChatModelPort::complete(
            &openai_model(server.base_url_with_path("/v1")),
            simple_request(),
        )
        .await
        .expect_err("provider status should fail");
        assert_eq!(normalized(&error).category, expected_category);
    }

    let schema_server = TestHttpServer::spawn(vec![HttpResponseSpec::json(
        200,
        r#"{"choices":[{"message":{"role":"assistant"}}]}"#,
    )])
    .await?;
    let schema_error = zen_agent_ports::ChatModelPort::complete(
        &openai_model(schema_server.base_url_with_path("/v1")),
        simple_request(),
    )
    .await
    .expect_err("schema should fail");
    assert_eq!(normalized(&schema_error).category, "schema_mismatch");

    let timeout_server = TestHttpServer::spawn(vec![HttpResponseSpec::delayed_json(
        200,
        r#"{"choices":[{"message":{"role":"assistant","content":"late"}}]}"#,
        Duration::from_millis(150),
    )])
    .await?;
    let timeout_error = zen_agent_ports::ChatModelPort::complete(
        &openai_model_with_timeout(timeout_server.base_url_with_path("/v1"), 25),
        simple_request(),
    )
    .await
    .expect_err("timeout should fail");
    assert_eq!(normalized(&timeout_error).category, "timeout");
    Ok(())
}

fn openai_model(base_url: String) -> TaiyiChatModel {
    openai_model_with_timeout(base_url, 5_000)
}

fn openai_model_with_timeout(base_url: String, timeout_ms: u64) -> TaiyiChatModel {
    TaiyiChatModel::from_driver(
        Arc::new(OpenAiCompatibleDriver::new(OpenAiCompatibleDriverConfig {
            provider_id: "openai".to_owned(),
            base_url,
            model: "gpt-4.1-mini".to_owned(),
            api_key: Some("test-key".to_owned()),
            timeout_ms,
            response_excerpt_chars: 4096,
        })),
        TaiyiChatModelMetadata::new("openai", "gpt-4.1-mini"),
    )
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
