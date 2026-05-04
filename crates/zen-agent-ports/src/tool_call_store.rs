use anyhow::Result;
use async_trait::async_trait;
use zen_agent_domain::{TaskId, ToolCallId, ToolCallRecord};

#[async_trait]
pub trait ToolCallStorePort: Send + Sync {
    async fn create_tool_call(&self, tool_call: ToolCallRecord) -> Result<ToolCallRecord>;

    async fn get_tool_call(&self, tool_call_id: &ToolCallId) -> Result<Option<ToolCallRecord>>;

    async fn update_tool_call(&self, tool_call: ToolCallRecord) -> Result<ToolCallRecord>;

    async fn list_task_tool_calls(&self, task_id: &TaskId) -> Result<Vec<ToolCallRecord>>;
}
