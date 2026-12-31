use anyhow::{Context, Result};
use async_trait::async_trait;
use sqlx::Row;
use uuid::Uuid;
use zen_agent_domain::{
    CompactionCheckpointEvidence, CompactionCheckpointId, CompactionCheckpointRecord,
    CompressionLayer, FrontierStoreBreakerRecord, FrontierStoreFailureEvidence,
    LlmCompactionAttemptId, LlmCompactionAttemptRecord, LlmCompactionAttemptState,
    LlmCompactionBreakerReason, LlmCompactionBreakerRecord, LlmCompactionBreakerState,
    LlmCompactionMode, LlmCompactionValidationFailure, SemanticFoldBreakerReason,
    SemanticFoldBreakerRecord, SemanticFoldBreakerState, SessionContextProjectionId,
    SessionContextProjectionRecord, SessionId, ToolOutputContextProjectionId,
    ToolOutputContextProjectionRecord,
};
use zen_agent_ports::{
    ContextProjectionStorePort, FrontierCommitCommand, FrontierCommitOutcome,
    ProjectionRepairCommand, ProjectionRepairOutcome, SessionProjectionPayloadEncoding,
    SessionProjectionRowEnvelope, SessionProjectionRowToken, UnreadableSessionProjection,
};

use super::session_store::{format_timestamp, parse_timestamp};
use super::SqliteRuntimeStateStore;

#[async_trait]
impl ContextProjectionStorePort for SqliteRuntimeStateStore {
    async fn compare_and_advance_session_frontier(
        &self,
        command: FrontierCommitCommand,
    ) -> Result<FrontierCommitOutcome> {
        self.compare_and_advance_frontier(command).await
    }

    async fn compare_and_repair_session_projection(
        &self,
        command: ProjectionRepairCommand,
    ) -> Result<ProjectionRepairOutcome> {
        self.compare_and_repair_frontier(command).await
    }

    async fn get_frontier_store_breaker(
        &self,
        session_id: &SessionId,
    ) -> Result<Option<FrontierStoreBreakerRecord>> {
        self.load_frontier_store_breaker(session_id).await
    }

    async fn upsert_frontier_store_breaker(
        &self,
        record: FrontierStoreBreakerRecord,
    ) -> Result<FrontierStoreBreakerRecord> {
        self.persist_frontier_store_breaker(record).await
    }

    async fn insert_frontier_store_failure(
        &self,
        evidence: FrontierStoreFailureEvidence,
    ) -> Result<FrontierStoreFailureEvidence> {
        self.persist_frontier_store_failure(evidence).await
    }

    async fn get_frontier_checkpoint_by_projection_id(
        &self,
        projection_id: &SessionContextProjectionId,
    ) -> Result<Option<CompactionCheckpointRecord>> {
        self.load_frontier_checkpoint_by_projection_id(projection_id)
            .await
    }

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
                payload_encoding,
                created_at,
                updated_at
            )
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)
            ON CONFLICT(session_id) DO UPDATE SET
                projection_id = excluded.projection_id,
                workspace_id = excluded.workspace_id,
                through_sequence_no = excluded.through_sequence_no,
                source_first_sequence_no = excluded.source_first_sequence_no,
                source_last_sequence_no = excluded.source_last_sequence_no,
                source_event_count = excluded.source_event_count,
                compression_reason = excluded.compression_reason,
                compressed_transcript = excluded.compressed_transcript,
                payload_encoding = excluded.payload_encoding,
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
        .bind(
            if projection.compression_reason == "deterministic_frontier_v1" {
                "deterministic_frontier_json_v1"
            } else {
                "legacy_transcript_v0190"
            },
        )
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

        row.map(map_projection_row)
            .transpose()
            .context(UnreadableSessionProjection)
    }

    async fn get_latest_session_projection_row_envelope(
        &self,
        session_id: &SessionId,
    ) -> Result<Option<SessionProjectionRowEnvelope>> {
        let row = sqlx::query(
            r#"
            SELECT projection_id, session_id, workspace_id, through_sequence_no,
                   source_first_sequence_no, source_last_sequence_no, source_event_count,
                   compression_reason, compressed_transcript, payload_encoding,
                   created_at, updated_at
            FROM session_context_projections
            WHERE session_id = ?1
            "#,
        )
        .bind(session_id.0.to_string())
        .fetch_optional(&self.pool)
        .await?;

        row.map(map_projection_envelope_row)
            .transpose()
            .context(UnreadableSessionProjection)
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

    async fn upsert_llm_compaction_breaker(
        &self,
        breaker: LlmCompactionBreakerRecord,
    ) -> Result<LlmCompactionBreakerRecord> {
        breaker.validate()?;
        sqlx::query(
            r#"
            INSERT INTO llm_compaction_breakers (
                session_id, state, reason, consecutive_failures, opened_at,
                half_open_probe_started_at, latest_attempt_id, updated_at
            )
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
            ON CONFLICT(session_id) DO UPDATE SET
                state = excluded.state,
                reason = excluded.reason,
                consecutive_failures = excluded.consecutive_failures,
                opened_at = excluded.opened_at,
                half_open_probe_started_at = excluded.half_open_probe_started_at,
                latest_attempt_id = excluded.latest_attempt_id,
                updated_at = excluded.updated_at
            "#,
        )
        .bind(breaker.session_id.0.to_string())
        .bind(breaker.state.as_str())
        .bind(breaker.reason.map(|reason| reason.as_str().to_owned()))
        .bind(i64::from(breaker.consecutive_failures))
        .bind(breaker.opened_at.map(format_timestamp).transpose()?)
        .bind(
            breaker
                .half_open_probe_started_at
                .map(format_timestamp)
                .transpose()?,
        )
        .bind(
            breaker
                .latest_attempt_id
                .as_ref()
                .map(|attempt_id| attempt_id.0.to_string()),
        )
        .bind(format_timestamp(breaker.updated_at)?)
        .execute(&self.pool)
        .await?;
        Ok(breaker)
    }

    async fn get_llm_compaction_breaker(
        &self,
        session_id: &SessionId,
    ) -> Result<Option<LlmCompactionBreakerRecord>> {
        let row = sqlx::query(
            r#"
            SELECT session_id, state, reason, consecutive_failures, opened_at,
                   half_open_probe_started_at, latest_attempt_id, updated_at
            FROM llm_compaction_breakers
            WHERE session_id = ?1
            "#,
        )
        .bind(session_id.0.to_string())
        .fetch_optional(&self.pool)
        .await?;
        row.map(map_llm_compaction_breaker_row).transpose()
    }

    async fn insert_llm_compaction_attempt(
        &self,
        attempt: LlmCompactionAttemptRecord,
    ) -> Result<LlmCompactionAttemptRecord> {
        attempt.validate()?;
        sqlx::query(
            r#"
            INSERT INTO llm_compaction_attempts (
                attempt_id, session_id, checkpoint_id, layer, mode, provider_label,
                model_label, input_units, output_units, result_state, fallback_reason,
                validation_failure, breaker_reason, cost_micros, created_at
            )
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15)
            "#,
        )
        .bind(attempt.attempt_id.0.to_string())
        .bind(attempt.session_id.0.to_string())
        .bind(
            attempt
                .checkpoint_id
                .as_ref()
                .map(|checkpoint_id| checkpoint_id.0.to_string()),
        )
        .bind(attempt.layer.as_str())
        .bind(attempt.mode.as_str())
        .bind(attempt.provider_label.clone())
        .bind(attempt.model_label.clone())
        .bind(i64::from(attempt.input_units))
        .bind(i64::from(attempt.output_units))
        .bind(attempt.result_state.as_str())
        .bind(attempt.fallback_reason.clone())
        .bind(
            attempt
                .validation_failure
                .map(|failure| failure.as_str().to_owned()),
        )
        .bind(
            attempt
                .breaker_reason
                .map(|reason| reason.as_str().to_owned()),
        )
        .bind(attempt.cost_micros.map(i64::try_from).transpose()?)
        .bind(format_timestamp(attempt.created_at)?)
        .execute(&self.pool)
        .await?;
        Ok(attempt)
    }

    async fn get_latest_llm_compaction_attempt(
        &self,
        session_id: &SessionId,
    ) -> Result<Option<LlmCompactionAttemptRecord>> {
        let row = sqlx::query(
            r#"
            SELECT attempt_id, session_id, checkpoint_id, layer, mode, provider_label,
                   model_label, input_units, output_units, result_state, fallback_reason,
                   validation_failure, breaker_reason, cost_micros, created_at
            FROM llm_compaction_attempts
            WHERE session_id = ?1
            ORDER BY created_at DESC, attempt_id DESC
            LIMIT 1
            "#,
        )
        .bind(session_id.0.to_string())
        .fetch_optional(&self.pool)
        .await?;
        row.map(map_llm_compaction_attempt_row).transpose()
    }

    #[allow(clippy::too_many_arguments)]
    async fn get_semantic_fold_breaker(
        &self,
        workspace_id: &str,
        route_id: &str,
        provider_id: &str,
        model_id: &str,
        data_processing_policy_id: &str,
        data_processing_policy_revision: u16,
    ) -> Result<Option<SemanticFoldBreakerRecord>> {
        if [
            workspace_id,
            route_id,
            provider_id,
            model_id,
            data_processing_policy_id,
        ]
        .iter()
        .any(|value| value.trim().is_empty())
            || data_processing_policy_revision == 0
        {
            anyhow::bail!("semantic fold breaker identity is invalid");
        }
        let row = sqlx::query(
            r#"
            SELECT workspace_id, route_id, provider_id, model_id,
                   data_processing_policy_id, data_processing_policy_revision,
                   state, reason, consecutive_failures, opened_at,
                   half_open_probe_started_at, updated_at
            FROM semantic_fold_breakers
            WHERE workspace_id = ?1 AND route_id = ?2 AND provider_id = ?3
              AND model_id = ?4 AND data_processing_policy_id = ?5
              AND data_processing_policy_revision = ?6
            "#,
        )
        .bind(workspace_id)
        .bind(route_id)
        .bind(provider_id)
        .bind(model_id)
        .bind(data_processing_policy_id)
        .bind(i64::from(data_processing_policy_revision))
        .fetch_optional(&self.pool)
        .await?;
        row.map(map_semantic_fold_breaker_row).transpose()
    }

    async fn upsert_semantic_fold_breaker(
        &self,
        breaker: SemanticFoldBreakerRecord,
    ) -> Result<SemanticFoldBreakerRecord> {
        breaker.validate()?;
        sqlx::query(
            r#"
            INSERT INTO semantic_fold_breakers (
                workspace_id, route_id, provider_id, model_id,
                data_processing_policy_id, data_processing_policy_revision,
                state, reason, consecutive_failures, opened_at,
                half_open_probe_started_at, updated_at
            )
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)
            ON CONFLICT (
                workspace_id, route_id, provider_id, model_id,
                data_processing_policy_id, data_processing_policy_revision
            ) DO UPDATE SET
                state = excluded.state,
                reason = excluded.reason,
                consecutive_failures = excluded.consecutive_failures,
                opened_at = excluded.opened_at,
                half_open_probe_started_at = excluded.half_open_probe_started_at,
                updated_at = excluded.updated_at
            "#,
        )
        .bind(&breaker.workspace_id)
        .bind(&breaker.route_id)
        .bind(&breaker.provider_id)
        .bind(&breaker.model_id)
        .bind(&breaker.data_processing_policy_id)
        .bind(i64::from(breaker.data_processing_policy_revision))
        .bind(breaker.state.as_str())
        .bind(breaker.reason.map(|reason| reason.as_str().to_owned()))
        .bind(i64::from(breaker.consecutive_failures))
        .bind(breaker.opened_at.map(format_timestamp).transpose()?)
        .bind(
            breaker
                .half_open_probe_started_at
                .map(format_timestamp)
                .transpose()?,
        )
        .bind(format_timestamp(breaker.updated_at)?)
        .execute(&self.pool)
        .await?;
        Ok(breaker)
    }
}

fn map_projection_row(row: sqlx::sqlite::SqliteRow) -> Result<SessionContextProjectionRecord> {
    let through_sequence_no: i64 = row.try_get("through_sequence_no")?;
    let source_event_count: i64 = row.try_get("source_event_count")?;
    Ok(SessionContextProjectionRecord {
        projection_id: SessionContextProjectionId(Uuid::parse_str(
            row.try_get::<&str, _>("projection_id")?,
        )?),
        session_id: SessionId(Uuid::parse_str(row.try_get::<&str, _>("session_id")?)?),
        workspace_id: row.try_get("workspace_id")?,
        through_sequence_no,
        source_first_sequence_no: row.try_get("source_first_sequence_no")?,
        source_last_sequence_no: row.try_get("source_last_sequence_no")?,
        source_event_count: usize::try_from(source_event_count)?,
        compression_reason: row.try_get("compression_reason")?,
        compressed_transcript: row.try_get("compressed_transcript")?,
        created_at: parse_timestamp(row.try_get::<&str, _>("created_at")?)?,
        updated_at: parse_timestamp(row.try_get::<&str, _>("updated_at")?)?,
    })
}

fn map_projection_envelope_row(
    row: sqlx::sqlite::SqliteRow,
) -> Result<SessionProjectionRowEnvelope> {
    let envelope = SessionProjectionRowEnvelope {
        token: SessionProjectionRowToken {
            projection_id: SessionContextProjectionId(Uuid::parse_str(
                row.try_get::<&str, _>("projection_id")?,
            )?),
            session_id: SessionId(Uuid::parse_str(row.try_get::<&str, _>("session_id")?)?),
            workspace_id: row.try_get("workspace_id")?,
            through_sequence_no: row.try_get("through_sequence_no")?,
        },
        source_first_sequence_no: row.try_get("source_first_sequence_no")?,
        source_last_sequence_no: row.try_get("source_last_sequence_no")?,
        source_event_count: usize::try_from(row.try_get::<i64, _>("source_event_count")?)?,
        compression_reason: row.try_get("compression_reason")?,
        payload_encoding: parse_session_projection_payload_encoding(
            row.try_get::<&str, _>("payload_encoding")?,
        )?,
        encoded_payload: row.try_get("compressed_transcript")?,
        created_at: parse_timestamp(row.try_get::<&str, _>("created_at")?)?,
        updated_at: parse_timestamp(row.try_get::<&str, _>("updated_at")?)?,
    };
    envelope.validate_metadata()?;
    Ok(envelope)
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

pub(super) fn map_compaction_checkpoint_row(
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

fn parse_session_projection_payload_encoding(
    value: &str,
) -> Result<SessionProjectionPayloadEncoding> {
    match value {
        "legacy_transcript_v0190" => Ok(SessionProjectionPayloadEncoding::LegacyTranscriptV0190),
        "deterministic_frontier_json_v1" => {
            Ok(SessionProjectionPayloadEncoding::DeterministicFrontierJsonV1)
        }
        other => Err(anyhow::anyhow!(
            "unknown session projection payload encoding: {other}"
        )),
    }
}

fn parse_compression_layer(value: &str) -> Result<CompressionLayer> {
    match value {
        "none" => Ok(CompressionLayer::None),
        "tool_output_compaction" => Ok(CompressionLayer::ToolOutputCompaction),
        "prompt_replay" => Ok(CompressionLayer::PromptReplay),
        "microcompact" => Ok(CompressionLayer::Microcompact),
        "session_memory_checkpoint" => Ok(CompressionLayer::SessionMemoryCheckpoint),
        "reactive_retry_compaction" => Ok(CompressionLayer::ReactiveRetryCompaction),
        other => Err(anyhow::anyhow!("unknown compression layer: {other}")),
    }
}

fn map_llm_compaction_breaker_row(
    row: sqlx::sqlite::SqliteRow,
) -> Result<LlmCompactionBreakerRecord> {
    let consecutive_failures: i64 = row.get("consecutive_failures");
    let record = LlmCompactionBreakerRecord {
        session_id: SessionId(Uuid::parse_str(row.get::<&str, _>("session_id"))?),
        state: parse_llm_compaction_breaker_state(row.get::<&str, _>("state"))?,
        reason: row
            .get::<Option<&str>, _>("reason")
            .map(parse_llm_compaction_breaker_reason)
            .transpose()?,
        consecutive_failures: u32::try_from(consecutive_failures)?,
        opened_at: row
            .get::<Option<&str>, _>("opened_at")
            .map(parse_timestamp)
            .transpose()?,
        half_open_probe_started_at: row
            .get::<Option<&str>, _>("half_open_probe_started_at")
            .map(parse_timestamp)
            .transpose()?,
        latest_attempt_id: row
            .get::<Option<&str>, _>("latest_attempt_id")
            .map(Uuid::parse_str)
            .transpose()?
            .map(LlmCompactionAttemptId),
        updated_at: parse_timestamp(row.get::<&str, _>("updated_at"))?,
    };
    record.validate()?;
    Ok(record)
}

fn map_llm_compaction_attempt_row(
    row: sqlx::sqlite::SqliteRow,
) -> Result<LlmCompactionAttemptRecord> {
    let input_units: i64 = row.get("input_units");
    let output_units: i64 = row.get("output_units");
    let cost_micros: Option<i64> = row.get("cost_micros");
    let record = LlmCompactionAttemptRecord {
        attempt_id: LlmCompactionAttemptId(Uuid::parse_str(row.get::<&str, _>("attempt_id"))?),
        session_id: SessionId(Uuid::parse_str(row.get::<&str, _>("session_id"))?),
        checkpoint_id: row
            .get::<Option<&str>, _>("checkpoint_id")
            .map(Uuid::parse_str)
            .transpose()?
            .map(CompactionCheckpointId),
        layer: parse_compression_layer(row.get::<&str, _>("layer"))?,
        mode: parse_llm_compaction_mode(row.get::<&str, _>("mode"))?,
        provider_label: row.get("provider_label"),
        model_label: row.get("model_label"),
        input_units: u32::try_from(input_units)?,
        output_units: u32::try_from(output_units)?,
        result_state: parse_llm_compaction_attempt_state(row.get::<&str, _>("result_state"))?,
        fallback_reason: row.get("fallback_reason"),
        validation_failure: row
            .get::<Option<&str>, _>("validation_failure")
            .map(parse_llm_compaction_validation_failure)
            .transpose()?,
        breaker_reason: row
            .get::<Option<&str>, _>("breaker_reason")
            .map(parse_llm_compaction_breaker_reason)
            .transpose()?,
        cost_micros: cost_micros.map(u64::try_from).transpose()?,
        created_at: parse_timestamp(row.get::<&str, _>("created_at"))?,
    };
    record.validate()?;
    Ok(record)
}

fn parse_llm_compaction_breaker_state(value: &str) -> Result<LlmCompactionBreakerState> {
    match value {
        "closed" => Ok(LlmCompactionBreakerState::Closed),
        "open" => Ok(LlmCompactionBreakerState::Open),
        "half_open" => Ok(LlmCompactionBreakerState::HalfOpen),
        "operator_disabled" => Ok(LlmCompactionBreakerState::OperatorDisabled),
        other => Err(anyhow::anyhow!(
            "unknown llm compaction breaker state: {other}"
        )),
    }
}

fn parse_llm_compaction_breaker_reason(value: &str) -> Result<LlmCompactionBreakerReason> {
    match value {
        "provider_timeout" => Ok(LlmCompactionBreakerReason::ProviderTimeout),
        "provider_unavailable" => Ok(LlmCompactionBreakerReason::ProviderUnavailable),
        "provider_auth_failed" => Ok(LlmCompactionBreakerReason::ProviderAuthFailed),
        "provider_prompt_too_long" => Ok(LlmCompactionBreakerReason::ProviderPromptTooLong),
        "unsafe_output" => Ok(LlmCompactionBreakerReason::UnsafeOutput),
        "output_oversize" => Ok(LlmCompactionBreakerReason::OutputOversize),
        "cost_overrun" => Ok(LlmCompactionBreakerReason::CostOverrun),
        "consecutive_failures" => Ok(LlmCompactionBreakerReason::ConsecutiveFailures),
        "operator_disabled" => Ok(LlmCompactionBreakerReason::OperatorDisabled),
        other => Err(anyhow::anyhow!(
            "unknown llm compaction breaker reason: {other}"
        )),
    }
}

fn parse_llm_compaction_mode(value: &str) -> Result<LlmCompactionMode> {
    match value {
        "deterministic" => Ok(LlmCompactionMode::Deterministic),
        "llm_assisted" => Ok(LlmCompactionMode::LlmAssisted),
        "fallback" => Ok(LlmCompactionMode::Fallback),
        other => Err(anyhow::anyhow!("unknown llm compaction mode: {other}")),
    }
}

fn parse_llm_compaction_attempt_state(value: &str) -> Result<LlmCompactionAttemptState> {
    match value {
        "disabled" => Ok(LlmCompactionAttemptState::Disabled),
        "prepared" => Ok(LlmCompactionAttemptState::Prepared),
        "succeeded" => Ok(LlmCompactionAttemptState::Succeeded),
        "fell_back" => Ok(LlmCompactionAttemptState::FellBack),
        "rejected" => Ok(LlmCompactionAttemptState::Rejected),
        other => Err(anyhow::anyhow!(
            "unknown llm compaction attempt state: {other}"
        )),
    }
}

fn parse_llm_compaction_validation_failure(value: &str) -> Result<LlmCompactionValidationFailure> {
    match value {
        "empty_summary" => Ok(LlmCompactionValidationFailure::EmptySummary),
        "output_oversize" => Ok(LlmCompactionValidationFailure::OutputOversize),
        "unsafe_secret_like_output" => Ok(LlmCompactionValidationFailure::UnsafeSecretLikeOutput),
        "tool_call_requested" => Ok(LlmCompactionValidationFailure::ToolCallRequested),
        other => Err(anyhow::anyhow!(
            "unknown llm compaction validation failure: {other}"
        )),
    }
}

fn map_semantic_fold_breaker_row(
    row: sqlx::sqlite::SqliteRow,
) -> Result<SemanticFoldBreakerRecord> {
    let record = SemanticFoldBreakerRecord {
        workspace_id: row.get("workspace_id"),
        route_id: row.get("route_id"),
        provider_id: row.get("provider_id"),
        model_id: row.get("model_id"),
        data_processing_policy_id: row.get("data_processing_policy_id"),
        data_processing_policy_revision: u16::try_from(
            row.get::<i64, _>("data_processing_policy_revision"),
        )?,
        state: SemanticFoldBreakerState::parse_canonical(row.get::<&str, _>("state"))
            .ok_or_else(|| anyhow::anyhow!("unknown semantic fold breaker state"))?,
        reason: row
            .get::<Option<&str>, _>("reason")
            .map(|value| {
                SemanticFoldBreakerReason::parse_canonical(value)
                    .ok_or_else(|| anyhow::anyhow!("unknown semantic fold breaker reason"))
            })
            .transpose()?,
        consecutive_failures: u32::try_from(row.get::<i64, _>("consecutive_failures"))?,
        opened_at: row
            .get::<Option<&str>, _>("opened_at")
            .map(parse_timestamp)
            .transpose()?,
        half_open_probe_started_at: row
            .get::<Option<&str>, _>("half_open_probe_started_at")
            .map(parse_timestamp)
            .transpose()?,
        updated_at: parse_timestamp(row.get::<&str, _>("updated_at"))?,
    };
    record.validate()?;
    Ok(record)
}
