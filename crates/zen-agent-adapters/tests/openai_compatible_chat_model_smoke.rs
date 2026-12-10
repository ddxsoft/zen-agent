use anyhow::Result;
use std::sync::Arc;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::sync::{oneshot, Mutex};
use zen_agent_domain::{
    ChatCompletionOutcome, ChatCompletionRequest, ModelMessage, ModelToolCall,
    NormalizedProviderError, ToolInputSchema, ToolSpec,
};
use zen_agent_ports::{
    ChatModelPort, ModelAttemptContext, ModelRouteDescriptor, ToolRegistryPort, ToolSpecQuery,
};

#[test]
fn openai_compatible_chat_model_is_frozen_as_legacy_complete_adapter() {
    let source = include_str!("../src/llm/openai_compatible_chat_model.rs");

    assert!(source.contains("retained for explicit rollback compatibility"));
    assert!(source.contains("async fn complete"));
    assert!(!source.contains("stream_chat"));
    assert!(!source.contains("fallback_routes"));
    assert!(!source.contains("ModelCatalog"));
}

#[tokio::test]
async fn openai_request_preserves_remote_mcp_schema() -> Result<()> {
    let captured = Arc::new(Mutex::new(Vec::new()));
    let server = TestHttpServer::spawn(
        vec![HttpResponseSpec::json(
            200,
            r#"{"choices":[{"message":{"role":"assistant","content":"done"}}]}"#,
        )],
        captured.clone(),
    )
    .await?;
    let schema = serde_json::json!({"type":"object","properties":{"limit":{"type":"integer","minimum":1},"filter":{"type":"object","properties":{"tags":{"type":"array","items":{"enum":["x","y"]}}}}},"required":["limit"],"additionalProperties":true});
    let model = zen_agent_adapters::OpenAiCompatibleChatModel::new(
        server.base_url(),
        "model".into(),
        "key".into(),
        std::time::Duration::from_secs(5),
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
    assert_eq!(body["tools"][0]["function"]["parameters"], schema);
    Ok(())
}

#[tokio::test]
async fn openai_compatible_chat_model_maps_request_and_decodes_final_text() -> Result<()> {
    let captured = Arc::new(Mutex::new(Vec::new()));
    let server = TestHttpServer::spawn(
        vec![HttpResponseSpec::json(
            200,
            r#"{"choices":[{"message":{"role":"assistant","content":"real-echo: hello"}}]}"#,
        )],
        captured.clone(),
    )
    .await?;
    let model = zen_agent_adapters::OpenAiCompatibleChatModel::new(
        server.base_url(),
        "gpt-4.1-mini".to_owned(),
        "test-key".to_owned(),
        std::time::Duration::from_secs(5),
    )?;

    let reply = model
        .complete(ChatCompletionRequest {
            messages: vec![ModelMessage::system("system"), ModelMessage::user("hello")],
            tools: vec![ToolSpec::native(
                "native.echo",
                "Echoes text",
                ToolInputSchema::object(vec![("text".to_owned(), "string".to_owned())]),
            )],
        })
        .await?;

    match reply.outcome {
        ChatCompletionOutcome::FinalAssistantMessage { assistant_message } => {
            assert_eq!(assistant_message.content, "real-echo: hello");
        }
        _ => panic!("expected final assistant message"),
    }

    let requests = captured.lock().await.clone();
    assert_eq!(requests.len(), 1);
    let body: serde_json::Value = serde_json::from_slice(&requests[0].body)?;
    assert_eq!(body["model"], "gpt-4.1-mini");
    assert_eq!(body["messages"][0]["role"], "system");
    assert_eq!(body["messages"][1]["role"], "user");
    assert_eq!(body["tools"][0]["type"], "function");
    assert_eq!(body["tools"][0]["function"]["name"], "native.echo");
    assert_eq!(
        body["tools"][0]["function"]["parameters"]["properties"]["text"]["type"],
        "string"
    );
    Ok(())
}

#[tokio::test]
async fn openai_complete_attempt_with_usage_normalizes_usage() -> Result<()> {
    let server = TestHttpServer::spawn(
        vec![HttpResponseSpec::json(
            200,
            r#"{"choices":[{"message":{"role":"assistant","content":"done"}}],"usage":{"prompt_tokens":10,"completion_tokens":2,"total_tokens":12}}"#,
        )],
        Arc::new(Mutex::new(Vec::new())),
    )
    .await?;
    let model = zen_agent_adapters::OpenAiCompatibleChatModel::new(
        server.base_url(),
        "gpt-test".to_owned(),
        "test-key".to_owned(),
        std::time::Duration::from_secs(5),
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
async fn openai_compatible_chat_model_includes_registry_backed_m3_tools_in_request() -> Result<()> {
    let captured = Arc::new(Mutex::new(Vec::new()));
    let server = TestHttpServer::spawn(
        vec![HttpResponseSpec::json(
            200,
            r#"{"choices":[{"message":{"role":"assistant","content":"real-echo: hello"}}]}"#,
        )],
        captured.clone(),
    )
    .await?;
    let model = zen_agent_adapters::OpenAiCompatibleChatModel::new(
        server.base_url(),
        "gpt-4.1-mini".to_owned(),
        "test-key".to_owned(),
        std::time::Duration::from_secs(5),
    )?;
    let tools = zen_agent_adapters::StaticToolRegistry::for_p4_m3()
        .list_tools(ToolSpecQuery::all())
        .await?;

    let _reply = model
        .complete(ChatCompletionRequest {
            messages: vec![ModelMessage::user("hello")],
            tools,
        })
        .await?;

    let requests = captured.lock().await.clone();
    assert_eq!(requests.len(), 1);
    let body: serde_json::Value = serde_json::from_slice(&requests[0].body)?;
    let tool_names = body["tools"]
        .as_array()
        .expect("tools array")
        .iter()
        .filter_map(|tool| tool["function"]["name"].as_str())
        .collect::<Vec<_>>();
    assert!(tool_names.contains(&"native.fs.read"));
    assert!(tool_names.contains(&"native.fs.write"));
    assert!(tool_names.contains(&"native.shell.run"));
    Ok(())
}

#[tokio::test]
async fn openai_compatible_chat_model_maps_tool_replay_messages_and_decodes_tool_calls(
) -> Result<()> {
    let captured = Arc::new(Mutex::new(Vec::new()));
    let server = TestHttpServer::spawn(
        vec![
            HttpResponseSpec::json(
                200,
                r#"{"choices":[{"message":{"role":"assistant","content":null,"tool_calls":[{"id":"call_1","type":"function","function":{"name":"native.echo","arguments":"{\"text\":\"hello\"}"}}]}}]}"#,
            ),
            HttpResponseSpec::json(
                200,
                r#"{"choices":[{"message":{"role":"assistant","content":"tool-finished: hello"}}]}"#,
            ),
        ],
        captured.clone(),
    )
    .await?;
    let model = zen_agent_adapters::OpenAiCompatibleChatModel::new(
        server.base_url(),
        "gpt-4.1-mini".to_owned(),
        "test-key".to_owned(),
        std::time::Duration::from_secs(5),
    )?;
    let tools = vec![ToolSpec::native(
        "native.echo",
        "Echoes text",
        ToolInputSchema::object_with_optional(
            vec![
                ("text".to_owned(), "string".to_owned()),
                ("metadata".to_owned(), "object".to_owned()),
                ("count".to_owned(), "integer".to_owned()),
                ("ratio".to_owned(), "number".to_owned()),
                ("enabled".to_owned(), "boolean".to_owned()),
                ("tags".to_owned(), "array".to_owned()),
            ],
            vec![("mystery".to_owned(), "mystery".to_owned())],
        ),
    )];

    let first = model
        .complete(ChatCompletionRequest {
            messages: vec![ModelMessage::user("hello")],
            tools: tools.clone(),
        })
        .await?;
    match first.outcome {
        ChatCompletionOutcome::ToolCalls { tool_calls } => {
            assert_eq!(tool_calls.len(), 1);
            assert_eq!(tool_calls[0].tool_call_id, "call_1");
            assert_eq!(tool_calls[0].tool_name, "native.echo");
        }
        _ => panic!("expected tool calls"),
    }

    let calls = vec![
        ModelToolCall {
            tool_call_id: "call_1".to_owned(),
            tool_name: "native.echo".to_owned(),
            arguments_json: r#"{"text":"hello"}"#.to_owned(),
        },
        ModelToolCall {
            tool_call_id: "call_question".to_owned(),
            tool_name: "ask_user_question".to_owned(),
            arguments_json: r#"{"question":"Which format?"}"#.to_owned(),
        },
    ];
    let batch = zen_agent_domain::InteractionBatch::select(&calls, |call| call.tool_name == "ask_user_question")?.unwrap();
    let mut messages = vec![ModelMessage::user("hello"), ModelMessage::assistant_tool_calls(calls)];
    messages.extend(batch.complete(ModelMessage::tool(
        "call_question",
        Some("ask_user_question".to_owned()),
        r#"{"status":"answered","text":"Markdown"}"#,
    ))?);
    let second = model
        .complete(ChatCompletionRequest {
            messages,
            tools,
        })
        .await?;
    match second.outcome {
        ChatCompletionOutcome::FinalAssistantMessage { assistant_message } => {
            assert_eq!(assistant_message.content, "tool-finished: hello");
        }
        _ => panic!("expected final reply"),
    }

    let requests = captured.lock().await.clone();
    assert_eq!(requests.len(), 2);
    let first_body: serde_json::Value = serde_json::from_slice(&requests[0].body)?;
    assert_eq!(
        first_body["tools"][0]["function"]["parameters"]["properties"]["metadata"]["type"],
        "object"
    );
    assert_eq!(
        first_body["tools"][0]["function"]["parameters"]["properties"]["count"]["type"],
        "integer"
    );
    assert_eq!(
        first_body["tools"][0]["function"]["parameters"]["properties"]["ratio"]["type"],
        "number"
    );
    assert_eq!(
        first_body["tools"][0]["function"]["parameters"]["properties"]["enabled"]["type"],
        "boolean"
    );
    assert_eq!(
        first_body["tools"][0]["function"]["parameters"]["properties"]["tags"]["type"],
        "array"
    );
    assert_eq!(
        first_body["tools"][0]["function"]["parameters"]["properties"]["mystery"]["type"],
        "string"
    );
    assert_eq!(
        first_body["tools"][0]["function"]["parameters"]["required"],
        serde_json::json!(["text", "metadata", "count", "ratio", "enabled", "tags"])
    );
    assert_eq!(
        first_body["tools"][0]["function"]["parameters"]["additionalProperties"],
        false
    );

    let second_body: serde_json::Value = serde_json::from_slice(&requests[1].body)?;
    assert_eq!(second_body["messages"][1]["role"], "assistant");
    assert_eq!(second_body["messages"][1]["tool_calls"][0]["id"], "call_1");
    let messages = second_body["messages"].as_array().unwrap();
    let declarations = messages[1]["tool_calls"].as_array().unwrap();
    let results = &messages[2..];
    assert_eq!(results.len(), 2);
    for (declaration, result) in declarations.iter().zip(results) {
        assert_eq!(result["role"], "tool");
        assert_eq!(result["tool_call_id"], declaration["id"]);
    }
    assert_eq!(serde_json::from_str::<serde_json::Value>(results[0]["content"].as_str().unwrap())?["reason_code"], "interaction.batch_skipped");
    assert_eq!(serde_json::from_str::<serde_json::Value>(results[1]["content"].as_str().unwrap())?["text"], "Markdown");
    Ok(())
}

#[tokio::test]
async fn openai_compatible_chat_model_classifies_http_and_schema_failures() -> Result<()> {
    let captured = Arc::new(Mutex::new(Vec::new()));
    let auth_server = TestHttpServer::spawn(
        vec![HttpResponseSpec::json(401, r#"{"error":"bad auth"}"#)],
        captured.clone(),
    )
    .await?;
    let auth_model = zen_agent_adapters::OpenAiCompatibleChatModel::new(
        auth_server.base_url(),
        "gpt-4.1-mini".to_owned(),
        "test-key".to_owned(),
        std::time::Duration::from_secs(5),
    )?;
    let auth_err = auth_model
        .complete(ChatCompletionRequest {
            messages: vec![ModelMessage::user("hello")],
            tools: vec![],
        })
        .await
        .expect_err("401 should fail");
    let auth_normalized = auth_err
        .downcast_ref::<NormalizedProviderError>()
        .expect("normalized auth");
    assert_eq!(auth_normalized.category, "auth_rejected");
    assert!(auth_err.to_string().contains("http status 401"));

    let http_server = TestHttpServer::spawn(
        vec![HttpResponseSpec::json(502, r#"{"error":"upstream down"}"#)],
        Arc::new(Mutex::new(Vec::new())),
    )
    .await?;
    let http_model = zen_agent_adapters::OpenAiCompatibleChatModel::new(
        http_server.base_url(),
        "gpt-4.1-mini".to_owned(),
        "test-key".to_owned(),
        std::time::Duration::from_secs(5),
    )?;
    let http_err = http_model
        .complete(ChatCompletionRequest {
            messages: vec![ModelMessage::user("hello")],
            tools: vec![],
        })
        .await
        .expect_err("502 should fail");
    let http_normalized = http_err
        .downcast_ref::<NormalizedProviderError>()
        .expect("normalized http");
    assert_eq!(http_normalized.category, "http_502");
    assert!(http_err
        .to_string()
        .contains("provider returned http status 502"));
    assert!(!http_normalized.message.contains("upstream down"));

    let schema_server = TestHttpServer::spawn(
        vec![HttpResponseSpec::json(
            200,
            r#"{"choices":[{"message":{"role":"assistant"}}]}"#,
        )],
        Arc::new(Mutex::new(Vec::new())),
    )
    .await?;
    let schema_model = zen_agent_adapters::OpenAiCompatibleChatModel::new(
        schema_server.base_url(),
        "gpt-4.1-mini".to_owned(),
        "test-key".to_owned(),
        std::time::Duration::from_secs(5),
    )?;
    let schema_err = schema_model
        .complete(ChatCompletionRequest {
            messages: vec![ModelMessage::user("hello")],
            tools: vec![],
        })
        .await
        .expect_err("missing content/tool_calls should fail");
    let schema_normalized = schema_err
        .downcast_ref::<NormalizedProviderError>()
        .expect("normalized schema");
    assert_eq!(schema_normalized.category, "schema_mismatch");
    assert!(schema_err
        .to_string()
        .contains("provider response missing assistant content"));
    Ok(())
}

#[tokio::test]
async fn openai_rate_limit_preserves_retry_after_without_exposing_body() -> Result<()> {
    let server = TestHttpServer::spawn(
        vec![
            HttpResponseSpec::json(429, r#"{"error":"private quota detail"}"#)
                .with_header("Retry-After", "2"),
        ],
        Arc::new(Mutex::new(Vec::new())),
    )
    .await?;
    let model = zen_agent_adapters::OpenAiCompatibleChatModel::new(
        server.base_url(),
        "gpt-4.1-mini".to_owned(),
        "test-key".to_owned(),
        std::time::Duration::from_secs(5),
    )?;
    let error = model
        .complete(ChatCompletionRequest {
            messages: vec![ModelMessage::user("hello")],
            tools: vec![],
        })
        .await
        .expect_err("429 should fail");
    let normalized = error
        .downcast_ref::<NormalizedProviderError>()
        .expect("normalized rate limit");

    assert_eq!(normalized.category, "rate_limited");
    assert_eq!(normalized.retry_after_ms, Some(2_000));
    assert!(!normalized.message.contains("private quota detail"));
    Ok(())
}
#[tokio::test]
async fn openai_compatible_chat_model_classifies_timeout() -> Result<()> {
    let captured = Arc::new(Mutex::new(Vec::new()));
    let server = TestHttpServer::spawn(
        vec![HttpResponseSpec::delayed_json(
            200,
            r#"{"choices":[{"message":{"role":"assistant","content":"late"}}]}"#,
            std::time::Duration::from_millis(150),
        )],
        captured,
    )
    .await?;
    let model = zen_agent_adapters::OpenAiCompatibleChatModel::new(
        server.base_url(),
        "gpt-4.1-mini".to_owned(),
        "test-key".to_owned(),
        std::time::Duration::from_millis(25),
    )?;

    let error = model
        .complete(ChatCompletionRequest {
            messages: vec![ModelMessage::user("hello")],
            tools: vec![],
        })
        .await
        .expect_err("timeout should fail");

    let normalized = error
        .downcast_ref::<NormalizedProviderError>()
        .expect("normalized timeout");
    assert_eq!(normalized.category, "timeout");
    assert!(error.to_string().contains("provider request timed out"));
    Ok(())
}

#[tokio::test]
async fn openai_compatible_chat_model_returns_normalized_auth_error() -> Result<()> {
    let server = TestHttpServer::spawn(
        vec![HttpResponseSpec::json(401, r#"{"error":"bad auth"}"#)],
        Arc::new(Mutex::new(Vec::new())),
    )
    .await?;
    let model = zen_agent_adapters::OpenAiCompatibleChatModel::new(
        server.base_url(),
        "gpt-4.1-mini".to_owned(),
        "test-key".to_owned(),
        std::time::Duration::from_secs(5),
    )?;

    let err = model
        .complete(ChatCompletionRequest {
            messages: vec![ModelMessage::user("hello")],
            tools: vec![],
        })
        .await
        .expect_err("401 should fail");

    let normalized = err
        .downcast_ref::<NormalizedProviderError>()
        .expect("normalized provider error");
    assert_eq!(normalized.category, "auth_rejected");
    assert!(normalized.message.contains("401"));
    assert!(normalized.operator_note.contains("API key"));
    Ok(())
}

#[tokio::test]
async fn openai_compatible_chat_model_returns_normalized_timeout_and_schema_errors() -> Result<()> {
    let timeout_server = TestHttpServer::spawn(
        vec![HttpResponseSpec::delayed_json(
            200,
            r#"{"choices":[{"message":{"role":"assistant","content":"late"}}]}"#,
            std::time::Duration::from_millis(150),
        )],
        Arc::new(Mutex::new(Vec::new())),
    )
    .await?;
    let timeout_model = zen_agent_adapters::OpenAiCompatibleChatModel::new(
        timeout_server.base_url(),
        "gpt-4.1-mini".to_owned(),
        "test-key".to_owned(),
        std::time::Duration::from_millis(25),
    )?;
    let timeout_err = timeout_model
        .complete(ChatCompletionRequest {
            messages: vec![ModelMessage::user("hello")],
            tools: vec![],
        })
        .await
        .expect_err("timeout should fail");
    let timeout = timeout_err
        .downcast_ref::<NormalizedProviderError>()
        .expect("normalized timeout");
    assert_eq!(timeout.category, "timeout");
    assert!(timeout.operator_note.contains("timeout_secs"));

    let schema_server = TestHttpServer::spawn(
        vec![HttpResponseSpec::json(
            200,
            r#"{"choices":[{"message":{"role":"assistant"}}]}"#,
        )],
        Arc::new(Mutex::new(Vec::new())),
    )
    .await?;
    let schema_model = zen_agent_adapters::OpenAiCompatibleChatModel::new(
        schema_server.base_url(),
        "gpt-4.1-mini".to_owned(),
        "test-key".to_owned(),
        std::time::Duration::from_secs(5),
    )?;
    let schema_err = schema_model
        .complete(ChatCompletionRequest {
            messages: vec![ModelMessage::user("hello")],
            tools: vec![],
        })
        .await
        .expect_err("schema mismatch should fail");
    let schema = schema_err
        .downcast_ref::<NormalizedProviderError>()
        .expect("normalized schema mismatch");
    assert_eq!(schema.category, "schema_mismatch");
    assert!(schema.operator_note.contains("adapter response decoding"));
    Ok(())
}

#[derive(Debug, Clone)]
struct CapturedRequest {
    body: Vec<u8>,
}

#[derive(Debug, Clone)]
struct HttpResponseSpec {
    status_code: u16,
    body: String,
    delay: std::time::Duration,
    headers: Vec<(String, String)>,
}

impl HttpResponseSpec {
    fn json(status_code: u16, body: &str) -> Self {
        Self {
            status_code,
            body: body.to_owned(),
            delay: std::time::Duration::from_millis(0),
            headers: Vec::new(),
        }
    }

    fn delayed_json(status_code: u16, body: &str, delay: std::time::Duration) -> Self {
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
                let accept = listener.accept().await;
                let (mut socket, _) = match accept {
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

                let headers = String::from_utf8_lossy(&buffer[..header_end]);
                let content_length = headers
                    .lines()
                    .find_map(|line| {
                        let lower = line.to_ascii_lowercase();
                        lower
                            .strip_prefix("content-length:")
                            .and_then(|value| value.trim().parse::<usize>().ok())
                    })
                    .unwrap_or(0);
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
                    401 => "Unauthorized",
                    403 => "Forbidden",
                    502 => "Bad Gateway",
                    500 => "Internal Server Error",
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
            base_url: format!("http://{addr}/v1"),
        })
    }

    fn base_url(&self) -> String {
        self.base_url.clone()
    }
}
