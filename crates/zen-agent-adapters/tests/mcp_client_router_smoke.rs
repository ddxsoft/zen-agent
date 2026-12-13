use std::sync::Arc;

use anyhow::Result;
use zen_agent_adapters::{McpClientRouter, McpRoute, McpStdioClient};
use zen_agent_ports::{
    McpClientPort, McpInitializeRequest, McpListToolsRequest, McpResourceDescriptor,
    McpToolDescriptor,
};

#[tokio::test]
async fn mcp_client_router_dispatches_by_server_id() -> Result<()> {
    let http = Arc::new(McpStdioClient::fake_for_test(
        "docs_http",
        vec![McpToolDescriptor {
            name: "http_search".to_owned(),
            description: "Search".to_owned(),
            input_schema_json: "{}".to_owned(),
            read_only: true,
            read_only_hint: None,
        }],
        vec![],
    ));

    let router = McpClientRouter::new(vec![McpRoute::new("docs_http", "http", http)])?;

    router
        .initialize(McpInitializeRequest {
            server_id: "docs_http".to_owned(),
        })
        .await?;
    let tools = router
        .list_tools(McpListToolsRequest {
            server_id: "docs_http".to_owned(),
        })
        .await?;
    assert_eq!(tools[0].name, "http_search");

    let missing = router
        .initialize(McpInitializeRequest {
            server_id: "missing".to_owned(),
        })
        .await
        .expect_err("missing route");
    assert!(missing.to_string().contains("unknown MCP server"));
    Ok(())
}

#[test]
fn mcp_client_router_rejects_context_free_stdio_route() {
    let stdio = Arc::new(McpStdioClient::fake_for_test(
        "docs_stdio",
        vec![McpToolDescriptor {
            name: "stdio_search".to_owned(),
            description: "Search".to_owned(),
            input_schema_json: "{}".to_owned(),
            read_only: true,
            read_only_hint: None,
        }],
        vec![McpResourceDescriptor {
            uri: "file:///README.md".to_owned(),
            name: "Readme".to_owned(),
            content_type: None,
        }],
    ));

    let error = match McpClientRouter::new(vec![McpRoute::new("docs_stdio", "stdio", stdio)]) {
        Ok(_) => panic!("stdio must use the contextful process-session registry"),
        Err(error) => error,
    };

    assert_eq!(error.to_string(), "mcp.stdio_session_context_required");
}
