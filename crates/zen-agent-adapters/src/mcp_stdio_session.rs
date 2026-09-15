use anyhow::{anyhow, Result};

use crate::mcp_protocol::{
    build_mcp_json_rpc_notification, build_mcp_json_rpc_request, decode_mcp_stdio_message,
    encode_mcp_stdio_message,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpStdioFramedRequest {
    request_id: u64,
    payload: Vec<u8>,
}

impl McpStdioFramedRequest {
    pub const fn request_id(&self) -> u64 {
        self.request_id
    }

    pub fn payload(&self) -> &[u8] {
        &self.payload
    }
}

#[derive(Debug, Clone)]
pub struct McpStdioFraming {
    next_id: u64,
}

impl Default for McpStdioFraming {
    fn default() -> Self {
        Self::new()
    }
}

impl McpStdioFraming {
    pub const fn new() -> Self {
        Self { next_id: 1 }
    }

    pub fn request(
        &mut self,
        method: &str,
        params: serde_json::Value,
    ) -> Result<McpStdioFramedRequest> {
        let request_id = self.next_id;
        self.next_id = self
            .next_id
            .checked_add(1)
            .ok_or_else(|| anyhow!("mcp.operator.transport.protocol_invalid"))?;
        Ok(McpStdioFramedRequest {
            request_id,
            payload: encode_mcp_stdio_message(&build_mcp_json_rpc_request(
                request_id, method, params,
            ))?,
        })
    }

    pub fn initialized_notification(&self) -> Result<Vec<u8>> {
        encode_mcp_stdio_message(&build_mcp_json_rpc_notification(
            "notifications/initialized",
            serde_json::json!({}),
        ))
    }

    pub fn decode_reply(
        &self,
        request: &McpStdioFramedRequest,
        payload: &[u8],
    ) -> Result<serde_json::Value> {
        let response = decode_mcp_stdio_message(payload)
            .map_err(|_| anyhow!("mcp.operator.transport.protocol_invalid"))?;
        if response.get("id") != Some(&serde_json::json!(request.request_id)) {
            return Err(anyhow!("mcp.operator.transport.protocol_invalid"));
        }
        if let Some(error) = response.get("error") {
            if error.get("code").and_then(serde_json::Value::as_i64) == Some(-32601) {
                return Err(anyhow!("mcp.operator.transport.method_not_found"));
            }
            return Err(anyhow!("mcp.operator.transport.protocol_invalid"));
        }
        response
            .get("result")
            .cloned()
            .ok_or_else(|| anyhow!("mcp.operator.transport.protocol_invalid"))
    }
}
