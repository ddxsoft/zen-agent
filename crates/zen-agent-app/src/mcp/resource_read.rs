use std::sync::Arc;

use anyhow::Result;
use zen_agent_ports::McpClientPort;

use super::snapshot::McpResourceReadSnapshot;
use crate::app::services::extensions::ExtensionService;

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
    ExtensionService::read_mcp_resource_with_client(mcp_client, request).await
}

#[cfg(test)]
pub(crate) fn normalize_resource_uri_for_test(
    server_id: &str,
    resource_uri: &str,
) -> Result<(String, String)> {
    ExtensionService::normalize_mcp_resource_uri(server_id, resource_uri)
}

#[cfg(test)]
mod tests {
    use super::normalize_resource_uri_for_test;

    #[test]
    fn normalize_resource_uri_accepts_raw_and_mcp_uri() {
        let (normalized, raw) =
            normalize_resource_uri_for_test("docs", "file:///README.md").expect("raw uri");
        assert_eq!(normalized, "mcp://docs/file:///README.md");
        assert_eq!(raw, "file:///README.md");

        let (normalized, raw) =
            normalize_resource_uri_for_test("docs", "mcp://docs/file:///README.md")
                .expect("mcp uri");
        assert_eq!(normalized, "mcp://docs/file:///README.md");
        assert_eq!(raw, "file:///README.md");
    }
}
