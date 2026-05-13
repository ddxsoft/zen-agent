use anyhow::{anyhow, Result};
use async_trait::async_trait;
use sqlx::Row;
use uuid::Uuid;
use zen_agent_domain::{
    ExperienceExtractionStatus, ExperienceOutcome, ExperienceRecord, ExperienceRecordId,
    LearningSignal, SessionId, TaskId,
};
use zen_agent_ports::ExperienceRecordStorePort;

use super::session_store::{format_timestamp, parse_timestamp};
use super::SqliteRuntimeStateStore;

#[async_trait]
impl ExperienceRecordStorePort for SqliteRuntimeStateStore {
    async fn create_experience_record(&self, record: ExperienceRecord) -> Result<ExperienceRecord> {
        record.validate()?;

        sqlx::query(
            r#"
            INSERT INTO experience_records (
                experience_id,
                session_id,
                task_id,
                outcome,
                extraction_status,
                source_first_sequence_no,
                source_last_sequence_no,
                summary,
                signals_json,
                confidence,
                created_at,
                updated_at
            )
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)
            "#,
        )
        .bind(record.experience_id.0.to_string())
        .bind(record.session_id.0.to_string())
        .bind(record.task_id.0.to_string())
        .bind(record.outcome.as_str())
        .bind(record.extraction_status.as_str())
        .bind(record.source_first_sequence_no)
        .bind(record.source_last_sequence_no)
        .bind(record.summary.clone())
        .bind(serde_json::to_string(&record.signals)?)
        .bind(i64::from(record.confidence))
        .bind(format_timestamp(record.created_at)?)
        .bind(format_timestamp(record.updated_at)?)
        .execute(&self.pool)
        .await?;

        Ok(record)
    }

    async fn get_experience_record(
        &self,
        experience_id: &ExperienceRecordId,
    ) -> Result<Option<ExperienceRecord>> {
        let row = sqlx::query(
            r#"
            SELECT experience_id, session_id, task_id, outcome, extraction_status,
                   source_first_sequence_no, source_last_sequence_no, summary,
                   signals_json, confidence, created_at, updated_at
            FROM experience_records
            WHERE experience_id = ?1
            "#,
        )
        .bind(experience_id.0.to_string())
        .fetch_optional(&self.pool)
        .await?;

        row.map(map_experience_row).transpose()
    }

    async fn get_experience_record_for_task(
        &self,
        task_id: &TaskId,
    ) -> Result<Option<ExperienceRecord>> {
        let row = sqlx::query(
            r#"
            SELECT experience_id, session_id, task_id, outcome, extraction_status,
                   source_first_sequence_no, source_last_sequence_no, summary,
                   signals_json, confidence, created_at, updated_at
            FROM experience_records
            WHERE task_id = ?1
            "#,
        )
        .bind(task_id.0.to_string())
        .fetch_optional(&self.pool)
        .await?;

        row.map(map_experience_row).transpose()
    }

    async fn list_experience_records_for_session(
        &self,
        session_id: &SessionId,
        limit: usize,
    ) -> Result<Vec<ExperienceRecord>> {
        let rows = sqlx::query(
            r#"
            SELECT experience_id, session_id, task_id, outcome, extraction_status,
                   source_first_sequence_no, source_last_sequence_no, summary,
                   signals_json, confidence, created_at, updated_at
            FROM experience_records
            WHERE session_id = ?1
            ORDER BY updated_at DESC, experience_id DESC
            LIMIT ?2
            "#,
        )
        .bind(session_id.0.to_string())
        .bind(limit as i64)
        .fetch_all(&self.pool)
        .await?;

        rows.into_iter().map(map_experience_row).collect()
    }
}

fn map_experience_row(row: sqlx::sqlite::SqliteRow) -> Result<ExperienceRecord> {
    Ok(ExperienceRecord {
        experience_id: ExperienceRecordId(Uuid::parse_str(
            row.get::<&str, _>("experience_id"),
        )?),
        session_id: SessionId(Uuid::parse_str(row.get::<&str, _>("session_id"))?),
        task_id: TaskId(Uuid::parse_str(row.get::<&str, _>("task_id"))?),
        outcome: parse_outcome(row.get::<&str, _>("outcome"))?,
        extraction_status: parse_extraction_status(row.get::<&str, _>("extraction_status"))?,
        source_first_sequence_no: row.get("source_first_sequence_no"),
        source_last_sequence_no: row.get("source_last_sequence_no"),
        summary: row.get("summary"),
        signals: serde_json::from_str::<Vec<LearningSignal>>(row.get::<&str, _>("signals_json"))?,
        confidence: row.get::<i64, _>("confidence") as u8,
        created_at: parse_timestamp(row.get::<&str, _>("created_at"))?,
        updated_at: parse_timestamp(row.get::<&str, _>("updated_at"))?,
    })
}

fn parse_outcome(value: &str) -> Result<ExperienceOutcome> {
    match value {
        "SUCCEEDED" => Ok(ExperienceOutcome::Succeeded),
        "FAILED" => Ok(ExperienceOutcome::Failed),
        "BLOCKED" => Ok(ExperienceOutcome::Blocked),
        "ABANDONED" => Ok(ExperienceOutcome::Abandoned),
        _ => Err(anyhow!("unknown experience outcome: {value}")),
    }
}

fn parse_extraction_status(value: &str) -> Result<ExperienceExtractionStatus> {
    match value {
        "EXTRACTED" => Ok(ExperienceExtractionStatus::Extracted),
        "DEGRADED" => Ok(ExperienceExtractionStatus::Degraded),
        "SKIPPED" => Ok(ExperienceExtractionStatus::Skipped),
        _ => Err(anyhow!("unknown experience extraction status: {value}")),
    }
}
