use std::sync::Arc;

use anyhow::Result;
use zen_agent_adapters::{FakeMcpToolOutput, McpStdioClient, McpToolExecutor};
use zen_agent_domain::ToolBackend;
use zen_agent_ports::{
    McpClientPort, McpInitializeRequest, McpToolDescriptor, ToolExecutionContext,
    ToolExecutionRequest, ToolExecutorPort,
};

#[tokio::test]
async fn mcp_tool_executor_invokes_raw_tool_from_normalized_name() -> Result<()> {
    let mcp = Arc::new(McpStdioClient::fake_for_test_with_runtime(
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
            output_json: serde_json::json!({ "matches": ["ok"] }).to_string(),
        }],
    ));
    mcp.initialize(McpInitializeRequest {
        server_id: "docs".to_owned(),
    })
    .await?;
    let executor = McpToolExecutor::new(mcp);

    let result = executor
        .execute_tool(ToolExecutionRequest {
            tool_name: "mcp.docs.search_docs".to_owned(),
            input_json: serde_json::json!({ "query": "ok" }).to_string(),
            context: ToolExecutionContext::test_default(),
            backend: Some(ToolBackend::McpStdio),
        })
        .await?;

    let output: serde_json::Value = serde_json::from_str(&result.output_json)?;
    assert_eq!(output["contract_kind"], "mcp_tool_output");
    assert_eq!(output["backend"], "mcp");
    assert_eq!(output["transport"], "stdio");
    assert_eq!(output["server_id"], "docs");
    assert_eq!(output["normalized_tool_name"], "mcp.docs.search_docs");
    assert_eq!(output["raw_tool_name"], "search_docs");
    assert_eq!(output["truncated"], false);
    Ok(())
}

#[tokio::test]
async fn mcp_tool_executor_accepts_transport_neutral_backend_and_records_transport() -> Result<()> {
    let mcp = Arc::new(McpStdioClient::fake_for_test_with_runtime(
        "docs_http",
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
            output_json: serde_json::json!({ "matches": ["ok"] }).to_string(),
        }],
    ));
    mcp.initialize(McpInitializeRequest {
        server_id: "docs_http".to_owned(),
    })
    .await?;
    let executor = McpToolExecutor::new_with_transport_map(
        mcp,
        [("docs_http".to_owned(), "http".to_owned())].into(),
    );

    let result = executor
        .execute_tool(ToolExecutionRequest {
            tool_name: "mcp.docs_http.search_docs".to_owned(),
            input_json: serde_json::json!({ "query": "ok" }).to_string(),
            context: ToolExecutionContext::test_default(),
            backend: Some(ToolBackend::Mcp),
        })
        .await?;

    let output: serde_json::Value = serde_json::from_str(&result.output_json)?;
    assert_eq!(output["contract_kind"], "mcp_tool_output");
    assert_eq!(output["backend"], "mcp");
    assert_eq!(output["transport"], "http");
    assert_eq!(output["server_id"], "docs_http");
    assert_eq!(output["normalized_tool_name"], "mcp.docs_http.search_docs");
    assert_eq!(output["raw_tool_name"], "search_docs");
    Ok(())
}

#[tokio::test]
async fn mcp_tool_executor_rejects_malformed_normalized_names() -> Result<()> {
    let mcp = Arc::new(McpStdioClient::fake_for_test(
        "docs",
        Vec::new(),
        Vec::new(),
    ));
    let executor = McpToolExecutor::new(mcp);

    let error = executor
        .execute_tool(ToolExecutionRequest {
            tool_name: "mcp.docs".to_owned(),
            input_json: "{}".to_owned(),
            context: ToolExecutionContext::test_default(),
            backend: Some(ToolBackend::McpStdio),
        })
        .await
        .expect_err("malformed name should fail");

    assert!(error.to_string().contains("malformed MCP tool name"));
    Ok(())
}
