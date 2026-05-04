use anyhow::Result;
use async_trait::async_trait;
use zen_agent_domain::{TaskEventRecord, TaskId};

#[async_trait]
pub trait TaskEventStorePort: Send + Sync {
    async fn append_task_event(&self, event: TaskEventRecord) -> Result<TaskEventRecord>;

    async fn list_task_events(&self, task_id: &TaskId) -> Result<Vec<TaskEventRecord>>;
}
