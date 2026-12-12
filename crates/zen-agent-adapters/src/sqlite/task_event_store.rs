use anyhow::{anyhow, Result};
use async_trait::async_trait;
use sqlx::Row;
use uuid::Uuid;
use zen_agent_domain::{TaskEventId, TaskEventKind, TaskEventRecord, TaskId};
use zen_agent_ports::TaskEventStorePort;

use super::session_store::{format_timestamp, parse_timestamp};
use super::SqliteRuntimeStateStore;

#[async_trait]
impl TaskEventStorePort for SqliteRuntimeStateStore {
    async fn append_task_event(&self, event: TaskEventRecord) -> Result<TaskEventRecord> {
        sqlx::query(
            r#"
            INSERT INTO task_events (
                event_id,
                task_id,
                sequence_no,
                event_kind,
                payload_json,
                recorded_at
            )
            VALUES (?1, ?2, ?3, ?4, ?5, ?6)
            "#,
        )
        .bind(event.event_id.0.to_string())
        .bind(event.task_id.0.to_string())
        .bind(event.sequence_no)
        .bind(event.event_kind.as_str())
        .bind(event.payload_json.clone())
        .bind(format_timestamp(event.recorded_at)?)
        .execute(&self.pool)
        .await?;

        self.notify_runtime_event(super::RuntimeEventNotice::Task(event.task_id.clone()));
        Ok(event)
    }

    async fn list_task_events(&self, task_id: &TaskId) -> Result<Vec<TaskEventRecord>> {
        let rows = sqlx::query(
            r#"
            SELECT event_id, task_id, sequence_no, event_kind, payload_json, recorded_at
            FROM task_events
            WHERE task_id = ?1
            ORDER BY sequence_no ASC
            "#,
        )
        .bind(task_id.0.to_string())
        .fetch_all(&self.read_pool)
        .await?;

        rows.into_iter().map(map_task_event_row).collect()
    }

    async fn list_task_events_after(
        &self,
        task_id: &TaskId,
        after_sequence_no: i64,
    ) -> Result<Vec<TaskEventRecord>> {
        let rows = sqlx::query(
            r#"
            SELECT event_id, task_id, sequence_no, event_kind, payload_json, recorded_at
            FROM task_events
            WHERE task_id = ?1 AND sequence_no > ?2
            ORDER BY sequence_no ASC
            "#,
        )
        .bind(task_id.0.to_string())
        .bind(after_sequence_no)
        .fetch_all(&self.read_pool)
        .await?;

        rows.into_iter().map(map_task_event_row).collect()
    }
}

fn map_task_event_row(row: sqlx::sqlite::SqliteRow) -> Result<TaskEventRecord> {
    Ok(TaskEventRecord {
        event_id: TaskEventId(Uuid::parse_str(row.get::<&str, _>("event_id"))?),
        task_id: TaskId(Uuid::parse_str(row.get::<&str, _>("task_id"))?),
        sequence_no: row.get("sequence_no"),
        event_kind: parse_task_event_kind(row.get::<&str, _>("event_kind"))?,
        payload_json: row.get("payload_json"),
        recorded_at: parse_timestamp(row.get::<&str, _>("recorded_at"))?,
    })
}

fn parse_task_event_kind(value: &str) -> Result<TaskEventKind> {
    match value {
        "TaskCreated" => Ok(TaskEventKind::TaskCreated),
        "TaskTransitioned" => Ok(TaskEventKind::TaskTransitioned),
        "subagent.spawn.requested" => Ok(TaskEventKind::SubagentSpawnRequested),
        "subagent.spawn.decided" => Ok(TaskEventKind::SubagentSpawnDecided),
        "subagent.state_changed" => Ok(TaskEventKind::SubagentStateChanged),
        "subagent.dispatch.committed" => Ok(TaskEventKind::SubagentDispatchCommitted),
        _ => Err(anyhow!("unknown task event_kind: {value}")),
    }
}
