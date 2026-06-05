use anyhow::Result;
use zen_agent_adapters::{
    mcp_stdio_command_args_for_test, FakeMcpResourceContent, FakeMcpToolOutput, McpStdioClient,
    McpStdioServerConfig,
};
use zen_agent_domain::{
    ManagedRuntimeKind, ManagedRuntimeReasonCode, McpConnectionState, RuntimeResolutionEvidence,
    RuntimeResolutionSource, RuntimeResolutionState, RuntimeSideEffectMode,
};
use zen_agent_ports::{
    McpClientPort, McpInitializeRequest, McpInvokeToolRequest, McpListResourcesRequest,
    McpListToolsRequest, McpReadResourceRequest, McpResourceDescriptor, McpToolDescriptor,
};

#[tokio::test]
async fn mcp_stdio_client_reports_not_started_before_initialize() -> Result<()> {
    let client = McpStdioClient::new(vec![McpStdioServerConfig {
        server_id: "docs".to_owned(),
        command: "missing-mcp-command".to_owned(),
        args: Vec::new(),
        working_dir: None,
        timeout_secs: 1,
        runtime_kind: None,
        script_entrypoint: None,
        runtime_resolution: None,
    }]);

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

#[test]
fn mcp_stdio_frames_json_rpc_messages_with_content_length() -> Result<()> {
    let frame = zen_agent_adapters::encode_mcp_json_rpc_frame(
        &serde_json::json!({"jsonrpc":"2.0","id":1,"method":"initialize"}),
    )?;

    assert!(frame.starts_with(b"Content-Length: "));
    assert!(frame.windows(4).any(|window| window == b"\r\n\r\n"));

    let decoded = zen_agent_adapters::decode_mcp_json_rpc_frame(&frame)?;
    assert_eq!(decoded["method"], "initialize");
    Ok(())
}

#[test]
fn mcp_stdio_rejects_oversized_frames() {
    let body = "x".repeat(128 * 1024 + 1);
    let frame = format!("Content-Length: {}\r\n\r\n{}", body.len(), body).into_bytes();

    let error = zen_agent_adapters::decode_mcp_json_rpc_frame(&frame)
        .expect_err("oversized MCP frame should fail");

    assert!(error.to_string().contains("MCP frame exceeds"));
}

#[tokio::test]
async fn mcp_stdio_fake_transport_initializes_and_lists_catalog() -> Result<()> {
    let client = McpStdioClient::fake_for_test(
        "docs",
        vec![McpToolDescriptor {
            name: "search_docs".to_owned(),
            description: "Search docs".to_owned(),
            input_schema_json: serde_json::json!({
                "type": "object",
                "required": ["query"]
            })
            .to_string(),
            read_only: true,
        }],
        vec![McpResourceDescriptor {
            uri: "file:///README.md".to_owned(),
            name: "Readme".to_owned(),
            content_type: Some("text/markdown".to_owned()),
        }],
    );

    let status = client
        .initialize(McpInitializeRequest {
            server_id: "docs".to_owned(),
        })
        .await?;
    let tools = client
        .list_tools(McpListToolsRequest {
            server_id: "docs".to_owned(),
        })
        .await?;
    let resources = client
        .list_resources(McpListResourcesRequest {
            server_id: "docs".to_owned(),
        })
        .await?;

    assert_eq!(status.state, "ready");
    assert_eq!(tools[0].name, "search_docs");
    assert_eq!(tools[0].read_only, true);
    assert_eq!(resources[0].uri, "file:///README.md");
    Ok(())
}

#[tokio::test]
async fn fake_mcp_server_reads_resource_with_bounded_output() -> Result<()> {
    let client = McpStdioClient::fake_for_test_with_runtime(
        "docs",
        Vec::new(),
        vec![McpResourceDescriptor {
            uri: "file:///README.md".to_owned(),
            name: "Readme".to_owned(),
            content_type: Some("text/markdown".to_owned()),
        }],
        vec![FakeMcpResourceContent {
            uri: "file:///README.md".to_owned(),
            content_json: serde_json::json!({ "text": "abcdef" }).to_string(),
        }],
        Vec::new(),
    );
    client
        .initialize(McpInitializeRequest {
            server_id: "docs".to_owned(),
        })
        .await?;

    let result = client
        .read_resource(McpReadResourceRequest {
            server_id: "docs".to_owned(),
            resource_uri: "file:///README.md".to_owned(),
            max_result_bytes: 10,
        })
        .await?;

    assert_eq!(result.server_id, "docs");
    assert_eq!(result.resource_uri, "file:///README.md");
    assert!(result.returned_bytes <= 10 || result.truncated);
    assert!(result.content_json.contains("text") || result.content_json.contains("truncated"));
    Ok(())
}

#[tokio::test]
async fn fake_mcp_server_invokes_tool_with_bounded_output() -> Result<()> {
    let client = McpStdioClient::fake_for_test_with_runtime(
        "docs",
        vec![McpToolDescriptor {
            name: "search_docs".to_owned(),
            description: "Search docs".to_owned(),
            input_schema_json: serde_json::json!({ "type": "object" }).to_string(),
            read_only: true,
        }],
        Vec::new(),
        Vec::new(),
        vec![FakeMcpToolOutput {
            raw_tool_name: "search_docs".to_owned(),
            output_json: serde_json::json!({ "matches": ["abcdef"] }).to_string(),
        }],
    );
    client
        .initialize(McpInitializeRequest {
            server_id: "docs".to_owned(),
        })
        .await?;

    let result = client
        .invoke_tool(McpInvokeToolRequest {
            server_id: "docs".to_owned(),
            raw_tool_name: "search_docs".to_owned(),
            input_json: serde_json::json!({ "query": "abc" }).to_string(),
            max_result_bytes: 16,
        })
        .await?;

    assert_eq!(result.server_id, "docs");
    assert_eq!(result.raw_tool_name, "search_docs");
    assert!(result.returned_bytes <= 16 || result.truncated);
    Ok(())
}

#[tokio::test]
async fn mcp_stdio_initialize_reports_bounded_startup_failure() -> Result<()> {
    let client = McpStdioClient::new(vec![McpStdioServerConfig {
        server_id: "bad".to_owned(),
        command: "definitely-missing-mcp-command".to_owned(),
        args: Vec::new(),
        working_dir: None,
        timeout_secs: 1,
        runtime_kind: None,
        script_entrypoint: None,
        runtime_resolution: None,
    }]);

    let error = client
        .initialize(McpInitializeRequest {
            server_id: "bad".to_owned(),
        })
        .await
        .expect_err("startup should fail");

    assert!(error
        .to_string()
        .contains("failed to start MCP stdio server"));
    let status = client.connection_status("bad").await?;
    assert_eq!(status.state, "degraded");
    assert!(status.message.len() <= 2048);
    Ok(())
}

#[test]
fn runtime_declared_stdio_builds_interpreter_args_with_script_entrypoint() -> Result<()> {
    let workspace = unique_workspace("mcp-runtime-stdio")?;
    std::fs::create_dir_all(workspace.join("servers"))?;
    let script = workspace.join("servers").join("docs.js");
    std::fs::write(&script, "// mcp fixture")?;
    let config = McpStdioServerConfig {
        server_id: "docs".to_owned(),
        command: "node".to_owned(),
        args: vec!["--stdio".to_owned()],
        working_dir: Some(workspace.clone()),
        timeout_secs: 1,
        runtime_kind: Some(ManagedRuntimeKind::Node),
        script_entrypoint: Some("servers/docs.js".to_owned()),
        runtime_resolution: Some(ready_runtime_evidence()),
    };

    let args = mcp_stdio_command_args_for_test(&config)?;
    assert_eq!(
        args,
        vec![
            script.canonicalize()?.to_string_lossy().to_string(),
            "--stdio".to_owned()
        ]
    );
    Ok(())
}

fn ready_runtime_evidence() -> RuntimeResolutionEvidence {
    RuntimeResolutionEvidence {
        runtime_kind: ManagedRuntimeKind::Node,
        required_version: "22.x".to_owned(),
        resolved_version: Some("v22.11.0".to_owned()),
        source: RuntimeResolutionSource::ManagedCache,
        state: RuntimeResolutionState::Ready,
        path_label: Some("managed-cache".to_owned()),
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
