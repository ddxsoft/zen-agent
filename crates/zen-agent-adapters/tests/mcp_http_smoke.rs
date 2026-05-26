use anyhow::{anyhow, Result};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
};
use zen_agent_adapters::{McpHttpClient, McpHttpServerConfig};
use zen_agent_ports::{
    McpClientPort, McpInitializeRequest, McpInvokeToolRequest, McpListResourcesRequest,
    McpListToolsRequest, McpReadResourceRequest,
};

#[tokio::test]
async fn mcp_http_client_initializes_lists_reads_invokes_and_closes() -> Result<()> {
    let fixture = HttpMcpFixture::spawn(FixtureMode::Success).await?;
    let client = McpHttpClient::new(vec![McpHttpServerConfig {
        server_id: "docs_http".to_owned(),
        endpoint_url: fixture.endpoint_url(),
        credential_ref: Some("credential.mcp.docs".to_owned()),
        header_ref_names: vec!["Authorization".to_owned()],
        connect_timeout_secs: 2,
        request_timeout_secs: 2,
        max_response_bytes: 64,
    }])?;

    let status = client
        .initialize(McpInitializeRequest {
            server_id: "docs_http".to_owned(),
        })
        .await?;
    assert_eq!(status.state, "ready");

    let tools = client
        .list_tools(McpListToolsRequest {
            server_id: "docs_http".to_owned(),
        })
        .await?;
    assert_eq!(tools[0].name, "search_docs");

    let resources = client
        .list_resources(McpListResourcesRequest {
            server_id: "docs_http".to_owned(),
        })
        .await?;
    assert_eq!(resources[0].name, "Readme");

    let read = client
        .read_resource(McpReadResourceRequest {
            server_id: "docs_http".to_owned(),
            resource_uri: "https://mcp.example.test/resources/readme".to_owned(),
            max_result_bytes: 16,
        })
        .await?;
    assert!(read.returned_bytes <= 16 || read.truncated);

    let invoke = client
        .invoke_tool(McpInvokeToolRequest {
            server_id: "docs_http".to_owned(),
            raw_tool_name: "search_docs".to_owned(),
            input_json: serde_json::json!({ "query": "mcp" }).to_string(),
            max_result_bytes: 16,
        })
        .await?;
    assert_eq!(invoke.raw_tool_name, "search_docs");

    client.close("docs_http").await?;
    let closed = client.connection_status("docs_http").await?;
    assert_eq!(closed.state, "not_started");
    Ok(())
}

#[tokio::test]
async fn mcp_http_client_classifies_unauthorized_without_secret_values() -> Result<()> {
    let fixture = HttpMcpFixture::spawn(FixtureMode::Unauthorized).await?;
    let client = McpHttpClient::new(vec![McpHttpServerConfig {
        server_id: "docs_http".to_owned(),
        endpoint_url: fixture.endpoint_url(),
        credential_ref: Some("credential.mcp.docs".to_owned()),
        header_ref_names: vec!["Authorization".to_owned()],
        connect_timeout_secs: 2,
        request_timeout_secs: 2,
        max_response_bytes: 64,
    }])?;

    let error = client
        .initialize(McpInitializeRequest {
            server_id: "docs_http".to_owned(),
        })
        .await
        .expect_err("unauthorized response should fail");
    let message = error.to_string();
    assert!(message.contains("unauthorized"));
    assert!(!message.contains("sk-live-secret"));
    assert!(!message.contains("Bearer"));
    Ok(())
}

#[tokio::test]
async fn mcp_http_client_classifies_protocol_shape_invalid() -> Result<()> {
    let fixture = HttpMcpFixture::spawn(FixtureMode::ProtocolInvalid).await?;
    let client = McpHttpClient::new(vec![McpHttpServerConfig {
        server_id: "docs_http".to_owned(),
        endpoint_url: fixture.endpoint_url(),
        credential_ref: None,
        header_ref_names: vec![],
        connect_timeout_secs: 2,
        request_timeout_secs: 2,
        max_response_bytes: 64,
    }])?;

    let error = client
        .initialize(McpInitializeRequest {
            server_id: "docs_http".to_owned(),
        })
        .await
        .expect_err("invalid protocol shape should fail");
    assert!(error.to_string().contains("protocol_invalid"));
    Ok(())
}

#[tokio::test]
async fn mcp_http_client_blocks_unknown_server() -> Result<()> {
    let client = McpHttpClient::new(Vec::new())?;

    let error = client
        .initialize(McpInitializeRequest {
            server_id: "missing".to_owned(),
        })
        .await
        .expect_err("unknown server should fail");

    assert!(error.to_string().contains("unknown MCP server"));
    Ok(())
}

#[derive(Debug, Clone, Copy)]
enum FixtureMode {
    Success,
    Unauthorized,
    ProtocolInvalid,
}

struct HttpMcpFixture {
    endpoint_url: String,
}

impl HttpMcpFixture {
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
                    let response = match read_http_json_rpc_body(&mut socket).await {
                        Ok(body) => fixture_response(mode, body),
                        Err(error) => http_response(400, "Bad Request", error.to_string()),
                    };
                    let _ = socket.write_all(response.as_bytes()).await;
                });
            }
        });
        Ok(Self {
            endpoint_url: format!("http://{addr}/rpc"),
        })
    }

    fn endpoint_url(&self) -> String {
        self.endpoint_url.clone()
    }
}

async fn read_http_json_rpc_body(socket: &mut tokio::net::TcpStream) -> Result<serde_json::Value> {
    let mut buffer = vec![0; 8192];
    let read = socket.read(&mut buffer).await?;
    let request = String::from_utf8_lossy(&buffer[..read]);
    let (_, body) = request
        .split_once("\r\n\r\n")
        .ok_or_else(|| anyhow!("missing request body"))?;
    Ok(serde_json::from_str(body.trim_matches(char::from(0)))?)
}

fn fixture_response(mode: FixtureMode, request: serde_json::Value) -> String {
    match mode {
        FixtureMode::Unauthorized => {
            http_response(401, "Unauthorized", "MCP HTTP unauthorized".to_owned())
        }
        FixtureMode::ProtocolInvalid => http_response(
            200,
            "OK",
            serde_json::json!({"jsonrpc":"2.0","id":1}).to_string(),
        ),
        FixtureMode::Success => {
            let method = request
                .get("method")
                .and_then(|value| value.as_str())
                .unwrap_or_default();
            let result = match method {
                "initialize" => serde_json::json!({"protocolVersion":"2024-11-05"}),
                "tools/list" => serde_json::json!({"tools":[{
                    "name":"search_docs",
                    "description":"Search docs",
                    "inputSchema":{"type":"object"},
                    "annotations":{"readOnlyHint":true}
                }]}),
                "resources/list" => serde_json::json!({"resources":[{
                    "uri":"https://mcp.example.test/resources/readme",
                    "name":"Readme",
                    "mimeType":"text/markdown"
                }]}),
                "resources/read" => serde_json::json!({"contents":[{"text":"abcdef"}]}),
                "tools/call" => serde_json::json!({"content":[{"type":"text","text":"abcdef"}]}),
                _ => serde_json::json!({}),
            };
            http_response(
                200,
                "OK",
                serde_json::json!({"jsonrpc":"2.0","id":1,"result":result}).to_string(),
            )
        }
    }
}

fn http_response(status: u16, reason: &str, body: String) -> String {
    format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
}
