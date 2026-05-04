use anyhow::{anyhow, Result};
use async_trait::async_trait;
use sqlx::Row;
use uuid::Uuid;
use zen_agent_domain::{MemoryId, MemoryRecord, MemoryScope, SessionId, TaskId};
use zen_agent_ports::MemoryStorePort;

use super::session_store::{format_timestamp, parse_timestamp};
use super::SqliteRuntimeStateStore;

#[async_trait]
impl MemoryStorePort for SqliteRuntimeStateStore {
    async fn create_memory(&self, memory: MemoryRecord) -> Result<MemoryRecord> {
        memory.validate()?;

        sqlx::query(
            r#"
            INSERT INTO memories (
                memory_id,
                workspace_id,
                scope,
                session_id,
                source_task_id,
                title,
                content,
                created_at,
                updated_at
            )
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
            "#,
        )
        .bind(memory.memory_id.0.to_string())
        .bind(memory.workspace_id.clone())
        .bind(memory.scope.as_str())
        .bind(memory.session_id.as_ref().map(|id| id.0.to_string()))
        .bind(memory.source_task_id.as_ref().map(|id| id.0.to_string()))
        .bind(memory.title.clone())
        .bind(memory.content.clone())
        .bind(format_timestamp(memory.created_at)?)
        .bind(format_timestamp(memory.updated_at)?)
        .execute(&self.pool)
        .await?;

        Ok(memory)
    }

    async fn update_memory(&self, memory: MemoryRecord) -> Result<MemoryRecord> {
        memory.validate()?;

        sqlx::query(
            r#"
            UPDATE memories
            SET workspace_id = ?2,
                scope = ?3,
                session_id = ?4,
                source_task_id = ?5,
                title = ?6,
                content = ?7,
                updated_at = ?8
            WHERE memory_id = ?1
            "#,
        )
        .bind(memory.memory_id.0.to_string())
        .bind(memory.workspace_id.clone())
        .bind(memory.scope.as_str())
        .bind(memory.session_id.as_ref().map(|id| id.0.to_string()))
        .bind(memory.source_task_id.as_ref().map(|id| id.0.to_string()))
        .bind(memory.title.clone())
        .bind(memory.content.clone())
        .bind(format_timestamp(memory.updated_at)?)
        .execute(&self.pool)
        .await?;

        Ok(memory)
    }

    async fn get_memory(&self, memory_id: &MemoryId) -> Result<Option<MemoryRecord>> {
        let row = sqlx::query(
            r#"
            SELECT memory_id, workspace_id, scope, session_id, source_task_id, title, content, created_at, updated_at
            FROM memories
            WHERE memory_id = ?1
            "#,
        )
        .bind(memory_id.0.to_string())
        .fetch_optional(&self.pool)
        .await?;

        row.map(map_memory_row).transpose()
    }

    async fn list_memories_for_context(
        &self,
        workspace_id: &str,
        session_id: Option<&SessionId>,
    ) -> Result<Vec<MemoryRecord>> {
        let rows = sqlx::query(
            r#"
            SELECT memory_id, workspace_id, scope, session_id, source_task_id, title, content, created_at, updated_at
            FROM memories
            WHERE
                scope = 'USER'
                OR (scope = 'WORKSPACE' AND workspace_id = ?1)
                OR (scope = 'SESSION' AND workspace_id = ?1 AND session_id = ?2)
            ORDER BY
                CASE scope
                    WHEN 'USER' THEN 0
                    WHEN 'WORKSPACE' THEN 1
                    WHEN 'SESSION' THEN 2
                    ELSE 9
                END ASC,
                updated_at DESC,
                memory_id DESC
            "#,
        )
        .bind(workspace_id)
        .bind(session_id.map(|id| id.0.to_string()))
        .fetch_all(&self.pool)
        .await?;

        rows.into_iter().map(map_memory_row).collect()
    }
}

fn map_memory_row(row: sqlx::sqlite::SqliteRow) -> Result<MemoryRecord> {
    Ok(MemoryRecord {
        memory_id: MemoryId(Uuid::parse_str(row.get::<&str, _>("memory_id"))?),
        workspace_id: row.get("workspace_id"),
        scope: parse_memory_scope(row.get::<&str, _>("scope"))?,
        session_id: row
            .get::<Option<String>, _>("session_id")
            .map(|value| Uuid::parse_str(&value))
            .transpose()?
            .map(SessionId),
        source_task_id: row
            .get::<Option<String>, _>("source_task_id")
            .map(|value| Uuid::parse_str(&value))
            .transpose()?
            .map(TaskId),
        title: row.get("title"),
        content: row.get("content"),
        created_at: parse_timestamp(row.get::<&str, _>("created_at"))?,
        updated_at: parse_timestamp(row.get::<&str, _>("updated_at"))?,
    })
}

fn parse_memory_scope(value: &str) -> Result<MemoryScope> {
    match value {
        "USER" => Ok(MemoryScope::User),
        "WORKSPACE" => Ok(MemoryScope::Workspace),
        "SESSION" => Ok(MemoryScope::Session),
        _ => Err(anyhow!("unknown memory scope: {value}")),
    }
}
