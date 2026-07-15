use anyhow::{anyhow, Result};
use async_trait::async_trait;
use sqlx::Row;
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_domain::{
    BackgroundJobExecutionRecord, BackgroundJobId, BackgroundJobLifecycleState,
    BackgroundJobRecord, SchedulerClaim, SchedulerExecutionState, SchedulerFailureClass,
    SchedulerMutationOutcome, SessionId, TaskId,
};
use zen_agent_ports::{
    BackgroundJobClaimRequest, BackgroundJobCompletionRequest, BackgroundJobFailureRequest,
    BackgroundJobLeaseRenewRequest, BackgroundJobRecoveryRequest, BackgroundJobRecoverySummary,
    BackgroundJobStorePort, ClaimedBackgroundJob,
};

use super::session_store::{format_timestamp, parse_timestamp};
use super::SqliteRuntimeStateStore;

#[async_trait]
impl BackgroundJobStorePort for SqliteRuntimeStateStore {
    async fn create_background_job(&self, job: BackgroundJobRecord) -> Result<BackgroundJobRecord> {
        let (execution_state, recovery_note, dead_lettered_at) =
            scheduler_defaults_for_lifecycle(&job.lifecycle_state, job.finished_at);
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
                finished_at,
                execution_state,
                attempt_count,
                max_attempts,
                fencing_token,
                dead_lettered_at,
                recovery_note
            )
            VALUES (
                ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13,
                ?14, 0, 3, 0, ?15, ?16
            )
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
        .bind(execution_state.as_str())
        .bind(dead_lettered_at.map(format_timestamp).transpose()?)
        .bind(recovery_note)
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

    async fn get_background_job_execution(
        &self,
        background_job_id: &BackgroundJobId,
    ) -> Result<Option<BackgroundJobExecutionRecord>> {
        let row = sqlx::query(
            r#"
            SELECT background_job_id, execution_state, attempt_count, max_attempts,
                   next_attempt_at, claimed_by, lease_expires_at, last_heartbeat_at,
                   fencing_token, execution_timeout_at, last_error_code, failure_class,
                   dead_lettered_at, recovery_note
            FROM background_jobs
            WHERE background_job_id = ?1
            "#,
        )
        .bind(background_job_id.0.to_string())
        .fetch_optional(&self.pool)
        .await?;

        row.map(map_background_job_execution_row).transpose()
    }

    async fn claim_due_background_jobs(
        &self,
        _request: BackgroundJobClaimRequest,
    ) -> Result<Vec<ClaimedBackgroundJob>> {
        Err(anyhow!("background job atomic claim is not implemented"))
    }

    async fn begin_background_job_execution(
        &self,
        _claim: SchedulerClaim,
        _now: OffsetDateTime,
    ) -> Result<SchedulerMutationOutcome> {
        Err(anyhow!("background job fenced begin is not implemented"))
    }

    async fn renew_background_job_lease(
        &self,
        _request: BackgroundJobLeaseRenewRequest,
    ) -> Result<SchedulerMutationOutcome> {
        Err(anyhow!("background job lease renewal is not implemented"))
    }

    async fn complete_background_job(
        &self,
        _request: BackgroundJobCompletionRequest,
    ) -> Result<SchedulerMutationOutcome> {
        Err(anyhow!(
            "background job fenced completion is not implemented"
        ))
    }

    async fn fail_background_job(
        &self,
        _request: BackgroundJobFailureRequest,
    ) -> Result<SchedulerMutationOutcome> {
        Err(anyhow!("background job fenced failure is not implemented"))
    }

    async fn recover_expired_background_jobs(
        &self,
        _request: BackgroundJobRecoveryRequest,
    ) -> Result<BackgroundJobRecoverySummary> {
        Err(anyhow!("background job lease recovery is not implemented"))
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

fn scheduler_defaults_for_lifecycle(
    lifecycle_state: &BackgroundJobLifecycleState,
    finished_at: Option<OffsetDateTime>,
) -> (
    SchedulerExecutionState,
    Option<&'static str>,
    Option<OffsetDateTime>,
) {
    match lifecycle_state {
        BackgroundJobLifecycleState::Pending => (SchedulerExecutionState::Ready, None, None),
        BackgroundJobLifecycleState::Running => (
            SchedulerExecutionState::RecoveryRequired,
            Some("scheduler.recovery.legacy_running_without_lease"),
            None,
        ),
        BackgroundJobLifecycleState::Succeeded => (SchedulerExecutionState::Succeeded, None, None),
        BackgroundJobLifecycleState::Failed => {
            (SchedulerExecutionState::DeadLettered, None, finished_at)
        }
        BackgroundJobLifecycleState::Canceled => (SchedulerExecutionState::Canceled, None, None),
    }
}

fn map_background_job_execution_row(
    row: sqlx::sqlite::SqliteRow,
) -> Result<BackgroundJobExecutionRecord> {
    Ok(BackgroundJobExecutionRecord {
        background_job_id: BackgroundJobId(Uuid::parse_str(
            row.get::<&str, _>("background_job_id"),
        )?),
        execution_state: SchedulerExecutionState::parse(row.get::<&str, _>("execution_state"))?,
        attempt_count: u32::try_from(row.get::<i64, _>("attempt_count"))?,
        max_attempts: u32::try_from(row.get::<i64, _>("max_attempts"))?,
        next_attempt_at: parse_optional_timestamp(&row, "next_attempt_at")?,
        claimed_by: row.get("claimed_by"),
        lease_expires_at: parse_optional_timestamp(&row, "lease_expires_at")?,
        last_heartbeat_at: parse_optional_timestamp(&row, "last_heartbeat_at")?,
        fencing_token: u64::try_from(row.get::<i64, _>("fencing_token"))?,
        execution_timeout_at: parse_optional_timestamp(&row, "execution_timeout_at")?,
        last_error_code: row.get("last_error_code"),
        failure_class: row
            .get::<Option<String>, _>("failure_class")
            .as_deref()
            .map(SchedulerFailureClass::parse)
            .transpose()?,
        dead_lettered_at: parse_optional_timestamp(&row, "dead_lettered_at")?,
        recovery_note: row.get("recovery_note"),
    })
}

fn parse_optional_timestamp(
    row: &sqlx::sqlite::SqliteRow,
    column: &str,
) -> Result<Option<OffsetDateTime>> {
    row.get::<Option<String>, _>(column)
        .as_deref()
        .map(parse_timestamp)
        .transpose()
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
