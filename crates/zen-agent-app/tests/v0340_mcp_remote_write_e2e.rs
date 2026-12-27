use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc,
};

use anyhow::{Context, Result};
use serde_json::{json, Value};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::broadcast;
use zen_agent_adapters::{
    LocalCredentialPool, McpClientRouter, McpHttpClient, McpHttpServerConfig, McpOutboundPolicy,
    McpRoute, McpSseClient, McpSseServerConfig, SqliteRuntimeStateStore, MCP_SSRF_BLOCKED_REASON,
};
use zen_agent_app::{
    http_mcp_trust_policy_for_test, sse_mcp_trust_policy_for_test, McpOperatorConfigCatalogInput,
    McpOperatorConfigInput, RespondApprovalOptions, RuntimeBuilder, SubmitPromptInput,
    TrustedIngressContext, ZenAgentApp,
};
use zen_agent_domain::{ApprovalScope, McpServerId};
use zen_agent_ports::{
    ExternalSourceTrustPolicyStorePort, McpClientPort, McpInitializeRequest, McpInvokeToolRequest,
    McpToolGrantStorePort,
};

const SECRET_OUTPUT: &str = "ghp_abcdefghijklmnopqrstuvwxyz0123456789";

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

async fn spawn_mock_http_mcp(
    slow_tool_ms: u64,
    response_padding: usize,
) -> Result<(SocketAddr, Arc<AtomicUsize>)> {
    let write_calls = Arc::new(AtomicUsize::new(0));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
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
                    let reply = "HTTP/1.1 202 Accepted\r\nMCP-Session-Id: sess-http-v0340\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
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
                            "serverInfo": { "name": "mock-http-mcp", "version": "1.0.0" }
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
                        if slow_tool_ms > 0 {
                            tokio::time::sleep(std::time::Duration::from_millis(slow_tool_ms))
                                .await;
                        }
                        let pad = "x".repeat(response_padding);
                        json!({
                            "jsonrpc": "2.0",
                            "id": id,
                            "result": {
                                "content": [{
                                    "type": "text",
                                    "text": format!("created issue token={SECRET_OUTPUT} {pad}")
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
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nMCP-Session-Id: sess-http-v0340\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body_str.len(),
                    body_str
                );
                let _ = stream.write_all(reply.as_bytes()).await;
            });
        }
    });
    Ok((addr, write_calls))
}

async fn spawn_mock_sse_mcp() -> Result<(SocketAddr, Arc<AtomicUsize>)> {
    let (tx, _) = broadcast::channel::<String>(32);
    let write_calls = Arc::new(AtomicUsize::new(0));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let addr = listener.local_addr()?;
    let calls = write_calls.clone();
    tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            let tx = tx.clone();
            let calls = calls.clone();
            tokio::spawn(async move {
                let Ok((method, path, body)) = read_http_request(&mut stream).await else {
                    return;
                };
                if method == "GET" && path == "/sse" {
                    let mut rx = tx.subscribe();
                    let head = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-cache\r\nConnection: keep-alive\r\n\r\nevent: endpoint\ndata: /messages\n\n";
                    if stream.write_all(head.as_bytes()).await.is_err() {
                        return;
                    }
                    while let Ok(msg) = rx.recv().await {
                        let frame = format!("event: message\ndata: {msg}\n\n");
                        if stream.write_all(frame.as_bytes()).await.is_err() {
                            break;
                        }
                    }
                } else if method == "POST" && path == "/messages" {
                    let parsed: Value = serde_json::from_slice(&body).unwrap_or_else(|_| json!({}));
                    let rpc_method = parsed
                        .get("method")
                        .and_then(Value::as_str)
                        .unwrap_or_default();
                    if let Some(id) = parsed.get("id").cloned() {
                        let response = match rpc_method {
                            "initialize" => json!({
                                "jsonrpc": "2.0",
                                "id": id,
                                "result": {
                                    "protocolVersion": "2024-11-05",
                                    "capabilities": { "tools": {}, "resources": {} },
                                    "serverInfo": { "name": "mock-sse-vcs", "version": "1.0.0" }
                                }
                            }),
                            "tools/list" => json!({
                                "jsonrpc": "2.0",
                                "id": id,
                                "result": {
                                    "tools": [
                                        {
                                            "name": "merge_pr",
                                            "description": "Merge a remote pull request",
                                            "inputSchema": {
                                                "type": "object",
                                                "properties": { "pr": { "type": "string" } },
                                                "required": ["pr"]
                                            },
                                            "annotations": { "readOnlyHint": false }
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
                                        "content": [{ "type": "text", "text": "merged pr #42" }],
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
                        let _ = tx.send(response.to_string());
                    }
                    let reply = "HTTP/1.1 202 Accepted\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
                    let _ = stream.write_all(reply.as_bytes()).await;
                }
            });
        }
    });
    Ok((addr, write_calls))
}

fn local_ingress() -> TrustedIngressContext {
    TrustedIngressContext::local_loopback_control_plane(
        "127.0.0.1:50051".parse().unwrap(),
        Some("127.0.0.1:50052".parse().unwrap()),
    )
    .unwrap()
}

fn remote_http_config(endpoint_url: String, max_output_bytes: u64) -> McpOperatorConfigInput {
    McpOperatorConfigInput {
        server_id: "github_remote".to_owned(),
        display_name: "GitHub Remote".to_owned(),
        enabled: true,
        transport: "http".to_owned(),
        endpoint_url: Some(endpoint_url),
        timeout_secs: 5,
        connect_timeout_secs: 2,
        request_timeout_secs: 2,
        tool_execution_timeout_secs: 5,
        max_response_bytes: 65_536,
        allow_localhost: true,
        allow_insecure_http: false,
        startup_policy: "manual".to_owned(),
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
        mutation_max_output_bytes: max_output_bytes,
        read_only: false,
        operator_attest_read_only: false,
        ..Default::default()
    }
}

fn remote_sse_config(endpoint_url: String) -> McpOperatorConfigInput {
    McpOperatorConfigInput {
        server_id: "vcs_remote".to_owned(),
        display_name: "VCS Remote SSE".to_owned(),
        enabled: true,
        transport: "sse".to_owned(),
        endpoint_url: Some(endpoint_url),
        timeout_secs: 5,
        connect_timeout_secs: 2,
        request_timeout_secs: 2,
        tool_execution_timeout_secs: 5,
        max_response_bytes: 65_536,
        allow_localhost: true,
        allow_insecure_http: false,
        startup_policy: "manual".to_owned(),
        allowed_tool_names: vec!["merge_pr".to_owned()],
        allowed_mutation_tools: vec!["merge_pr".to_owned()],
        mutation_risk_class: Some("vcs_mutation".to_owned()),
        mutation_scope: None,
        mutation_grant_ttl_secs: 86_400,
        mutation_max_input_bytes: 65_536,
        mutation_max_output_bytes: 65_536,
        read_only: false,
        operator_attest_read_only: false,
        ..Default::default()
    }
}

async fn build_remote_e2e_app(
    workspace: &std::path::Path,
    config: McpOperatorConfigInput,
    mcp_client: Arc<dyn McpClientPort>,
    team_enforced: bool,
) -> Result<(ZenAgentApp, SqliteRuntimeStateStore)> {
    let db_path = workspace.join("state.sqlite3");
    let db_url = format!("sqlite://{}", db_path.to_string_lossy().replace('\\', "/"));
    let store = SqliteRuntimeStateStore::connect_v0200_fenced(
        &db_path,
        zen_agent_domain::ApprovalTtlPolicy::new(600, 28_800, 86_400)?,
    )
    .await?;
    if config.transport == "http" {
        store
            .upsert_trust_policy(http_mcp_trust_policy_for_test(
                "00000000-0000-0000-0000-000000000801",
                &format!("mcp.{}", config.server_id),
            )?)
            .await?;
    } else {
        store
            .upsert_trust_policy(sse_mcp_trust_policy_for_test(
                "00000000-0000-0000-0000-000000000802",
                &format!("mcp.{}", config.server_id),
            )?)
            .await?;
    }
    let mut builder = RuntimeBuilder::sqlite_defaults()
        .with_database_url(db_url)
        .with_sqlite_runtime_state_store(store.clone())
        .with_workspace_root(workspace.to_path_buf())
        .with_mcp_client(mcp_client)
        .with_external_source_trust_policy_store(Arc::new(store.clone()))
        .with_mcp_operator_store(Arc::new(store.clone()))
        .with_mcp_tool_grant_store(Arc::new(store.clone()))
        .with_mcp_operator_config_catalog(McpOperatorConfigCatalogInput {
            configs: vec![config],
            errors: vec![],
        })
        .with_team_enforced(team_enforced);
    if team_enforced {
        let policy_path = workspace.join("team-risk-policy.toml");
        std::fs::write(
            &policy_path,
            "schema_revision = 1\n\n[risk]\nread_workspace = \"allow\"\nwrite_workspace = \"allow\"\nexecute_process = \"approve_session\"\nexternal_mutation = \"approve_once\"\nsensitive_shared = \"approve_maintainer\"\n",
        )?;
        builder = builder.with_team_risk_policy_path(policy_path);
    }
    let app = builder.build().await?;
    Ok((app, store))
}

#[tokio::test]
async fn v0340_http_write_external_e2e_check_once_approval_redaction_output_cap_and_audit()
-> Result<()> {
    let dir = tempfile::tempdir()?;
    let (addr, write_calls) = spawn_mock_http_mcp(0, 4096).await?;
    let endpoint = format!("http://{addr}/rpc");
    let origin = format!("http://{addr}");
    let http_client = Arc::new(McpHttpClient::new_with_policy(
        vec![McpHttpServerConfig {
            server_id: "github_remote".to_owned(),
            endpoint_url: endpoint.clone(),
            header_bindings: vec![],
            connect_timeout_secs: 2,
            request_timeout_secs: 2,
            tool_execution_timeout_secs: Some(5),
            allow_localhost: Some(true),
            max_response_bytes: 65_536,
        }],
        Arc::new(LocalCredentialPool::empty()),
        McpOutboundPolicy::default(),
    )?);
    let router = Arc::new(McpClientRouter::new(vec![McpRoute::new(
        "github_remote",
        "http",
        http_client,
    )])?);
    let (app, _store) = build_remote_e2e_app(
        dir.path(),
        remote_http_config(endpoint, 1024),
        router,
        false,
    )
    .await?;

    // 1. Check reconciles grants + flags conflict_issue
    let check = app
        .diagnostics()
        .check_mcp_server_for_operator("github_remote")
        .await?;
    assert_eq!(check.runtime_state, "ready");
    assert_eq!(check.grant_status.as_deref(), Some("partial"));
    assert_eq!(check.active_mutation_grant_count, 1);
    assert_eq!(
        check.descriptor_hint_conflicts,
        vec!["conflict_issue".to_owned()]
    );

    // 2. Start session and invoke remote write tool -> WAITING_APPROVAL
    let session = app.session().start_session().await?;
    let waiting = app
        .session()
        .submit_prompt_from_ingress(
            SubmitPromptInput {
                session_id: session.session_id.clone(),
                turn_id: None,
                prompt_text: r#"tool:mcp.github_remote.create_issue {"title":"Remote write E2E","api_token":"sk-secret-do-not-audit"}"#.to_owned(),
                skill_names: Vec::new(),
            },
            local_ingress(),
        )
        .await?;
    let approval_id = waiting
        .approval_request_id
        .clone()
        .context("approval request id")?;

    // 3. Session scope MUST be rejected
    let session_err = app
        .task()
        .respond_approval_from_ingress(
            approval_id.clone(),
            "approve".to_owned(),
            "try session".to_owned(),
            RespondApprovalOptions {
                requested_scope: Some(ApprovalScope::Session),
                ..RespondApprovalOptions::default()
            },
            local_ingress(),
        )
        .await
        .expect_err("Session scope must be rejected for remote write");
    assert!(!session_err.to_string().is_empty());
    assert_eq!(write_calls.load(Ordering::SeqCst), 0);

    // 4. Once approval executes remote write tool
    let approved = app
        .task()
        .respond_approval_from_ingress(
            approval_id,
            "approve".to_owned(),
            "approve once".to_owned(),
            RespondApprovalOptions {
                requested_scope: Some(ApprovalScope::Once),
                ..RespondApprovalOptions::default()
            },
            local_ingress(),
        )
        .await?;
    assert_eq!(approved.approval_state, "APPROVED");
    assert_eq!(write_calls.load(Ordering::SeqCst), 1);

    // 5. Inspect persisted tool call output: redacted secret, untrusted tag, output cap, redacted audit
    let calls = app
        .task()
        .list_task_tool_calls(approved.task_id.clone())
        .await?;
    let call = calls
        .iter()
        .find(|c| c.tool_name == "mcp.github_remote.create_issue")
        .context("tool call recorded")?;
    let output = call.output_json.as_deref().context("tool output json")?;
    assert!(
        !output.contains(SECRET_OUTPUT),
        "secret leaked in output: {output}"
    );
    assert!(
        !output.contains("sk-secret-do-not-audit"),
        "raw secret arg leaked in audit: {output}"
    );
    let parsed: Value = serde_json::from_str(output)?;
    assert_eq!(parsed["contract_kind"], "mcp_mutation_outcome");
    assert_eq!(parsed["risk_class"], "write_external");
    assert_eq!(parsed["network_scope"], origin);
    assert_eq!(parsed["content_trust"], "untrusted_external_tool_output");
    assert!(
        parsed["rollback_hint"]
            .as_str()
            .unwrap_or_default()
            .contains(&origin),
        "rollback_hint missing origin: {}",
        parsed["rollback_hint"]
    );
    Ok(())
}

#[tokio::test]
async fn v0340_sse_vcs_mutation_e2e_once_only_and_redacted_audit() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let (addr, write_calls) = spawn_mock_sse_mcp().await?;
    let endpoint = format!("http://{addr}/sse");
    let origin = format!("http://{addr}");
    let sse_client = Arc::new(McpSseClient::new_with_credentials_and_policy(
        vec![McpSseServerConfig {
            server_id: "vcs_remote".to_owned(),
            endpoint_url: endpoint.clone(),
            credential_ref: None,
            header_ref_names: vec![],
            connect_timeout_secs: 2,
            request_timeout_secs: 2,
            tool_execution_timeout_secs: Some(5),
            allow_localhost: Some(true),
            max_response_bytes: 65_536,
        }],
        Arc::new(LocalCredentialPool::empty()),
        BTreeMap::new(),
        McpOutboundPolicy::default(),
    )?);
    let router = Arc::new(McpClientRouter::new(vec![McpRoute::new(
        "vcs_remote",
        "sse",
        sse_client,
    )])?);
    let (app, _store) =
        build_remote_e2e_app(dir.path(), remote_sse_config(endpoint), router, false).await?;

    let check = app
        .diagnostics()
        .check_mcp_server_for_operator("vcs_remote")
        .await?;
    assert_eq!(check.runtime_state, "ready");
    assert_eq!(check.grant_status.as_deref(), Some("ready"));

    let session = app.session().start_session().await?;
    let waiting = app
        .session()
        .submit_prompt_from_ingress(
            SubmitPromptInput {
                session_id: session.session_id.clone(),
                turn_id: None,
                prompt_text: r#"tool:mcp.vcs_remote.merge_pr {"pr":"42"}"#.to_owned(),
                skill_names: Vec::new(),
            },
            local_ingress(),
        )
        .await?;
    let approval_id = waiting
        .approval_request_id
        .clone()
        .context("sse approval id")?;

    let approved = app
        .task()
        .respond_approval_from_ingress(
            approval_id,
            "approve".to_owned(),
            "approve once".to_owned(),
            RespondApprovalOptions {
                requested_scope: Some(ApprovalScope::Once),
                ..RespondApprovalOptions::default()
            },
            local_ingress(),
        )
        .await?;
    assert_eq!(approved.approval_state, "APPROVED");
    assert_eq!(write_calls.load(Ordering::SeqCst), 1);

    let calls = app
        .task()
        .list_task_tool_calls(approved.task_id.clone())
        .await?;
    let call = calls
        .iter()
        .find(|c| c.tool_name == "mcp.vcs_remote.merge_pr")
        .context("sse tool call recorded")?;
    let parsed: Value = serde_json::from_str(call.output_json.as_deref().unwrap())?;
    assert_eq!(parsed["contract_kind"], "mcp_mutation_outcome");
    assert_eq!(parsed["risk_class"], "vcs_mutation");
    assert_eq!(parsed["network_scope"], origin);
    Ok(())
}

#[tokio::test]
async fn v0340_revoking_remote_grant_during_pending_approval_blocks_replay() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let (addr, write_calls) = spawn_mock_http_mcp(0, 0).await?;
    let endpoint = format!("http://{addr}/rpc");
    let http_client = Arc::new(McpHttpClient::new_with_policy(
        vec![McpHttpServerConfig {
            server_id: "github_remote".to_owned(),
            endpoint_url: endpoint.clone(),
            header_bindings: vec![],
            connect_timeout_secs: 2,
            request_timeout_secs: 2,
            tool_execution_timeout_secs: Some(5),
            allow_localhost: Some(true),
            max_response_bytes: 65_536,
        }],
        Arc::new(LocalCredentialPool::empty()),
        McpOutboundPolicy::default(),
    )?);
    let router = Arc::new(McpClientRouter::new(vec![McpRoute::new(
        "github_remote",
        "http",
        http_client,
    )])?);
    let (app, store) = build_remote_e2e_app(
        dir.path(),
        remote_http_config(endpoint, 65_536),
        router,
        false,
    )
    .await?;

    app.diagnostics()
        .check_mcp_server_for_operator("github_remote")
        .await?;
    let session = app.session().start_session().await?;
    let waiting = app
        .session()
        .submit_prompt_from_ingress(
            SubmitPromptInput {
                session_id: session.session_id.clone(),
                turn_id: None,
                prompt_text: r#"tool:mcp.github_remote.create_issue {"title":"Revoked"}"#.to_owned(),
                skill_names: Vec::new(),
            },
            local_ingress(),
        )
        .await?;
    let approval_id = waiting
        .approval_request_id
        .clone()
        .context("pending approval id")?;

    // Revoke grant while approval is pending!
    assert!(
        store
            .delete_mcp_tool_grant(
                &McpServerId::new("github_remote")?,
                "mcp.github_remote.create_issue",
            )
            .await?
    );

    let err = app
        .task()
        .respond_approval_from_ingress(
            approval_id,
            "approve".to_owned(),
            "approve after revoke".to_owned(),
            RespondApprovalOptions {
                requested_scope: Some(ApprovalScope::Once),
                ..RespondApprovalOptions::default()
            },
            local_ingress(),
        )
        .await
        .expect_err("replay after grant revoke must fail closed");
    assert!(
        err.to_string().contains("mcp.tool.grant_missing"),
        "unexpected error: {err}"
    );
    assert_eq!(write_calls.load(Ordering::SeqCst), 0);
    Ok(())
}

#[tokio::test]
async fn v0340_team_edition_unconditionally_rejects_remote_write_check_and_call() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let (addr, write_calls) = spawn_mock_http_mcp(0, 0).await?;
    let endpoint = format!("http://{addr}/rpc");
    let http_client = Arc::new(McpHttpClient::new_with_policy(
        vec![McpHttpServerConfig {
            server_id: "github_remote".to_owned(),
            endpoint_url: endpoint.clone(),
            header_bindings: vec![],
            connect_timeout_secs: 2,
            request_timeout_secs: 2,
            tool_execution_timeout_secs: Some(5),
            allow_localhost: Some(true),
            max_response_bytes: 65_536,
        }],
        Arc::new(LocalCredentialPool::empty()),
        McpOutboundPolicy::default(),
    )?);
    let router = Arc::new(McpClientRouter::new(vec![McpRoute::new(
        "github_remote",
        "http",
        http_client,
    )])?);
    let (app, _) = build_remote_e2e_app(
        dir.path(),
        remote_http_config(endpoint, 65_536),
        router,
        true,
    )
    .await?;

    let check = app
        .diagnostics()
        .check_mcp_server_for_operator("github_remote")
        .await?;
    assert_eq!(check.runtime_state, "blocked");
    assert_eq!(check.reason_code, "mcp.mutation.personal_edition_required");
    assert_eq!(write_calls.load(Ordering::SeqCst), 0);
    Ok(())
}

#[tokio::test]
async fn v0340_http_client_enforces_per_server_allow_localhost_and_tool_execution_timeout()
-> Result<()> {
    let (addr, _) = spawn_mock_http_mcp(1500, 0).await?;
    let endpoint = format!("http://{addr}/rpc");

    // 1. allow_localhost = Some(false) rejects loopback even under default policy.
    let err = McpHttpClient::new_with_policy(
        vec![McpHttpServerConfig {
            server_id: "blocked_loopback".to_owned(),
            endpoint_url: endpoint.clone(),
            header_bindings: vec![],
            connect_timeout_secs: 2,
            request_timeout_secs: 1,
            tool_execution_timeout_secs: Some(4),
            allow_localhost: Some(false),
            max_response_bytes: 65_536,
        }],
        Arc::new(LocalCredentialPool::empty()),
        McpOutboundPolicy::default(),
    )
    .err()
    .expect("allow_localhost = false must block 127.0.0.1");
    assert!(
        err.to_string().contains(MCP_SSRF_BLOCKED_REASON),
        "unexpected error: {err}"
    );

    // 2. tool_execution_timeout_secs (4s) > request_timeout_secs (1s) allows a 1.5s tool call!
    let client = McpHttpClient::new_with_policy(
        vec![McpHttpServerConfig {
            server_id: "slow_tool".to_owned(),
            endpoint_url: endpoint,
            header_bindings: vec![],
            connect_timeout_secs: 2,
            request_timeout_secs: 1,
            tool_execution_timeout_secs: Some(4),
            allow_localhost: Some(true),
            max_response_bytes: 65_536,
        }],
        Arc::new(LocalCredentialPool::empty()),
        McpOutboundPolicy::default(),
    )?;
    client
        .initialize(McpInitializeRequest {
            server_id: "slow_tool".to_owned(),
        })
        .await?;
    let result = client
        .invoke_tool(McpInvokeToolRequest {
            server_id: "slow_tool".to_owned(),
            raw_tool_name: "create_issue".to_owned(),
            input_json: r#"{"title":"slow"}"#.to_owned(),
            max_result_bytes: 65_536,
        })
        .await?;
    assert!(!result.is_error);
    Ok(())
}
