use anyhow::Result;
use zen_agent_adapters::{McpStdioClient, McpStdioServerConfig};
use zen_agent_domain::McpConnectionState;
use zen_agent_ports::{McpClientPort, McpInitializeRequest};

#[tokio::test]
async fn mcp_stdio_client_reports_not_started_before_initialize() -> Result<()> {
    let client = McpStdioClient::new(vec![McpStdioServerConfig {
        server_id: "docs".to_owned(),
        command: "missing-mcp-command".to_owned(),
        args: Vec::new(),
        working_dir: None,
        timeout_secs: 1,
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
