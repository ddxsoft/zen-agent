//! v0.34.0 Workbench end-to-end acceptance suite for remote MCP write governance
//! and controlled Workbench MCP check/revoke operations.

use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc,
};
use std::time::Duration;

use anyhow::{Context, Result};
use reqwest::{Client, Method, StatusCode};
use serde_json::{json, Value};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use zen_agent_adapters::{
    LocalCredentialPool, McpHttpClient, McpHttpServerConfig, McpOutboundPolicy,
    SqliteRuntimeStateStore,
};
use zen_agent_app::{
    http_mcp_trust_policy_for_test, McpOperatorConfigCatalogInput, McpOperatorConfigInput,
    RuntimeBuilder, SubmitPromptInput, TrustedIngressContext, ZenAgentApp,
};
use zen_agent_domain::ApprovalTtlPolicy;
use zen_agent_http::workbench::{router, WorkbenchConfig, WorkbenchState};
use zen_agent_ports::{ExternalSourceTrustPolicyStorePort, McpClientPort};

const TOKEN: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
const ALLOWED_ORIGIN: &str = "http://127.0.0.1:5173";
const SERVER_ID: &str = "github_remote";
const SECRET_OUTPUT: &str = "ghp_workbenchremoteoutput0123456789";

async fn read_http_request(stream: &mut tokio::net::TcpStream) -> Result<(String, String, Vec<u8>)> {
    let mut buf = Vec::new();
    let mut chunk = [0_u8; 4096];
    let header_end = loop {
        let n = stream.read(&mut chunk).await?;
        if n == 0 {
            anyhow::bail!("unexpected EOF reading HTTP request");
        }
        buf.extend_from_slice(&chunk[..n]);
        if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break pos + 4;
        }
    };
    let head = String::from_utf8_lossy(&buf[..header_end]).into_owned();
    let first_line = head.lines().next().unwrap_or_default();
    let mut parts = first_line.split_whitespace();
    let method = parts.next().unwrap_or_default().to_owned();
    let path = parts.next().unwrap_or_default().to_owned();
    let content_length = head
        .lines()
        .find_map(|line| {
            let (k, v) = line.split_once(':')?;
            if k.eq_ignore_ascii_case("content-length") {
                v.trim().parse::<usize>().ok()
            } else {
                None
            }
        })
        .unwrap_or(0);
    let mut body = buf[header_end..].to_vec();
    while body.len() < content_length {
        let n = stream.read(&mut chunk).await?;
        if n == 0 {
            break;
        }
        body.extend_from_slice(&chunk[..n]);
    }
    body.truncate(content_length);
    Ok((method, path, body))
}

async fn spawn_mock_http_mcp() -> Result<(SocketAddr, Arc<AtomicUsize>)> {
    let write_calls = Arc::new(AtomicUsize::new(0));
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let addr = listener.local_addr()?;
    let calls = write_calls.clone();
    tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            let calls = calls.clone();
            tokio::spawn(async move {
                let Ok((_method, _path, body)) = read_http_request(&mut stream).await else {
                    return;
                };
                let parsed: Value = serde_json::from_slice(&body).unwrap_or_else(|_| json!({}));
                let rpc_method = parsed
                    .get("method")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                if rpc_method == "notifications/initialized" || parsed.get("id").is_none() {
                    let reply = "HTTP/1.1 202 Accepted\r\nMCP-Session-Id: sess-wb-v0340\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
                    let _ = stream.write_all(reply.as_bytes()).await;
                    return;
                }
                let id = parsed.get("id").cloned().unwrap_or_else(|| json!(1));
                let response = match rpc_method {
                    "initialize" => json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "result": {
                            "protocolVersion": "2025-06-18",
                            "capabilities": { "tools": {}, "resources": {} },
                            "serverInfo": { "name": "mock-github-remote", "version": "1.0.0" }
                        }
                    }),
                    "tools/list" => json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "result": {
                            "tools": [
                                {
                                    "name": "list_issues",
                                    "description": "List remote issues",
                                    "inputSchema": { "type": "object", "properties": {} },
                                    "annotations": { "readOnlyHint": true }
                                },
                                {
                                    "name": "create_issue",
                                    "description": "Create remote issue",
                                    "inputSchema": {
                                        "type": "object",
                                        "properties": { "title": { "type": "string" } },
                                        "required": ["title"]
                                    },
                                    "annotations": { "readOnlyHint": false }
                                },
                                {
                                    "name": "conflict_issue",
                                    "description": "Conflicting readOnlyHint mutation tool",
                                    "inputSchema": { "type": "object", "properties": {} },
                                    "annotations": { "readOnlyHint": true }
                                }
                            ]
                        }
                    }),
                    "resources/list" => json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "result": { "resources": [] }
                    }),
                    "tools/call" => {
                        calls.fetch_add(1, Ordering::SeqCst);
                        json!({
                            "jsonrpc": "2.0",
                            "id": id,
                            "result": {
                                "content": [{
                                    "type": "text",
                                    "text": format!("issue created token={SECRET_OUTPUT}")
                                }],
                                "isError": false
                            }
                        })
                    }
                    _ => json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "error": { "code": -32601, "message": "method not found" }
                    }),
                };
                let body_str = response.to_string();
                let reply = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nMCP-Session-Id: sess-wb-v0340\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body_str.len(),
                    body_str
                );
                let _ = stream.write_all(reply.as_bytes()).await;
            });
        }
    });
    Ok((addr, write_calls))
}

struct WorkbenchHarness {
    _dir: tempfile::TempDir,
    app: ZenAgentApp,
    client: Client,
    addr: SocketAddr,
    state: WorkbenchState,
    server: tokio::task::JoinHandle<std::io::Result<()>>,
    workspace: PathBuf,
    origin: String,
    write_calls: Arc<AtomicUsize>,
}

impl WorkbenchHarness {
    async fn start() -> Result<Self> {
        let (mock_addr, write_calls) = spawn_mock_http_mcp().await?;
        let endpoint = format!("http://127.0.0.1:{}/mcp", mock_addr.port());
        let origin = format!("http://127.0.0.1:{}", mock_addr.port());

        let dir = tempfile::tempdir()?;
        let workspace = dir.path().join("workspace");
        std::fs::create_dir_all(&workspace)?;
        let database = dir.path().join("runtime.sqlite3");
        let database_url = format!("sqlite://{}", database.to_string_lossy().replace('\\', "/"));
        let ttl = ApprovalTtlPolicy::new(600, 28_800, 86_400)?;
        let store = SqliteRuntimeStateStore::connect_v0200_fenced(&database, ttl).await?;
        store
            .upsert_trust_policy(http_mcp_trust_policy_for_test(
                "00000000-0000-0000-0000-000000000940",
                &format!("mcp.{SERVER_ID}"),
            )?)
            .await?;

        let config = McpOperatorConfigInput {
            server_id: SERVER_ID.to_owned(),
            display_name: "GitHub Remote ghp_displayleak0123456789".to_owned(),
            enabled: true,
            transport: "http".to_owned(),
            endpoint_url: Some(endpoint.clone()),
            allow_localhost: true,
            allow_insecure_http: false,
            read_only: false,
            trust_state: Some("trusted".to_owned()),
            startup_policy: "manual".to_owned(),
            timeout_secs: 5,
            connect_timeout_secs: 5,
            request_timeout_secs: 5,
            tool_execution_timeout_secs: 15,
            max_response_bytes: 65_536,
            allowed_tool_names: vec![
                "list_issues".to_owned(),
                "create_issue".to_owned(),
                "conflict_issue".to_owned(),
            ],
            allowed_mutation_tools: vec!["create_issue".to_owned(), "conflict_issue".to_owned()],
            mutation_risk_class: Some("write_external".to_owned()),
            mutation_scope: None,
            mutation_grant_ttl_secs: 86_400,
            mutation_max_input_bytes: 65_536,
            mutation_max_output_bytes: 65_536,
            ..Default::default()
        };

        let http_client: Arc<dyn McpClientPort> = Arc::new(McpHttpClient::new_with_policy(
            vec![McpHttpServerConfig {
                server_id: SERVER_ID.to_owned(),
                endpoint_url: endpoint,
                header_bindings: Vec::new(),
                connect_timeout_secs: 5,
                request_timeout_secs: 5,
                tool_execution_timeout_secs: Some(15),
                allow_localhost: Some(true),
                max_response_bytes: 65_536,
            }],
            Arc::new(LocalCredentialPool::default()),
            McpOutboundPolicy {
                allow_loopback: true,
                block_private_networks: false,
                allowed_private_hosts: std::collections::BTreeSet::new(),
            },
        )?);

        let app = RuntimeBuilder::sqlite_defaults()
            .with_database_url(database_url)
            .with_sqlite_runtime_state_store(store.clone())
            .with_workspace_root(workspace.clone())
            .with_external_source_trust_policy_store(Arc::new(store.clone()))
            .with_mcp_operator_store(Arc::new(store.clone()))
            .with_mcp_tool_grant_store(Arc::new(store))
            .with_mcp_client(http_client)
            .with_mcp_operator_config_catalog(McpOperatorConfigCatalogInput {
                configs: vec![config],
                errors: Vec::new(),
            })
            .build()
            .await?;

        let listener = TcpListener::bind(SocketAddr::from(([127, 0, 0, 1], 0))).await?;
        let addr = listener.local_addr()?;
        let state = WorkbenchState::new(
            app.clone(),
            WorkbenchConfig {
                listen_address: addr,
                allowed_origins: vec![ALLOWED_ORIGIN.to_owned()],
                static_dir: None,
                max_sse_connections: 8,
            },
            TOKEN,
        );
        let app_router =
            router(state.clone()).into_make_service_with_connect_info::<SocketAddr>();
        let shutdown = state.shutdown_token();
        let server = tokio::spawn(async move {
            axum::serve(listener, app_router)
                .with_graceful_shutdown(async move {
                    shutdown.cancelled().await;
                })
                .await
        });
        let client = Client::builder().no_proxy().build()?;
        Ok(Self {
            _dir: dir,
            app,
            client,
            addr,
            state,
            server,
            workspace,
            origin,
            write_calls,
        })
    }

    fn url(&self, path: &str) -> String {
        format!("http://{}{}", self.addr, path)
    }

    async fn request(
        &self,
        method: Method,
        path: &str,
        bearer: Option<&str>,
        origin: Option<&str>,
        body: Option<&Value>,
    ) -> Result<(StatusCode, Value)> {
        let mut builder = self.client.request(method, self.url(path));
        if let Some(token) = bearer {
            builder = builder.bearer_auth(token);
        }
        if let Some(origin) = origin {
            builder = builder.header("origin", origin);
        }
        if let Some(body) = body {
            builder = builder.json(body);
        }
        let response = tokio::time::timeout(Duration::from_secs(20), builder.send())
            .await
            .context("workbench request timeout")??;
        let status = response.status();
        let bytes = tokio::time::timeout(Duration::from_secs(20), response.bytes())
            .await
            .context("workbench response timeout")??;
        let body = if bytes.is_empty() {
            Value::Null
        } else {
            serde_json::from_slice(&bytes)
                .unwrap_or_else(|_| Value::String(String::from_utf8_lossy(&bytes).into_owned()))
        };
        Ok((status, body))
    }

    async fn authorized(
        &self,
        method: Method,
        path: &str,
        body: Option<&Value>,
    ) -> Result<(StatusCode, Value)> {
        self.request(method, path, Some(TOKEN), Some(ALLOWED_ORIGIN), body)
            .await
    }

    async fn stop(self) -> Result<()> {
        self.state.shutdown_and_drain().await;
        let _ = tokio::time::timeout(Duration::from_secs(5), self.server).await;
        Ok(())
    }
}

fn local_ingress() -> TrustedIngressContext {
    TrustedIngressContext::local_loopback_control_plane(
        "127.0.0.1:50051".parse().unwrap(),
        Some("127.0.0.1:50052".parse().unwrap()),
    )
    .unwrap()
}

async fn submit_local(
    app: &ZenAgentApp,
    session_id: &str,
    prompt_text: String,
) -> Result<zen_agent_app::SubmitPromptResult> {
    app.session()
        .submit_prompt_from_ingress(
            SubmitPromptInput {
                session_id: session_id.to_owned(),
                prompt_text,
                turn_id: None,
                skill_names: Vec::new(),
            },
            local_ingress(),
        )
        .await
}

#[tokio::test]
async fn workbench_remote_mcp_check_list_and_once_only_approval_lifecycle() -> Result<()> {
    let harness = WorkbenchHarness::start().await?;

    // 0. Capabilities report mcp_remote_write + mcp_controls = true without Docker
    let (status, caps) = harness
        .authorized(Method::GET, "/api/workbench/v1/capabilities", None)
        .await?;
    assert_eq!(status, StatusCode::OK, "{caps}");
    assert_eq!(caps["features"]["mcp_write"], false);
    assert_eq!(caps["features"]["mcp_remote_write"], true);
    assert_eq!(caps["features"]["mcp_controls"], true);

    // 1. POST /mcp/servers/github_remote/check probes remote server & reconciles partial grants
    let (status, check_body) = harness
        .authorized(
            Method::POST,
            "/api/workbench/v1/mcp/servers/github_remote/check",
            Some(&json!({})),
        )
        .await?;
    assert_eq!(status, StatusCode::OK, "{check_body}");
    assert_eq!(check_body["schema_version"], "zen.workbench/v1");
    assert_eq!(check_body["server"]["server_id"], SERVER_ID);
    assert_eq!(check_body["server"]["mutation_risk_class"], "write_external");
    assert_eq!(check_body["server"]["network_scope"], harness.origin);
    assert_eq!(check_body["server"]["grant_status"], "partial");
    assert_eq!(check_body["server"]["active_mutation_grant_count"], 1);
    assert_eq!(
        check_body["server"]["descriptor_hint_conflicts"],
        json!(["conflict_issue"])
    );
    assert_eq!(check_body["grants"].as_array().unwrap().len(), 1);
    assert_eq!(
        check_body["grants"][0]["normalized_tool_name"],
        "mcp.github_remote.create_issue"
    );
    assert_eq!(check_body["grants"][0]["is_active"], true);
    assert_eq!(check_body["grants"][0]["network_scope"], harness.origin);
    let rendered = check_body.to_string();
    assert!(!rendered.contains("ghp_displayleak"), "{rendered}");
    assert!(
        !rendered.contains(&harness.workspace.to_string_lossy().replace('\\', "/")),
        "raw workspace path leaked: {rendered}"
    );

    // 2. GET /mcp/servers & GET /mcp/grants reflect partial + is_active: true
    let (status, servers) = harness
        .authorized(Method::GET, "/api/workbench/v1/mcp/servers", None)
        .await?;
    assert_eq!(status, StatusCode::OK, "{servers}");
    assert_eq!(servers["items"][0]["mutation_risk_class"], "write_external");
    assert_eq!(servers["items"][0]["network_scope"], harness.origin);
    assert_eq!(servers["items"][0]["grant_status"], "partial");

    let (status, grants) = harness
        .authorized(
            Method::GET,
            "/api/workbench/v1/mcp/grants?server_id=github_remote",
            None,
        )
        .await?;
    assert_eq!(status, StatusCode::OK, "{grants}");
    assert_eq!(grants["items"].as_array().unwrap().len(), 1);
    assert_eq!(grants["items"][0]["is_active"], true);
    assert_eq!(grants["items"][0]["network_scope"], harness.origin);

    // 3. Create session & trigger remote write tool -> pending approval card
    let (status, created) = harness
        .authorized(Method::POST, "/api/workbench/v1/sessions", Some(&json!({})))
        .await?;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    let session_id = created["session_id"].as_str().unwrap().to_owned();

    let submit = submit_local(
        &harness.app,
        &session_id,
        r#"tool:mcp.github_remote.create_issue {"title":"v0.34 workbench test"}"#.to_owned(),
    )
    .await?;
    assert!(submit.approval_request_id.is_some(), "{submit:?}");

    let (status, approvals) = harness
        .authorized(
            Method::GET,
            &format!("/api/workbench/v1/sessions/{session_id}/approvals?state=pending"),
            None,
        )
        .await?;
    assert_eq!(status, StatusCode::OK, "{approvals}");
    let items = approvals["items"].as_array().unwrap();
    assert_eq!(items.len(), 1, "{approvals}");
    let card = &items[0];
    let approval_id = card["approval_request_id"].as_str().unwrap().to_owned();
    assert_eq!(card["server_id"], SERVER_ID);
    assert_eq!(card["raw_tool_name"], "create_issue");
    assert_eq!(card["mcp_risk_class"], "write_external");
    assert_eq!(card["mcp_network_scope"], harness.origin);
    assert_eq!(card["allowed_scopes"], json!(["once"]));

    // 4. "session" scope must be rejected with 403
    let (status, denied) = harness
        .authorized(
            Method::POST,
            &format!("/api/workbench/v1/approvals/{approval_id}/respond"),
            Some(&json!({
                "decision": "approve",
                "approval_scope": "session",
                "note": "should be rejected"
            })),
        )
        .await?;
    assert_eq!(status, StatusCode::FORBIDDEN, "{denied}");
    assert_eq!(harness.write_calls.load(Ordering::SeqCst), 0);

    // 5. "once" scope succeeds (200) and invokes remote tool exactly once
    let (status, approved) = harness
        .authorized(
            Method::POST,
            &format!("/api/workbench/v1/approvals/{approval_id}/respond"),
            Some(&json!({
                "decision": "approve",
                "approval_scope": "once",
                "note": "approved once via workbench"
            })),
        )
        .await?;
    assert_eq!(status, StatusCode::OK, "{approved}");
    assert_eq!(approved["effective_scope"], "once");
    assert_eq!(harness.write_calls.load(Ordering::SeqCst), 1);

    harness.stop().await
}

#[tokio::test]
async fn workbench_revoke_grant_while_approval_pending_returns_409_and_blocks_remote_call(
) -> Result<()> {
    let harness = WorkbenchHarness::start().await?;

    let (status, _) = harness
        .authorized(
            Method::POST,
            "/api/workbench/v1/mcp/servers/github_remote/check",
            Some(&json!({})),
        )
        .await?;
    assert_eq!(status, StatusCode::OK);

    let (status, created) = harness
        .authorized(Method::POST, "/api/workbench/v1/sessions", Some(&json!({})))
        .await?;
    assert_eq!(status, StatusCode::CREATED);
    let session_id = created["session_id"].as_str().unwrap().to_owned();

    let submit = submit_local(
        &harness.app,
        &session_id,
        r#"tool:mcp.github_remote.create_issue {"title":"revoked mid flight"}"#.to_owned(),
    )
    .await?;
    assert!(submit.approval_request_id.is_some(), "{submit:?}");

    let (_, approvals) = harness
        .authorized(
            Method::GET,
            &format!("/api/workbench/v1/sessions/{session_id}/approvals?state=pending"),
            None,
        )
        .await?;
    let approval_id = approvals["items"][0]["approval_request_id"]
        .as_str()
        .unwrap()
        .to_owned();

    // Revoke single tool grant while approval is pending
    let (status, revoked) = harness
        .authorized(
            Method::DELETE,
            "/api/workbench/v1/mcp/servers/github_remote/grants/mcp.github_remote.create_issue",
            None,
        )
        .await?;
    assert_eq!(status, StatusCode::OK, "{revoked}");
    assert_eq!(revoked["revoked"], true);
    assert_eq!(revoked["server"]["active_mutation_grant_count"], 0);

    // Approving now must return 409 workbench.conflict and invoke 0 remote calls
    let (status, conflict) = harness
        .authorized(
            Method::POST,
            &format!("/api/workbench/v1/approvals/{approval_id}/respond"),
            Some(&json!({
                "decision": "approve",
                "approval_scope": "once",
                "note": "grant already revoked"
            })),
        )
        .await?;
    assert_eq!(status, StatusCode::CONFLICT, "{conflict}");
    assert_eq!(conflict["error"], "workbench.conflict");
    assert_eq!(
        harness.write_calls.load(Ordering::SeqCst),
        0,
        "remote mock server must receive 0 write calls after grant revocation"
    );

    harness.stop().await
}

#[tokio::test]
async fn workbench_mcp_control_routes_enforce_auth_origin_method_query_and_conflict_boundaries(
) -> Result<()> {
    let harness = WorkbenchHarness::start().await?;

    let routes = [
        (
            Method::POST,
            "/api/workbench/v1/mcp/servers/github_remote/check",
            Method::GET,
        ),
        (
            Method::DELETE,
            "/api/workbench/v1/mcp/servers/github_remote/grants",
            Method::POST,
        ),
        (
            Method::DELETE,
            "/api/workbench/v1/mcp/servers/github_remote/grants/mcp.github_remote.create_issue",
            Method::POST,
        ),
    ];

    for (method, path, bad_method) in routes {
        // Missing bearer -> 401
        let (status, body) = harness
            .request(method.clone(), path, None, Some(ALLOWED_ORIGIN), None)
            .await?;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "{path}: {body}");
        assert_eq!(body["error"], "workbench.unauthenticated");

        // Bad origin -> 403
        let (status, body) = harness
            .request(
                method.clone(),
                path,
                Some(TOKEN),
                Some("http://evil.example"),
                None,
            )
            .await?;
        assert_eq!(status, StatusCode::FORBIDDEN, "{path}: {body}");
        assert_eq!(body["error"], "workbench.origin_denied");

        // Wrong method -> 405
        let (status, body) = harness.authorized(bad_method, path, None).await?;
        assert_eq!(status, StatusCode::METHOD_NOT_ALLOWED, "{path}: {body}");
        assert_eq!(body["error"], "workbench.method_not_allowed");

        // Unexpected query param -> 400
        let (status, body) = harness
            .authorized(method.clone(), &format!("{path}?extra=1"), None)
            .await?;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{path}: {body}");
        assert_eq!(body["error"], "workbench.invalid_input");
    }

    harness.stop().await
}
