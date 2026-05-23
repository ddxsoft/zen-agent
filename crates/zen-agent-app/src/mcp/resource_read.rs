use std::sync::Arc;

use anyhow::{anyhow, Result};
use zen_agent_domain::{McpConnectionState, McpReadinessReasonCode};
use zen_agent_ports::{McpClientPort, McpReadResourceRequest};

use super::snapshot::McpResourceReadSnapshot;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReadMcpResourceRequest {
    pub server_id: String,
    pub resource_uri: String,
    pub allowed_uri_prefixes: Vec<String>,
    pub max_result_bytes: usize,
}

pub async fn read_mcp_resource(
    mcp_client: Arc<dyn McpClientPort>,
    request: ReadMcpResourceRequest,
) -> Result<McpResourceReadSnapshot> {
    let (normalized_resource_uri, raw_resource_uri) =
        normalize_resource_uri(&request.server_id, &request.resource_uri)?;
    if !request
        .allowed_uri_prefixes
        .iter()
        .any(|prefix| normalized_resource_uri.starts_with(prefix))
    {
        return Err(anyhow!(
            "{}: MCP resource URI is outside allowed prefixes",
            McpReadinessReasonCode::ResourcePrefixBlocked.as_str()
        ));
    }

    let status = mcp_client.connection_status(&request.server_id).await?;
    if status.state != McpConnectionState::Ready.as_str() {
        return Err(anyhow!(
            "MCP server {} is not ready: {}",
            request.server_id,
            status.message
        ));
    }

    let result = mcp_client
        .read_resource(McpReadResourceRequest {
            server_id: request.server_id.clone(),
            resource_uri: raw_resource_uri,
            max_result_bytes: request.max_result_bytes,
        })
        .await?;
    let reason_code = McpReadinessReasonCode::ResourceReadSucceeded.as_str();
    let truncation_reason_code = result
        .truncated
        .then(|| McpReadinessReasonCode::OutputTruncated.as_str().to_owned());
    let audit_json = serde_json::json!({
        "contract_kind": "mcp_resource_read",
        "server_id": request.server_id,
        "normalized_resource_uri": normalized_resource_uri,
        "raw_resource_uri": result.resource_uri,
        "outcome": "SUCCEEDED",
        "original_bytes": result.original_bytes,
        "returned_bytes": result.returned_bytes,
        "truncated": result.truncated,
        "reason_code": reason_code,
        "truncation_reason_code": truncation_reason_code,
    })
    .to_string();

    Ok(McpResourceReadSnapshot {
        server_id: result.server_id,
        normalized_resource_uri,
        outcome: "SUCCEEDED".to_owned(),
        original_bytes: result.original_bytes as u32,
        returned_bytes: result.returned_bytes as u32,
        truncated: result.truncated,
        reason_code: reason_code.to_owned(),
        truncation_reason_code,
        reason: "MCP resource read succeeded".to_owned(),
        audit_json,
    })
}

fn normalize_resource_uri(server_id: &str, resource_uri: &str) -> Result<(String, String)> {
    let mcp_prefix = "mcp://";
    if let Some(rest) = resource_uri.strip_prefix(mcp_prefix) {
        let (uri_server_id, raw_resource_uri) = rest
            .split_once('/')
            .ok_or_else(|| anyhow!("invalid MCP resource URI"))?;
        if uri_server_id != server_id {
            return Err(anyhow!("MCP resource URI server does not match request"));
        }
        if raw_resource_uri.is_empty() {
            return Err(anyhow!("invalid MCP resource URI"));
        }
        return Ok((resource_uri.to_owned(), raw_resource_uri.to_owned()));
    }

    Ok((
        format!("mcp://{server_id}/{resource_uri}"),
        resource_uri.to_owned(),
    ))
}

#[cfg(test)]
mod tests {
    use super::normalize_resource_uri;

    #[test]
    fn normalize_resource_uri_accepts_raw_and_mcp_uri() {
        let (normalized, raw) =
            normalize_resource_uri("docs", "file:///README.md").expect("raw uri");
        assert_eq!(normalized, "mcp://docs/file:///README.md");
        assert_eq!(raw, "file:///README.md");

        let (normalized, raw) =
            normalize_resource_uri("docs", "mcp://docs/file:///README.md").expect("mcp uri");
        assert_eq!(normalized, "mcp://docs/file:///README.md");
        assert_eq!(raw, "file:///README.md");
    }
}
