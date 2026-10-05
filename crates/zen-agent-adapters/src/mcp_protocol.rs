use anyhow::{anyhow, ensure, Result};
use zen_agent_ports::{
    McpInvokeToolRequest, McpInvokeToolResult, McpReadResourceRequest, McpReadResourceResult,
    McpResourceDescriptor, McpToolDescriptor,
};

pub const MAX_MCP_FRAME_BYTES: usize = 128 * 1024;

#[derive(Debug, Clone)]
pub struct McpNegotiatedCapabilities {
    pub protocol_version: String,
    pub tools: bool,
    pub resources: bool,
}

pub fn mcp_initialize_params(version: &str) -> serde_json::Value {
    serde_json::json!({
        "protocolVersion":version,"capabilities":{},
        "clientInfo":{"name":"zen-agent","version":env!("CARGO_PKG_VERSION")}
    })
}

pub fn negotiate_mcp_initialize(result: &serde_json::Value) -> Result<McpNegotiatedCapabilities> {
    let version = result
        .get("protocolVersion")
        .and_then(serde_json::Value::as_str)
        .ok_or_else(|| anyhow!("mcp.operator.transport.protocol_invalid"))?;
    ensure!(
        matches!(version, "2025-06-18" | "2024-11-05"),
        "mcp.operator.transport.protocol_invalid"
    );
    let info = result
        .get("serverInfo")
        .ok_or_else(|| anyhow!("mcp.operator.transport.protocol_invalid"))?;
    ensure!(
        info.get("name")
            .and_then(serde_json::Value::as_str)
            .is_some_and(|name| !name.is_empty())
            && info
                .get("version")
                .and_then(serde_json::Value::as_str)
                .is_some(),
        "mcp.operator.transport.protocol_invalid"
    );
    let caps = result
        .get("capabilities")
        .and_then(serde_json::Value::as_object)
        .ok_or_else(|| anyhow!("mcp.operator.transport.protocol_invalid"))?;
    ensure!(
        caps.get("tools").is_none_or(serde_json::Value::is_object)
            && caps
                .get("resources")
                .is_none_or(serde_json::Value::is_object),
        "mcp.operator.transport.protocol_invalid"
    );
    Ok(McpNegotiatedCapabilities {
        protocol_version: version.to_owned(),
        tools: caps.contains_key("tools"),
        resources: caps.contains_key("resources"),
    })
}

pub fn extract_mcp_response(
    response: serde_json::Value,
    expected_id: u64,
) -> Result<serde_json::Value> {
    ensure!(
        response.get("id").and_then(serde_json::Value::as_u64) == Some(expected_id),
        "mcp.operator.transport.protocol_invalid"
    );
    extract_mcp_json_rpc_result(response)
}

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
    ensure!(
        response.get("jsonrpc").and_then(serde_json::Value::as_str) == Some("2.0")
            && response
                .get("id")
                .and_then(serde_json::Value::as_u64)
                .is_some()
            && response.get("result").is_some() != response.get("error").is_some(),
        "mcp.operator.transport.protocol_invalid"
    );
    if let Some(error) = response.get("error") {
        let code = error.get("code").and_then(serde_json::Value::as_i64);
        return Err(anyhow!(if code == Some(-32601) {
            "mcp.operator.transport.method_not_found"
        } else {
            "mcp.operator.transport.protocol_invalid"
        }));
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
        bound_mcp_json_output(result.to_string(), request.max_result_bytes)?;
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
    let is_error = result
        .get("isError")
        .and_then(serde_json::Value::as_bool)
        .unwrap_or(false);
    let (output_json, original_bytes, returned_bytes, truncated) =
        bound_mcp_json_output(result.to_string(), request.max_result_bytes)?;
    Ok(McpInvokeToolResult {
        is_error,
        output_json,
        original_bytes,
        returned_bytes,
        truncated,
        server_id: request.server_id.clone(),
        raw_tool_name: request.raw_tool_name.clone(),
    })
}

pub fn bound_mcp_json_output(
    raw: String,
    max_result_bytes: usize,
) -> Result<(String, usize, usize, bool)> {
    let original_bytes = raw.len();
    if original_bytes <= max_result_bytes {
        return Ok((raw, original_bytes, original_bytes, false));
    }
    let envelope = |end: usize| {
        serde_json::json!({
            "contract_kind": "mcp_output_truncated",
            "content_prefix": &raw[..end],
            "truncated": true
        })
        .to_string()
    };
    ensure!(
        envelope(0).len() <= max_result_bytes,
        "mcp.output_budget_too_small"
    );
    let (mut low, mut high) = (0, raw.len().min(max_result_bytes));
    while low < high {
        let mut mid = low + (high - low).div_ceil(2);
        while !raw.is_char_boundary(mid) {
            mid -= 1;
        }
        if mid <= low {
            break;
        }
        if envelope(mid).len() <= max_result_bytes {
            low = mid;
        } else {
            high = mid - 1;
        }
    }
    let bounded = envelope(low);
    let returned_bytes = bounded.len();
    Ok((bounded, original_bytes, returned_bytes, true))
}

#[cfg(test)]
mod lifecycle_tests {
    use super::*;
    #[test]
    fn negotiates_only_supported_versions_and_declared_capabilities() {
        let params = mcp_initialize_params("2025-06-18");
        assert_eq!(params["capabilities"], serde_json::json!({}));
        let mut result = serde_json::json!({"protocolVersion":"2025-06-18","serverInfo":{"name":"fixture","version":"1"},"capabilities":{"tools":{}}});
        let caps = negotiate_mcp_initialize(&result).unwrap();
        assert!(caps.tools && !caps.resources);
        result["protocolVersion"] = serde_json::json!("2099-01-01");
        assert!(negotiate_mcp_initialize(&result).is_err());
        assert!(
            negotiate_mcp_initialize(&serde_json::json!({"protocolVersion":"2024-11-05"})).is_err()
        );
        assert!(
            extract_mcp_response(serde_json::json!({"jsonrpc":"2.0","id":2,"result":{}}), 1)
                .is_err()
        );
    }
}
