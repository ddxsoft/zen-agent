use anyhow::{anyhow, Result};
use async_trait::async_trait;
use sqlx::Row;
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_domain::{MaintenanceJobId, MaintenanceJobLifecycleState, MaintenanceJobRecord};
use zen_agent_ports::MaintenanceJobStorePort;

use super::{
    session_store::{format_timestamp, parse_timestamp},
    SqliteRuntimeStateStore,
};

#[async_trait]
impl MaintenanceJobStorePort for SqliteRuntimeStateStore {
    async fn create_maintenance_job(
        &self,
        job: MaintenanceJobRecord,
    ) -> Result<MaintenanceJobRecord> {
        write_job(&self.pool, &job, true).await?;
        Ok(job)
    }
    async fn get_maintenance_job(
        &self,
        id: &MaintenanceJobId,
    ) -> Result<Option<MaintenanceJobRecord>> {
        sqlx::query("SELECT * FROM maintenance_jobs WHERE maintenance_job_id = ?1")
            .bind(id.0.to_string())
            .fetch_optional(&self.pool)
            .await?
            .map(map_job)
            .transpose()
    }
    async fn update_maintenance_job(
        &self,
        job: MaintenanceJobRecord,
    ) -> Result<MaintenanceJobRecord> {
        write_job(&self.pool, &job, false).await?;
        Ok(job)
    }
    async fn list_runnable_maintenance_jobs(
        &self,
        now: OffsetDateTime,
        limit: usize,
    ) -> Result<Vec<MaintenanceJobRecord>> {
        sqlx::query("SELECT * FROM maintenance_jobs WHERE lifecycle_state = 'PENDING' AND due_at <= ?1 ORDER BY due_at ASC, maintenance_job_id ASC LIMIT ?2")
            .bind(format_timestamp(now)?).bind(limit as i64).fetch_all(&self.pool).await?.into_iter().map(map_job).collect()
    }
}

async fn write_job(
    pool: &sqlx::SqlitePool,
    job: &MaintenanceJobRecord,
    insert: bool,
) -> Result<()> {
    let sql = if insert {
        "INSERT INTO maintenance_jobs (maintenance_job_id, job_type, payload_json, due_at, lifecycle_state, output_json, last_error, created_at, updated_at, started_at, finished_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)"
    } else {
        "UPDATE maintenance_jobs SET job_type=?2, payload_json=?3, due_at=?4, lifecycle_state=?5, output_json=?6, last_error=?7, updated_at=?9, started_at=?10, finished_at=?11 WHERE maintenance_job_id=?1"
    };
    sqlx::query(sql)
        .bind(job.maintenance_job_id.0.to_string())
        .bind(&job.job_type)
        .bind(&job.payload_json)
        .bind(format_timestamp(job.due_at)?)
        .bind(job.lifecycle_state.as_str())
        .bind(&job.output_json)
        .bind(&job.last_error)
        .bind(format_timestamp(job.created_at)?)
        .bind(format_timestamp(job.updated_at)?)
        .bind(job.started_at.map(format_timestamp).transpose()?)
        .bind(job.finished_at.map(format_timestamp).transpose()?)
        .execute(pool)
        .await?;
    Ok(())
}

fn map_job(row: sqlx::sqlite::SqliteRow) -> Result<MaintenanceJobRecord> {
    Ok(MaintenanceJobRecord {
        maintenance_job_id: MaintenanceJobId(Uuid::parse_str(
            row.get::<&str, _>("maintenance_job_id"),
        )?),
        job_type: row.get("job_type"),
        payload_json: row.get("payload_json"),
        due_at: parse_timestamp(row.get("due_at"))?,
        lifecycle_state: match row.get::<&str, _>("lifecycle_state") {
            "PENDING" => MaintenanceJobLifecycleState::Pending,
            "RUNNING" => MaintenanceJobLifecycleState::Running,
            "SUCCEEDED" => MaintenanceJobLifecycleState::Succeeded,
            "FAILED" => MaintenanceJobLifecycleState::Failed,
            other => return Err(anyhow!("unknown maintenance job state: {other}")),
        },
        output_json: row.get("output_json"),
        last_error: row.get("last_error"),
        created_at: parse_timestamp(row.get("created_at"))?,
        updated_at: parse_timestamp(row.get("updated_at"))?,
        started_at: row
            .get::<Option<String>, _>("started_at")
            .map(|v| parse_timestamp(&v))
            .transpose()?,
        finished_at: row
            .get::<Option<String>, _>("finished_at")
            .map(|v| parse_timestamp(&v))
            .transpose()?,
    })
}
