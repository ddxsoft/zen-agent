use anyhow::{anyhow, Result};
use async_trait::async_trait;
use sqlx::Row;
use uuid::Uuid;
use zen_agent_domain::{SessionId, TaskId, TaskLifecycleState, TaskRecord};
use zen_agent_ports::TaskStorePort;

use super::session_store::{format_timestamp, parse_timestamp};
use super::SqliteRuntimeStateStore;

#[async_trait]
impl TaskStorePort for SqliteRuntimeStateStore {
    async fn create_task(&self, task: TaskRecord) -> Result<TaskRecord> {
        sqlx::query(
            r#"
            INSERT INTO tasks (
                task_id,
                session_id,
                turn_id,
                workspace_id,
                input_text,
                lifecycle_state,
                created_at,
                updated_at
            )
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
            "#,
        )
        .bind(task.task_id.0.to_string())
        .bind(task.session_id.0.to_string())
        .bind(task.turn_id.clone())
        .bind(task.workspace_id.clone())
        .bind(task.input_text.clone())
        .bind(task.lifecycle_state.as_str())
        .bind(format_timestamp(task.created_at)?)
        .bind(format_timestamp(task.updated_at)?)
        .execute(&self.pool)
        .await?;

        Ok(task)
    }

    async fn get_task(&self, task_id: &TaskId) -> Result<Option<TaskRecord>> {
        let row = sqlx::query(
            r#"
            SELECT task_id, session_id, COALESCE(turn_id, '') AS turn_id, workspace_id, input_text, lifecycle_state, created_at, updated_at
            FROM tasks
            WHERE task_id = ?1
            "#,
        )
        .bind(task_id.0.to_string())
        .fetch_optional(&self.pool)
        .await?;

        row.map(map_task_row).transpose()
    }

    async fn get_task_for_turn(
        &self,
        session_id: &SessionId,
        turn_id: &str,
    ) -> Result<Option<TaskRecord>> {
        let row = sqlx::query(
            r#"
            SELECT task_id, session_id, COALESCE(turn_id, '') AS turn_id, workspace_id, input_text, lifecycle_state, created_at, updated_at
            FROM tasks
            WHERE session_id = ?1 AND turn_id = ?2
            "#,
        )
        .bind(session_id.0.to_string())
        .bind(turn_id)
        .fetch_optional(&self.pool)
        .await?;

        row.map(map_task_row).transpose()
    }

    async fn update_task(&self, task: TaskRecord) -> Result<TaskRecord> {
        sqlx::query(
            r#"
            UPDATE tasks
            SET workspace_id = ?2,
                input_text = ?3,
                lifecycle_state = ?4,
                updated_at = ?5
            WHERE task_id = ?1
            "#,
        )
        .bind(task.task_id.0.to_string())
        .bind(task.workspace_id.clone())
        .bind(task.input_text.clone())
        .bind(task.lifecycle_state.as_str())
        .bind(format_timestamp(task.updated_at)?)
        .execute(&self.pool)
        .await?;

        Ok(task)
    }

    async fn list_tasks(&self) -> Result<Vec<TaskRecord>> {
        let rows = sqlx::query(
            r#"
            SELECT task_id, session_id, COALESCE(turn_id, '') AS turn_id, workspace_id, input_text, lifecycle_state, created_at, updated_at
            FROM tasks
            ORDER BY created_at DESC, task_id DESC
            "#,
        )
        .fetch_all(&self.pool)
        .await?;

        rows.into_iter().map(map_task_row).collect()
    }

    async fn list_session_tasks(&self, session_id: &SessionId) -> Result<Vec<TaskRecord>> {
        let rows = sqlx::query(
            r#"
            SELECT task_id, session_id, COALESCE(turn_id, '') AS turn_id, workspace_id, input_text, lifecycle_state, created_at, updated_at
            FROM tasks
            WHERE session_id = ?1
            ORDER BY created_at ASC, task_id ASC
            "#,
        )
        .bind(session_id.0.to_string())
        .fetch_all(&self.pool)
        .await?;

        rows.into_iter().map(map_task_row).collect()
    }

    async fn get_latest_task_for_session(
        &self,
        session_id: &SessionId,
    ) -> Result<Option<TaskRecord>> {
        let row = sqlx::query(
            r#"
            SELECT task_id, session_id, COALESCE(turn_id, '') AS turn_id, workspace_id, input_text, lifecycle_state, created_at, updated_at
            FROM tasks
            WHERE session_id = ?1
            ORDER BY created_at DESC, task_id DESC
            LIMIT 1
            "#,
        )
        .bind(session_id.0.to_string())
        .fetch_optional(&self.pool)
        .await?;

        row.map(map_task_row).transpose()
    }
}

fn map_task_row(row: sqlx::sqlite::SqliteRow) -> Result<TaskRecord> {
    Ok(TaskRecord {
        task_id: TaskId(Uuid::parse_str(row.get::<&str, _>("task_id"))?),
        session_id: SessionId(Uuid::parse_str(row.get::<&str, _>("session_id"))?),
        turn_id: row.get("turn_id"),
        workspace_id: row.get("workspace_id"),
        input_text: row.get("input_text"),
        lifecycle_state: parse_task_lifecycle_state(row.get::<&str, _>("lifecycle_state"))?,
        created_at: parse_timestamp(row.get::<&str, _>("created_at"))?,
        updated_at: parse_timestamp(row.get::<&str, _>("updated_at"))?,
    })
}

pub(crate) fn parse_task_lifecycle_state(value: &str) -> Result<TaskLifecycleState> {
    match value {
        "QUEUED" => Ok(TaskLifecycleState::Queued),
        "PLANNED" => Ok(TaskLifecycleState::Planned),
        "EXECUTING" => Ok(TaskLifecycleState::Executing),
        "WAITING_TOOL" => Ok(TaskLifecycleState::WaitingTool),
        "WAITING_APPROVAL" => Ok(TaskLifecycleState::WaitingApproval),
        "COMPLETED" => Ok(TaskLifecycleState::Completed),
        "FAILED" => Ok(TaskLifecycleState::Failed),
        "CANCELED" => Ok(TaskLifecycleState::Canceled),
        _ => Err(anyhow!("unknown task lifecycle_state: {value}")),
    }
}
