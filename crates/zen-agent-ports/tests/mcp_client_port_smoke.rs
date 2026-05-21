use zen_agent_domain::McpConnectionState;
use zen_agent_ports::{
    McpConnectionStatus, McpInitializeRequest, McpListResourcesRequest, McpListToolsRequest,
    McpResourceDescriptor, McpToolDescriptor,
};

#[test]
fn mcp_port_contracts_expose_static_request_shapes() {
    let init = McpInitializeRequest {
        server_id: "docs".to_owned(),
    };
    let tools = McpListToolsRequest {
        server_id: "docs".to_owned(),
    };
    let resources = McpListResourcesRequest {
        server_id: "docs".to_owned(),
    };
    let status = McpConnectionStatus {
        server_id: "docs".to_owned(),
        state: McpConnectionState::NotStarted.as_str().to_owned(),
        message: "not initialized".to_owned(),
    };

    assert_eq!(init.server_id, tools.server_id);
    assert_eq!(tools.server_id, resources.server_id);
    assert_eq!(status.state, "not_started");
}

#[test]
fn mcp_tool_and_resource_descriptors_carry_catalog_metadata() {
    let tool = McpToolDescriptor {
        name: "search_docs".to_owned(),
        description: "Search docs".to_owned(),
        input_schema_json: serde_json::json!({
            "type": "object",
            "required": ["query"],
            "properties": { "query": { "type": "string" } }
        })
        .to_string(),
        read_only: true,
    };
    let resource = McpResourceDescriptor {
        uri: "file:///README.md".to_owned(),
        name: "Readme".to_owned(),
        content_type: Some("text/markdown".to_owned()),
    };

    assert_eq!(tool.input_schema_json.contains("query"), true);
    assert_eq!(tool.read_only, true);
    assert_eq!(resource.content_type.as_deref(), Some("text/markdown"));
}
