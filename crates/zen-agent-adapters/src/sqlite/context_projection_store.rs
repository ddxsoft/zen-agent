use anyhow::Result;
use async_trait::async_trait;
use sqlx::Row;
use uuid::Uuid;
use zen_agent_domain::{
    CompactionCheckpointEvidence, CompactionCheckpointId, CompactionCheckpointRecord,
    CompressionLayer, SessionContextProjectionId, SessionContextProjectionRecord, SessionId,
    ToolOutputContextProjectionId, ToolOutputContextProjectionRecord,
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
                source_first_sequence_no,
                source_last_sequence_no,
                source_event_count,
                compression_reason,
                compressed_transcript,
                created_at,
                updated_at
            )
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)
            ON CONFLICT(session_id) DO UPDATE SET
                projection_id = excluded.projection_id,
                workspace_id = excluded.workspace_id,
                through_sequence_no = excluded.through_sequence_no,
                source_first_sequence_no = excluded.source_first_sequence_no,
                source_last_sequence_no = excluded.source_last_sequence_no,
                source_event_count = excluded.source_event_count,
                compression_reason = excluded.compression_reason,
                compressed_transcript = excluded.compressed_transcript,
                updated_at = excluded.updated_at
            "#,
        )
        .bind(projection.projection_id.0.to_string())
        .bind(projection.session_id.0.to_string())
        .bind(projection.workspace_id.clone())
        .bind(projection.through_sequence_no)
        .bind(projection.source_first_sequence_no)
        .bind(projection.source_last_sequence_no)
        .bind(projection.source_event_count as i64)
        .bind(projection.compression_reason.clone())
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
                source_first_sequence_no,
                source_last_sequence_no,
                source_event_count,
                compression_reason,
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

    async fn insert_tool_output_projection(
        &self,
        projection: ToolOutputContextProjectionRecord,
    ) -> Result<ToolOutputContextProjectionRecord> {
        sqlx::query(
            r#"
            INSERT INTO tool_output_context_projections (
                projection_id,
                session_id,
                task_id,
                tool_call_id,
                tool_name,
                original_output_json,
                compacted_output_json,
                evidence_json,
                created_at
            )
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
            "#,
        )
        .bind(projection.projection_id.0.to_string())
        .bind(projection.session_id.0.to_string())
        .bind(projection.task_id.clone())
        .bind(projection.tool_call_id.clone())
        .bind(projection.tool_name.clone())
        .bind(projection.original_output_json.clone())
        .bind(projection.compacted_output_json.clone())
        .bind(serde_json::to_string(&projection.evidence)?)
        .bind(format_timestamp(projection.created_at)?)
        .execute(&self.pool)
        .await?;

        Ok(projection)
    }

    async fn get_tool_output_projection(
        &self,
        tool_call_id: &str,
    ) -> Result<Option<ToolOutputContextProjectionRecord>> {
        let row = sqlx::query(
            r#"
            SELECT
                projection_id,
                session_id,
                task_id,
                tool_call_id,
                tool_name,
                original_output_json,
                compacted_output_json,
                evidence_json,
                created_at
            FROM tool_output_context_projections
            WHERE tool_call_id = ?1
            "#,
        )
        .bind(tool_call_id)
        .fetch_optional(&self.pool)
        .await?;

        row.map(map_tool_output_projection_row).transpose()
    }

    async fn insert_compaction_checkpoint(
        &self,
        checkpoint: CompactionCheckpointRecord,
    ) -> Result<CompactionCheckpointRecord> {
        checkpoint.validate()?;
        let evidence = &checkpoint.evidence;
        sqlx::query(
            r#"
            INSERT INTO compaction_checkpoints (
                checkpoint_id,
                session_id,
                layer,
                trigger_reason,
                source_sequence_start,
                source_sequence_end,
                input_bytes,
                output_bytes,
                input_units,
                output_units,
                retention_policy,
                dropped_policy,
                source_projection_id,
                retry_attempt_id,
                created_at
            )
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15)
            "#,
        )
        .bind(evidence.checkpoint_id.0.to_string())
        .bind(evidence.session_id.0.to_string())
        .bind(evidence.layer.as_str())
        .bind(evidence.trigger_reason.clone())
        .bind(evidence.source_sequence_start)
        .bind(evidence.source_sequence_end)
        .bind(i64::try_from(evidence.input_bytes)?)
        .bind(i64::try_from(evidence.output_bytes)?)
        .bind(i64::try_from(evidence.input_units)?)
        .bind(i64::try_from(evidence.output_units)?)
        .bind(evidence.retention_policy.clone())
        .bind(evidence.dropped_policy.clone())
        .bind(evidence.source_projection_id.clone())
        .bind(evidence.retry_attempt_id.clone())
        .bind(format_timestamp(evidence.created_at)?)
        .execute(&self.pool)
        .await?;

        Ok(checkpoint)
    }

    async fn get_latest_compaction_checkpoint(
        &self,
        session_id: &SessionId,
    ) -> Result<Option<CompactionCheckpointRecord>> {
        let row = sqlx::query(
            r#"
            SELECT
                checkpoint_id,
                session_id,
                layer,
                trigger_reason,
                source_sequence_start,
                source_sequence_end,
                input_bytes,
                output_bytes,
                input_units,
                output_units,
                retention_policy,
                dropped_policy,
                source_projection_id,
                retry_attempt_id,
                created_at
            FROM compaction_checkpoints
            WHERE session_id = ?1
            ORDER BY created_at DESC, checkpoint_id DESC
            LIMIT 1
            "#,
        )
        .bind(session_id.0.to_string())
        .fetch_optional(&self.pool)
        .await?;

        row.map(map_compaction_checkpoint_row).transpose()
    }
}

fn map_projection_row(row: sqlx::sqlite::SqliteRow) -> Result<SessionContextProjectionRecord> {
    let through_sequence_no: i64 = row.get("through_sequence_no");
    let source_event_count: i64 = row.get("source_event_count");
    Ok(SessionContextProjectionRecord {
        projection_id: SessionContextProjectionId(Uuid::parse_str(
            row.get::<&str, _>("projection_id"),
        )?),
        session_id: SessionId(Uuid::parse_str(row.get::<&str, _>("session_id"))?),
        workspace_id: row.get("workspace_id"),
        through_sequence_no,
        source_first_sequence_no: row.get("source_first_sequence_no"),
        source_last_sequence_no: row.get("source_last_sequence_no"),
        source_event_count: usize::try_from(source_event_count)?,
        compression_reason: row.get("compression_reason"),
        compressed_transcript: row.get("compressed_transcript"),
        created_at: parse_timestamp(row.get::<&str, _>("created_at"))?,
        updated_at: parse_timestamp(row.get::<&str, _>("updated_at"))?,
    })
}

fn map_tool_output_projection_row(
    row: sqlx::sqlite::SqliteRow,
) -> Result<ToolOutputContextProjectionRecord> {
    Ok(ToolOutputContextProjectionRecord {
        projection_id: ToolOutputContextProjectionId(Uuid::parse_str(
            row.get::<&str, _>("projection_id"),
        )?),
        session_id: SessionId(Uuid::parse_str(row.get::<&str, _>("session_id"))?),
        task_id: row.get("task_id"),
        tool_call_id: row.get("tool_call_id"),
        tool_name: row.get("tool_name"),
        original_output_json: row.get("original_output_json"),
        compacted_output_json: row.get("compacted_output_json"),
        evidence: serde_json::from_str(row.get::<&str, _>("evidence_json"))?,
        created_at: parse_timestamp(row.get::<&str, _>("created_at"))?,
    })
}

fn map_compaction_checkpoint_row(
    row: sqlx::sqlite::SqliteRow,
) -> Result<CompactionCheckpointRecord> {
    let input_bytes: i64 = row.get("input_bytes");
    let output_bytes: i64 = row.get("output_bytes");
    let input_units: i64 = row.get("input_units");
    let output_units: i64 = row.get("output_units");
    let record = CompactionCheckpointRecord {
        evidence: CompactionCheckpointEvidence {
            checkpoint_id: CompactionCheckpointId(Uuid::parse_str(
                row.get::<&str, _>("checkpoint_id"),
            )?),
            session_id: SessionId(Uuid::parse_str(row.get::<&str, _>("session_id"))?),
            layer: parse_compression_layer(row.get::<&str, _>("layer"))?,
            trigger_reason: row.get("trigger_reason"),
            source_sequence_start: row.get("source_sequence_start"),
            source_sequence_end: row.get("source_sequence_end"),
            input_bytes: usize::try_from(input_bytes)?,
            output_bytes: usize::try_from(output_bytes)?,
            input_units: usize::try_from(input_units)?,
            output_units: usize::try_from(output_units)?,
            retention_policy: row.get("retention_policy"),
            dropped_policy: row.get("dropped_policy"),
            source_projection_id: row.get("source_projection_id"),
            retry_attempt_id: row.get("retry_attempt_id"),
            created_at: parse_timestamp(row.get::<&str, _>("created_at"))?,
        },
    };
    record.validate()?;
    Ok(record)
}

fn parse_compression_layer(value: &str) -> Result<CompressionLayer> {
    match value {
        "none" => Ok(CompressionLayer::None),
        "tool_output_compaction" => Ok(CompressionLayer::ToolOutputCompaction),
        "microcompact" => Ok(CompressionLayer::Microcompact),
        "session_memory_checkpoint" => Ok(CompressionLayer::SessionMemoryCheckpoint),
        "reactive_retry_compaction" => Ok(CompressionLayer::ReactiveRetryCompaction),
        other => Err(anyhow::anyhow!("unknown compression layer: {other}")),
    }
}
