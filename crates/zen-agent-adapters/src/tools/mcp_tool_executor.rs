use std::{collections::BTreeMap, sync::Arc};

use anyhow::{anyhow, Result};
use async_trait::async_trait;
use zen_agent_domain::ToolBackend;
use zen_agent_ports::{
    McpClientPort, McpInvokeToolRequest, ToolExecutionRequest, ToolExecutionResult,
    ToolExecutorPort,
};

const DEFAULT_MCP_TOOL_MAX_RESULT_BYTES: usize = 64 * 1024;

#[derive(Clone)]
pub struct McpToolExecutor {
    mcp_client: Arc<dyn McpClientPort>,
    transports_by_server_id: Arc<BTreeMap<String, String>>,
    max_result_bytes_by_server_id: Arc<BTreeMap<String, usize>>,
}

impl McpToolExecutor {
    pub fn new(mcp_client: Arc<dyn McpClientPort>) -> Self {
        Self {
            mcp_client,
            transports_by_server_id: Arc::new(BTreeMap::new()),
            max_result_bytes_by_server_id: Arc::new(BTreeMap::new()),
        }
    }

    pub fn new_with_transport_map(
        mcp_client: Arc<dyn McpClientPort>,
        transports_by_server_id: BTreeMap<String, String>,
    ) -> Self {
        Self {
            mcp_client,
            transports_by_server_id: Arc::new(transports_by_server_id),
            max_result_bytes_by_server_id: Arc::new(BTreeMap::new()),
        }
    }

    pub fn new_with_transport_and_result_bound_maps(
        mcp_client: Arc<dyn McpClientPort>,
        transports_by_server_id: BTreeMap<String, String>,
        max_result_bytes_by_server_id: BTreeMap<String, usize>,
    ) -> Self {
        Self {
            mcp_client,
            transports_by_server_id: Arc::new(transports_by_server_id),
            max_result_bytes_by_server_id: Arc::new(max_result_bytes_by_server_id),
        }
    }
}

impl std::fmt::Debug for McpToolExecutor {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("McpToolExecutor")
            .finish_non_exhaustive()
    }
}

fn parse_normalized_mcp_tool_name(tool_name: &str) -> Result<(String, String)> {
    let without_prefix = tool_name
        .strip_prefix("mcp.")
        .ok_or_else(|| anyhow!("malformed MCP tool name: {tool_name}"))?;
    let (server_id, raw_tool_name) = without_prefix
        .split_once('.')
        .ok_or_else(|| anyhow!("malformed MCP tool name: {tool_name}"))?;
    if server_id.is_empty() || raw_tool_name.is_empty() {
        return Err(anyhow!("malformed MCP tool name: {tool_name}"));
    }
    Ok((server_id.to_owned(), raw_tool_name.to_owned()))
}

#[async_trait]
impl ToolExecutorPort for McpToolExecutor {
    async fn execute_tool(&self, request: ToolExecutionRequest) -> Result<ToolExecutionResult> {
        if !matches!(
            request.backend,
            Some(ToolBackend::Mcp) | Some(ToolBackend::McpStdio)
        ) {
            return Err(anyhow!("McpToolExecutor only supports mcp backend"));
        }
        let normalized_tool_name = request.tool_name.clone();
        let (server_id, raw_tool_name) = parse_normalized_mcp_tool_name(&normalized_tool_name)?;
        let transport = self
            .transports_by_server_id
            .get(&server_id)
            .cloned()
            .unwrap_or_else(|| "stdio".to_owned());
        let input_bytes = request.input_json.len();
        let max_result_bytes = self
            .max_result_bytes_by_server_id
            .get(&server_id)
            .copied()
            .unwrap_or(DEFAULT_MCP_TOOL_MAX_RESULT_BYTES);
        let result = self
            .mcp_client
            .invoke_tool(McpInvokeToolRequest {
                server_id: server_id.clone(),
                raw_tool_name: raw_tool_name.clone(),
                input_json: request.input_json,
                max_result_bytes,
            })
            .await?;
        let output_json = serde_json::json!({
            "contract_kind": "mcp_tool_output",
            "backend": "mcp",
            "transport": transport,
            "server_id": server_id,
            "normalized_tool_name": normalized_tool_name,
            "raw_tool_name": raw_tool_name,
            "input_bytes": input_bytes,
            "original_bytes": result.original_bytes,
            "returned_bytes": result.returned_bytes,
            "truncated": result.truncated,
            "output_json": result.output_json
        })
        .to_string();

        Ok(ToolExecutionResult::succeeded(output_json))
    }
}

#[cfg(test)]
mod tests {
    use super::parse_normalized_mcp_tool_name;

    #[test]
    fn parse_normalized_mcp_tool_name_splits_server_and_raw_name() {
        let (server_id, raw_tool_name) =
            parse_normalized_mcp_tool_name("mcp.docs.search.docs").expect("valid mcp name");

        assert_eq!(server_id, "docs");
        assert_eq!(raw_tool_name, "search.docs");
    }
}
