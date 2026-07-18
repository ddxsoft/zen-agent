use anyhow::Result;
use async_trait::async_trait;
use zen_agent_domain::{SessionId, TaskId, TaskRecord};

#[async_trait]
pub trait TaskStorePort: Send + Sync {
    async fn create_task(&self, task: TaskRecord) -> Result<TaskRecord>;

    async fn get_task(&self, task_id: &TaskId) -> Result<Option<TaskRecord>>;

    async fn get_task_for_turn(
        &self,
        session_id: &SessionId,
        turn_id: &str,
    ) -> Result<Option<TaskRecord>>;

    async fn update_task(&self, task: TaskRecord) -> Result<TaskRecord>;

    async fn list_tasks(&self) -> Result<Vec<TaskRecord>>;

    async fn list_session_tasks(&self, session_id: &SessionId) -> Result<Vec<TaskRecord>>;

    async fn get_latest_task_for_session(
        &self,
        session_id: &SessionId,
    ) -> Result<Option<TaskRecord>>;
}
