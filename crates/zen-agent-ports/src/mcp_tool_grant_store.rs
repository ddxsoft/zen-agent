use anyhow::Result;
use async_trait::async_trait;
use zen_agent_domain::{McpServerId, McpToolGrant};

#[async_trait]
pub trait McpToolGrantStorePort: Send + Sync {
    async fn upsert_mcp_tool_grant(&self, grant: McpToolGrant) -> Result<()>;

    async fn get_mcp_tool_grant(
        &self,
        server_id: &McpServerId,
        normalized_tool_name: &str,
    ) -> Result<Option<McpToolGrant>>;
}
