use anyhow::{anyhow, Result};
use async_trait::async_trait;
use sqlx::Row;
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_domain::{
    BackgroundJobId, BackgroundJobLifecycleState, BackgroundJobRecord, SessionId, TaskId,
};
use zen_agent_ports::BackgroundJobStorePort;

use super::session_store::{format_timestamp, parse_timestamp};
use super::SqliteRuntimeStateStore;

#[async_trait]
impl BackgroundJobStorePort for SqliteRuntimeStateStore {
    async fn create_background_job(&self, job: BackgroundJobRecord) -> Result<BackgroundJobRecord> {
        sqlx::query(
            r#"
            INSERT INTO background_jobs (
                background_job_id,
                task_id,
                session_id,
                job_type,
                payload_json,
                due_at,
                lifecycle_state,
                output_json,
                last_error,
                created_at,
                updated_at,
                started_at,
                finished_at
            )
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)
            "#,
        )
        .bind(job.background_job_id.0.to_string())
        .bind(job.task_id.0.to_string())
        .bind(job.session_id.0.to_string())
        .bind(job.job_type.clone())
        .bind(job.payload_json.clone())
        .bind(format_timestamp(job.due_at)?)
        .bind(job.lifecycle_state.as_str())
        .bind(job.output_json.clone())
        .bind(job.last_error.clone())
        .bind(format_timestamp(job.created_at)?)
        .bind(format_timestamp(job.updated_at)?)
        .bind(job.started_at.map(format_timestamp).transpose()?)
        .bind(job.finished_at.map(format_timestamp).transpose()?)
        .execute(&self.pool)
        .await?;

        Ok(job)
    }

    async fn get_background_job(
        &self,
        background_job_id: &BackgroundJobId,
    ) -> Result<Option<BackgroundJobRecord>> {
        let row = sqlx::query(
            r#"
            SELECT background_job_id, task_id, session_id, job_type, payload_json, due_at,
                   lifecycle_state, output_json, last_error, created_at, updated_at, started_at,
                   finished_at
            FROM background_jobs
            WHERE background_job_id = ?1
            "#,
        )
        .bind(background_job_id.0.to_string())
        .fetch_optional(&self.pool)
        .await?;

        row.map(map_background_job_row).transpose()
    }

    async fn update_background_job(&self, job: BackgroundJobRecord) -> Result<BackgroundJobRecord> {
        sqlx::query(
            r#"
            UPDATE background_jobs
            SET task_id = ?2,
                session_id = ?3,
                job_type = ?4,
                payload_json = ?5,
                due_at = ?6,
                lifecycle_state = ?7,
                output_json = ?8,
                last_error = ?9,
                updated_at = ?10,
                started_at = ?11,
                finished_at = ?12
            WHERE background_job_id = ?1
            "#,
        )
        .bind(job.background_job_id.0.to_string())
        .bind(job.task_id.0.to_string())
        .bind(job.session_id.0.to_string())
        .bind(job.job_type.clone())
        .bind(job.payload_json.clone())
        .bind(format_timestamp(job.due_at)?)
        .bind(job.lifecycle_state.as_str())
        .bind(job.output_json.clone())
        .bind(job.last_error.clone())
        .bind(format_timestamp(job.updated_at)?)
        .bind(job.started_at.map(format_timestamp).transpose()?)
        .bind(job.finished_at.map(format_timestamp).transpose()?)
        .execute(&self.pool)
        .await?;

        Ok(job)
    }

    async fn list_task_background_jobs(
        &self,
        task_id: &TaskId,
    ) -> Result<Vec<BackgroundJobRecord>> {
        let rows = sqlx::query(
            r#"
            SELECT background_job_id, task_id, session_id, job_type, payload_json, due_at,
                   lifecycle_state, output_json, last_error, created_at, updated_at, started_at,
                   finished_at
            FROM background_jobs
            WHERE task_id = ?1
            ORDER BY created_at ASC, background_job_id ASC
            "#,
        )
        .bind(task_id.0.to_string())
        .fetch_all(&self.pool)
        .await?;

        rows.into_iter().map(map_background_job_row).collect()
    }

    async fn list_runnable_background_jobs(
        &self,
        now: OffsetDateTime,
        limit: usize,
    ) -> Result<Vec<BackgroundJobRecord>> {
        let rows = sqlx::query(
            r#"
            SELECT background_job_id, task_id, session_id, job_type, payload_json, due_at,
                   lifecycle_state, output_json, last_error, created_at, updated_at, started_at,
                   finished_at
            FROM background_jobs
            WHERE lifecycle_state = 'PENDING' AND due_at <= ?1
            ORDER BY due_at ASC, background_job_id ASC
            LIMIT ?2
            "#,
        )
        .bind(format_timestamp(now)?)
        .bind(limit as i64)
        .fetch_all(&self.pool)
        .await?;

        rows.into_iter().map(map_background_job_row).collect()
    }

    async fn list_active_background_jobs_for_session_by_type(
        &self,
        session_id: &SessionId,
        job_type: &str,
        limit: usize,
    ) -> Result<Vec<BackgroundJobRecord>> {
        let rows = sqlx::query(
            r#"
            SELECT background_job_id, task_id, session_id, job_type, payload_json, due_at,
                   lifecycle_state, output_json, last_error, created_at, updated_at, started_at,
                   finished_at
            FROM background_jobs
            WHERE session_id = ?1
              AND job_type = ?2
              AND lifecycle_state IN ('PENDING', 'RUNNING')
            ORDER BY created_at ASC, background_job_id ASC
            LIMIT ?3
            "#,
        )
        .bind(session_id.0.to_string())
        .bind(job_type)
        .bind(limit as i64)
        .fetch_all(&self.pool)
        .await?;

        rows.into_iter().map(map_background_job_row).collect()
    }

    async fn get_latest_background_job_for_session(
        &self,
        session_id: &SessionId,
    ) -> Result<Option<BackgroundJobRecord>> {
        let row = sqlx::query(
            r#"
            SELECT background_job_id, task_id, session_id, job_type, payload_json, due_at,
                   lifecycle_state, output_json, last_error, created_at, updated_at, started_at,
                   finished_at
            FROM background_jobs
            WHERE session_id = ?1
            ORDER BY created_at DESC, background_job_id DESC
            LIMIT 1
            "#,
        )
        .bind(session_id.0.to_string())
        .fetch_optional(&self.pool)
        .await?;

        row.map(map_background_job_row).transpose()
    }
}

fn map_background_job_row(row: sqlx::sqlite::SqliteRow) -> Result<BackgroundJobRecord> {
    Ok(BackgroundJobRecord {
        background_job_id: BackgroundJobId(Uuid::parse_str(
            row.get::<&str, _>("background_job_id"),
        )?),
        task_id: TaskId(Uuid::parse_str(row.get::<&str, _>("task_id"))?),
        session_id: SessionId(Uuid::parse_str(row.get::<&str, _>("session_id"))?),
        job_type: row.get("job_type"),
        payload_json: row.get("payload_json"),
        due_at: parse_timestamp(row.get::<&str, _>("due_at"))?,
        lifecycle_state: parse_background_job_lifecycle_state(
            row.get::<&str, _>("lifecycle_state"),
        )?,
        output_json: row.get("output_json"),
        last_error: row.get("last_error"),
        created_at: parse_timestamp(row.get::<&str, _>("created_at"))?,
        updated_at: parse_timestamp(row.get::<&str, _>("updated_at"))?,
        started_at: row
            .get::<Option<String>, _>("started_at")
            .as_deref()
            .map(parse_timestamp)
            .transpose()?,
        finished_at: row
            .get::<Option<String>, _>("finished_at")
            .as_deref()
            .map(parse_timestamp)
            .transpose()?,
    })
}

pub(crate) fn parse_background_job_lifecycle_state(
    value: &str,
) -> Result<BackgroundJobLifecycleState> {
    match value {
        "PENDING" => Ok(BackgroundJobLifecycleState::Pending),
        "RUNNING" => Ok(BackgroundJobLifecycleState::Running),
        "SUCCEEDED" => Ok(BackgroundJobLifecycleState::Succeeded),
        "FAILED" => Ok(BackgroundJobLifecycleState::Failed),
        "CANCELED" => Ok(BackgroundJobLifecycleState::Canceled),
        _ => Err(anyhow!("unknown background job lifecycle_state: {value}")),
    }
}
