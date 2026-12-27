use anyhow::{anyhow, Result};
use std::sync::Arc;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
};
use zen_agent_adapters::{
    CredentialDefinition, LocalCredentialPool, McpHeaderBinding, McpHttpClient, McpHttpServerConfig,
};
use zen_agent_domain::{CredentialKind, CredentialReference, CredentialScope};
use zen_agent_ports::{
    McpClientPort, McpInitializeRequest, McpInvokeToolRequest, McpListResourcesRequest,
    McpListToolsRequest, McpReadResourceRequest,
};

#[tokio::test]
async fn mcp_http_client_initializes_lists_reads_invokes_and_closes() -> Result<()> {
    std::env::set_var("ZEN_AGENT_TEST_HTTP_BEARER", "sk-live-secret");
    let fixture = HttpMcpFixture::spawn(FixtureMode::RequireBearer).await?;
    let client = McpHttpClient::new(
        vec![McpHttpServerConfig {
            server_id: "docs_http".to_owned(),
            endpoint_url: fixture.endpoint_url(),
            header_bindings: vec![McpHeaderBinding {
                name: "Authorization".to_owned(),
                credential_ref: "credential.mcp.docs".to_owned(),
                value_format: "bearer".to_owned(),
            }],
            connect_timeout_secs: 2,
            request_timeout_secs: 2,
            tool_execution_timeout_secs: None,
            allow_localhost: None,
            max_response_bytes: 65_536,
        }],
        Arc::new(LocalCredentialPool::new(vec![CredentialDefinition::env(
            CredentialReference::new("credential.mcp.docs")?,
            CredentialScope::Mcp,
            CredentialKind::ApiKey,
            "ZEN_AGENT_TEST_HTTP_BEARER",
        )])),
    )?;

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
            max_result_bytes: 128,
        })
        .await?;
    assert!(read.returned_bytes <= 128);

    let invoke = client
        .invoke_tool(McpInvokeToolRequest {
            server_id: "docs_http".to_owned(),
            raw_tool_name: "search_docs".to_owned(),
            input_json: serde_json::json!({ "query": "mcp" }).to_string(),
            max_result_bytes: 128,
        })
        .await?;
    assert_eq!(invoke.raw_tool_name, "search_docs");

    client.close("docs_http").await?;
    let closed = client.connection_status("docs_http").await?;
    assert_eq!(closed.state, "not_started");
    std::env::remove_var("ZEN_AGENT_TEST_HTTP_BEARER");
    Ok(())
}

#[tokio::test]
async fn mcp_http_client_classifies_unauthorized_without_secret_values() -> Result<()> {
    let fixture = HttpMcpFixture::spawn(FixtureMode::Unauthorized).await?;
    let client = McpHttpClient::new(
        vec![McpHttpServerConfig {
            server_id: "docs_http".to_owned(),
            endpoint_url: fixture.endpoint_url(),
            header_bindings: vec![],
            connect_timeout_secs: 2,
            request_timeout_secs: 2,
            tool_execution_timeout_secs: None,
            allow_localhost: None,
            max_response_bytes: 64,
        }],
        Arc::new(LocalCredentialPool::empty()),
    )?;

    let error = client
        .initialize(McpInitializeRequest {
            server_id: "docs_http".to_owned(),
        })
        .await
        .expect_err("unauthorized response should fail");
    let message = error.to_string();
    assert!(
        message.contains("mcp.operator.transport.unauthorized"),
        "{message}"
    );
    assert!(!message.contains("sk-live-secret"));
    assert!(!message.contains("Bearer"));
    Ok(())
}

#[tokio::test]
async fn mcp_http_client_classifies_protocol_shape_invalid() -> Result<()> {
    let fixture = HttpMcpFixture::spawn(FixtureMode::ProtocolInvalid).await?;
    let client = McpHttpClient::new(
        vec![McpHttpServerConfig {
            server_id: "docs_http".to_owned(),
            endpoint_url: fixture.endpoint_url(),
            header_bindings: vec![],
            connect_timeout_secs: 2,
            request_timeout_secs: 2,
            tool_execution_timeout_secs: None,
            allow_localhost: None,
            max_response_bytes: 64,
        }],
        Arc::new(LocalCredentialPool::empty()),
    )?;

    let error = client
        .initialize(McpInitializeRequest {
            server_id: "docs_http".to_owned(),
        })
        .await
        .expect_err("invalid protocol shape should fail");
    assert!(
        error
            .to_string()
            .contains("mcp.operator.transport.protocol_invalid"),
        "{error}"
    );
    Ok(())
}

#[tokio::test]
async fn mcp_http_client_blocks_unknown_server() -> Result<()> {
    let client = McpHttpClient::new(Vec::new(), Arc::new(LocalCredentialPool::empty()))?;

    let error = client
        .initialize(McpInitializeRequest {
            server_id: "missing".to_owned(),
        })
        .await
        .expect_err("unknown server should fail");

    assert!(error.to_string().contains("unknown MCP server"));
    Ok(())
}

#[tokio::test]
async fn mcp_http_client_injects_raw_api_key_header() -> Result<()> {
    std::env::set_var("ZEN_AGENT_TEST_HTTP_API_KEY", "sk-live-secret");
    let fixture = HttpMcpFixture::spawn(FixtureMode::RequireRawApiKey).await?;
    let client = McpHttpClient::new(
        vec![McpHttpServerConfig {
            server_id: "docs_http".to_owned(),
            endpoint_url: fixture.endpoint_url(),
            header_bindings: vec![McpHeaderBinding {
                name: "X-API-Key".to_owned(),
                credential_ref: "credential.mcp.docs".to_owned(),
                value_format: "raw".to_owned(),
            }],
            connect_timeout_secs: 2,
            request_timeout_secs: 2,
            tool_execution_timeout_secs: None,
            allow_localhost: None,
            max_response_bytes: 65_536,
        }],
        Arc::new(LocalCredentialPool::new(vec![CredentialDefinition::env(
            CredentialReference::new("credential.mcp.docs")?,
            CredentialScope::Mcp,
            CredentialKind::ApiKey,
            "ZEN_AGENT_TEST_HTTP_API_KEY",
        )])),
    )?;

    client
        .initialize(McpInitializeRequest {
            server_id: "docs_http".to_owned(),
        })
        .await?;
    std::env::remove_var("ZEN_AGENT_TEST_HTTP_API_KEY");
    Ok(())
}

#[tokio::test]
async fn mcp_http_client_fails_before_connection_when_credential_is_missing() -> Result<()> {
    std::env::remove_var("ZEN_AGENT_TEST_HTTP_MISSING");
    let client = McpHttpClient::new(
        vec![McpHttpServerConfig {
            server_id: "docs_http".to_owned(),
            endpoint_url: "http://127.0.0.1:9/rpc".to_owned(),
            header_bindings: vec![McpHeaderBinding {
                name: "Authorization".to_owned(),
                credential_ref: "credential.mcp.missing".to_owned(),
                value_format: "bearer".to_owned(),
            }],
            connect_timeout_secs: 1,
            request_timeout_secs: 1,
            tool_execution_timeout_secs: None,
            allow_localhost: None,
            max_response_bytes: 64,
        }],
        Arc::new(LocalCredentialPool::new(vec![CredentialDefinition::env(
            CredentialReference::new("credential.mcp.missing")?,
            CredentialScope::Mcp,
            CredentialKind::ApiKey,
            "ZEN_AGENT_TEST_HTTP_MISSING",
        )])),
    )?;

    let error = client
        .initialize(McpInitializeRequest {
            server_id: "docs_http".to_owned(),
        })
        .await
        .expect_err("missing credential must fail");
    let message = error.to_string();
    assert!(
        message.contains("mcp.operator.credential.missing"),
        "{message}"
    );
    assert!(!message.contains("sk-live-secret"), "{message}");
    assert!(!message.contains("Bearer sk-live-secret"), "{message}");
    Ok(())
}

#[tokio::test]
async fn http_mcp_distinguishes_403_forbidden_without_evicting_healthy_session() -> Result<()> {
    let fixture = ScriptedHttpMcpFixture::spawn().await?;
    let client = scripted_http_client(&fixture)?;

    let status = client
        .initialize(McpInitializeRequest {
            server_id: "docs_http".to_owned(),
        })
        .await?;
    assert_eq!(status.state, "ready");
    assert_eq!(fixture.latest_session_id().as_deref(), Some("mcp-session-1"));

    fixture.set_next_status(Some(403));
    let error = client
        .invoke_tool(McpInvokeToolRequest {
            server_id: "docs_http".to_owned(),
            raw_tool_name: "search_docs".to_owned(),
            input_json: serde_json::json!({ "query": "mcp" }).to_string(),
            max_result_bytes: 128,
        })
        .await
        .expect_err("403 forbidden should fail");
    assert!(
        error.to_string().contains("mcp.operator.transport.forbidden"),
        "{error}"
    );
    let status = client.connection_status("docs_http").await?;
    assert_eq!(status.state, "ready");

    fixture.set_next_status(None);
    let invoke = client
        .invoke_tool(McpInvokeToolRequest {
            server_id: "docs_http".to_owned(),
            raw_tool_name: "search_docs".to_owned(),
            input_json: serde_json::json!({ "query": "mcp" }).to_string(),
            max_result_bytes: 128,
        })
        .await?;
    assert_eq!(invoke.raw_tool_name, "search_docs");

    let calls: Vec<_> = fixture
        .requests()
        .into_iter()
        .filter(|request| request.rpc_method == "tools/call")
        .collect();
    assert_eq!(calls.len(), 2);
    assert!(calls
        .iter()
        .all(|request| request.session_id.as_deref() == Some("mcp-session-1")));
    Ok(())
}

#[tokio::test]
async fn http_mcp_evicts_cached_session_on_401_and_404_session_expired() -> Result<()> {
    let fixture = ScriptedHttpMcpFixture::spawn().await?;
    let client = scripted_http_client(&fixture)?;

    client
        .initialize(McpInitializeRequest {
            server_id: "docs_http".to_owned(),
        })
        .await?;
    assert_eq!(fixture.latest_session_id().as_deref(), Some("mcp-session-1"));

    fixture.set_next_status(Some(401));
    let error = client
        .invoke_tool(McpInvokeToolRequest {
            server_id: "docs_http".to_owned(),
            raw_tool_name: "search_docs".to_owned(),
            input_json: serde_json::json!({ "query": "mcp" }).to_string(),
            max_result_bytes: 128,
        })
        .await
        .expect_err("401 unauthorized should fail");
    assert!(
        error.to_string().contains("mcp.operator.transport.unauthorized"),
        "{error}"
    );
    let status = client.connection_status("docs_http").await?;
    assert_eq!(status.state, "degraded");

    fixture.set_next_status(Some(503));
    let reconnect_error = client
        .invoke_tool(McpInvokeToolRequest {
            server_id: "docs_http".to_owned(),
            raw_tool_name: "search_docs".to_owned(),
            input_json: serde_json::json!({ "query": "mcp" }).to_string(),
            max_result_bytes: 128,
        })
        .await
        .expect_err("temporary service outage should fail this call");
    assert_eq!(reconnect_error.to_string(), "mcp.operator.transport.connect_failed");

    client
        .invoke_tool(McpInvokeToolRequest {
            server_id: "docs_http".to_owned(),
            raw_tool_name: "search_docs".to_owned(),
            input_json: serde_json::json!({ "query": "mcp" }).to_string(),
            max_result_bytes: 128,
        })
        .await?;
    assert_eq!(client.connection_status("docs_http").await?.state, "ready");
    assert_eq!(fixture.latest_session_id().as_deref(), Some("mcp-session-2"));

    fixture.set_next_status(Some(404));
    let error = client
        .invoke_tool(McpInvokeToolRequest {
            server_id: "docs_http".to_owned(),
            raw_tool_name: "search_docs".to_owned(),
            input_json: serde_json::json!({ "query": "mcp" }).to_string(),
            max_result_bytes: 128,
        })
        .await
        .expect_err("404 with session id should fail as expired");
    assert!(
        error
            .to_string()
            .contains("mcp.operator.transport.session_expired"),
        "{error}"
    );
    let status = client.connection_status("docs_http").await?;
    assert_eq!(status.state, "degraded");

    client
        .invoke_tool(McpInvokeToolRequest {
            server_id: "docs_http".to_owned(),
            raw_tool_name: "search_docs".to_owned(),
            input_json: serde_json::json!({ "query": "mcp" }).to_string(),
            max_result_bytes: 128,
        })
        .await?;
    assert_eq!(client.connection_status("docs_http").await?.state, "ready");
    assert_eq!(fixture.latest_session_id().as_deref(), Some("mcp-session-3"));

    fixture.set_next_status(Some(410));
    let error = client
        .invoke_tool(McpInvokeToolRequest {
            server_id: "docs_http".to_owned(),
            raw_tool_name: "search_docs".to_owned(),
            input_json: serde_json::json!({ "query": "mcp" }).to_string(),
            max_result_bytes: 128,
        })
        .await
        .expect_err("410 with session id should fail as expired");
    assert!(
        error
            .to_string()
            .contains("mcp.operator.transport.session_expired"),
        "{error}"
    );
    let status = client.connection_status("docs_http").await?;
    assert_eq!(status.state, "degraded");

    client
        .invoke_tool(McpInvokeToolRequest {
            server_id: "docs_http".to_owned(),
            raw_tool_name: "search_docs".to_owned(),
            input_json: serde_json::json!({ "query": "mcp" }).to_string(),
            max_result_bytes: 128,
        })
        .await?;
    assert_eq!(client.connection_status("docs_http").await?.state, "ready");
    assert_eq!(fixture.latest_session_id().as_deref(), Some("mcp-session-4"));

    let initializes: Vec<_> = fixture
        .requests()
        .into_iter()
        .filter(|request| request.rpc_method == "initialize")
        .collect();
    assert_eq!(initializes.len(), 5);
    assert!(initializes.iter().all(|request| request.session_id.is_none()));
    Ok(())
}

#[tokio::test]
async fn http_mcp_evicts_session_on_initialized_notification_401_and_close_treats_410_as_idempotent(
) -> Result<()> {
    let fixture = ScriptedHttpMcpFixture::spawn().await?;
    let client = scripted_http_client(&fixture)?;

    fixture.set_initialized_notification_status(Some(401));
    let error = client
        .initialize(McpInitializeRequest {
            server_id: "docs_http".to_owned(),
        })
        .await
        .expect_err("401 on initialized notification should fail");
    assert!(
        error.to_string().contains("mcp.operator.transport.unauthorized"),
        "{error}"
    );
    let status = client.connection_status("docs_http").await?;
    assert_eq!(status.state, "degraded");

    let requests = fixture.requests();
    let notification = requests
        .iter()
        .find(|request| request.rpc_method == "notifications/initialized")
        .expect("notification request");
    assert_eq!(notification.session_id.as_deref(), Some("mcp-session-1"));

    let status = client
        .initialize(McpInitializeRequest {
            server_id: "docs_http".to_owned(),
        })
        .await?;
    assert_eq!(status.state, "ready");
    assert_eq!(fixture.latest_session_id().as_deref(), Some("mcp-session-2"));
    let second_initialize = fixture
        .requests()
        .into_iter()
        .filter(|request| request.rpc_method == "initialize")
        .nth(1)
        .expect("second initialize");
    assert!(second_initialize.session_id.is_none());

    fixture.set_delete_status(Some(410));
    client.close("docs_http").await?;
    let closed = client.connection_status("docs_http").await?;
    assert_eq!(closed.state, "not_started");
    Ok(())
}

fn scripted_http_client(fixture: &ScriptedHttpMcpFixture) -> Result<McpHttpClient> {
    McpHttpClient::new(
        vec![McpHttpServerConfig {
            server_id: "docs_http".to_owned(),
            endpoint_url: fixture.endpoint_url(),
            header_bindings: vec![],
            connect_timeout_secs: 2,
            request_timeout_secs: 2,
            tool_execution_timeout_secs: None,
            allow_localhost: None,
            max_response_bytes: 65_536,
        }],
        Arc::new(LocalCredentialPool::empty()),
    )
}

#[derive(Debug, Clone, Copy)]
enum FixtureMode {
    RequireBearer,
    RequireRawApiKey,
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
                    let response = match read_http_json_rpc_request(&mut socket).await {
                        Ok((headers, body)) => fixture_response(mode, headers, body),
                        Err(error) => http_response(400, "Bad Request", error.to_string()),
                    };
                    let _ = socket.write_all(response.as_bytes()).await;
                    let _ = socket.shutdown().await;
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

async fn read_http_json_rpc_request(
    socket: &mut tokio::net::TcpStream,
) -> Result<(String, serde_json::Value)> {
    let mut buffer = Vec::new();
    let mut chunk = [0; 1024];
    loop {
        let read = socket.read(&mut chunk).await?;
        if read == 0 {
            return Err(anyhow!("connection closed before complete request body"));
        }
        buffer.extend_from_slice(&chunk[..read]);
        let Some(header_end) = buffer.windows(4).position(|window| window == b"\r\n\r\n") else {
            continue;
        };
        let headers = std::str::from_utf8(&buffer[..header_end])?;
        let content_length = headers
            .lines()
            .find_map(|line| {
                let (name, value) = line.split_once(':')?;
                name.eq_ignore_ascii_case("content-length")
                    .then(|| value.trim().parse::<usize>())
            })
            .transpose()?
            .unwrap_or(0);
        let request_length = header_end + 4 + content_length;
        if buffer.len() < request_length {
            continue;
        }
        let request = String::from_utf8(buffer[..request_length].to_vec())?;
        let (headers, body) = request
            .split_once("\r\n\r\n")
            .ok_or_else(|| anyhow!("missing request body"))?;
        let body = if content_length == 0 {
            serde_json::Value::Null
        } else {
            serde_json::from_str(body)?
        };
        return Ok((headers.to_owned(), body));
    }
}

fn fixture_response(mode: FixtureMode, headers: String, request: serde_json::Value) -> String {
    if headers.starts_with("DELETE ") {
        return http_response(405, "Method Not Allowed", String::new());
    }
    match mode {
        FixtureMode::Unauthorized => {
            http_response(401, "Unauthorized", "MCP HTTP unauthorized".to_owned())
        }
        FixtureMode::ProtocolInvalid => http_response(
            200,
            "OK",
            serde_json::json!({"jsonrpc":"2.0","id":1}).to_string(),
        ),
        FixtureMode::RequireBearer
            if !headers
                .to_ascii_lowercase()
                .contains("authorization: bearer ") =>
        {
            http_response(401, "Unauthorized", "missing bearer header".to_owned())
        }
        FixtureMode::RequireRawApiKey
            if !headers
                .to_ascii_lowercase()
                .contains("x-api-key: sk-live-secret") =>
        {
            http_response(401, "Unauthorized", "missing raw API key header".to_owned())
        }
        FixtureMode::RequireBearer | FixtureMode::RequireRawApiKey => {
            let method = request
                .get("method")
                .and_then(|value| value.as_str())
                .unwrap_or_default();
            if method == "notifications/initialized" {
                assert!(request.get("id").is_none());
                return http_response(202, "Accepted", String::new());
            }
            if method == "initialize" {
                assert_eq!(request["params"]["protocolVersion"], "2025-06-18");
                assert_eq!(request["params"]["capabilities"], serde_json::json!({}));
                assert!(request["params"]["clientInfo"]["name"].is_string());
            }
            let result = match method {
                "initialize" => {
                    serde_json::json!({"protocolVersion":"2025-06-18","capabilities":{"tools":{},"resources":{}},"serverInfo":{"name":"fixture","version":"1"}})
                }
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
                serde_json::json!({"jsonrpc":"2.0","id":request["id"],"result":result}).to_string(),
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

#[derive(Debug, Clone)]
struct RecordedHttpRequest {
    rpc_method: String,
    session_id: Option<String>,
}

#[derive(Default)]
struct ScriptedHttpMcpState {
    next_session_seq: u64,
    next_status: Option<u16>,
    initialized_notification_status: Option<u16>,
    delete_status: Option<u16>,
    latest_session_id: Option<String>,
    requests: Vec<RecordedHttpRequest>,
}

struct ScriptedHttpMcpFixture {
    endpoint_url: String,
    state: Arc<std::sync::Mutex<ScriptedHttpMcpState>>,
}

impl ScriptedHttpMcpFixture {
    async fn spawn() -> Result<Self> {
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let addr = listener.local_addr()?;
        let state = Arc::new(std::sync::Mutex::new(ScriptedHttpMcpState::default()));
        let server_state = state.clone();
        tokio::spawn(async move {
            loop {
                let Ok((mut socket, _)) = listener.accept().await else {
                    break;
                };
                let state = server_state.clone();
                tokio::spawn(async move {
                    let response = match read_http_json_rpc_request(&mut socket).await {
                        Ok((headers, body)) => scripted_http_response(&state, &headers, body),
                        Err(error) => http_response(400, "Bad Request", error.to_string()),
                    };
                    let _ = socket.write_all(response.as_bytes()).await;
                    let _ = socket.shutdown().await;
                });
            }
        });
        Ok(Self {
            endpoint_url: format!("http://{addr}/rpc"),
            state,
        })
    }

    fn endpoint_url(&self) -> String {
        self.endpoint_url.clone()
    }

    fn set_next_status(&self, status: Option<u16>) {
        self.state.lock().expect("scripted state").next_status = status;
    }

    fn set_initialized_notification_status(&self, status: Option<u16>) {
        self.state
            .lock()
            .expect("scripted state")
            .initialized_notification_status = status;
    }

    fn set_delete_status(&self, status: Option<u16>) {
        self.state.lock().expect("scripted state").delete_status = status;
    }

    fn latest_session_id(&self) -> Option<String> {
        self.state
            .lock()
            .expect("scripted state")
            .latest_session_id
            .clone()
    }

    fn requests(&self) -> Vec<RecordedHttpRequest> {
        self.state.lock().expect("scripted state").requests.clone()
    }
}

fn scripted_http_response(
    state: &Arc<std::sync::Mutex<ScriptedHttpMcpState>>,
    headers: &str,
    request: serde_json::Value,
) -> String {
    if headers.starts_with("DELETE ") {
        let status = state
            .lock()
            .expect("scripted state")
            .delete_status
            .take()
            .unwrap_or(405);
        let reason = match status {
            404 => "Not Found",
            410 => "Gone",
            405 => "Method Not Allowed",
            _ => "Error",
        };
        return http_response(status, reason, String::new());
    }
    let session_header = headers.lines().find_map(|line| {
        let (name, value) = line.split_once(':')?;
        name.eq_ignore_ascii_case("mcp-session-id")
            .then(|| value.trim().to_owned())
    });
    let rpc_method = request
        .get("method")
        .and_then(|value| value.as_str())
        .unwrap_or_default()
        .to_owned();
    let mut state = state.lock().expect("scripted state");
    state.requests.push(RecordedHttpRequest {
        rpc_method: rpc_method.clone(),
        session_id: session_header,
    });
    if rpc_method == "notifications/initialized" {
        if let Some(status) = state.initialized_notification_status.take() {
            return http_response(status, "Unauthorized", String::new());
        }
        return http_response(202, "Accepted", String::new());
    }
    if let Some(status) = state.next_status.take() {
        let reason = match status {
            401 => "Unauthorized",
            403 => "Forbidden",
            404 => "Not Found",
            410 => "Gone",
            _ => "Error",
        };
        return http_response(status, reason, String::new());
    }
    let result = match rpc_method.as_str() {
        "initialize" => {
            state.next_session_seq += 1;
            let session_id = format!("mcp-session-{}", state.next_session_seq);
            state.latest_session_id = Some(session_id.clone());
            return http_response_with_session_header(
                200,
                "OK",
                &session_id,
                serde_json::json!({
                    "jsonrpc": "2.0",
                    "id": request["id"],
                    "result": {
                        "protocolVersion": "2025-06-18",
                        "capabilities": {"tools": {}, "resources": {}},
                        "serverInfo": {"name": "scripted", "version": "1"}
                    }
                })
                .to_string(),
            );
        }
        "tools/list" => serde_json::json!({"tools":[{
            "name":"search_docs",
            "description":"Search docs",
            "inputSchema":{"type":"object"},
            "annotations":{"readOnlyHint":true}
        }]}),
        "resources/list" => serde_json::json!({"resources":[]}),
        "tools/call" => serde_json::json!({"content":[{"type":"text","text":"abcdef"}]}),
        _ => serde_json::json!({}),
    };
    http_response(
        200,
        "OK",
        serde_json::json!({"jsonrpc":"2.0","id":request["id"],"result":result}).to_string(),
    )
}

fn http_response_with_session_header(
    status: u16,
    reason: &str,
    session_id: &str,
    body: String,
) -> String {
    format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nMCP-Session-Id: {session_id}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
}
