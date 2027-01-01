use anyhow::Result;
use std::{collections::BTreeMap, sync::Arc};
use taiyi_llm_adapters::{OpenAiCompatibleDriver, OpenAiCompatibleDriverConfig};
use taiyi_llm_config::{
    LlmCapabilities, LlmProviderConfig, LlmProviderCredentialConfig, LlmProviderKind,
    LlmProviderRequestDefaults,
};
use taiyi_llm_core::{LlmDriver, LlmRequest, LlmRequestMetadata, LlmStreamEvent};
use taiyi_llm_reliable::{LlmDriverFactory, LlmRoute};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
};
use tokio_stream::StreamExt;
use zen_agent_llm_bridge::{error::llm_error_to_normalized, factory::ZenAgentTaiyiDriverFactory};

async fn server(body: String) -> Result<String> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let address = listener.local_addr()?;
    tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut request = Vec::new();
        let mut bytes = [0; 4096];
        loop {
            let count = socket.read(&mut bytes).await.unwrap();
            if count == 0 {
                return;
            }
            request.extend_from_slice(&bytes[..count]);
            if let Some(end) = request.windows(4).position(|w| w == b"\r\n\r\n") {
                let headers = String::from_utf8_lossy(&request[..end]);
                let length = headers
                    .lines()
                    .find_map(|line| {
                        line.to_ascii_lowercase()
                            .strip_prefix("content-length:")
                            .and_then(|v| v.trim().parse::<usize>().ok())
                    })
                    .unwrap_or(0);
                if request.len() >= end + 4 + length {
                    break;
                }
            }
        }
        // No Content-Length: exercise the cumulative stream budget after text
        // has already been delivered, rather than only the header-size check.
        if socket
            .write_all(
                b"HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\nconnection: close\r\n\r\n",
            )
            .await
            .is_err()
        {
            return;
        }
        for bytes in body.as_bytes().chunks(16 * 1024) {
            if socket.write_all(bytes).await.is_err() {
                return;
            }
            tokio::task::yield_now().await;
        }
        let _ = socket.shutdown().await;
    });
    Ok(format!("http://{address}/v1"))
}

fn response(padding: usize) -> String {
    let mut body = format!(
        "data: {}\n\n",
        serde_json::json!({"choices":[{"delta":{"content":"historical answer"},"finish_reason":null}],"usage":{"prompt_tokens":46101,"completion_tokens":2120,"total_tokens":48221}})
    );
    // Legal SSE comments represent framing/metadata overhead, never model text.
    for _ in 0..padding.div_ceil(4096) {
        body.push_str(": ");
        body.push_str(&"x".repeat(4096));
        body.push_str("\n\n");
    }
    body.push_str(
        "data: {\"choices\":[{\"delta\":{},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n",
    );
    body
}

fn config(endpoint: String) -> OpenAiCompatibleDriverConfig {
    OpenAiCompatibleDriverConfig {
        provider_id: "local-stream".into(),
        base_url: endpoint,
        model: "fixture".into(),
        api_key: None,
        timeout_ms: 5000,
        response_excerpt_chars: 0,
    }
}

async fn factory_driver(endpoint: String) -> Result<Arc<dyn LlmDriver>> {
    let provider = LlmProviderConfig {
        id: "local-stream".into(),
        kind: LlmProviderKind::OpenAiCompatible,
        endpoint: Some(endpoint),
        default_model: Some("fixture".into()),
        credential: LlmProviderCredentialConfig::None,
        capabilities: LlmCapabilities {
            text: true,
            tool_calling: true,
            json_object: false,
            streaming: true,
            vision: false,
        },
        defaults: LlmProviderRequestDefaults::default(),
    };
    Ok(ZenAgentTaiyiDriverFactory::new(vec![provider])
        .build_driver(&LlmRoute::new("local", "local-stream", "fixture"))
        .await?)
}

fn request() -> LlmRequest {
    LlmRequest {
        messages: vec![],
        system: None,
        tools: vec![],
        response_format: None,
        temperature: None,
        max_tokens: None,
        metadata: LlmRequestMetadata {
            request_id: None,
            route_id: None,
            timeout_override_ms: None,
            total_timeout_ms: None,
            cancellation: None,
            tags: BTreeMap::new(),
            ..Default::default()
        },
        ..Default::default()
    }
}

#[tokio::test]
async fn upstream_one_mib_limit_reproduces_partial_answer_then_generic_schema_error() -> Result<()>
{
    let driver = OpenAiCompatibleDriver::new(config(server(response(2 * 1024 * 1024)).await?));
    let mut stream = driver.stream(request());
    let mut text = String::new();
    let mut error = None;
    while let Some(event) = stream.next().await {
        match event {
            Ok(LlmStreamEvent::TextDelta(delta)) => text.push_str(&delta),
            Err(e) => {
                error = Some(e);
                break;
            }
            _ => {}
        }
    }
    assert_eq!(text, "historical answer");
    let error = error.expect("upstream default must reject cumulative framing beyond one MiB");
    assert!(format!("{error:?}").contains("response body exceeded configured byte limit"));
    // Before the bridge fix this error was mislabeled schema_mismatch.
    let projected = llm_error_to_normalized(error);
    assert!(projected.message.contains("byte limit"), "{projected:?}");
    assert_ne!(projected.category, "schema_mismatch");
    Ok(())
}

#[tokio::test]
async fn openai_stream_preserves_reasoning_and_trailing_usage_before_end() -> Result<()> {
    use zen_agent_llm_bridge::stream::{project_stream_event, ZenAgentStreamProjection as Event};

    let body = concat!(
        "data: {\"choices\":[{\"delta\":{\"reasoning_content\":\"fixture\"}}]}\n\n",
        "data: {\"choices\":[{\"delta\":{\"content\":\"answer\"}}]}\n\n",
        "data: {\"choices\":[{\"delta\":{},\"finish_reason\":\"stop\"}]}\n\n",
        "data: {\"choices\":[],\"usage\":{\"prompt_tokens\":9,\"completion_tokens\":4,\"total_tokens\":13}}\n\n",
        "data: [DONE]\n\n",
    );
    let driver = factory_driver(server(body.to_owned()).await?).await?;
    let mut stream = driver.stream(request());
    let mut events = Vec::new();
    while let Some(event) = stream.next().await {
        if let Some(projected) = project_stream_event(event?) {
            events.push(projected);
        }
    }
    assert_eq!(
        events,
        [
            Event::MessageStarted,
            Event::ThinkingDelta {
                delta: "fixture".into()
            },
            Event::AssistantTextDelta {
                delta: "answer".into()
            },
            Event::Usage {
                input_tokens: Some(9),
                output_tokens: Some(4),
                total_tokens: Some(13),
            },
            Event::MessageEnded {
                finish_reason: Some("stop".into())
            },
        ]
    );
    Ok(())
}

#[tokio::test]
async fn configured_openai_stream_completes_beyond_one_mib_of_framing() -> Result<()> {
    let driver = factory_driver(server(response(2 * 1024 * 1024)).await?).await?;
    let mut stream = driver.stream(request());
    let mut text = String::new();
    let mut ended = false;
    while let Some(event) = stream.next().await {
        match event? {
            LlmStreamEvent::TextDelta(delta) => text.push_str(&delta),
            LlmStreamEvent::MessageEnd { .. } => ended = true,
            _ => {}
        }
    }
    assert_eq!(text, "historical answer");
    assert!(ended);
    Ok(())
}

#[tokio::test]
async fn configured_openai_stream_remains_bounded() -> Result<()> {
    let driver = factory_driver(server(response(9 * 1024 * 1024)).await?).await?;
    let mut stream = driver.stream(request());
    let mut failed = false;
    while let Some(event) = stream.next().await {
        if let Err(error) = event {
            let projected = llm_error_to_normalized(error);
            assert!(projected.message.contains("byte limit"), "{projected:?}");
            failed = true;
            break;
        }
    }
    assert!(
        failed,
        "oversized streams must still stop without automatic retry"
    );
    Ok(())
}

#[tokio::test]
async fn malformed_stream_record_still_rejects_without_echoing_provider_data() -> Result<()> {
    let driver = factory_driver(server("data: {private-upstream-body}\n\n".into()).await?).await?;
    let mut stream = driver.stream(request());
    let error = stream
        .next()
        .await
        .expect("malformed record error")
        .expect_err("must reject invalid JSON");
    let projected = llm_error_to_normalized(error);
    assert_eq!(projected.category, "schema_mismatch");
    assert!(!projected.message.contains("private-upstream-body"));
    Ok(())
}
