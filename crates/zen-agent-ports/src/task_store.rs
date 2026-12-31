use anyhow::Result;
use async_trait::async_trait;
use zen_agent_domain::{SessionId, TaskId, TaskRecord};

#[async_trait]
pub trait TaskStorePort: Send + Sync {
    async fn update_task_for_owner(
        &self,
        _owner: &zen_agent_domain::UserId,
        _task: TaskRecord,
    ) -> Result<TaskRecord> {
        anyhow::bail!("team.scope.unavailable")
    }
    async fn get_task_for_owner(
        &self,
        _owner: &zen_agent_domain::UserId,
        _task: &TaskId,
    ) -> Result<Option<TaskRecord>> {
        anyhow::bail!("team.scope.unavailable")
    }
    async fn list_tasks_for_owner(
        &self,
        _owner: &zen_agent_domain::UserId,
        _limit: usize,
    ) -> Result<Vec<TaskRecord>> {
        anyhow::bail!("team.scope.unavailable")
    }
    async fn list_session_tasks_for_owner(
        &self,
        _owner: &zen_agent_domain::UserId,
        _session_id: &SessionId,
        _limit: usize,
    ) -> Result<Vec<TaskRecord>> {
        anyhow::bail!("team.scope.unavailable")
    }

    async fn create_task(&self, task: TaskRecord) -> Result<TaskRecord>;

    async fn create_prompt_task_with_preset(
        &self,
        task: TaskRecord,
        preset: Option<zen_agent_domain::SubagentPreset>,
    ) -> Result<TaskRecord> {
        anyhow::ensure!(preset.is_none(), "subagent.unavailable");
        self.create_task(task).await
    }

    async fn get_task(&self, task_id: &TaskId) -> Result<Option<TaskRecord>>;

    /// Actorless diagnostics may read metadata for a local, non-project user
    /// session only. Implementations must scope before decoding task data.
    async fn get_local_task_for_diagnostics(&self, _id: &TaskId) -> Result<Option<TaskRecord>> {
        Ok(None)
    }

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

    /// Atomically claims a `QUEUED` delegated subtask (`relationship_kind = 'delegated_subtask'`)
    /// whose session is not governance-stopped and whose owner/project remain enabled,
    /// transitioning `lifecycle_state` from `QUEUED` to `EXECUTING` inside a single write transaction.
    async fn claim_queued_delegated_subtask(
        &self,
        _task_id: Option<&TaskId>,
    ) -> Result<Option<TaskRecord>> {
        Ok(None)
    }
}
