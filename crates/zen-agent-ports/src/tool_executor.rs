use anyhow::Result;
use async_trait::async_trait;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolExecutionRequest {
    pub tool_name: String,
    pub input_json: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolExecutionResult {
    pub output_json: String,
}

#[async_trait]
pub trait ToolExecutorPort: Send + Sync {
    async fn execute_tool(&self, request: ToolExecutionRequest) -> Result<ToolExecutionResult>;
}
