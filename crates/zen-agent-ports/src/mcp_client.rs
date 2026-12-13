use anyhow::Result;
use async_trait::async_trait;
use std::future::Future;

pub const MCP_STDIO_SESSION_CONTEXT_REQUIRED: &str = "mcp.stdio_session_context_required";

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct McpSessionScope {
    pub user_id: String,
    pub session_id: String,
}

impl McpSessionScope {
    pub fn new(user_id: impl Into<String>, session_id: impl Into<String>) -> Self {
        Self {
            user_id: user_id.into(),
            session_id: session_id.into(),
        }
    }

    pub fn scoped_server_key(&self, server_id: &str) -> String {
        format!("{}::{}::{}", self.user_id, self.session_id, server_id)
    }
}

tokio::task_local! {
    static MCP_SESSION_SCOPE: McpSessionScope;
}

pub async fn with_mcp_session_scope<F>(scope: McpSessionScope, fut: F) -> F::Output
where
    F: Future,
{
    MCP_SESSION_SCOPE.scope(scope, fut).await
}

pub fn current_mcp_session_scope() -> Option<McpSessionScope> {
    MCP_SESSION_SCOPE.try_with(Clone::clone).ok()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpInitializeRequest {
    pub server_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpListToolsRequest {
    pub server_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpListResourcesRequest {
    pub server_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpReadResourceRequest {
    pub server_id: String,
    pub resource_uri: String,
    pub max_result_bytes: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpInvokeToolRequest {
    pub server_id: String,
    pub raw_tool_name: String,
    pub input_json: String,
    pub max_result_bytes: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpConnectionStatus {
    pub server_id: String,
    pub state: String,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpToolDescriptor {
    pub name: String,
    pub description: String,
    pub input_schema_json: String,
    /// 有效只读（`read_only_hint.unwrap_or(false)`），保持既有消费方语义。
    pub read_only: bool,
    /// 远端声明原值：None=未声明，Some(false)=显式有副作用。
    pub read_only_hint: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpResourceDescriptor {
    pub uri: String,
    pub name: String,
    pub content_type: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpReadResourceResult {
    pub content_json: String,
    pub original_bytes: usize,
    pub returned_bytes: usize,
    pub truncated: bool,
    pub server_id: String,
    pub resource_uri: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpInvokeToolResult {
    pub is_error: bool,
    pub output_json: String,
    pub original_bytes: usize,
    pub returned_bytes: usize,
    pub truncated: bool,
    pub server_id: String,
    pub raw_tool_name: String,
}

#[async_trait]
pub trait McpClientPort: Send + Sync {
    async fn initialize(&self, request: McpInitializeRequest) -> Result<McpConnectionStatus>;

    async fn list_tools(&self, request: McpListToolsRequest) -> Result<Vec<McpToolDescriptor>>;

    async fn list_resources(
        &self,
        request: McpListResourcesRequest,
    ) -> Result<Vec<McpResourceDescriptor>>;

    async fn read_resource(&self, request: McpReadResourceRequest)
        -> Result<McpReadResourceResult>;

    async fn invoke_tool(&self, request: McpInvokeToolRequest) -> Result<McpInvokeToolResult>;

    async fn connection_status(&self, server_id: &str) -> Result<McpConnectionStatus>;

    async fn close(&self, server_id: &str) -> Result<()>;
}
