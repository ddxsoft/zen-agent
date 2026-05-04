use anyhow::Result;
use async_trait::async_trait;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolExecutionContext {
    pub workspace_id: String,
    pub session_id: String,
    pub task_id: String,
}

impl ToolExecutionContext {
    pub fn test_default() -> Self {
        Self {
            workspace_id: "default".to_owned(),
            session_id: "00000000-0000-0000-0000-000000000000".to_owned(),
            task_id: "00000000-0000-0000-0000-000000000000".to_owned(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolExecutionRequest {
    pub tool_name: String,
    pub input_json: String,
    pub context: ToolExecutionContext,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolExecutionResult {
    pub output_json: String,
}

#[async_trait]
pub trait ToolExecutorPort: Send + Sync {
    async fn execute_tool(&self, request: ToolExecutionRequest) -> Result<ToolExecutionResult>;
}
