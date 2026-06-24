use anyhow::{anyhow, Result};
use zen_agent_ports::{
    McpInvokeToolRequest, McpInvokeToolResult, McpReadResourceRequest, McpReadResourceResult,
    McpResourceDescriptor, McpToolDescriptor,
};

pub const MAX_MCP_FRAME_BYTES: usize = 128 * 1024;

pub fn encode_mcp_stdio_message(value: &serde_json::Value) -> Result<Vec<u8>> {
    let body = serde_json::to_vec(value)?;
    if body.len() > MAX_MCP_FRAME_BYTES {
        return Err(anyhow!("MCP message exceeds {} bytes", MAX_MCP_FRAME_BYTES));
    }
    let mut message = body;
    message.push(b'\n');
    if message.len() > MAX_MCP_FRAME_BYTES {
        return Err(anyhow!("MCP message exceeds {} bytes", MAX_MCP_FRAME_BYTES));
    }
    Ok(message)
}

pub fn decode_mcp_stdio_message(message: &[u8]) -> Result<serde_json::Value> {
    if message.len() > MAX_MCP_FRAME_BYTES {
        return Err(anyhow!("MCP message exceeds {} bytes", MAX_MCP_FRAME_BYTES));
    }
    if !message.ends_with(b"\n") || message[..message.len().saturating_sub(1)].contains(&b'\n') {
        return Err(anyhow!(
            "MCP stdio message must contain exactly one trailing newline"
        ));
    }
    Ok(serde_json::from_slice(&message[..message.len() - 1])?)
}

pub fn build_mcp_json_rpc_request(
    id: u64,
    method: &str,
    params: serde_json::Value,
) -> serde_json::Value {
    serde_json::json!({
        "jsonrpc": "2.0",
        "id": id,
        "method": method,
        "params": params
    })
}

pub fn build_mcp_json_rpc_notification(
    method: &str,
    params: serde_json::Value,
) -> serde_json::Value {
    serde_json::json!({
        "jsonrpc": "2.0",
        "method": method,
        "params": params
    })
}

pub fn extract_mcp_json_rpc_result(response: serde_json::Value) -> Result<serde_json::Value> {
    if let Some(error) = response.get("error") {
        return Err(anyhow!("MCP JSON-RPC error: {error}"));
    }
    response
        .get("result")
        .cloned()
        .ok_or_else(|| anyhow!("missing MCP JSON-RPC result"))
}

pub fn map_mcp_tools_list_result(result: serde_json::Value) -> Result<Vec<McpToolDescriptor>> {
    let tools = result
        .get("tools")
        .and_then(|value| value.as_array())
        .ok_or_else(|| anyhow!("missing MCP tools list"))?;
    Ok(tools
        .iter()
        .map(|tool| McpToolDescriptor {
            name: tool
                .get("name")
                .and_then(|value| value.as_str())
                .unwrap_or_default()
                .to_owned(),
            description: tool
                .get("description")
                .and_then(|value| value.as_str())
                .unwrap_or_default()
                .to_owned(),
            input_schema_json: tool
                .get("inputSchema")
                .cloned()
                .unwrap_or_else(|| serde_json::json!({ "type": "object" }))
                .to_string(),
            read_only: tool
                .get("annotations")
                .and_then(|annotations| annotations.get("readOnlyHint"))
                .and_then(|value| value.as_bool())
                .unwrap_or(false),
        })
        .collect())
}

pub fn map_mcp_resources_list_result(
    result: serde_json::Value,
) -> Result<Vec<McpResourceDescriptor>> {
    let resources = result
        .get("resources")
        .and_then(|value| value.as_array())
        .ok_or_else(|| anyhow!("missing MCP resources list"))?;
    Ok(resources
        .iter()
        .map(|resource| McpResourceDescriptor {
            uri: resource
                .get("uri")
                .and_then(|value| value.as_str())
                .unwrap_or_default()
                .to_owned(),
            name: resource
                .get("name")
                .and_then(|value| value.as_str())
                .unwrap_or_default()
                .to_owned(),
            content_type: resource
                .get("mimeType")
                .and_then(|value| value.as_str())
                .map(str::to_owned),
        })
        .collect())
}

pub fn map_mcp_resource_read_result(
    result: serde_json::Value,
    request: &McpReadResourceRequest,
) -> Result<McpReadResourceResult> {
    let (content_json, original_bytes, returned_bytes, truncated) =
        bound_mcp_json_output(result.to_string(), request.max_result_bytes);
    Ok(McpReadResourceResult {
        content_json,
        original_bytes,
        returned_bytes,
        truncated,
        server_id: request.server_id.clone(),
        resource_uri: request.resource_uri.clone(),
    })
}

pub fn map_mcp_tool_call_result(
    result: serde_json::Value,
    request: &McpInvokeToolRequest,
) -> Result<McpInvokeToolResult> {
    let (output_json, original_bytes, returned_bytes, truncated) =
        bound_mcp_json_output(result.to_string(), request.max_result_bytes);
    Ok(McpInvokeToolResult {
        output_json,
        original_bytes,
        returned_bytes,
        truncated,
        server_id: request.server_id.clone(),
        raw_tool_name: request.raw_tool_name.clone(),
    })
}

pub fn bound_mcp_json_output(raw: String, max_result_bytes: usize) -> (String, usize, usize, bool) {
    let original_bytes = raw.len();
    if max_result_bytes == 0 {
        let bounded = serde_json::json!({
            "contract_kind": "mcp_output_truncated",
            "content_prefix": "",
            "truncated": true
        })
        .to_string();
        let returned_bytes = bounded.len();
        return (bounded, original_bytes, returned_bytes, true);
    }
    if original_bytes <= max_result_bytes {
        return (raw, original_bytes, original_bytes, false);
    }

    let mut end = max_result_bytes.min(raw.len());
    while !raw.is_char_boundary(end) {
        end -= 1;
    }
    let bounded = serde_json::json!({
        "contract_kind": "mcp_output_truncated",
        "content_prefix": &raw[..end],
        "truncated": true
    })
    .to_string();
    let returned_bytes = bounded.len();
    (bounded, original_bytes, returned_bytes, true)
}
