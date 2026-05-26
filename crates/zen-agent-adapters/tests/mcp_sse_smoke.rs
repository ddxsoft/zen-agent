use anyhow::{anyhow, Result};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
};
use zen_agent_adapters::{McpSseClient, McpSseServerConfig};
use zen_agent_ports::{McpClientPort, McpInitializeRequest, McpListToolsRequest};

#[tokio::test]
async fn mcp_sse_client_initializes_from_event_stream_and_lists_catalog() -> Result<()> {
    let fixture = SseMcpFixture::spawn(FixtureMode::Success).await?;
    let client = McpSseClient::new(vec![McpSseServerConfig {
        server_id: "docs_sse".to_owned(),
        endpoint_url: fixture.endpoint_url(),
        credential_ref: Some("credential.mcp.docs".to_owned()),
        header_ref_names: vec!["Authorization".to_owned()],
        connect_timeout_secs: 2,
        request_timeout_secs: 2,
        max_response_bytes: 64,
    }])?;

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
    assert_eq!(tools[0].name, "search_docs");
    Ok(())
}

#[tokio::test]
async fn mcp_sse_client_classifies_malformed_event_stream() -> Result<()> {
    let fixture = SseMcpFixture::spawn(FixtureMode::Malformed).await?;
    let client = McpSseClient::new(vec![McpSseServerConfig {
        server_id: "docs_sse".to_owned(),
        endpoint_url: fixture.endpoint_url(),
        credential_ref: None,
        header_ref_names: vec![],
        connect_timeout_secs: 2,
        request_timeout_secs: 2,
        max_response_bytes: 64,
    }])?;

    let error = client
        .initialize(McpInitializeRequest {
            server_id: "docs_sse".to_owned(),
        })
        .await
        .expect_err("malformed SSE should fail");
    assert!(error.to_string().contains("protocol_invalid"));
    Ok(())
}

#[tokio::test]
async fn mcp_sse_client_close_resets_status() -> Result<()> {
    let fixture = SseMcpFixture::spawn(FixtureMode::Success).await?;
    let client = McpSseClient::new(vec![McpSseServerConfig {
        server_id: "docs_sse".to_owned(),
        endpoint_url: fixture.endpoint_url(),
        credential_ref: None,
        header_ref_names: vec![],
        connect_timeout_secs: 2,
        request_timeout_secs: 2,
        max_response_bytes: 64,
    }])?;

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

#[derive(Debug, Clone, Copy)]
enum FixtureMode {
    Success,
    Malformed,
}

struct SseMcpFixture {
    endpoint_url: String,
}

impl SseMcpFixture {
    async fn spawn(mode: FixtureMode) -> Result<Self> {
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let addr = listener.local_addr()?;
        tokio::spawn(async move {
            loop {
                let Ok((mut socket, _)) = listener.accept().await else {
                    break;
                };
                let mode = mode;
                tokio::spawn(async move {
                    let response = match read_http_request(&mut socket).await {
                        Ok((method, _body)) if method == "GET" => sse_response(mode),
                        Ok((_, body)) => json_rpc_response(body),
                        Err(error) => http_response(
                            400,
                            "Bad Request",
                            "application/json",
                            error.to_string(),
                        ),
                    };
                    let _ = socket.write_all(response.as_bytes()).await;
                });
            }
        });
        Ok(Self {
            endpoint_url: format!("http://{addr}/events"),
        })
    }

    fn endpoint_url(&self) -> String {
        self.endpoint_url.clone()
    }
}

async fn read_http_request(socket: &mut tokio::net::TcpStream) -> Result<(String, String)> {
    let mut buffer = vec![0; 8192];
    let read = socket.read(&mut buffer).await?;
    let request = String::from_utf8_lossy(&buffer[..read]);
    let method = request
        .split_whitespace()
        .next()
        .ok_or_else(|| anyhow!("missing HTTP method"))?
        .to_owned();
    let body = request
        .split_once("\r\n\r\n")
        .map(|(_, body)| body.trim_matches(char::from(0)).to_owned())
        .unwrap_or_default();
    Ok((method, body))
}

fn sse_response(mode: FixtureMode) -> String {
    let body = match mode {
        FixtureMode::Success => {
            "event: message\ndata: {\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{\"protocolVersion\":\"2024-11-05\"}}\n\n"
        }
        FixtureMode::Malformed => "event: message\n\n",
    };
    http_response(200, "OK", "text/event-stream", body.to_owned())
}

fn json_rpc_response(body: String) -> String {
    let request: serde_json::Value = serde_json::from_str(&body).unwrap_or_default();
    let method = request
        .get("method")
        .and_then(|value| value.as_str())
        .unwrap_or_default();
    let result = match method {
        "tools/list" => serde_json::json!({"tools":[{
            "name":"search_docs",
            "description":"Search docs",
            "inputSchema":{"type":"object"},
            "annotations":{"readOnlyHint":true}
        }]}),
        "resources/list" => serde_json::json!({"resources":[]}),
        "resources/read" => serde_json::json!({"contents":[{"text":"abcdef"}]}),
        "tools/call" => serde_json::json!({"content":[{"type":"text","text":"abcdef"}]}),
        _ => serde_json::json!({"tools":[]}),
    };
    http_response(
        200,
        "OK",
        "application/json",
        serde_json::json!({"jsonrpc":"2.0","id":1,"result":result}).to_string(),
    )
}

fn http_response(status: u16, reason: &str, content_type: &str, body: String) -> String {
    format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
}
