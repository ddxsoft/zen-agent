use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc, OnceLock,
};

use anyhow::{anyhow, Result};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
    task::JoinHandle,
};
use zen_agent_adapters::{
    CredentialDefinition, LocalCredentialPool, McpHeaderBinding, McpSseClient, McpSseServerConfig,
};
use zen_agent_domain::{CredentialKind, CredentialReference, CredentialScope};
use zen_agent_ports::{
    McpClientPort, McpInitializeRequest, McpInvokeToolRequest, McpListResourcesRequest,
    McpListToolsRequest,
};

const RAW_SSE_SENTINEL: &str = "RAW_SSE_EVENT_M2_SENTINEL";
const TOKEN_SENTINEL: &str = "ACCESS_TOKEN_M2_SENTINEL";

#[tokio::test]
async fn sse_authenticates_get_and_post_and_rechecks_credentials_before_send() -> Result<()> {
    let _fixture_guard = sse_fixture_lock().lock().await;
    let fixture = SseMcpFixture::spawn(FixtureMode::RequireBearer).await?;
    std::env::set_var("ZEN_MCP_SSE_AUTH_FIXTURE", TOKEN_SENTINEL);
    let config = McpSseServerConfig {
        server_id: "docs_sse".into(),
        endpoint_url: fixture.endpoint_url(),
        credential_ref: None,
        header_ref_names: vec![],
        connect_timeout_secs: 1,
        request_timeout_secs: 1,
        tool_execution_timeout_secs: None,
        allow_localhost: None,
        max_response_bytes: 65536,
    };
    let pool = Arc::new(LocalCredentialPool::new(vec![CredentialDefinition::env(
        CredentialReference::new("credential.mcp.sse")?,
        CredentialScope::Mcp,
        CredentialKind::BearerToken,
        "ZEN_MCP_SSE_AUTH_FIXTURE",
    )]));
    let client = McpSseClient::new_with_credentials(
        vec![config],
        pool,
        [(
            "docs_sse".into(),
            vec![McpHeaderBinding {
                name: "Authorization".into(),
                credential_ref: "credential.mcp.sse".into(),
                value_format: "bearer".into(),
            }],
        )]
        .into(),
    )?;
    client
        .initialize(McpInitializeRequest {
            server_id: "docs_sse".into(),
        })
        .await?;
    tokio::time::sleep(std::time::Duration::from_millis(1100)).await;
    assert_eq!(
        client
            .list_tools(McpListToolsRequest {
                server_id: "docs_sse".into()
            })
            .await?
            .len(),
        1
    );
    let sent = fixture.post_count();
    std::env::remove_var("ZEN_MCP_SSE_AUTH_FIXTURE");
    let error = client
        .list_tools(McpListToolsRequest {
            server_id: "docs_sse".into(),
        })
        .await
        .unwrap_err();
    assert!(!error.to_string().contains(TOKEN_SENTINEL));
    assert_eq!(fixture.post_count(), sent);
    client.close("docs_sse").await?;
    Ok(())
}

#[tokio::test]
async fn sse_distinguishes_403_forbidden_without_closing_healthy_stream() -> Result<()> {
    let _fixture_guard = sse_fixture_lock().lock().await;
    let fixture = SseMcpFixture::spawn(FixtureMode::ForbiddenPost).await?;
    let client = sse_client(&fixture, 65_536)?;

    let status = client
        .initialize(McpInitializeRequest {
            server_id: "docs_sse".to_owned(),
        })
        .await?;
    assert_eq!(status.state, "ready");

    let error = client
        .list_tools(McpListToolsRequest {
            server_id: "docs_sse".to_owned(),
        })
        .await
        .unwrap_err();
    assert!(
        error.to_string().contains("mcp.operator.transport.forbidden"),
        "{error}"
    );

    let resources = client
        .list_resources(McpListResourcesRequest {
            server_id: "docs_sse".to_owned(),
        })
        .await?;
    assert!(resources.is_empty());
    client.close("docs_sse").await?;
    Ok(())
}

#[tokio::test]
async fn sse_rejects_cross_origin_endpoint_before_post() -> Result<()> {
    let _fixture_guard = sse_fixture_lock().lock().await;
    let fixture = SseMcpFixture::spawn(FixtureMode::CrossOrigin).await?;
    let error = sse_client(&fixture, 65536)?
        .initialize(McpInitializeRequest {
            server_id: "docs_sse".into(),
        })
        .await
        .unwrap_err();
    assert_eq!(error.to_string(), "mcp.sse.endpoint_untrusted");
    assert_eq!(fixture.post_count(), 0);
    Ok(())
}

#[tokio::test]
async fn mcp_sse_client_negotiates_endpoint_and_correlates_list_tools() -> Result<()> {
    let _fixture_guard = sse_fixture_lock().lock().await;
    let fixture = SseMcpFixture::spawn(FixtureMode::Success).await?;
    let client = sse_client(&fixture, 65_536)?;

    let status = client
        .initialize(McpInitializeRequest {
            server_id: "docs_sse".to_owned(),
        })
        .await?;
    assert_eq!(status.state, "ready");

    let tools = client
        .list_tools(McpListToolsRequest {
            server_id: "docs_sse".to_owned(),
        })
        .await?;
    assert_eq!(tools.len(), 1);
    assert_eq!(tools[0].name, "search_docs");
    assert!(tools[0].read_only);
    assert_eq!(fixture.get_count(), 1);
    assert_eq!(fixture.post_count(), 3);
    Ok(())
}

#[tokio::test]
async fn mcp_sse_client_rejects_unmatched_response_id_without_raw_event_leak() -> Result<()> {
    let _fixture_guard = sse_fixture_lock().lock().await;
    let fixture = SseMcpFixture::spawn(FixtureMode::UnmatchedResponse).await?;
    let client = sse_client(&fixture, 65_536)?;

    client
        .initialize(McpInitializeRequest {
            server_id: "docs_sse".to_owned(),
        })
        .await?;

    let error = client
        .list_tools(McpListToolsRequest {
            server_id: "docs_sse".to_owned(),
        })
        .await
        .expect_err("unmatched response id should fail");
    let message = error.to_string();
    assert!(
        message.contains("mcp.sse.response_unmatched"),
        "expected mcp.sse.response_unmatched, got {message}"
    );
    assert!(!message.contains(RAW_SSE_SENTINEL));
    assert!(!message.contains(TOKEN_SENTINEL));
    Ok(())
}

#[tokio::test]
async fn mcp_sse_client_bounds_malformed_timeout_closed_and_oversized_events() -> Result<()> {
    let _fixture_guard = sse_fixture_lock().lock().await;
    let cases = [
        (FixtureMode::Malformed, "mcp.sse.event_malformed", 65_536),
        (FixtureMode::Delayed, "mcp.sse.request_timeout", 65_536),
        (FixtureMode::Closed, "mcp.sse.stream_closed", 65_536),
        (FixtureMode::Oversized, "mcp.sse.event_too_large", 64),
    ];
    for (mode, reason, max_response_bytes) in cases {
        let fixture = SseMcpFixture::spawn(mode).await?;
        let client = if matches!(mode, FixtureMode::Delayed) {
            sse_client_with_request_timeout(&fixture, max_response_bytes, 1)?
        } else {
            sse_client(&fixture, max_response_bytes)?
        };
        let error = if matches!(mode, FixtureMode::Delayed) {
            client
                .initialize(McpInitializeRequest {
                    server_id: "docs_sse".to_owned(),
                })
                .await?;
            client
                .list_tools(McpListToolsRequest {
                    server_id: "docs_sse".to_owned(),
                })
                .await
                .expect_err("delayed SSE response should fail")
        } else {
            client
                .initialize(McpInitializeRequest {
                    server_id: "docs_sse".to_owned(),
                })
                .await
                .expect_err("bounded SSE failure should fail")
        };
        let message = error.to_string();
        assert!(message.contains(reason), "expected {reason}, got {message}");
        assert!(!message.contains(RAW_SSE_SENTINEL));
        assert!(!message.contains(TOKEN_SENTINEL));
    }
    Ok(())
}

#[tokio::test]
async fn mcp_sse_client_close_resets_status() -> Result<()> {
    let _fixture_guard = sse_fixture_lock().lock().await;
    let fixture = SseMcpFixture::spawn(FixtureMode::Success).await?;
    let client = sse_client(&fixture, 65_536)?;

    client
        .initialize(McpInitializeRequest {
            server_id: "docs_sse".to_owned(),
        })
        .await?;
    client.close("docs_sse").await?;
    let status = client.connection_status("docs_sse").await?;
    assert_eq!(status.state, "not_started");
    Ok(())
}

#[tokio::test]
async fn mcp_sse_client_invokes_read_only_tool_with_correlated_response() -> Result<()> {
    let _fixture_guard = sse_fixture_lock().lock().await;
    let fixture = SseMcpFixture::spawn(FixtureMode::Success).await?;
    let client = sse_client(&fixture, 65_536)?;

    client
        .initialize(McpInitializeRequest {
            server_id: "docs_sse".to_owned(),
        })
        .await?;
    let output = client
        .invoke_tool(McpInvokeToolRequest {
            server_id: "docs_sse".to_owned(),
            raw_tool_name: "search_docs".to_owned(),
            input_json: r#"{"query":"public docs"}"#.to_owned(),
            max_result_bytes: 1024,
        })
        .await?;

    assert_eq!(output.server_id, "docs_sse");
    assert_eq!(output.raw_tool_name, "search_docs");
    assert!(output.output_json.contains("docs result"));
    assert_eq!(fixture.post_count(), 3);
    Ok(())
}

fn sse_client(fixture: &SseMcpFixture, max_response_bytes: u64) -> Result<McpSseClient> {
    sse_client_with_request_timeout(fixture, max_response_bytes, 5)
}

fn sse_client_with_request_timeout(
    fixture: &SseMcpFixture,
    max_response_bytes: u64,
    request_timeout_secs: u64,
) -> Result<McpSseClient> {
    McpSseClient::new(vec![McpSseServerConfig {
        server_id: "docs_sse".to_owned(),
        endpoint_url: fixture.endpoint_url(),
        credential_ref: None,
        header_ref_names: vec![],
        connect_timeout_secs: 5,
        request_timeout_secs,
        tool_execution_timeout_secs: None,
        allow_localhost: None,
        max_response_bytes,
    }])
}

#[derive(Debug, Clone, Copy)]
enum FixtureMode {
    Success,
    Malformed,
    Oversized,
    UnmatchedResponse,
    Closed,
    Delayed,
    RequireBearer,
    CrossOrigin,
    ForbiddenPost,
}

struct SseMcpFixture {
    endpoint_url: String,
    get_count: Arc<AtomicUsize>,
    post_count: Arc<AtomicUsize>,
    server_task: JoinHandle<()>,
    stream: Arc<tokio::sync::Mutex<Option<tokio::net::TcpStream>>>,
}

fn sse_fixture_lock() -> &'static tokio::sync::Mutex<()> {
    static LOCK: OnceLock<tokio::sync::Mutex<()>> = OnceLock::new();
    LOCK.get_or_init(|| tokio::sync::Mutex::new(()))
}

impl SseMcpFixture {
    async fn spawn(mode: FixtureMode) -> Result<Self> {
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let addr = listener.local_addr()?;
        let get_count = Arc::new(AtomicUsize::new(0));
        let post_count = Arc::new(AtomicUsize::new(0));
        let server_get_count = Arc::clone(&get_count);
        let server_post_count = Arc::clone(&post_count);
        let stream = Arc::new(tokio::sync::Mutex::new(None::<tokio::net::TcpStream>));
        let server_stream = stream.clone();
        let server_task = tokio::spawn(async move {
            loop {
                let Ok((mut socket, _)) = listener.accept().await else {
                    break;
                };
                let server_get_count = Arc::clone(&server_get_count);
                let server_post_count = Arc::clone(&server_post_count);
                let stream = server_stream.clone();
                tokio::spawn(async move {
                    let response = match read_http_request(&mut socket).await {
                        Ok((method, path, _body, headers))
                            if method == "GET" && path == "/events" =>
                        {
                            server_get_count.fetch_add(1, Ordering::SeqCst);
                            if matches!(mode, FixtureMode::RequireBearer) {
                                assert!(headers.to_ascii_lowercase().contains(&format!(
                                    "authorization: bearer {}",
                                    TOKEN_SENTINEL.to_ascii_lowercase()
                                )));
                            }
                            if matches!(
                                mode,
                                FixtureMode::Success
                                    | FixtureMode::Delayed
                                    | FixtureMode::UnmatchedResponse
                                    | FixtureMode::RequireBearer
                                    | FixtureMode::ForbiddenPost
                            ) {
                                let _ = socket.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n").await;
                                for chunk in b": heartbeat\r\n\r\nevent: endpoint\r\ndata: /message?session=session-1\r\n\r\n".chunks(7) {let _=socket.write_all(chunk).await; tokio::task::yield_now().await;}
                                *stream.lock().await = Some(socket);
                                return;
                            }
                            sse_endpoint_response(mode)
                        }
                        Ok((method, path, body, headers))
                            if method == "POST" && path.starts_with("/message?session=") =>
                        {
                            server_post_count.fetch_add(1, Ordering::SeqCst);
                            if matches!(mode, FixtureMode::RequireBearer) {
                                assert!(headers.to_ascii_lowercase().contains(&format!(
                                    "authorization: bearer {}",
                                    TOKEN_SENTINEL.to_ascii_lowercase()
                                )));
                            }
                            let request: serde_json::Value = serde_json::from_str(&body).unwrap();
                            if matches!(mode, FixtureMode::ForbiddenPost)
                                && request["method"] == "tools/list"
                            {
                                http_response(403, "Forbidden", "text/plain", String::new())
                            } else {
                                if request["method"] != "notifications/initialized" {
                                    let response = sse_json_rpc_response(mode, body).await;
                                    let event = response.split_once("\r\n\r\n").unwrap().1;
                                    if let Some(receiver) = stream.lock().await.as_mut() {
                                        for chunk in event.as_bytes().chunks(5) {
                                            let _ = receiver.write_all(chunk).await;
                                            tokio::task::yield_now().await;
                                        }
                                    }
                                } else {
                                    assert!(request.get("id").is_none());
                                }
                                http_response(202, "Accepted", "text/plain", String::new())
                            }
                        }
                        Ok(_) => http_response(404, "Not Found", "text/plain", String::new()),
                        Err(error) => {
                            http_response(400, "Bad Request", "application/json", error.to_string())
                        }
                    };
                    let _ = socket.write_all(response.as_bytes()).await;
                    let _ = socket.shutdown().await;
                });
            }
        });
        Ok(Self {
            endpoint_url: format!("http://{addr}/events"),
            get_count,
            post_count,
            server_task,
            stream,
        })
    }

    fn endpoint_url(&self) -> String {
        self.endpoint_url.clone()
    }

    fn get_count(&self) -> usize {
        self.get_count.load(Ordering::SeqCst)
    }

    fn post_count(&self) -> usize {
        self.post_count.load(Ordering::SeqCst)
    }
}

impl Drop for SseMcpFixture {
    fn drop(&mut self) {
        self.server_task.abort();
        if let Ok(mut stream) = self.stream.try_lock() {
            stream.take();
        }
    }
}

async fn read_http_request(
    socket: &mut tokio::net::TcpStream,
) -> Result<(String, String, String, String)> {
    let mut buffer = vec![0; 8192];
    let mut read = socket.read(&mut buffer).await?;
    let mut request = String::from_utf8_lossy(&buffer[..read]).to_string();
    let content_length = request
        .lines()
        .find_map(|line| {
            line.split_once(':').and_then(|(name, value)| {
                name.eq_ignore_ascii_case("content-length").then_some(value)
            })
        })
        .and_then(|value| value.trim().parse::<usize>().ok())
        .unwrap_or(0);
    while request
        .split_once("\r\n\r\n")
        .map(|(_, body)| body.len() < content_length)
        .unwrap_or(true)
    {
        let next = socket.read(&mut buffer[read..]).await?;
        if next == 0 {
            break;
        }
        read += next;
        request = String::from_utf8_lossy(&buffer[..read]).to_string();
    }
    let mut parts = request.split_whitespace();
    let method = parts
        .next()
        .ok_or_else(|| anyhow!("missing HTTP method"))?
        .to_owned();
    let path = parts
        .next()
        .ok_or_else(|| anyhow!("missing HTTP path"))?
        .to_owned();
    let body = request
        .split_once("\r\n\r\n")
        .map(|(_, body)| body.trim_matches(char::from(0)).to_owned())
        .unwrap_or_default();
    let headers = request.split_once("\r\n\r\n").unwrap().0.to_owned();
    Ok((method, path, body, headers))
}

fn sse_endpoint_response(mode: FixtureMode) -> String {
    match mode {
        FixtureMode::CrossOrigin => http_response(
            200,
            "OK",
            "text/event-stream",
            "event: endpoint\ndata: https://untrusted.example.test/message\n\n".into(),
        ),
        FixtureMode::Closed => http_response(200, "OK", "text/event-stream", String::new()),
        FixtureMode::Malformed => http_response(
            200,
            "OK",
            "text/event-stream",
            "event: message\ndata: not-an-endpoint\n\n".to_owned(),
        ),
        FixtureMode::Oversized => http_response(
            200,
            "OK",
            "text/event-stream",
            format!("event: endpoint\ndata: {}\n\n", "x".repeat(512)),
        ),
        _ => http_response(
            200,
            "OK",
            "text/event-stream",
            "event: endpoint\ndata: /message?session=session-1\n\n".to_owned(),
        ),
    }
}

async fn sse_json_rpc_response(mode: FixtureMode, body: String) -> String {
    let request: serde_json::Value = serde_json::from_str(&body).unwrap_or_default();
    if matches!(mode, FixtureMode::Delayed) && request["method"] == "tools/list" {
        tokio::time::sleep(std::time::Duration::from_secs(2)).await;
    }
    let request_id = request
        .get("id")
        .and_then(|value| value.as_u64())
        .unwrap_or(1);
    let response_id =
        if matches!(mode, FixtureMode::UnmatchedResponse) && request["method"] == "tools/list" {
            request_id + 1
        } else {
            request_id
        };
    let method = request
        .get("method")
        .and_then(|value| value.as_str())
        .unwrap_or_default();
    let result = match method {
        "initialize" => {
            assert_eq!(request["params"]["protocolVersion"], "2024-11-05");
            assert_eq!(request["params"]["capabilities"], serde_json::json!({}));
            serde_json::json!({"protocolVersion":"2024-11-05","serverInfo":{"name":"fixture","version":"1"},"capabilities":{"tools":{},"resources":{}}})
        }
        "tools/list" => serde_json::json!({"tools":[{
            "name":"search_docs",
            "description":"Search docs",
            "inputSchema":{"type":"object"},
            "annotations":{"readOnlyHint":true}
        }]}),
        "resources/list" => serde_json::json!({"resources":[]}),
        "resources/read" => serde_json::json!({"contents":[{"text":"docs resource"}]}),
        "tools/call" => serde_json::json!({"content":[{"type":"text","text":"docs result"}]}),
        _ => serde_json::json!({}),
    };
    let response = serde_json::json!({
        "jsonrpc": "2.0",
        "id": response_id,
        "result": result
    });
    http_response(
        200,
        "OK",
        "text/event-stream",
        format!("event: message\ndata: {response}\n\n"),
    )
}

fn http_response(status: u16, reason: &str, content_type: &str, body: String) -> String {
    format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
}
