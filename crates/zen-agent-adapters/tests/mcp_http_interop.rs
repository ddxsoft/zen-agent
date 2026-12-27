use anyhow::{anyhow, Result};
use serde_json::{json, Value};
use std::{
    collections::BTreeSet,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    task::JoinHandle,
};
use zen_agent_adapters::{LocalCredentialPool, McpHttpClient, McpHttpServerConfig};
use zen_agent_ports::{
    McpClientPort, McpInitializeRequest, McpInvokeToolRequest, McpListResourcesRequest,
    McpListToolsRequest,
};

#[derive(Clone, Copy)]
enum Mode {
    Json,
    Sse,
    RepeatedCursor,
    WrongId,
    InvalidVersion,
    Slow,
    Oversized,
    FloatPayload,
    LegacyVersion,
    SlowNotification,
}
struct Fixture {
    url: String,
    methods: Arc<Mutex<Vec<String>>>,
    task: JoinHandle<()>,
}
impl Drop for Fixture {
    fn drop(&mut self) {
        self.task.abort();
    }
}
impl Fixture {
    async fn spawn(mode: Mode) -> Result<Self> {
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let url = format!("http://{}/mcp", listener.local_addr()?);
        let methods = Arc::new(Mutex::new(vec![]));
        let captured = methods.clone();
        let initialized = Arc::new(AtomicBool::new(false));
        let ids = Arc::new(Mutex::new(BTreeSet::new()));
        let task = tokio::spawn(async move {
            while let Ok((mut socket, _)) = listener.accept().await {
                let methods = captured.clone();
                let initialized = initialized.clone();
                let ids = ids.clone();
                tokio::spawn(async move {
                    let Ok((headers, body)) = read_request(&mut socket).await else {
                        return;
                    };
                    let lower = headers.to_ascii_lowercase();
                    if headers.starts_with("DELETE ") {
                        methods.lock().unwrap().push("DELETE".into());
                        let _=socket.write_all(b"HTTP/1.1 405 Method Not Allowed\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").await;
                        return;
                    }
                    let method = body["method"].as_str().unwrap_or("").to_owned();
                    methods.lock().unwrap().push(method.clone());
                    let mut valid = lower.contains("accept: application/json, text/event-stream")
                        && body["jsonrpc"] == "2.0";
                    if method == "initialize" {
                        valid &= body["params"]["protocolVersion"] == "2025-06-18"
                            && body["params"]["capabilities"] == json!({})
                            && body["params"]["clientInfo"]["name"] == "zen-agent";
                    } else {
                        valid &= lower.contains("mcp-session-id: fixture-session")
                            && lower.contains(if matches!(mode, Mode::LegacyVersion) {
                                "mcp-protocol-version: 2024-11-05"
                            } else {
                                "mcp-protocol-version: 2025-06-18"
                            });
                    }
                    if method == "notifications/initialized" {
                        if matches!(mode, Mode::SlowNotification) {
                            tokio::time::sleep(Duration::from_millis(400)).await;
                        }
                        valid &= body.get("id").is_none();
                        if valid {
                            initialized.store(true, Ordering::SeqCst);
                        }
                        let _=socket.write_all(if valid { b"HTTP/1.1 202 Accepted\r\nContent-Length: 0\r\nConnection: close\r\n\r\n" } else { b"HTTP/1.1 400 Bad Request\r\nContent-Length: 0\r\nConnection: close\r\n\r\n" }).await;
                        return;
                    }
                    let id = body["id"].as_u64().unwrap_or(0);
                    valid &= id != 0 && ids.lock().unwrap().insert(id);
                    if method != "initialize" {
                        valid &= initialized.load(Ordering::SeqCst);
                    }
                    if !valid {
                        let _=socket.write_all(b"HTTP/1.1 400 Bad Request\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").await;
                        return;
                    }
                    if method == "tools/list" && matches!(mode, Mode::Slow) {
                        tokio::time::sleep(Duration::from_millis(1200)).await;
                    }
                    if method == "tools/list" && matches!(mode, Mode::Oversized) {
                        let _=socket.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nConnection: close\r\n\r\n").await;
                        let _ = socket.write_all(&vec![b'x'; 1024]).await;
                        tokio::time::sleep(Duration::from_secs(5)).await;
                        return;
                    }
                    let result = if method == "initialize" {
                        json!({"protocolVersion":if matches!(mode,Mode::InvalidVersion){"2099-01-01"}else if matches!(mode,Mode::LegacyVersion){"2024-11-05"}else{"2025-06-18"},"serverInfo":{"name":"fixture","version":"1"},"capabilities":{"tools":{}}})
                    } else if method == "tools/list" {
                        let second = body["params"].get("cursor").is_some();
                        let tool = json!({"name":if second{"second"}else{"first"},"inputSchema":{"type":"object"},"annotations":{"readOnlyHint":true}});
                        if !second || matches!(mode, Mode::RepeatedCursor) {
                            json!({"tools":[tool],"nextCursor":"page-2"})
                        } else {
                            json!({"tools":[tool]})
                        }
                    } else if method == "tools/call" && matches!(mode, Mode::FloatPayload) {
                        json!({"structuredContent":{"value":0.9741978540146911_f64},
                            "content":[{"type":"text","text":"{\"value\":0.9741978540146911}"}],"isError":false})
                    } else {
                        json!({})
                    };
                    let response=json!({"jsonrpc":"2.0","id":if matches!(mode,Mode::WrongId)&&method=="tools/list"{id+100}else{id},"result":result}).to_string();
                    let sse = matches!(mode, Mode::Sse) && method == "tools/list";
                    let body = if sse {
                        format!(": heartbeat\r\n\r\nevent: message\r\ndata: {response}\r\n\r\n")
                    } else {
                        response
                    };
                    let reply=format!("HTTP/1.1 200 OK\r\nContent-Type: {}\r\nMCP-Session-Id: fixture-session\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",if sse{"text/event-stream"}else{"application/json"},body.len());
                    let _ = socket.write_all(reply.as_bytes()).await;
                    for chunk in body.as_bytes().chunks(7) {
                        if socket.write_all(chunk).await.is_err() {
                            break;
                        }
                        tokio::task::yield_now().await;
                    }
                });
            }
        });
        Ok(Self { url, methods, task })
    }
    fn config(&self, id: &str, timeout: u64, bound: u64) -> McpHttpServerConfig {
        McpHttpServerConfig {
            server_id: id.into(),
            endpoint_url: self.url.clone(),
            header_bindings: vec![],
            connect_timeout_secs: timeout,
            request_timeout_secs: timeout,
            tool_execution_timeout_secs: None,
            allow_localhost: None,
            max_response_bytes: bound,
        }
    }
    fn client(&self) -> Result<McpHttpClient> {
        McpHttpClient::new(
            vec![self.config("docs", 3, 65536)],
            Arc::new(LocalCredentialPool::empty()),
        )
    }
}
async fn read_request(socket: &mut TcpStream) -> Result<(String, Value)> {
    let mut bytes = vec![];
    let mut chunk = [0u8; 1024];
    loop {
        let n = socket.read(&mut chunk).await?;
        if n == 0 {
            return Err(anyhow!("closed"));
        }
        bytes.extend_from_slice(&chunk[..n]);
        if let Some(end) = bytes.windows(4).position(|x| x == b"\r\n\r\n") {
            let headers = std::str::from_utf8(&bytes[..end])?;
            let len = headers
                .lines()
                .find_map(|line| {
                    let (k, v) = line.split_once(':')?;
                    k.eq_ignore_ascii_case("content-length")
                        .then(|| v.trim().parse::<usize>().unwrap())
                })
                .unwrap_or(0);
            if bytes.len() < end + 4 + len {
                continue;
            }
            return Ok((
                headers.to_owned(),
                if len == 0 {
                    Value::Null
                } else {
                    serde_json::from_slice(&bytes[end + 4..end + 4 + len])?
                },
            ));
        }
    }
}
#[tokio::test]
async fn cancelled_initialize_never_admits_tools_and_can_reconnect() -> Result<()> {
    let fixture = Fixture::spawn(Mode::SlowNotification).await?;
    let client = fixture.client()?;
    assert!(tokio::time::timeout(
        Duration::from_millis(100),
        client.initialize(McpInitializeRequest {
            server_id: "docs".into()
        })
    )
    .await
    .is_err());
    assert!(client
        .list_tools(McpListToolsRequest {
            server_id: "docs".into()
        })
        .await
        .is_err());
    assert_eq!(
        client
            .initialize(McpInitializeRequest {
                server_id: "docs".into()
            })
            .await?
            .state,
        "ready"
    );
    Ok(())
}

#[tokio::test]
async fn strict_http_handshake_session_headers_capabilities_paging_and_close() -> Result<()> {
    for mode in [Mode::Json, Mode::Sse] {
        let fixture = Fixture::spawn(mode).await?;
        let client = fixture.client()?;
        client
            .initialize(McpInitializeRequest {
                server_id: "docs".into(),
            })
            .await?;
        assert!(client
            .list_resources(McpListResourcesRequest {
                server_id: "docs".into()
            })
            .await?
            .is_empty());
        let tools = client
            .list_tools(McpListToolsRequest {
                server_id: "docs".into(),
            })
            .await?;
        assert_eq!(
            tools.iter().map(|x| x.name.as_str()).collect::<Vec<_>>(),
            vec!["first", "second"]
        );
        client.close("docs").await?;
        assert_eq!(
            fixture.methods.lock().unwrap().as_slice(),
            [
                "initialize",
                "notifications/initialized",
                "tools/list",
                "tools/list",
                "DELETE"
            ]
        );
    }
    Ok(())
}
#[tokio::test]
async fn rejects_repeated_cursor_wrong_id_and_unknown_protocol() -> Result<()> {
    for mode in [Mode::RepeatedCursor, Mode::WrongId, Mode::InvalidVersion] {
        let fixture = Fixture::spawn(mode).await?;
        let client = fixture.client()?;
        let initialized = client
            .initialize(McpInitializeRequest {
                server_id: "docs".into(),
            })
            .await;
        if matches!(mode, Mode::InvalidVersion) {
            assert!(initialized.is_err());
        } else {
            initialized?;
            assert!(client
                .list_tools(McpListToolsRequest {
                    server_id: "docs".into()
                })
                .await
                .is_err());
        }
    }
    Ok(())
}
#[tokio::test]
async fn server_timeouts_are_independent_and_body_limit_precedes_eof() -> Result<()> {
    let fixture = Fixture::spawn(Mode::Slow).await?;
    let client = McpHttpClient::new(
        vec![
            fixture.config("fast", 1, 65536),
            fixture.config("slow", 3, 65536),
        ],
        Arc::new(LocalCredentialPool::empty()),
    )?;
    client
        .initialize(McpInitializeRequest {
            server_id: "slow".into(),
        })
        .await?;
    assert_eq!(
        client
            .list_tools(McpListToolsRequest {
                server_id: "slow".into()
            })
            .await?
            .len(),
        2
    );
    let fixture = Fixture::spawn(Mode::Oversized).await?;
    let client = McpHttpClient::new(
        vec![fixture.config("docs", 3, 256)],
        Arc::new(LocalCredentialPool::empty()),
    )?;
    client
        .initialize(McpInitializeRequest {
            server_id: "docs".into(),
        })
        .await?;
    let result = tokio::time::timeout(
        Duration::from_millis(500),
        client.list_tools(McpListToolsRequest {
            server_id: "docs".into(),
        }),
    )
    .await;
    assert!(result
        .expect("must reject a chunk over the limit before EOF")
        .is_err());
    Ok(())
}

#[tokio::test]
async fn structured_float_survives_http_forwarding_without_changing_text_copy() -> Result<()> {
    let fixture = Fixture::spawn(Mode::FloatPayload).await?;
    let client = fixture.client()?;
    client
        .initialize(McpInitializeRequest {
            server_id: "docs".into(),
        })
        .await?;
    let result = client
        .invoke_tool(McpInvokeToolRequest {
            server_id: "docs".into(),
            raw_tool_name: "first".into(),
            input_json: "{}".into(),
            max_result_bytes: 65536,
        })
        .await?;
    let forwarded: Value = serde_json::from_str(&result.output_json)?;
    assert_eq!(
        forwarded["structuredContent"]["value"]
            .as_f64()
            .unwrap()
            .to_bits(),
        0.9741978540146911_f64.to_bits()
    );
    let text: Value = serde_json::from_str(forwarded["content"][0]["text"].as_str().unwrap())?;
    assert_eq!(forwarded["structuredContent"], text);
    Ok(())
}

#[tokio::test]
async fn connection_status_reports_selected_protocol_including_legacy_negotiation() -> Result<()> {
    for (mode, selected) in [
        (Mode::Json, "2025-06-18"),
        (Mode::LegacyVersion, "2024-11-05"),
    ] {
        let fixture = Fixture::spawn(mode).await?;
        let client = fixture.client()?;
        let status = client
            .initialize(McpInitializeRequest {
                server_id: "docs".into(),
            })
            .await?;
        assert!(
            status.message.contains(selected),
            "selected protocol missing from connection diagnostics"
        );
    }
    Ok(())
}
