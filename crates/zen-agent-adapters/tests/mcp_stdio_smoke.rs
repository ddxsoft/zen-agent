use anyhow::Result;

#[test]
fn stdio_reply_accepts_notifications_before_correlated_response() -> Result<()> {
    let mut framing = zen_agent_adapters::McpStdioFraming::new();
    let request = framing.request("initialize", serde_json::json!({}))?;
    let payload = b"{\"jsonrpc\":\"2.0\",\"method\":\"notifications/message\",\"params\":{}}\n{\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{\"ok\":true}}\n";
    assert_eq!(framing.decode_reply(&request, payload)?["ok"], true);
    Ok(())
}
use zen_agent_adapters::{
    mcp_stdio_command_args_for_test, FakeMcpResourceContent, FakeMcpToolOutput, McpStdioClient,
    McpStdioFraming, McpStdioServerConfig,
};
use zen_agent_domain::{
    ManagedRuntimeKind, ManagedRuntimeReasonCode, McpConnectionState, RuntimeResolutionEvidence,
    RuntimeResolutionSource, RuntimeResolutionState, RuntimeSideEffectMode,
};
use zen_agent_ports::{
    McpClientPort, McpInitializeRequest, McpInvokeToolRequest, McpListResourcesRequest,
    McpListToolsRequest, McpReadResourceRequest, McpResourceDescriptor, McpToolDescriptor,
    MCP_STDIO_SESSION_CONTEXT_REQUIRED,
};

fn stdio_config(server_id: &str) -> McpStdioServerConfig {
    McpStdioServerConfig {
        server_id: server_id.to_owned(),
        command: "must-not-run".to_owned(),
        args: Vec::new(),
        working_dir: None,
        timeout_secs: 1,
        runtime_kind: None,
        script_entrypoint: None,
        runtime_resolution: None,
        env_keys: Vec::new(),
    }
}

#[tokio::test]
async fn mcp_stdio_client_reports_not_started_without_a_contextful_session() -> Result<()> {
    let client = McpStdioClient::new(vec![stdio_config("docs")]);

    let status = client.connection_status("docs").await?;

    assert_eq!(status.server_id, "docs");
    assert_eq!(status.state, McpConnectionState::NotStarted.as_str());
    Ok(())
}

#[tokio::test]
async fn mcp_stdio_client_blocks_unknown_server() -> Result<()> {
    let client = McpStdioClient::new(Vec::new());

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
async fn context_free_stdio_operations_require_process_session_context() -> Result<()> {
    let client = McpStdioClient::new(vec![stdio_config("docs")]);

    let initialize = client
        .initialize(McpInitializeRequest {
            server_id: "docs".to_owned(),
        })
        .await
        .unwrap_err();
    let list_tools = client
        .list_tools(McpListToolsRequest {
            server_id: "docs".to_owned(),
        })
        .await
        .unwrap_err();
    let list_resources = client
        .list_resources(McpListResourcesRequest {
            server_id: "docs".to_owned(),
        })
        .await
        .unwrap_err();
    let read = client
        .read_resource(McpReadResourceRequest {
            server_id: "docs".to_owned(),
            resource_uri: "fixture://readme".to_owned(),
            max_result_bytes: 1024,
        })
        .await
        .unwrap_err();
    let invoke = client
        .invoke_tool(McpInvokeToolRequest {
            server_id: "docs".to_owned(),
            raw_tool_name: "search".to_owned(),
            input_json: "{}".to_owned(),
            max_result_bytes: 1024,
        })
        .await
        .unwrap_err();
    let close = client.close("docs").await.unwrap_err();

    for error in [initialize, list_tools, list_resources, read, invoke, close] {
        assert_eq!(error.to_string(), MCP_STDIO_SESSION_CONTEXT_REQUIRED);
    }
    assert_eq!(client.connection_status("docs").await?.state, "not_started");
    Ok(())
}

#[test]
fn mcp_stdio_messages_are_newline_delimited_json_rpc() -> Result<()> {
    let message = zen_agent_adapters::encode_mcp_stdio_message(
        &serde_json::json!({"jsonrpc":"2.0","id":1,"method":"initialize"}),
    )?;

    assert_eq!(message.last(), Some(&b'\n'));
    assert!(!message
        .windows(b"Content-Length".len())
        .any(|window| window == b"Content-Length"));
    assert_eq!(
        zen_agent_adapters::decode_mcp_stdio_message(&message)?["method"],
        "initialize"
    );
    Ok(())
}

#[test]
fn mcp_stdio_rejects_oversized_messages() {
    let body = "x".repeat(128 * 1024 + 1);
    let message = format!("{{\"text\":\"{body}\"}}\n").into_bytes();

    let error = zen_agent_adapters::decode_mcp_stdio_message(&message)
        .expect_err("oversized MCP message should fail");

    assert!(error.to_string().contains("MCP message exceeds"));
}

#[test]
fn mcp_stdio_framing_tracks_request_ids_without_owning_a_process() -> Result<()> {
    let mut framing = McpStdioFraming::new();
    let initialize = framing.request(
        "initialize",
        serde_json::json!({"protocolVersion":"2024-11-05"}),
    )?;
    let list = framing.request("tools/list", serde_json::json!({}))?;

    assert_eq!(initialize.request_id(), 1);
    assert_eq!(list.request_id(), 2);
    assert_eq!(
        zen_agent_adapters::decode_mcp_stdio_message(initialize.payload())?["method"],
        "initialize"
    );
    let result = framing.decode_reply(
        &list,
        &zen_agent_adapters::encode_mcp_stdio_message(
            &serde_json::json!({"jsonrpc":"2.0","id":2,"result":{"tools":[]}}),
        )?,
    )?;
    assert_eq!(result["tools"], serde_json::json!([]));
    assert_eq!(
        zen_agent_adapters::decode_mcp_stdio_message(&framing.initialized_notification()?)?
            ["method"],
        "notifications/initialized"
    );
    Ok(())
}

#[test]
fn mcp_stdio_framing_rejects_mismatched_ids_and_preserves_method_not_found() -> Result<()> {
    let mut framing = McpStdioFraming::new();
    let request = framing.request("tools/list", serde_json::json!({}))?;

    let mismatched = zen_agent_adapters::encode_mcp_stdio_message(
        &serde_json::json!({"jsonrpc":"2.0","id":2,"result":{"tools":[]}}),
    )?;
    assert_eq!(
        framing
            .decode_reply(&request, &mismatched)
            .unwrap_err()
            .to_string(),
        "mcp.operator.transport.protocol_invalid"
    );

    let unsupported = zen_agent_adapters::encode_mcp_stdio_message(
        &serde_json::json!({"jsonrpc":"2.0","id":1,"error":{"code":-32601,"message":"missing"}}),
    )?;
    assert_eq!(
        framing
            .decode_reply(&request, &unsupported)
            .unwrap_err()
            .to_string(),
        "mcp.operator.transport.method_not_found"
    );
    Ok(())
}

#[tokio::test]
async fn fake_transport_preserves_catalog_and_bounded_result_contracts() -> Result<()> {
    let client = McpStdioClient::fake_for_test_with_runtime(
        "docs",
        vec![McpToolDescriptor {
            name: "search_docs".to_owned(),
            description: "Search docs".to_owned(),
            input_schema_json: serde_json::json!({"type":"object"}).to_string(),
            read_only: true,
            read_only_hint: None,
        }],
        vec![McpResourceDescriptor {
            uri: "fixture://readme".to_owned(),
            name: "Readme".to_owned(),
            content_type: Some("text/plain".to_owned()),
        }],
        vec![FakeMcpResourceContent {
            uri: "fixture://readme".to_owned(),
            content_json: serde_json::json!({"text":"abcdef".repeat(64)}).to_string(),
        }],
        vec![FakeMcpToolOutput {
            raw_tool_name: "search_docs".to_owned(),
            output_json: serde_json::json!({"matches":["abcdef".repeat(64)]}).to_string(),
        }],
    );
    assert_eq!(
        client
            .initialize(McpInitializeRequest {
                server_id: "docs".to_owned(),
            })
            .await?
            .state,
        "ready"
    );
    assert_eq!(
        client
            .list_tools(McpListToolsRequest {
                server_id: "docs".to_owned(),
            })
            .await?[0]
            .name,
        "search_docs"
    );
    assert_eq!(
        client
            .list_resources(McpListResourcesRequest {
                server_id: "docs".to_owned(),
            })
            .await?[0]
            .uri,
        "fixture://readme"
    );
    assert!(
        client
            .read_resource(McpReadResourceRequest {
                server_id: "docs".to_owned(),
                resource_uri: "fixture://readme".to_owned(),
                max_result_bytes: 128,
            })
            .await?
            .truncated
    );
    assert!(
        client
            .invoke_tool(McpInvokeToolRequest {
                server_id: "docs".to_owned(),
                raw_tool_name: "search_docs".to_owned(),
                input_json: "{}".to_owned(),
                max_result_bytes: 128,
            })
            .await?
            .truncated
    );
    client.close("docs").await?;
    Ok(())
}

#[test]
fn runtime_declared_stdio_builds_interpreter_args_with_script_entrypoint() -> Result<()> {
    let workspace = unique_workspace("mcp-runtime-stdio")?;
    std::fs::create_dir_all(workspace.join("servers"))?;
    let script = workspace.join("servers").join("docs.js");
    std::fs::write(&script, "console.log('ok');")?;
    let config = McpStdioServerConfig {
        server_id: "runtime_docs".to_owned(),
        command: "node".to_owned(),
        args: vec!["--stdio".to_owned()],
        working_dir: Some(workspace),
        timeout_secs: 5,
        runtime_kind: Some(ManagedRuntimeKind::Node),
        script_entrypoint: Some("servers/docs.js".to_owned()),
        runtime_resolution: Some(ready_runtime_evidence()),
        env_keys: Vec::new(),
    };

    let args = mcp_stdio_command_args_for_test(&config)?;

    assert_eq!(std::path::PathBuf::from(&args[0]), script.canonicalize()?);
    assert_eq!(args[1], "--stdio");
    Ok(())
}

fn ready_runtime_evidence() -> RuntimeResolutionEvidence {
    RuntimeResolutionEvidence {
        runtime_kind: ManagedRuntimeKind::Node,
        required_version: "22.x".to_owned(),
        resolved_version: Some("v22.11.0".to_owned()),
        source: RuntimeResolutionSource::ManagedCache,
        state: RuntimeResolutionState::Ready,
        path_label: Some("managed-cache:node-v22.11.0".to_owned()),
        cache_key: Some("node-v22.11.0".to_owned()),
        checksum_state: Some("verified".to_owned()),
        download_source_label: None,
        reason_code: ManagedRuntimeReasonCode::RuntimeReady,
        operator_hint: None,
        side_effects: RuntimeSideEffectMode::None,
    }
}

fn unique_workspace(label: &str) -> Result<std::path::PathBuf> {
    let root = std::env::temp_dir().join(format!("zen-agent-{label}-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&root)?;
    Ok(root)
}
