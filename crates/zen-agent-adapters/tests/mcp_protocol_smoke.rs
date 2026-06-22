use anyhow::Result;
use zen_agent_adapters::{
    build_mcp_json_rpc_request_for_test, extract_mcp_json_rpc_result_for_test,
    map_mcp_resource_read_result_for_test, map_mcp_resources_list_result_for_test,
    map_mcp_tool_call_result_for_test, map_mcp_tools_list_result_for_test,
};
use zen_agent_ports::{McpInvokeToolRequest, McpReadResourceRequest};

#[test]
fn mcp_protocol_builds_json_rpc_requests_and_extracts_results() -> Result<()> {
    let request = build_mcp_json_rpc_request_for_test(
        1,
        "tools/list",
        serde_json::json!({ "cursor": null }),
    );
    let second = build_mcp_json_rpc_request_for_test(2, "resources/list", serde_json::json!({}));
    assert_eq!(request["jsonrpc"], "2.0");
    assert_eq!(request["id"], 1);
    assert_eq!(second["id"], 2);
    assert_eq!(request["method"], "tools/list");

    let result = extract_mcp_json_rpc_result_for_test(serde_json::json!({
        "jsonrpc": "2.0",
        "id": 1,
        "result": { "ok": true }
    }))?;
    assert_eq!(result["ok"], true);
    Ok(())
}

#[test]
fn mcp_protocol_maps_tools_resources_and_bounded_outputs() -> Result<()> {
    let tools = map_mcp_tools_list_result_for_test(serde_json::json!({
        "tools": [{
            "name": "search_docs",
            "description": "Search docs",
            "inputSchema": { "type": "object" },
            "annotations": { "readOnlyHint": true }
        }]
    }))?;
    assert_eq!(tools[0].name, "search_docs");
    assert!(tools[0].read_only);

    let resources = map_mcp_resources_list_result_for_test(serde_json::json!({
        "resources": [{
            "uri": "https://mcp.example.test/resources/readme",
            "name": "Readme",
            "mimeType": "text/markdown"
        }]
    }))?;
    assert_eq!(resources[0].content_type.as_deref(), Some("text/markdown"));

    let read = map_mcp_resource_read_result_for_test(
        serde_json::json!({ "contents": [{ "text": "abcdef" }] }),
        &McpReadResourceRequest {
            server_id: "docs_http".to_owned(),
            resource_uri: "https://mcp.example.test/resources/readme".to_owned(),
            max_result_bytes: 12,
        },
    )?;
    assert_eq!(read.server_id, "docs_http");
    assert!(read.returned_bytes <= 12 || read.truncated);

    let tool = map_mcp_tool_call_result_for_test(
        serde_json::json!({ "content": [{ "type": "text", "text": "abcdef" }] }),
        &McpInvokeToolRequest {
            server_id: "docs_http".to_owned(),
            raw_tool_name: "search_docs".to_owned(),
            input_json: "{}".to_owned(),
            max_result_bytes: 12,
        },
    )?;
    assert_eq!(tool.raw_tool_name, "search_docs");
    assert!(tool.returned_bytes <= 12 || tool.truncated);
    Ok(())
}
