use zen_agent_domain::McpConnectionState;
use zen_agent_ports::{
    McpConnectionStatus, McpInitializeRequest, McpInvokeToolRequest, McpInvokeToolResult,
    McpListResourcesRequest, McpListToolsRequest, McpReadResourceRequest, McpReadResourceResult,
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
        read_only_hint: None,
    };
    let resource = McpResourceDescriptor {
        uri: "file:///README.md".to_owned(),
        name: "Readme".to_owned(),
        content_type: Some("text/markdown".to_owned()),
    };

    assert!(tool.input_schema_json.contains("query"));
    assert!(tool.read_only);
    assert_eq!(resource.content_type.as_deref(), Some("text/markdown"));
}

#[test]
fn mcp_read_and_invoke_requests_carry_runtime_bounds() {
    let read = McpReadResourceRequest {
        server_id: "docs".to_owned(),
        resource_uri: "mcp://docs/file:///README.md".to_owned(),
        max_result_bytes: 4096,
    };
    let invoke = McpInvokeToolRequest {
        server_id: "docs".to_owned(),
        raw_tool_name: "search_docs".to_owned(),
        input_json: serde_json::json!({ "query": "policy" }).to_string(),
        max_result_bytes: 8192,
    };
    let read_result = McpReadResourceResult {
        content_json: serde_json::json!({ "contents": [] }).to_string(),
        original_bytes: 12000,
        returned_bytes: 4096,
        truncated: true,
        server_id: "docs".to_owned(),
        resource_uri: "mcp://docs/file:///README.md".to_owned(),
    };
    let invoke_result = McpInvokeToolResult {
        is_error: false,
        output_json: serde_json::json!({ "content": [] }).to_string(),
        original_bytes: 9000,
        returned_bytes: 8192,
        truncated: true,
        server_id: "docs".to_owned(),
        raw_tool_name: "search_docs".to_owned(),
    };

    assert_eq!(read.max_result_bytes, 4096);
    assert_eq!(invoke.max_result_bytes, 8192);
    assert!(read_result.truncated);
    assert!(invoke_result.truncated);
}
