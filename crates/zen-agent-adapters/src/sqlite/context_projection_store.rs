use anyhow::Result;
use async_trait::async_trait;
use sqlx::Row;
use uuid::Uuid;
use zen_agent_domain::{
    SessionContextProjectionId, SessionContextProjectionRecord, SessionId,
};
use zen_agent_ports::ContextProjectionStorePort;

use super::session_store::{format_timestamp, parse_timestamp};
use super::SqliteRuntimeStateStore;

#[async_trait]
impl ContextProjectionStorePort for SqliteRuntimeStateStore {
    async fn upsert_latest_session_projection(
        &self,
        projection: SessionContextProjectionRecord,
    ) -> Result<SessionContextProjectionRecord> {
        projection.validate()?;

        sqlx::query(
            r#"
            INSERT INTO session_context_projections (
                projection_id,
                session_id,
                workspace_id,
                through_sequence_no,
                compressed_transcript,
                created_at,
                updated_at
            )
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
            ON CONFLICT(session_id) DO UPDATE SET
                projection_id = excluded.projection_id,
                workspace_id = excluded.workspace_id,
                through_sequence_no = excluded.through_sequence_no,
                compressed_transcript = excluded.compressed_transcript,
                updated_at = excluded.updated_at
            "#,
        )
        .bind(projection.projection_id.0.to_string())
        .bind(projection.session_id.0.to_string())
        .bind(projection.workspace_id.clone())
        .bind(projection.through_sequence_no)
        .bind(projection.compressed_transcript.clone())
        .bind(format_timestamp(projection.created_at)?)
        .bind(format_timestamp(projection.updated_at)?)
        .execute(&self.pool)
        .await?;

        Ok(projection)
    }

    async fn get_latest_session_projection(
        &self,
        session_id: &SessionId,
    ) -> Result<Option<SessionContextProjectionRecord>> {
        let row = sqlx::query(
            r#"
            SELECT
                projection_id,
                session_id,
                workspace_id,
                through_sequence_no,
                compressed_transcript,
                created_at,
                updated_at
            FROM session_context_projections
            WHERE session_id = ?1
            "#,
        )
        .bind(session_id.0.to_string())
        .fetch_optional(&self.pool)
        .await?;

        row.map(map_projection_row).transpose()
    }
}

fn map_projection_row(row: sqlx::sqlite::SqliteRow) -> Result<SessionContextProjectionRecord> {
    Ok(SessionContextProjectionRecord {
        projection_id: SessionContextProjectionId(Uuid::parse_str(
            row.get::<&str, _>("projection_id"),
        )?),
        session_id: SessionId(Uuid::parse_str(row.get::<&str, _>("session_id"))?),
        workspace_id: row.get("workspace_id"),
        through_sequence_no: row.get("through_sequence_no"),
        compressed_transcript: row.get("compressed_transcript"),
        created_at: parse_timestamp(row.get::<&str, _>("created_at"))?,
        updated_at: parse_timestamp(row.get::<&str, _>("updated_at"))?,
    })
}
