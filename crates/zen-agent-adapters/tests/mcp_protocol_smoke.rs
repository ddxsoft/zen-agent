use anyhow::Result;
use zen_agent_adapters::{
    build_mcp_json_rpc_request_for_test, extract_mcp_json_rpc_result_for_test,
    map_mcp_resource_read_result_for_test, map_mcp_resources_list_result_for_test,
    map_mcp_tool_call_result_for_test, map_mcp_tools_list_result_for_test,
};
use zen_agent_ports::{McpInvokeToolRequest, McpReadResourceRequest};

#[test]
fn rejects_invalid_rpc_envelopes_and_tiny_output_budget() {
    for response in [
        serde_json::json!({"result":{}}),
        serde_json::json!({"jsonrpc":"1.0","id":1,"result":{}}),
        serde_json::json!({"jsonrpc":"2.0","id":1,"result":{},"error":{"code":-1}}),
        serde_json::json!({"jsonrpc":"2.0","id":null,"result":{}}),
    ] {
        assert!(extract_mcp_json_rpc_result_for_test(response).is_err());
    }
    let request = McpInvokeToolRequest {
        server_id: "docs".into(),
        raw_tool_name: "search".into(),
        input_json: "{}".into(),
        max_result_bytes: 12,
    };
    assert!(map_mcp_tool_call_result_for_test(
        serde_json::json!({"content":[{"text":"x".repeat(512)}]}),
        &request
    )
    .is_err());
}

#[test]
fn rejects_malformed_catalog_descriptors_instead_of_fabricating_defaults() {
    for tool in [
        serde_json::json!({"inputSchema":{"type":"object"}}),
        serde_json::json!({"name":"search"}),
        serde_json::json!({"name":"search","inputSchema":false}),
        serde_json::json!({"name":"search","inputSchema":{"type":"object"},"description":2}),
        serde_json::json!({"name":"search","inputSchema":{"type":"object"},"annotations":{"readOnlyHint":"true"}}),
    ] {
        assert!(map_mcp_tools_list_result_for_test(serde_json::json!({"tools":[tool]})).is_err());
    }
    for resource in [
        serde_json::json!({"name":"readme"}),
        serde_json::json!({"uri":"file:///readme"}),
    ] {
        assert!(map_mcp_resources_list_result_for_test(
            serde_json::json!({"resources":[resource]})
        )
        .is_err());
    }
}

#[test]
fn malformed_is_error_flag_cannot_be_reported_as_tool_success() {
    for flag in [
        serde_json::json!("true"),
        serde_json::json!(1),
        serde_json::Value::Null,
    ] {
        assert!(map_mcp_tool_call_result_for_test(
            serde_json::json!({"content":[], "isError":flag}),
            &McpInvokeToolRequest {
                server_id: "docs".into(),
                raw_tool_name: "search".into(),
                input_json: "{}".into(),
                max_result_bytes: 1024
            },
        )
        .is_err());
    }
}

#[test]
fn final_output_budget_includes_utf8_and_escaped_truncation_envelope() -> Result<()> {
    let raw = serde_json::json!({"content":[{"text":"\"中文\n\\".repeat(512)}]});
    for budget in [96, 128, 256, 1024] {
        let result = map_mcp_tool_call_result_for_test(
            raw.clone(),
            &McpInvokeToolRequest {
                server_id: "docs".into(),
                raw_tool_name: "search".into(),
                input_json: "{}".into(),
                max_result_bytes: budget,
            },
        )?;
        assert!(result.truncated);
        assert_eq!(result.returned_bytes, result.output_json.len());
        assert!(
            result.returned_bytes <= budget,
            "{} exceeds {budget}",
            result.returned_bytes
        );
        let _: serde_json::Value = serde_json::from_str(&result.output_json)?;
    }
    Ok(())
}

#[test]
fn mcp_protocol_builds_json_rpc_requests_and_extracts_results() -> Result<()> {
    let request =
        build_mcp_json_rpc_request_for_test(1, "tools/list", serde_json::json!({ "cursor": null }));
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
fn mcp_tools_list_distinguishes_missing_and_explicit_write_hints() -> anyhow::Result<()> {
    use zen_agent_adapters::map_mcp_tools_list_result_for_test;
    let tools = map_mcp_tools_list_result_for_test(serde_json::json!({
        "tools": [
            {"name":"missing_hint","description":"x","inputSchema":{"type":"object"}},
            {"name":"explicit_write","description":"x","inputSchema":{"type":"object"},
             "annotations":{"readOnlyHint":false}},
            {"name":"read","description":"x","inputSchema":{"type":"object"},
             "annotations":{"readOnlyHint":true}}
        ]
    }))?;
    assert_eq!(tools[0].read_only_hint, None);
    assert!(!tools[0].read_only);
    assert_eq!(tools[1].read_only_hint, Some(false));
    assert!(!tools[1].read_only);
    assert_eq!(tools[2].read_only_hint, Some(true));
    assert!(tools[2].read_only);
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
        serde_json::json!({ "contents": [{ "text": "abcdef".repeat(64) }] }),
        &McpReadResourceRequest {
            server_id: "docs_http".to_owned(),
            resource_uri: "https://mcp.example.test/resources/readme".to_owned(),
            max_result_bytes: 128,
        },
    )?;
    assert_eq!(read.server_id, "docs_http");
    assert!(read.truncated && read.returned_bytes <= 128);

    let tool = map_mcp_tool_call_result_for_test(
        serde_json::json!({ "content": [{ "type": "text", "text": "abcdef".repeat(64) }] }),
        &McpInvokeToolRequest {
            server_id: "docs_http".to_owned(),
            raw_tool_name: "search_docs".to_owned(),
            input_json: "{}".to_owned(),
            max_result_bytes: 128,
        },
    )?;
    assert_eq!(tool.raw_tool_name, "search_docs");
    assert!(tool.truncated && tool.returned_bytes <= 128);
    Ok(())
}
