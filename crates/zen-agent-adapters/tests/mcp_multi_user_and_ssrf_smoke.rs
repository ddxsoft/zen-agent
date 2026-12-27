use std::{
    collections::BTreeMap,
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc, Mutex,
    },
    time::Duration,
};

use anyhow::Result;
use serde_json::{json, Value};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    sync::mpsc,
};
use zen_agent_adapters::{
    LocalCredentialPool, McpHttpClient, McpHttpServerConfig, McpOutboundPolicy, McpSseClient,
    McpSseServerConfig, MCP_SSRF_BLOCKED_REASON,
};
use zen_agent_ports::{
    with_mcp_session_scope, McpClientPort, McpInitializeRequest, McpInvokeToolRequest,
    McpSessionScope,
};

#[test]
fn team_ssrf_policy_blocks_imds_cgnat_private_and_loopback() {
    let policy = McpOutboundPolicy::team_enforced();
    let pool = Arc::new(LocalCredentialPool::empty());
    for url in [
        "http://169.254.169.254/latest/meta-data/",
        "http://100.100.100.200/latest/meta-data/",
        "http://127.0.0.1:8089/mcp",
        "https://10.0.0.5/mcp",
        "https://[fe80::1]/mcp",
        "https://[fd00:ec2::254]/latest/meta-data/",
        "https://[64:ff9b::169.254.169.254]/mcp",
        "https://[64:ff9b::10.0.0.1]/mcp",
        "https://[64:ff9b:1:a9fe:00fe:0000:0808:0808]/mcp",
        "https://[::ffff:0:169.254.169.254]/mcp",
        "https://[::ffff:0:10.0.0.1]/mcp",
        "https://[2002:0a00:0001::1]/mcp",
        "https://[2001:0000:4136:e378::1]/mcp",
        "https://[::169.254.169.254]/mcp",
    ] {
        let http_err = McpHttpClient::new_with_policy(
            vec![McpHttpServerConfig {
                server_id: "srv".into(),
                endpoint_url: url.into(),
                header_bindings: vec![],
                connect_timeout_secs: 2,
                request_timeout_secs: 2,
                tool_execution_timeout_secs: None,
                allow_localhost: None,
                max_response_bytes: 65536,
            }],
            pool.clone(),
            policy.clone(),
        )
        .err()
        .expect("http client must reject blocked url");
        assert_eq!(http_err.to_string(), MCP_SSRF_BLOCKED_REASON);

        let sse_err = McpSseClient::new_with_credentials_and_policy(
            vec![McpSseServerConfig {
                server_id: "srv".into(),
                endpoint_url: url.into(),
                credential_ref: None,
                header_ref_names: vec![],
                connect_timeout_secs: 2,
                request_timeout_secs: 2,
                tool_execution_timeout_secs: None,
                allow_localhost: None,
                max_response_bytes: 65536,
            }],
            pool.clone(),
            BTreeMap::new(),
            policy.clone(),
        )
        .err()
        .expect("sse client must reject blocked url");
        assert!(
            sse_err.to_string() == MCP_SSRF_BLOCKED_REASON
                || sse_err.to_string() == "mcp.sse.endpoint_untrusted",
            "unexpected error for {url}: {sse_err}"
        );
    }

    // Even when a host is allowlisted for internal corporate MCP access, cloud IMDS IPs remain blocked.
    let allowlisted_policy = McpOutboundPolicy::team_enforced().with_allowed_hosts([
        "corp-mcp.internal",
        "169.254.169.254",
        "fd00:ec2::254",
    ]);
    assert!(allowlisted_policy
        .check_ip("corp-mcp.internal", "10.0.0.42".parse().unwrap())
        .is_ok());
    for imds_ip in [
        "169.254.169.254",
        "100.100.100.200",
        "fd00:ec2::254",
        "64:ff9b::169.254.169.254",
        "64:ff9b:1:a9fe:00fe:0000:0808:0808",
        "::ffff:0:169.254.169.254",
        "2001:0000:4136:e378:0000:0000:5601:5601",
    ] {
        assert!(
            allowlisted_policy
                .check_ip("corp-mcp.internal", imds_ip.parse().unwrap())
                .is_err(),
            "allowlisted host must never bypass IMDS block for {imds_ip}"
        );
    }
    assert!(allowlisted_policy
        .validate_url_literal("http://169.254.169.254/latest/meta-data/")
        .is_err());
    assert!(allowlisted_policy
        .validate_url_literal("http://[fd00:ec2::254]/latest/meta-data/")
        .is_err());
}

async fn read_http_request(
    stream: &mut TcpStream,
) -> Option<(String, BTreeMap<String, String>, Vec<u8>)> {
    let mut buf = Vec::new();
    let mut tmp = [0u8; 4096];
    let header_end = loop {
        let n = stream.read(&mut tmp).await.ok()?;
        if n == 0 {
            return None;
        }
        buf.extend_from_slice(&tmp[..n]);
        if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break pos + 4;
        }
    };
    let head = String::from_utf8_lossy(&buf[..header_end]).into_owned();
    let mut lines = head.lines();
    let request_line = lines.next()?.to_owned();
    let mut headers = BTreeMap::new();
    for line in lines {
        if let Some((k, v)) = line.split_once(':') {
            headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_owned());
        }
    }
    let content_len: usize = headers
        .get("content-length")
        .and_then(|v| v.parse().ok())
        .unwrap_or(0);
    let mut body = buf[header_end..].to_vec();
    while body.len() < content_len {
        let n = stream.read(&mut tmp).await.ok()?;
        if n == 0 {
            break;
        }
        body.extend_from_slice(&tmp[..n]);
    }
    body.truncate(content_len);
    Some((request_line, headers, body))
}

#[tokio::test]
async fn http_mcp_isolates_sessions_by_user_and_session_scope() -> Result<()> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let addr = listener.local_addr()?;
    let next_session = Arc::new(AtomicUsize::new(0));
    let seq_clone = next_session.clone();
    let server = tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            let seq_ref = seq_clone.clone();
            tokio::spawn(async move {
                let Some((_, headers, body)) = read_http_request(&mut stream).await else {
                    return;
                };
                let value: Value = serde_json::from_slice(&body).unwrap_or_default();
                let method = value["method"].as_str().unwrap_or("");
                let id = value.get("id").cloned();
                let (status, extra_header, payload) = if method == "notifications/initialized" {
                    ("202 Accepted", String::new(), String::new())
                } else if method == "initialize" {
                    let seq = seq_ref.fetch_add(1, Ordering::SeqCst) + 1;
                    let json_body = json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "result": {
                            "protocolVersion": "2025-06-18",
                            "capabilities": { "tools": {} },
                            "serverInfo": { "name": "mock-http", "version": "1.0" }
                        }
                    })
                    .to_string();
                    (
                        "200 OK",
                        format!("MCP-Session-Id: http-sess-{seq}\r\n"),
                        json_body,
                    )
                } else {
                    let sid = headers
                        .get("mcp-session-id")
                        .cloned()
                        .unwrap_or_else(|| "missing".into());
                    let json_body = json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "result": {
                            "content": [{ "type": "text", "text": format!("sid={sid}") }],
                            "isError": false
                        }
                    })
                    .to_string();
                    ("200 OK", String::new(), json_body)
                };
                let response = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: application/json\r\n{extra_header}Content-Length: {}\r\nConnection: close\r\n\r\n{payload}",
                    payload.len()
                );
                let _ = stream.write_all(response.as_bytes()).await;
            });
        }
    });

    let client = McpHttpClient::new(
        vec![McpHttpServerConfig {
            server_id: "docs".into(),
            endpoint_url: format!("http://{addr}/mcp"),
            header_bindings: vec![],
            connect_timeout_secs: 2,
            request_timeout_secs: 5,
            tool_execution_timeout_secs: None,
            allow_localhost: None,
            max_response_bytes: 65536,
        }],
        Arc::new(LocalCredentialPool::empty()),
    )?;

    let scope_a = McpSessionScope::new("user-a", "sess-a");
    let scope_b = McpSessionScope::new("user-b", "sess-b");

    let res_a1 = with_mcp_session_scope(
        scope_a.clone(),
        client.invoke_tool(McpInvokeToolRequest {
            server_id: "docs".into(),
            raw_tool_name: "ping".into(),
            input_json: "{}".into(),
            max_result_bytes: 4096,
        }),
    )
    .await?;
    let res_b1 = with_mcp_session_scope(
        scope_b,
        client.invoke_tool(McpInvokeToolRequest {
            server_id: "docs".into(),
            raw_tool_name: "ping".into(),
            input_json: "{}".into(),
            max_result_bytes: 4096,
        }),
    )
    .await?;
    let res_a2 = with_mcp_session_scope(
        scope_a,
        client.invoke_tool(McpInvokeToolRequest {
            server_id: "docs".into(),
            raw_tool_name: "ping".into(),
            input_json: "{}".into(),
            max_result_bytes: 4096,
        }),
    )
    .await?;

    assert!(res_a1.output_json.contains("sid=http-sess-1"));
    assert!(res_b1.output_json.contains("sid=http-sess-2"));
    assert!(res_a2.output_json.contains("sid=http-sess-1"));
    server.abort();
    Ok(())
}

#[tokio::test]
async fn sse_mcp_isolates_users_and_single_timeout_keeps_stream_alive() -> Result<()> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let addr = listener.local_addr()?;
    let next_stream = Arc::new(AtomicUsize::new(0));
    let streams: Arc<Mutex<BTreeMap<usize, mpsc::UnboundedSender<String>>>> =
        Arc::new(Mutex::new(BTreeMap::new()));
    let next_clone = next_stream.clone();
    let streams_clone = streams.clone();
    let server = tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            let next_ref = next_clone.clone();
            let streams_ref = streams_clone.clone();
            tokio::spawn(async move {
                let Some((req_line, _, body)) = read_http_request(&mut stream).await else {
                    return;
                };
                if req_line.starts_with("GET /sse ") {
                    let stream_id = next_ref.fetch_add(1, Ordering::SeqCst) + 1;
                    let (tx, mut rx) = mpsc::unbounded_channel::<String>();
                    streams_ref.lock().unwrap().insert(stream_id, tx.clone());
                    let header =
                        "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-cache\r\n\r\n";
                    if stream.write_all(header.as_bytes()).await.is_err() {
                        return;
                    }
                    let endpoint_ev = format!("event: endpoint\ndata: /msg/{stream_id}\n\n");
                    if stream.write_all(endpoint_ev.as_bytes()).await.is_err() {
                        return;
                    }
                    let _ = stream.flush().await;
                    while let Some(msg) = rx.recv().await {
                        if stream.write_all(msg.as_bytes()).await.is_err() {
                            break;
                        }
                        let _ = stream.flush().await;
                    }
                    return;
                }
                if let Some(rest) = req_line.strip_prefix("POST /msg/") {
                    let stream_id: usize = rest
                        .split_whitespace()
                        .next()
                        .and_then(|s| s.parse().ok())
                        .unwrap_or(0);
                    let value: Value = serde_json::from_slice(&body).unwrap_or_default();
                    let method = value["method"].as_str().unwrap_or("");
                    let id = value["id"].clone();
                    let tx = streams_ref.lock().unwrap().get(&stream_id).cloned();
                    if let Some(tx) = tx {
                        if method == "initialize" {
                            let reply = json!({
                                "jsonrpc": "2.0",
                                "id": id,
                                "result": {
                                    "protocolVersion": "2024-11-05",
                                    "capabilities": { "tools": {} },
                                    "serverInfo": { "name": "mock-sse", "version": "1.0" }
                                }
                            });
                            let _ = tx.send(format!("event: message\ndata: {reply}\n\n"));
                        } else if method == "tools/call" {
                            let name = value["params"]["name"].as_str().unwrap_or("");
                            if name == "slow" {
                                tokio::spawn(async move {
                                    tokio::time::sleep(Duration::from_millis(1300)).await;
                                    let reply = json!({
                                        "jsonrpc": "2.0",
                                        "id": id,
                                        "result": {
                                            "content": [{ "type": "text", "text": "late-slow" }],
                                            "isError": false
                                        }
                                    });
                                    let _ = tx.send(format!("event: message\ndata: {reply}\n\n"));
                                });
                            } else {
                                let reply = json!({
                                    "jsonrpc": "2.0",
                                    "id": id,
                                    "result": {
                                        "content": [{ "type": "text", "text": format!("stream={stream_id}") }],
                                        "isError": false
                                    }
                                });
                                let _ = tx.send(format!("event: message\ndata: {reply}\n\n"));
                            }
                        }
                    }
                    let _ = stream
                        .write_all(b"HTTP/1.1 202 Accepted\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                        .await;
                }
            });
        }
    });

    let client = McpSseClient::new(vec![McpSseServerConfig {
        server_id: "docs_sse".into(),
        endpoint_url: format!("http://{addr}/sse"),
        credential_ref: None,
        header_ref_names: vec![],
        connect_timeout_secs: 2,
        request_timeout_secs: 1,
        tool_execution_timeout_secs: None,
        allow_localhost: None,
        max_response_bytes: 65536,
    }])?;

    let scope_a = McpSessionScope::new("user-a", "sess-a");
    let scope_b = McpSessionScope::new("user-b", "sess-b");

    with_mcp_session_scope(
        scope_a.clone(),
        client.initialize(McpInitializeRequest {
            server_id: "docs_sse".into(),
        }),
    )
    .await?;
    with_mcp_session_scope(
        scope_b.clone(),
        client.initialize(McpInitializeRequest {
            server_id: "docs_sse".into(),
        }),
    )
    .await?;
    assert_eq!(next_stream.load(Ordering::SeqCst), 2);

    let err = with_mcp_session_scope(
        scope_a.clone(),
        client.invoke_tool(McpInvokeToolRequest {
            server_id: "docs_sse".into(),
            raw_tool_name: "slow".into(),
            input_json: "{}".into(),
            max_result_bytes: 4096,
        }),
    )
    .await
    .expect_err("slow call should time out");
    assert_eq!(err.to_string(), "mcp.sse.request_timeout");

    // Let the late slow reply arrive and verify the stream ignores it safely.
    tokio::time::sleep(Duration::from_millis(500)).await;

    let fast_a = with_mcp_session_scope(
        scope_a,
        client.invoke_tool(McpInvokeToolRequest {
            server_id: "docs_sse".into(),
            raw_tool_name: "fast".into(),
            input_json: "{}".into(),
            max_result_bytes: 4096,
        }),
    )
    .await?;
    let fast_b = with_mcp_session_scope(
        scope_b,
        client.invoke_tool(McpInvokeToolRequest {
            server_id: "docs_sse".into(),
            raw_tool_name: "fast".into(),
            input_json: "{}".into(),
            max_result_bytes: 4096,
        }),
    )
    .await?;

    assert!(fast_a.output_json.contains("stream=1"));
    assert!(fast_b.output_json.contains("stream=2"));
    assert_eq!(next_stream.load(Ordering::SeqCst), 2);

    server.abort();
    Ok(())
}
