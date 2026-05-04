use anyhow::{anyhow, Result};
use async_trait::async_trait;
use sqlx::Row;
use uuid::Uuid;
use zen_agent_domain::{TaskId, ToolCallId, ToolCallLifecycleState, ToolCallRecord};
use zen_agent_ports::ToolCallStorePort;

use super::session_store::{format_timestamp, parse_timestamp};
use super::SqliteRuntimeStateStore;

#[async_trait]
impl ToolCallStorePort for SqliteRuntimeStateStore {
    async fn create_tool_call(&self, tool_call: ToolCallRecord) -> Result<ToolCallRecord> {
        sqlx::query(
            r#"
            INSERT INTO tool_calls (
                tool_call_id,
                task_id,
                session_id,
                tool_name,
                input_json,
                lifecycle_state,
                output_json,
                created_at,
                updated_at
            )
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
            "#,
        )
        .bind(tool_call.tool_call_id.0.to_string())
        .bind(tool_call.task_id.0.to_string())
        .bind(tool_call.session_id.0.to_string())
        .bind(tool_call.tool_name.clone())
        .bind(tool_call.input_json.clone())
        .bind(tool_call.lifecycle_state.as_str())
        .bind(tool_call.output_json.clone())
        .bind(format_timestamp(tool_call.created_at)?)
        .bind(format_timestamp(tool_call.updated_at)?)
        .execute(&self.pool)
        .await?;

        Ok(tool_call)
    }

    async fn get_tool_call(&self, tool_call_id: &ToolCallId) -> Result<Option<ToolCallRecord>> {
        let row = sqlx::query(
            r#"
            SELECT tool_call_id, task_id, session_id, tool_name, input_json, lifecycle_state, output_json, created_at, updated_at
            FROM tool_calls
            WHERE tool_call_id = ?1
            "#,
        )
        .bind(tool_call_id.0.to_string())
        .fetch_optional(&self.pool)
        .await?;

        row.map(map_tool_call_row).transpose()
    }

    async fn update_tool_call(&self, tool_call: ToolCallRecord) -> Result<ToolCallRecord> {
        sqlx::query(
            r#"
            UPDATE tool_calls
            SET tool_name = ?2,
                input_json = ?3,
                lifecycle_state = ?4,
                output_json = ?5,
                updated_at = ?6
            WHERE tool_call_id = ?1
            "#,
        )
        .bind(tool_call.tool_call_id.0.to_string())
        .bind(tool_call.tool_name.clone())
        .bind(tool_call.input_json.clone())
        .bind(tool_call.lifecycle_state.as_str())
        .bind(tool_call.output_json.clone())
        .bind(format_timestamp(tool_call.updated_at)?)
        .execute(&self.pool)
        .await?;

        Ok(tool_call)
    }

    async fn list_task_tool_calls(&self, task_id: &TaskId) -> Result<Vec<ToolCallRecord>> {
        let rows = sqlx::query(
            r#"
            SELECT tool_call_id, task_id, session_id, tool_name, input_json, lifecycle_state, output_json, created_at, updated_at
            FROM tool_calls
            WHERE task_id = ?1
            ORDER BY created_at ASC, tool_call_id ASC
            "#,
        )
        .bind(task_id.0.to_string())
        .fetch_all(&self.pool)
        .await?;

        rows.into_iter().map(map_tool_call_row).collect()
    }
}

fn map_tool_call_row(row: sqlx::sqlite::SqliteRow) -> Result<ToolCallRecord> {
    Ok(ToolCallRecord {
        tool_call_id: ToolCallId(Uuid::parse_str(row.get::<&str, _>("tool_call_id"))?),
        task_id: TaskId(Uuid::parse_str(row.get::<&str, _>("task_id"))?),
        session_id: zen_agent_domain::SessionId(Uuid::parse_str(row.get::<&str, _>("session_id"))?),
        tool_name: row.get("tool_name"),
        input_json: row.get("input_json"),
        lifecycle_state: parse_tool_call_lifecycle_state(row.get::<&str, _>("lifecycle_state"))?,
        output_json: row.get("output_json"),
        created_at: parse_timestamp(row.get::<&str, _>("created_at"))?,
        updated_at: parse_timestamp(row.get::<&str, _>("updated_at"))?,
    })
}

pub(crate) fn parse_tool_call_lifecycle_state(value: &str) -> Result<ToolCallLifecycleState> {
    match value {
        "REQUESTED" => Ok(ToolCallLifecycleState::Requested),
        "RUNNING" => Ok(ToolCallLifecycleState::Running),
        "SUCCEEDED" => Ok(ToolCallLifecycleState::Succeeded),
        "FAILED" => Ok(ToolCallLifecycleState::Failed),
        "DENIED" => Ok(ToolCallLifecycleState::Denied),
        _ => Err(anyhow!("unknown tool call lifecycle_state: {value}")),
    }
}
