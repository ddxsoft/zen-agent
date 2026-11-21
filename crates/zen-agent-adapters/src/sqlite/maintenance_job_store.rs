use anyhow::{anyhow, ensure, Result};
use async_trait::async_trait;
use sqlx::{Row, SqliteConnection};
use time::{Duration, OffsetDateTime, UtcOffset};
use uuid::Uuid;
use zen_agent_domain::{
    MaintenanceClaim, MaintenanceFailure, MaintenanceFailureCode, MaintenanceJobId,
    MaintenanceJobLifecycleState as State, MaintenanceJobRecord, MaintenanceRecoverySummary,
    MaintenanceSuccess, SchedulerMutationOutcome as Mutation,
};
use zen_agent_ports::{MaintenanceJobStorePort, MemoryFtsMaintenancePort};

use super::{session_store::parse_timestamp, SqliteRuntimeStateStore};

const BACKFILL: &str = "memory_fts.backfill";

// A single UTC representation keeps leases ordered even at whole seconds.
fn timestamp(value: OffsetDateTime) -> Result<String> {
    Ok(value
        .to_offset(UtcOffset::UTC)
        .format(&time::format_description::parse(
            "[year]-[month]-[day]T[hour]:[minute]:[second].[subsecond digits:9]Z",
        )?)?)
}
fn bounded(limit: usize) -> Result<i64> {
    ensure!(
        (1..=100).contains(&limit),
        "maintenance.limit must be between 1 and 100"
    );
    Ok(limit as i64)
}
fn validate_pending(job: &MaintenanceJobRecord) -> Result<()> {
    ensure!(
        !job.job_type.trim().is_empty(),
        "maintenance.job_type required"
    );
    ensure!(
        job.lifecycle_state == State::Pending
            && job.output_json.is_none()
            && job.last_error.is_none()
            && job.started_at.is_none()
            && job.finished_at.is_none(),
        "maintenance.create requires a fresh pending record"
    );
    Ok(())
}

async fn insert_pending(
    connection: &mut SqliteConnection,
    job: &MaintenanceJobRecord,
) -> Result<MaintenanceJobRecord> {
    validate_pending(job)?;
    let row = sqlx::query(
        "INSERT INTO maintenance_jobs (maintenance_job_id,job_type,payload_json,due_at,lifecycle_state,created_at,updated_at)
         SELECT ?1,?2,?3,?4,'PENDING',?5,?6 WHERE ?2 <> 'memory_fts.backfill' OR NOT EXISTS
         (SELECT 1 FROM maintenance_jobs WHERE job_type=?2 AND lifecycle_state IN ('PENDING','RUNNING','RECOVERY_REQUIRED')) RETURNING *",
    ).bind(job.maintenance_job_id.0.to_string()).bind(&job.job_type).bind(&job.payload_json)
        .bind(timestamp(job.due_at)?).bind(timestamp(job.created_at)?).bind(timestamp(job.updated_at)?)
        .fetch_optional(&mut *connection).await?;
    match row {
        Some(row) => map_job(row),
        None => map_job(sqlx::query("SELECT * FROM maintenance_jobs WHERE job_type=? AND lifecycle_state IN ('PENDING','RUNNING','RECOVERY_REQUIRED') ORDER BY created_at,maintenance_job_id LIMIT 1")
            .bind(&job.job_type).fetch_one(connection).await?),
    }
}

async fn due_jobs(
    connection: &mut SqliteConnection,
    now: OffsetDateTime,
    limit: usize,
) -> Result<Vec<MaintenanceJobRecord>> {
    // SQLite rounding is only a bounded prefilter for baseline timestamp forms;
    // an exact parsed comparison below prevents early claims.
    let rows = sqlx::query("SELECT * FROM maintenance_jobs WHERE lifecycle_state='PENDING' AND julianday(due_at)<=julianday(?) ORDER BY julianday(due_at), maintenance_job_id LIMIT ?")
        .bind(timestamp(now)?).bind(bounded(limit)?).fetch_all(connection).await?;
    let mut jobs = rows.into_iter().map(map_job).collect::<Result<Vec<_>>>()?;
    jobs.retain(|job| job.due_at <= now);
    jobs.sort_by(|a, b| {
        a.due_at
            .cmp(&b.due_at)
            .then(a.maintenance_job_id.0.cmp(&b.maintenance_job_id.0))
    });
    Ok(jobs)
}

async fn rejected(connection: &mut SqliteConnection, id: &MaintenanceJobId) -> Result<Mutation> {
    let state: Option<String> = sqlx::query_scalar(
        "SELECT lifecycle_state FROM maintenance_jobs WHERE maintenance_job_id=?",
    )
    .bind(id.0.to_string())
    .fetch_optional(connection)
    .await?;
    Ok(match state.as_deref() {
        None => Mutation::NotFound,
        Some("RUNNING") => Mutation::StaleFence,
        _ => Mutation::InvalidState,
    })
}

#[async_trait]
impl MaintenanceJobStorePort for SqliteRuntimeStateStore {
    async fn create_maintenance_job(
        &self,
        job: MaintenanceJobRecord,
    ) -> Result<MaintenanceJobRecord> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let record = insert_pending(&mut tx, &job).await?;
        tx.commit().await?;
        Ok(record)
    }
    async fn get_maintenance_job(
        &self,
        id: &MaintenanceJobId,
    ) -> Result<Option<MaintenanceJobRecord>> {
        sqlx::query("SELECT * FROM maintenance_jobs WHERE maintenance_job_id=?")
            .bind(id.0.to_string())
            .fetch_optional(&self.pool)
            .await?
            .map(map_job)
            .transpose()
    }
    async fn list_runnable_maintenance_jobs(
        &self,
        now: OffsetDateTime,
        limit: usize,
    ) -> Result<Vec<MaintenanceJobRecord>> {
        due_jobs(&mut *self.pool.acquire().await?, now, limit).await
    }
    async fn claim_due_maintenance_jobs(
        &self,
        now: OffsetDateTime,
        holder_id: &str,
        lease_ttl: Duration,
        limit: usize,
    ) -> Result<Vec<MaintenanceClaim>> {
        ensure!(
            !holder_id.trim().is_empty() && holder_id.len() <= 256,
            "maintenance.holder_id required/bounded"
        );
        ensure!(
            lease_ttl.is_positive(),
            "maintenance.lease_ttl must be positive"
        );
        let expiry = now
            .checked_add(lease_ttl)
            .ok_or_else(|| anyhow!("maintenance.lease overflow"))?;
        bounded(limit)?;
        // Reserve the writer BEFORE reading, including across independent pools.
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let jobs = due_jobs(&mut tx, now, limit).await?;
        let mut claims = Vec::with_capacity(jobs.len());
        for job in jobs {
            let row = sqlx::query("UPDATE maintenance_jobs SET lifecycle_state='RUNNING', claimed_by=?2,lease_expires_at=?3,fencing_token=fencing_token+1,started_at=?4,updated_at=?4,finished_at=NULL WHERE maintenance_job_id=?1 AND lifecycle_state='PENDING' AND fencing_token<9223372036854775807 RETURNING *")
                .bind(job.maintenance_job_id.0.to_string()).bind(holder_id).bind(timestamp(expiry)?)
                .bind(timestamp(now)?).fetch_optional(&mut *tx).await?;
            if let Some(row) = row {
                let token = u64::try_from(row.try_get::<i64, _>("fencing_token")?)?;
                claims.push(MaintenanceClaim {
                    job: map_job(row)?,
                    holder_id: holder_id.into(),
                    fencing_token: token,
                    lease_expires_at: expiry,
                });
            }
        }
        tx.commit().await?;
        Ok(claims)
    }
    async fn renew_maintenance_claim(
        &self,
        claim: &MaintenanceClaim,
        now: OffsetDateTime,
        renewed_until: OffsetDateTime,
    ) -> Result<Mutation> {
        ensure!(
            renewed_until > now,
            "maintenance.renewal must extend beyond now"
        );
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let result = sqlx::query("UPDATE maintenance_jobs SET lease_expires_at=MAX(lease_expires_at,?4),updated_at=?5 WHERE maintenance_job_id=?1 AND claimed_by=?2 AND fencing_token=?3 AND lifecycle_state='RUNNING' AND lease_expires_at>?5")
            .bind(claim.job.maintenance_job_id.0.to_string()).bind(&claim.holder_id)
            .bind(i64::try_from(claim.fencing_token)?).bind(timestamp(renewed_until)?).bind(timestamp(now)?)
            .execute(&mut *tx).await?;
        let outcome = if result.rows_affected() == 1 {
            Mutation::Applied
        } else {
            rejected(&mut tx, &claim.job.maintenance_job_id).await?
        };
        tx.commit().await?;
        Ok(outcome)
    }
    async fn finish_maintenance_claim(
        &self,
        claim: &MaintenanceClaim,
        result: std::result::Result<MaintenanceSuccess, MaintenanceFailure>,
        now: OffsetDateTime,
    ) -> Result<Mutation> {
        let (state, output, error, continuation) = match result {
            Ok(success) => {
                serde_json::from_str::<serde_json::Value>(&success.output_json)?;
                let state = if success.continuation.is_some() {
                    State::Continued
                } else {
                    State::Succeeded
                };
                (state, Some(success.output_json), None, success.continuation)
            }
            Err(failure) => {
                let state = match failure.code {
                    MaintenanceFailureCode::RetryableDependency => State::Pending,
                    MaintenanceFailureCode::OutcomeUnknown => State::RecoveryRequired,
                    _ => State::Failed,
                };
                (
                    state,
                    None,
                    Some(format!("{}: {}", failure.code.as_str(), failure.message)),
                    None,
                )
            }
        };
        let finished = !matches!(state, State::Pending | State::RecoveryRequired);
        let due = if state == State::Pending {
            Some(timestamp(
                now.checked_add(Duration::seconds(30))
                    .ok_or_else(|| anyhow!("maintenance.retry overflow"))?,
            )?)
        } else {
            None
        };
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let row = sqlx::query("UPDATE maintenance_jobs SET lifecycle_state=?4,output_json=?5,last_error=?6,updated_at=?7,finished_at=?8,due_at=COALESCE(?9,due_at),claimed_by=CASE WHEN ?4='PENDING' THEN NULL ELSE claimed_by END,lease_expires_at=CASE WHEN ?4='PENDING' THEN NULL ELSE lease_expires_at END,started_at=CASE WHEN ?4='PENDING' THEN NULL ELSE started_at END WHERE maintenance_job_id=?1 AND claimed_by=?2 AND fencing_token=?3 AND lifecycle_state='RUNNING' AND lease_expires_at>?7 RETURNING *")
            .bind(claim.job.maintenance_job_id.0.to_string()).bind(&claim.holder_id).bind(i64::try_from(claim.fencing_token)?)
            .bind(state.as_str()).bind(output).bind(error).bind(timestamp(now)?)
            .bind(if finished { Some(timestamp(now)?) } else { None }).bind(due)
            .fetch_optional(&mut *tx).await?;
        let Some(row) = row else {
            let outcome = rejected(&mut tx, &claim.job.maintenance_job_id).await?;
            tx.commit().await?;
            return Ok(outcome);
        };
        let stored = map_job(row)?;
        if let Some(next) = continuation {
            ensure!(
                next.job_type == stored.job_type
                    && next.maintenance_job_id != stored.maintenance_job_id,
                "maintenance.continuation must preserve type and use a fresh ID"
            );
            let inserted = insert_pending(&mut tx, &next).await?;
            ensure!(
                inserted.maintenance_job_id == next.maintenance_job_id,
                "maintenance.continuation conflicts with an active job"
            );
        }
        tx.commit().await?;
        Ok(Mutation::Applied)
    }
    async fn recover_expired_maintenance_jobs(
        &self,
        now: OffsetDateTime,
        limit: usize,
    ) -> Result<MaintenanceRecoverySummary> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let rows = sqlx::query("SELECT * FROM maintenance_jobs WHERE lifecycle_state='RUNNING' AND (claimed_by IS NULL OR lease_expires_at IS NULL OR lease_expires_at<=?) ORDER BY COALESCE(lease_expires_at,''),maintenance_job_id LIMIT ?")
            .bind(timestamp(now)?).bind(bounded(limit)?).fetch_all(&mut *tx).await?;
        let mut summary = MaintenanceRecoverySummary::default();
        for row in rows {
            let job = map_job(row)?;
            let is_backfill = job.job_type == BACKFILL;
            let payload_check = is_backfill.then(|| backfill_limit(&job.payload_json));
            let payload_valid = matches!(payload_check, Some(Ok(_)));
            let (state, error) = match zen_agent_domain::evaluate_expired_maintenance_recovery(
                is_backfill,
                payload_valid,
            ) {
                zen_agent_domain::MaintenanceExpiredRecoveryDecision::RequeuePending => {
                    summary.requeued_count += 1;
                    (
                        State::Pending,
                        "maintenance.backfill.lease_expired_requeued".to_owned(),
                    )
                }
                zen_agent_domain::MaintenanceExpiredRecoveryDecision::FailInvalidPayload => {
                    summary.failed_count += 1;
                    let failure = payload_check
                        .and_then(std::result::Result::err)
                        .expect("invalid backfill payload produces MaintenanceFailure");
                    (
                        State::Failed,
                        format!("{}: {}", failure.code.as_str(), failure.message),
                    )
                }
                zen_agent_domain::MaintenanceExpiredRecoveryDecision::RecoveryRequired => {
                    summary.recovery_required_count += 1;
                    (
                        State::RecoveryRequired,
                        "OUTCOME_UNKNOWN: expired or baseline RUNNING effect requires recovery"
                            .into(),
                    )
                }
            };
            sqlx::query("UPDATE maintenance_jobs SET lifecycle_state=?2,last_error=?3,updated_at=?4,due_at=CASE WHEN ?2='PENDING' THEN ?4 ELSE due_at END,started_at=CASE WHEN ?2='PENDING' THEN NULL ELSE started_at END,finished_at=?5,claimed_by=CASE WHEN ?2='PENDING' THEN NULL ELSE claimed_by END,lease_expires_at=CASE WHEN ?2='PENDING' THEN NULL ELSE lease_expires_at END WHERE maintenance_job_id=?1 AND lifecycle_state='RUNNING'")
                .bind(job.maintenance_job_id.0.to_string()).bind(state.as_str()).bind(error).bind(timestamp(now)?)
                .bind(if state == State::Failed { Some(timestamp(now)?) } else { None })
                .execute(&mut *tx).await?;
        }
        tx.commit().await?;
        Ok(summary)
    }
}

fn backfill_limit(payload: &str) -> std::result::Result<usize, MaintenanceFailure> {
    let invalid = || MaintenanceFailure {
        code: MaintenanceFailureCode::InvalidInput,
        message: "backfill payload must be an object with batch_size in 1..=10000".into(),
    };
    let value: serde_json::Value = serde_json::from_str(payload).map_err(|_| invalid())?;
    let object = value.as_object().ok_or_else(invalid)?;
    let limit = match object.get("batch_size") {
        None => 100,
        Some(value) => value.as_u64().ok_or_else(invalid)?,
    };
    if !(1..=10000).contains(&limit) {
        return Err(invalid());
    }
    Ok(limit as usize)
}

pub(super) async fn ensure_backfill_scheduled(store: &SqliteRuntimeStateStore) -> Result<()> {
    if !store.fts_recall_enabled
        || (store.memory_fts_is_ready().await? && store.memory_lexical_revision().await? == 2)
    {
        return Ok(());
    }
    store
        .create_maintenance_job(MaintenanceJobRecord::pending(
            BACKFILL.into(),
            r#"{"batch_size":100}"#.into(),
            OffsetDateTime::now_utc(),
        ))
        .await?;
    Ok(())
}

pub(super) async fn run_due_once(
    store: &SqliteRuntimeStateStore,
    now: OffsetDateTime,
) -> Result<usize> {
    let started = std::time::Instant::now();
    store.recover_expired_maintenance_jobs(now, 100).await?;
    let claims = store
        .claim_due_maintenance_jobs(
            now,
            &format!("sqlite-maintenance-{}", Uuid::new_v4()),
            Duration::seconds(30),
            10,
        )
        .await?;
    let mut successful = 0;
    for claim in claims {
        let result = if claim.job.job_type != BACKFILL {
            Err(MaintenanceFailure {
                code: MaintenanceFailureCode::Unsupported,
                message: "unsupported maintenance job type".into(),
            })
        } else {
            match backfill_limit(&claim.job.payload_json) {
                Err(failure) => Err(failure),
                Ok(limit) => {
                    // Propagate storage faults, keeping the durable RUNNING
                    // claim for explicit expiry recovery, never fake success.
                    let status = store.backfill_memory_fts(limit).await?;
                    Ok(MaintenanceSuccess {
                        output_json: serde_json::json!({"inserted_count": status.inserted_count,"ready":status.ready}).to_string(),
                        continuation: (!status.ready).then(|| MaintenanceJobRecord::pending(BACKFILL.into(), claim.job.payload_json.clone(), now)),
                    })
                }
            }
        };
        let ready_success = matches!(&result, Ok(success) if success.continuation.is_none());
        let finished_at = now
            .checked_add(Duration::try_from(started.elapsed())?)
            .ok_or_else(|| anyhow!("maintenance.clock overflow"))?;
        let outcome = store
            .finish_maintenance_claim(&claim, result, finished_at)
            .await?;
        ensure!(outcome == Mutation::Applied, "maintenance.claim_lost");
        if ready_success {
            successful += 1;
        }
    }
    Ok(successful)
}

fn map_job(row: sqlx::sqlite::SqliteRow) -> Result<MaintenanceJobRecord> {
    Ok(MaintenanceJobRecord {
        maintenance_job_id: MaintenanceJobId(Uuid::parse_str(row.try_get("maintenance_job_id")?)?),
        job_type: row.try_get("job_type")?,
        payload_json: row.try_get("payload_json")?,
        due_at: parse_timestamp(row.try_get("due_at")?)?,
        lifecycle_state: match row.try_get::<&str, _>("lifecycle_state")? {
            "PENDING" => State::Pending,
            "RUNNING" => State::Running,
            "SUCCEEDED" => State::Succeeded,
            "FAILED" => State::Failed,
            "CONTINUED" => State::Continued,
            "RECOVERY_REQUIRED" => State::RecoveryRequired,
            other => return Err(anyhow!("unknown maintenance job state: {other}")),
        },
        output_json: row.try_get("output_json")?,
        last_error: row.try_get("last_error")?,
        created_at: parse_timestamp(row.try_get("created_at")?)?,
        updated_at: parse_timestamp(row.try_get("updated_at")?)?,
        started_at: row
            .try_get::<Option<String>, _>("started_at")?
            .as_deref()
            .map(parse_timestamp)
            .transpose()?,
        finished_at: row
            .try_get::<Option<String>, _>("finished_at")?
            .as_deref()
            .map(parse_timestamp)
            .transpose()?,
    })
}
