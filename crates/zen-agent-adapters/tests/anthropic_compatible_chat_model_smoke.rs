use anyhow::Result;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::sync::{oneshot, Mutex};
use zen_agent_domain::{
    ChatCompletionOutcome, ChatCompletionRequest, ChatCompletionResult, ModelMessage,
    ModelToolCall, NormalizedProviderError, ToolInputSchema, ToolSpec,
};
use zen_agent_ports::{ChatModelPort, ModelAttemptContext, ModelRouteDescriptor};

#[test]
fn anthropic_compatible_chat_model_is_frozen_as_legacy_complete_adapter() {
    let source = include_str!("../src/llm/anthropic_compatible_chat_model.rs");

    assert!(source.contains("retained for explicit rollback compatibility"));
    assert!(source.contains("async fn complete"));
    assert!(!source.contains("stream_chat"));
    assert!(!source.contains("fallback_routes"));
    assert!(!source.contains("ModelCatalog"));
}

#[tokio::test]
async fn anthropic_request_preserves_remote_mcp_schema() -> Result<()> {
    let captured = Arc::new(Mutex::new(Vec::new()));
    let server = TestHttpServer::spawn(
        vec![HttpResponseSpec::json(
            200,
            r#"{"content":[{"type":"text","text":"done"}]}"#,
        )],
        captured.clone(),
    )
    .await?;
    let schema = serde_json::json!({"type":"object","properties":{"limit":{"type":"integer"},"verbose":{"type":"boolean"},"tags":{"type":"array","items":{"enum":["a","b"]}}},"required":["limit"]});
    let model = zen_agent_adapters::AnthropicCompatibleChatModel::new(
        server.base_url(),
        "model".into(),
        "key".into(),
        "2023-06-01".into(),
        Duration::from_secs(5),
    )?;
    model
        .complete(ChatCompletionRequest {
            messages: vec![ModelMessage::user("search")],
            tools: vec![ToolSpec::native(
                "mcp.docs.search",
                "Search",
                ToolInputSchema::from_json_schema(schema.clone())?,
            )],
        })
        .await?;
    let requests = captured.lock().await;
    let body: serde_json::Value = serde_json::from_slice(&requests[0].body)?;
    assert_eq!(body["tools"][0]["input_schema"], schema);
    Ok(())
}

#[tokio::test]
async fn anthropic_messages_request_maps_roles_headers_and_decodes_final_text() -> Result<()> {
    let captured = Arc::new(Mutex::new(Vec::new()));
    let server = TestHttpServer::spawn(
        vec![HttpResponseSpec::json(
            200,
            r#"{
              "id":"msg_1",
              "type":"message",
              "role":"assistant",
              "content":[{"type":"text","text":"done"}],
              "stop_reason":"end_turn",
              "usage":{"input_tokens":10,"output_tokens":2}
            }"#,
        )],
        captured.clone(),
    )
    .await?;
    let model = zen_agent_adapters::AnthropicCompatibleChatModel::new(
        server.base_url(),
        "claude-sonnet-4-5".to_owned(),
        "sk-ant-test-secret".to_owned(),
        "2023-06-01".to_owned(),
        Duration::from_secs(5),
    )?;

    let result = model
        .complete(ChatCompletionRequest {
            messages: vec![
                ModelMessage::system("system prompt"),
                ModelMessage::user("hello"),
            ],
            tools: vec![echo_tool()],
        })
        .await?;

    assert_eq!(final_text(result), "done");
    let requests = captured.lock().await.clone();
    assert_eq!(requests.len(), 1);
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
    assert_eq!(
        body["tools"][0]["input_schema"]["properties"]["limit"]["type"],
        "integer"
    );
    assert_eq!(
        body["tools"][0]["input_schema"]["required"],
        serde_json::json!(["text"])
    );
    Ok(())
}

#[tokio::test]
async fn anthropic_complete_attempt_with_usage_normalizes_and_sums_usage() -> Result<()> {
    let server = TestHttpServer::spawn(
        vec![HttpResponseSpec::json(
            200,
            r#"{
              "content":[{"type":"text","text":"done"}],
              "usage":{"input_tokens":10,"output_tokens":2}
            }"#,
        )],
        Arc::new(Mutex::new(Vec::new())),
    )
    .await?;
    let model = zen_agent_adapters::AnthropicCompatibleChatModel::new(
        server.base_url(),
        "claude-test".to_owned(),
        "test-key".to_owned(),
        "2023-06-01".to_owned(),
        Duration::from_secs(5),
    )?;
    let route = ModelRouteDescriptor::from_metadata(model.capability_metadata());
    let attempt = ModelAttemptContext::for_route("turn", "call", 1, 0, None, &route);
    let result = model
        .complete_attempt_with_usage(
            ChatCompletionRequest {
                messages: vec![ModelMessage::user("hello")],
                tools: Vec::new(),
            },
            &attempt,
        )
        .await?;
    let usage = result.usage.expect("normalized usage");
    assert_eq!(usage.input_tokens, Some(10));
    assert_eq!(usage.output_tokens, Some(2));
    assert_eq!(usage.total_tokens, Some(12));
    Ok(())
}

#[tokio::test]
async fn anthropic_tool_use_decodes_model_tool_call() -> Result<()> {
    let captured = Arc::new(Mutex::new(Vec::new()));
    let server = TestHttpServer::spawn(
        vec![HttpResponseSpec::json(
            200,
            r#"{
              "id":"msg_tool",
              "type":"message",
              "role":"assistant",
              "content":[{
                "type":"tool_use",
                "id":"toolu_1",
                "name":"native.echo",
                "input":{"text":"hello"}
              }],
              "stop_reason":"tool_use"
            }"#,
        )],
        captured,
    )
    .await?;
    let model = zen_agent_adapters::AnthropicCompatibleChatModel::new(
        server.base_url(),
        "claude-sonnet-4-5".to_owned(),
        "sk-ant-test-secret".to_owned(),
        "2023-06-01".to_owned(),
        Duration::from_secs(5),
    )?;

    let result = model
        .complete(ChatCompletionRequest {
            messages: vec![ModelMessage::user("hello")],
            tools: vec![echo_tool()],
        })
        .await?;

    match result.outcome {
        ChatCompletionOutcome::ToolCalls { tool_calls } => {
            assert_eq!(tool_calls.len(), 1);
            assert_eq!(tool_calls[0].tool_call_id, "toolu_1");
            assert_eq!(tool_calls[0].tool_name, "native.echo");
            let arguments: serde_json::Value = serde_json::from_str(&tool_calls[0].arguments_json)?;
            assert_eq!(arguments, serde_json::json!({"text": "hello"}));
        }
        ChatCompletionOutcome::FinalAssistantMessage { .. } => panic!("expected tool call"),
    }
    Ok(())
}

#[tokio::test]
async fn anthropic_tool_replay_maps_assistant_tool_use_and_tool_result() -> Result<()> {
    let captured = Arc::new(Mutex::new(Vec::new()));
    let server = TestHttpServer::spawn(
        vec![HttpResponseSpec::json(
            200,
            r#"{
              "id":"msg_2",
              "type":"message",
              "role":"assistant",
              "content":[{"type":"text","text":"tool-finished: hello"}],
              "stop_reason":"end_turn"
            }"#,
        )],
        captured.clone(),
    )
    .await?;
    let model = zen_agent_adapters::AnthropicCompatibleChatModel::new(
        server.base_url(),
        "claude-sonnet-4-5".to_owned(),
        "sk-ant-test-secret".to_owned(),
        "2023-06-01".to_owned(),
        Duration::from_secs(5),
    )?;

    let mut messages = vec![ModelMessage::user("hello")];
    let calls = vec![
        ModelToolCall {
            tool_call_id: "toolu_1".to_owned(),
            tool_name: "native.echo".to_owned(),
            arguments_json: r#"{"text":"hello"}"#.to_owned(),
        },
        ModelToolCall {
            tool_call_id: "toolu_question".to_owned(),
            tool_name: "ask_user_question".to_owned(),
            arguments_json: r#"{"question":"Which format?"}"#.to_owned(),
        },
    ];
    let batch = zen_agent_domain::InteractionBatch::select(&calls, |call| call.tool_name == "ask_user_question")?.unwrap();
    messages.push(ModelMessage::assistant_tool_calls(calls));
    messages.extend(batch.complete(ModelMessage::tool(
        "toolu_question",
        Some("ask_user_question".to_owned()),
        r#"{"status":"answered","text":"Markdown"}"#,
    ))?);
    let result = model
        .complete(ChatCompletionRequest {
            messages,
            tools: vec![echo_tool()],
        })
        .await?;

    assert_eq!(final_text(result), "tool-finished: hello");
    let requests = captured.lock().await.clone();
    assert_eq!(requests.len(), 1);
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
    let declarations = body["messages"][1]["content"].as_array().unwrap();
    let results = body["messages"][2]["content"].as_array().unwrap();
    assert_eq!(results.len(), 2);
    for (declaration, result) in declarations.iter().zip(results) {
        assert_eq!(result["type"], "tool_result");
        assert_eq!(result["tool_use_id"], declaration["id"]);
    }
    assert_eq!(serde_json::from_str::<serde_json::Value>(results[0]["content"].as_str().unwrap())?["reason_code"], "interaction.batch_skipped");
    assert_eq!(serde_json::from_str::<serde_json::Value>(results[1]["content"].as_str().unwrap())?["text"], "Markdown");
    Ok(())
}

#[tokio::test]
async fn anthropic_error_missing_api_key_returns_auth_missing() -> Result<()> {
    let error = zen_agent_adapters::AnthropicCompatibleChatModel::new(
        "http://127.0.0.1:1".to_owned(),
        "claude-sonnet-4-5".to_owned(),
        String::new(),
        "2023-06-01".to_owned(),
        Duration::from_secs(5),
    )
    .expect_err("empty api key should fail");

    let normalized = normalized_provider_error(&error);
    assert_eq!(normalized.category, "auth_missing");
    Ok(())
}

#[tokio::test]
async fn anthropic_error_classifies_http_statuses_prompt_length_schema_and_timeout() -> Result<()> {
    for (status, body, expected_category) in [
        (401, r#"{"error":{"message":"bad auth"}}"#, "auth_rejected"),
        (403, r#"{"error":{"message":"forbidden"}}"#, "auth_rejected"),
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
        (502, r#"{"error":{"message":"upstream down"}}"#, "http_502"),
    ] {
        let server = TestHttpServer::spawn(
            vec![HttpResponseSpec::json(status, body)],
            Arc::new(Mutex::new(Vec::new())),
        )
        .await?;
        let model = anthropic_model(server.base_url())?;
        let error = model
            .complete(simple_request())
            .await
            .expect_err("provider status should fail");
        let normalized = normalized_provider_error(&error);
        assert_eq!(normalized.category, expected_category);
    }

    let schema_server = TestHttpServer::spawn(
        vec![HttpResponseSpec::json(
            200,
            r#"{"id":"msg_1","type":"message","role":"assistant"}"#,
        )],
        Arc::new(Mutex::new(Vec::new())),
    )
    .await?;
    let schema_error = anthropic_model(schema_server.base_url())?
        .complete(simple_request())
        .await
        .expect_err("malformed success body should fail");
    assert_eq!(
        normalized_provider_error(&schema_error).category,
        "schema_mismatch"
    );

    let timeout_server = TestHttpServer::spawn(
        vec![HttpResponseSpec::delayed_json(
            200,
            r#"{"content":[{"type":"text","text":"late"}]}"#,
            Duration::from_millis(150),
        )],
        Arc::new(Mutex::new(Vec::new())),
    )
    .await?;
    let timeout_model = zen_agent_adapters::AnthropicCompatibleChatModel::new(
        timeout_server.base_url(),
        "claude-sonnet-4-5".to_owned(),
        "sk-ant-test-secret".to_owned(),
        "2023-06-01".to_owned(),
        Duration::from_millis(25),
    )?;
    let timeout_error = timeout_model
        .complete(simple_request())
        .await
        .expect_err("timeout should fail");
    assert_eq!(
        normalized_provider_error(&timeout_error).category,
        "timeout"
    );
    Ok(())
}

#[tokio::test]
async fn anthropic_error_redacts_secret_and_truncates_large_error_body() -> Result<()> {
    let large_body = format!(
        r#"{{"error":{{"message":"{} sk-ant-test-secret"}}}}"#,
        "x".repeat(20_000)
    );
    let server = TestHttpServer::spawn(
        vec![HttpResponseSpec::raw(502, large_body)],
        Arc::new(Mutex::new(Vec::new())),
    )
    .await?;
    let model = anthropic_model(server.base_url())?;

    let error = model
        .complete(simple_request())
        .await
        .expect_err("large provider error should fail");
    let normalized = normalized_provider_error(&error);

    assert_eq!(normalized.category, "http_502");
    assert!(!normalized.message.contains(&"x".repeat(50)));
    assert!(!normalized.message.contains("sk-ant-test-secret"));
    assert!(!normalized.message.contains("x-api-key"));
    Ok(())
}

#[tokio::test]
async fn anthropic_rate_limit_preserves_retry_after_without_exposing_body() -> Result<()> {
    let server = TestHttpServer::spawn(
        vec![
            HttpResponseSpec::json(429, r#"{"error":{"message":"private quota"}}"#)
                .with_header("Retry-After", "3"),
        ],
        Arc::new(Mutex::new(Vec::new())),
    )
    .await?;
    let error = anthropic_model(server.base_url())?
        .complete(simple_request())
        .await
        .expect_err("429 should fail");
    let normalized = normalized_provider_error(&error);

    assert_eq!(normalized.category, "rate_limited");
    assert_eq!(normalized.retry_after_ms, Some(3_000));
    assert!(!normalized.message.contains("private quota"));
    Ok(())
}

fn final_text(result: ChatCompletionResult) -> String {
    match result.outcome {
        ChatCompletionOutcome::FinalAssistantMessage { assistant_message } => {
            assistant_message.content
        }
        ChatCompletionOutcome::ToolCalls { .. } => panic!("expected final assistant message"),
    }
}

fn anthropic_model(base_url: String) -> Result<zen_agent_adapters::AnthropicCompatibleChatModel> {
    zen_agent_adapters::AnthropicCompatibleChatModel::new(
        base_url,
        "claude-sonnet-4-5".to_owned(),
        "sk-ant-test-secret".to_owned(),
        "2023-06-01".to_owned(),
        Duration::from_secs(5),
    )
}

fn simple_request() -> ChatCompletionRequest {
    ChatCompletionRequest {
        messages: vec![ModelMessage::user("hello")],
        tools: vec![],
    }
}

fn normalized_provider_error(error: &anyhow::Error) -> &NormalizedProviderError {
    error
        .downcast_ref::<NormalizedProviderError>()
        .expect("normalized provider error")
}

fn echo_tool() -> ToolSpec {
    ToolSpec::native(
        "native.echo",
        "Echo text",
        ToolInputSchema::object_with_optional(
            vec![("text".to_owned(), "string".to_owned())],
            vec![("limit".to_owned(), "integer".to_owned())],
        ),
    )
}

#[derive(Debug, Clone)]
struct CapturedRequest {
    path: String,
    headers: HashMap<String, String>,
    body: Vec<u8>,
}

impl CapturedRequest {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .get(&name.to_ascii_lowercase())
            .map(String::as_str)
    }
}

#[derive(Debug, Clone)]
struct HttpResponseSpec {
    status_code: u16,
    body: String,
    delay: Duration,
    headers: Vec<(String, String)>,
}

impl HttpResponseSpec {
    fn json(status_code: u16, body: &str) -> Self {
        Self {
            status_code,
            body: body.to_owned(),
            delay: Duration::from_millis(0),
            headers: Vec::new(),
        }
    }

    fn raw(status_code: u16, body: String) -> Self {
        Self {
            status_code,
            body,
            delay: Duration::from_millis(0),
            headers: Vec::new(),
        }
    }

    fn delayed_json(status_code: u16, body: &str, delay: Duration) -> Self {
        Self {
            status_code,
            body: body.to_owned(),
            delay,
            headers: Vec::new(),
        }
    }

    fn with_header(mut self, name: &str, value: &str) -> Self {
        self.headers.push((name.to_owned(), value.to_owned()));
        self
    }
}

struct TestHttpServer {
    base_url: String,
}

impl TestHttpServer {
    async fn spawn(
        responses: Vec<HttpResponseSpec>,
        captured: Arc<Mutex<Vec<CapturedRequest>>>,
    ) -> Result<Self> {
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let addr = listener.local_addr()?;
        let response_specs = Arc::new(Mutex::new(responses));
        let (ready_tx, ready_rx) = oneshot::channel();

        tokio::spawn(async move {
            let _ = ready_tx.send(());
            loop {
                let (mut socket, _) = match listener.accept().await {
                    Ok(value) => value,
                    Err(_) => break,
                };
                let mut buffer = Vec::new();
                let mut chunk = [0u8; 4096];
                let header_end;
                loop {
                    let read = match socket.read(&mut chunk).await {
                        Ok(read) => read,
                        Err(_) => return,
                    };
                    if read == 0 {
                        return;
                    }
                    buffer.extend_from_slice(&chunk[..read]);
                    if let Some(pos) = buffer.windows(4).position(|window| window == b"\r\n\r\n") {
                        header_end = pos + 4;
                        break;
                    }
                }

                let header_text = String::from_utf8_lossy(&buffer[..header_end]);
                let (path, headers, content_length) = parse_headers(&header_text);
                while buffer.len() < header_end + content_length {
                    let read = match socket.read(&mut chunk).await {
                        Ok(read) => read,
                        Err(_) => return,
                    };
                    if read == 0 {
                        break;
                    }
                    buffer.extend_from_slice(&chunk[..read]);
                }

                captured.lock().await.push(CapturedRequest {
                    path,
                    headers,
                    body: buffer[header_end..header_end + content_length].to_vec(),
                });

                let spec = {
                    let mut guard = response_specs.lock().await;
                    if guard.is_empty() {
                        return;
                    }
                    guard.remove(0)
                };
                if !spec.delay.is_zero() {
                    tokio::time::sleep(spec.delay).await;
                }
                let status_text = match spec.status_code {
                    200 => "OK",
                    400 => "Bad Request",
                    401 => "Unauthorized",
                    403 => "Forbidden",
                    429 => "Too Many Requests",
                    502 => "Bad Gateway",
                    _ => "Error",
                };
                let extra_headers = spec
                    .headers
                    .iter()
                    .map(|(name, value)| format!("{name}: {value}\r\n"))
                    .collect::<String>();
                let response = format!(
                    "HTTP/1.1 {} {}\r\ncontent-type: application/json\r\n{}content-length: {}\r\nconnection: close\r\n\r\n{}",
                    spec.status_code,
                    status_text,
                    extra_headers,
                    spec.body.len(),
                    spec.body
                );
                let _ = socket.write_all(response.as_bytes()).await;
            }
        });

        ready_rx.await?;

        Ok(Self {
            base_url: format!("http://{addr}"),
        })
    }

    fn base_url(&self) -> String {
        self.base_url.clone()
    }
}

fn parse_headers(header_text: &str) -> (String, HashMap<String, String>, usize) {
    let mut lines = header_text.lines();
    let request_line = lines.next().unwrap_or_default();
    let path = request_line
        .split_whitespace()
        .nth(1)
        .unwrap_or_default()
        .to_owned();
    let mut headers = HashMap::new();
    let mut content_length = 0;
    for line in lines {
        let Some((name, value)) = line.split_once(':') else {
            continue;
        };
        let name = name.trim().to_ascii_lowercase();
        let value = value.trim().to_owned();
        if name == "content-length" {
            content_length = value.parse::<usize>().unwrap_or(0);
        }
        headers.insert(name, value);
    }
    (path, headers, content_length)
}
