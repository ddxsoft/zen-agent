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
        env_keys: Vec::new(),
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
fn mcp_stdio_messages_are_newline_delimited_json_rpc() -> Result<()> {
    let message = zen_agent_adapters::encode_mcp_stdio_message(
        &serde_json::json!({"jsonrpc":"2.0","id":1,"method":"initialize"}),
    )?;

    assert_eq!(message.last(), Some(&b'\n'));
    assert!(!message
        .windows(b"Content-Length".len())
        .any(|window| window == b"Content-Length"));

    let decoded = zen_agent_adapters::decode_mcp_stdio_message(&message)?;
    assert_eq!(decoded["method"], "initialize");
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
async fn pilot_fixtures_expose_tavily_and_brave_read_only_tools_with_bounded_output() -> Result<()>
{
    for (server_id, tool_name) in [
        ("tavily", "tavily-search"),
        ("brave_search", "brave_web_search"),
    ] {
        let client = McpStdioClient::fake_for_test_with_runtime(
            server_id,
            vec![McpToolDescriptor {
                name: tool_name.to_owned(),
                description: "Pilot web search".to_owned(),
                input_schema_json: serde_json::json!({
                    "type": "object",
                    "required": ["query"],
                    "properties": { "query": { "type": "string" } }
                })
                .to_string(),
                read_only: true,
            }],
            Vec::new(),
            Vec::new(),
            vec![FakeMcpToolOutput {
                raw_tool_name: tool_name.to_owned(),
                output_json: serde_json::json!({
                    "result": "fixture result fixture result fixture result"
                })
                .to_string(),
            }],
        );
        client
            .initialize(McpInitializeRequest {
                server_id: server_id.to_owned(),
            })
            .await?;
        let tools = client
            .list_tools(McpListToolsRequest {
                server_id: server_id.to_owned(),
            })
            .await?;
        assert_eq!(tools[0].name, tool_name);
        assert!(tools[0].read_only);

        let result = client
            .invoke_tool(McpInvokeToolRequest {
                server_id: server_id.to_owned(),
                raw_tool_name: tool_name.to_owned(),
                input_json: serde_json::json!({ "query": "zen agent" }).to_string(),
                max_result_bytes: 32,
            })
            .await?;
        assert!(result.truncated);
        assert!(result.original_bytes > 32);
        let output: serde_json::Value = serde_json::from_str(&result.output_json)?;
        assert!(
            output["content_prefix"]
                .as_str()
                .expect("content prefix")
                .len()
                <= 32
        );
    }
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
        env_keys: Vec::new(),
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

#[tokio::test]
async fn mcp_stdio_real_session_lists_reads_and_invokes() -> Result<()> {
    let client = McpStdioClient::new(vec![McpStdioServerConfig {
        server_id: "fixture".to_owned(),
        command: env!("CARGO_BIN_EXE_mcp_stdio_fixture").to_owned(),
        args: Vec::new(),
        working_dir: None,
        timeout_secs: 5,
        runtime_kind: None,
        script_entrypoint: None,
        runtime_resolution: None,
        env_keys: Vec::new(),
    }]);
    assert_eq!(
        client
            .initialize(McpInitializeRequest {
                server_id: "fixture".to_owned()
            })
            .await?
            .state,
        "ready"
    );
    assert_eq!(
        client
            .list_tools(McpListToolsRequest {
                server_id: "fixture".to_owned()
            })
            .await?[0]
            .name,
        "search_docs"
    );
    assert_eq!(
        client
            .list_resources(McpListResourcesRequest {
                server_id: "fixture".to_owned()
            })
            .await?[0]
            .uri,
        "fixture://readme"
    );
    assert!(client
        .read_resource(McpReadResourceRequest {
            server_id: "fixture".to_owned(),
            resource_uri: "fixture://readme".to_owned(),
            max_result_bytes: 1024
        })
        .await?
        .content_json
        .contains("fixture readme"));
    assert!(client
        .invoke_tool(McpInvokeToolRequest {
            server_id: "fixture".to_owned(),
            raw_tool_name: "search_docs".to_owned(),
            input_json: "{}".to_owned(),
            max_result_bytes: 1024
        })
        .await?
        .output_json
        .contains("fixture result"));
    client.close("fixture").await?;
    Ok(())
}

#[tokio::test]
async fn mcp_stdio_resources_method_not_found_returns_empty_catalog() -> Result<()> {
    let client = McpStdioClient::new(vec![McpStdioServerConfig {
        server_id: "no_resources".to_owned(),
        command: env!("CARGO_BIN_EXE_mcp_stdio_fixture").to_owned(),
        args: vec!["--no-resources".to_owned()],
        working_dir: None,
        timeout_secs: 5,
        runtime_kind: None,
        script_entrypoint: None,
        runtime_resolution: None,
        env_keys: Vec::new(),
    }]);
    assert_eq!(
        client
            .initialize(McpInitializeRequest {
                server_id: "no_resources".to_owned()
            })
            .await?
            .state,
        "ready"
    );
    assert_eq!(
        client
            .list_tools(McpListToolsRequest {
                server_id: "no_resources".to_owned()
            })
            .await?[0]
            .name,
        "search_docs"
    );
    assert!(client
        .list_resources(McpListResourcesRequest {
            server_id: "no_resources".to_owned()
        })
        .await?
        .is_empty());
    assert_eq!(
        client.connection_status("no_resources").await?.state,
        "ready"
    );
    assert!(client
        .invoke_tool(McpInvokeToolRequest {
            server_id: "no_resources".to_owned(),
            raw_tool_name: "search_docs".to_owned(),
            input_json: "{}".to_owned(),
            max_result_bytes: 1024
        })
        .await?
        .output_json
        .contains("fixture result"));
    client.close("no_resources").await?;
    Ok(())
}

#[tokio::test]
async fn mcp_stdio_missing_declared_env_is_redacted_and_degraded() -> Result<()> {
    let client = McpStdioClient::new(vec![McpStdioServerConfig {
        server_id: "missing_env".to_owned(),
        command: env!("CARGO_BIN_EXE_mcp_stdio_fixture").to_owned(),
        args: Vec::new(),
        working_dir: None,
        timeout_secs: 1,
        runtime_kind: None,
        script_entrypoint: None,
        runtime_resolution: None,
        env_keys: vec!["ZEN_AGENT_M1_MISSING_SECRET".to_owned()],
    }]);
    let error = client
        .initialize(McpInitializeRequest {
            server_id: "missing_env".to_owned(),
        })
        .await
        .expect_err("must fail before spawn");
    assert!(error
        .to_string()
        .contains("mcp.operator.credential.missing"));
    assert_eq!(
        client.connection_status("missing_env").await?.state,
        "degraded"
    );
    Ok(())
}

#[tokio::test]
async fn mcp_stdio_invalid_response_is_protocol_error() -> Result<()> {
    let client = McpStdioClient::new(vec![McpStdioServerConfig {
        server_id: "invalid".to_owned(),
        command: env!("CARGO_BIN_EXE_mcp_stdio_fixture").to_owned(),
        args: vec!["--invalid-response".to_owned()],
        working_dir: None,
        timeout_secs: 1,
        runtime_kind: None,
        script_entrypoint: None,
        runtime_resolution: None,
        env_keys: Vec::new(),
    }]);
    client
        .initialize(McpInitializeRequest {
            server_id: "invalid".to_owned(),
        })
        .await?;
    let error = client
        .list_tools(McpListToolsRequest {
            server_id: "invalid".to_owned(),
        })
        .await
        .expect_err("invalid JSON must fail");
    assert!(error
        .to_string()
        .contains("mcp.operator.transport.protocol_invalid"));
    assert_eq!(client.connection_status("invalid").await?.state, "degraded");
    assert!(client
        .list_tools(McpListToolsRequest {
            server_id: "invalid".to_owned()
        })
        .await
        .is_err());
    client.close("invalid").await?;
    Ok(())
}

#[tokio::test]
async fn mcp_stdio_timeout_discards_session() -> Result<()> {
    let client = McpStdioClient::new(vec![McpStdioServerConfig {
        server_id: "slow".to_owned(),
        command: env!("CARGO_BIN_EXE_mcp_stdio_fixture").to_owned(),
        args: vec!["--delay".to_owned()],
        working_dir: None,
        timeout_secs: 1,
        runtime_kind: None,
        script_entrypoint: None,
        runtime_resolution: None,
        env_keys: Vec::new(),
    }]);
    client
        .initialize(McpInitializeRequest {
            server_id: "slow".to_owned(),
        })
        .await?;
    assert!(client
        .list_tools(McpListToolsRequest {
            server_id: "slow".to_owned()
        })
        .await
        .expect_err("must time out")
        .to_string()
        .contains("timeout"));
    assert_eq!(client.connection_status("slow").await?.state, "degraded");
    Ok(())
}

#[tokio::test]
async fn mcp_stdio_close_allows_explicit_reinitialize() -> Result<()> {
    let client = McpStdioClient::new(vec![McpStdioServerConfig {
        server_id: "restart".to_owned(),
        command: env!("CARGO_BIN_EXE_mcp_stdio_fixture").to_owned(),
        args: Vec::new(),
        working_dir: None,
        timeout_secs: 1,
        runtime_kind: None,
        script_entrypoint: None,
        runtime_resolution: None,
        env_keys: Vec::new(),
    }]);
    client
        .initialize(McpInitializeRequest {
            server_id: "restart".to_owned(),
        })
        .await?;
    client.close("restart").await?;
    client
        .initialize(McpInitializeRequest {
            server_id: "restart".to_owned(),
        })
        .await?;
    assert_eq!(
        client
            .list_tools(McpListToolsRequest {
                server_id: "restart".to_owned()
            })
            .await?[0]
            .name,
        "search_docs"
    );
    client.close("restart").await?;
    Ok(())
}

#[tokio::test]
async fn mcp_stdio_serializes_concurrent_requests_per_session() -> Result<()> {
    let client = std::sync::Arc::new(McpStdioClient::new(vec![McpStdioServerConfig {
        server_id: "serial".to_owned(),
        command: env!("CARGO_BIN_EXE_mcp_stdio_fixture").to_owned(),
        args: vec!["--delay".to_owned()],
        working_dir: None,
        timeout_secs: 5,
        runtime_kind: None,
        script_entrypoint: None,
        runtime_resolution: None,
        env_keys: Vec::new(),
    }]));
    client
        .initialize(McpInitializeRequest {
            server_id: "serial".to_owned(),
        })
        .await?;
    let started = std::time::Instant::now();
    let first = {
        let client = client.clone();
        tokio::spawn(async move {
            client
                .list_tools(McpListToolsRequest {
                    server_id: "serial".to_owned(),
                })
                .await
        })
    };
    let second = {
        let client = client.clone();
        tokio::spawn(async move {
            client
                .list_tools(McpListToolsRequest {
                    server_id: "serial".to_owned(),
                })
                .await
        })
    };
    first.await??;
    second.await??;
    assert!(started.elapsed() >= std::time::Duration::from_secs(3));
    client.close("serial").await?;
    Ok(())
}

#[tokio::test]
async fn mcp_stdio_injects_declared_env_keys() -> Result<()> {
    unsafe { std::env::set_var("MCP_FIXTURE_TOKEN", "fixture-secret") };
    let client = McpStdioClient::new(vec![McpStdioServerConfig {
        server_id: "env".to_owned(),
        command: env!("CARGO_BIN_EXE_mcp_stdio_fixture").to_owned(),
        args: vec!["--require-token".to_owned()],
        working_dir: None,
        timeout_secs: 1,
        runtime_kind: None,
        script_entrypoint: None,
        runtime_resolution: None,
        env_keys: vec!["MCP_FIXTURE_TOKEN".to_owned()],
    }]);
    assert_eq!(
        client
            .initialize(McpInitializeRequest {
                server_id: "env".to_owned()
            })
            .await?
            .state,
        "ready"
    );
    unsafe { std::env::remove_var("MCP_FIXTURE_TOKEN") };
    client.close("env").await?;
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
        env_keys: Vec::new(),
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
