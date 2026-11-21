use anyhow::Result;
use sqlx::{Row, SqlitePool};
use time::{Duration, OffsetDateTime};
use zen_agent_adapters::SqliteRuntimeStateStore;
use zen_agent_domain::{
    MaintenanceFailure, MaintenanceFailureCode, MaintenanceJobId, MaintenanceJobRecord,
    MaintenanceSuccess, SchedulerMutationOutcome,
};
use zen_agent_ports::{MaintenanceJobStorePort, MemoryStorePort};

fn database(dir: &tempfile::TempDir) -> String {
    format!("sqlite://{}", dir.path().join("runtime.db").display()).replace('\\', "/")
}
fn job(kind: &str, payload: &str, now: OffsetDateTime) -> MaintenanceJobRecord {
    MaintenanceJobRecord::pending(kind.into(), payload.into(), now)
}

#[tokio::test]
async fn v024_t51_schema_restart_and_preserved_recovery_copy() -> Result<()> {
    use sha2::{Digest, Sha256};
    let dir = tempfile::tempdir()?;
    let configured = dir.path().join("state");
    let ttl = || zen_agent_domain::ApprovalTtlPolicy::new(600, 28800, 86400).unwrap();
    let store = SqliteRuntimeStateStore::connect_v0200_fenced(&configured, ttl()).await?;
    let runtime = configured.join("runtime-v0200.sqlite3");
    assert!(runtime.is_file());
    let url = format!("sqlite://{}", runtime.display()).replace('\\', "/");
    let pool = SqlitePool::connect(&url).await?;
    // Exact maintenance table shape of this task's current development baseline,
    // in an owned fenced fixture. No historical release compatibility claim.
    sqlx::query("DROP TABLE maintenance_jobs")
        .execute(&pool)
        .await?;
    sqlx::query("CREATE TABLE maintenance_jobs (maintenance_job_id TEXT PRIMARY KEY, job_type TEXT NOT NULL, payload_json TEXT NOT NULL, due_at TEXT NOT NULL, lifecycle_state TEXT NOT NULL, output_json TEXT, last_error TEXT, created_at TEXT NOT NULL, updated_at TEXT NOT NULL, started_at TEXT, finished_at TEXT)").execute(&pool).await?;
    let original = uuid::Uuid::new_v4();
    sqlx::query("INSERT INTO maintenance_jobs(maintenance_job_id,job_type,payload_json,due_at,lifecycle_state,created_at,updated_at,started_at) VALUES (?,'fixture.old_unknown','{}','1970-01-01T00:00:00Z','RUNNING','1970-01-01T00:00:00Z','1970-01-01T00:00:00Z','1970-01-01T00:00:00Z')").bind(original.to_string()).execute(&pool).await?;
    let before = dir.path().join("before-ddl.db");
    sqlx::query("VACUUM main INTO ?")
        .bind(before.to_string_lossy().as_ref())
        .execute(&pool)
        .await?;
    let digest = |path: &std::path::Path| -> Result<String> {
        Ok(format!("{:x}", Sha256::digest(std::fs::read(path)?)))
    };
    let before_hash = digest(&before)?;
    // Simulated committed interruption after the first of three additive fields.
    sqlx::query("ALTER TABLE maintenance_jobs ADD COLUMN claimed_by TEXT")
        .execute(&pool)
        .await?;
    pool.close().await;
    drop(store);
    let reopened = SqliteRuntimeStateStore::connect_v0200_fenced(&configured, ttl()).await?;
    let pool = SqlitePool::connect(&url).await?;
    let columns: Vec<String> = sqlx::query("PRAGMA table_info(maintenance_jobs)")
        .fetch_all(&pool)
        .await?
        .iter()
        .map(|r| r.get("name"))
        .collect();
    for expected in ["claimed_by", "lease_expires_at", "fencing_token"] {
        assert!(columns.iter().any(|c| c == expected));
    }
    let now = OffsetDateTime::UNIX_EPOCH + Duration::seconds(1);
    assert_eq!(
        reopened
            .recover_expired_maintenance_jobs(now, 10)
            .await?
            .recovery_required_count,
        1
    );
    let added = reopened
        .create_maintenance_job(job("fixture.new_unknown", "{}", now))
        .await?;
    let claim = reopened
        .claim_due_maintenance_jobs(now, "current-worker", Duration::seconds(10), 10)
        .await?
        .remove(0);
    reopened
        .finish_maintenance_claim(
            &claim,
            Err(MaintenanceFailure {
                code: MaintenanceFailureCode::OutcomeUnknown,
                message: "retained post-upgrade fact".into(),
            }),
            now,
        )
        .await?;
    let preserved = dir.path().join("preserved-current.db");
    sqlx::query("VACUUM main INTO ?")
        .bind(preserved.to_string_lossy().as_ref())
        .execute(&pool)
        .await?;
    assert_eq!(
        digest(&before)?,
        before_hash,
        "pre-upgrade backup must stay immutable"
    );
    pool.close().await;
    drop(reopened);
    let again = SqliteRuntimeStateStore::connect_v0200_fenced(&configured, ttl()).await?;
    for id in [MaintenanceJobId(original), added.maintenance_job_id.clone()] {
        assert_eq!(
            again
                .get_maintenance_job(&id)
                .await?
                .unwrap()
                .lifecycle_state
                .as_str(),
            "RECOVERY_REQUIRED"
        );
    }
    assert!(again
        .claim_due_maintenance_jobs(
            now + Duration::hours(1),
            "no-replay",
            Duration::seconds(10),
            10
        )
        .await?
        .is_empty());
    let copy = sqlx::sqlite::SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(
            sqlx::sqlite::SqliteConnectOptions::new()
                .filename(&preserved)
                .read_only(true),
        )
        .await?;
    assert_eq!(
        sqlx::query_scalar::<_, String>("PRAGMA integrity_check")
            .fetch_one(&copy)
            .await?,
        "ok"
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>(
            "SELECT COUNT(*) FROM maintenance_jobs WHERE lifecycle_state='RECOVERY_REQUIRED'"
        )
        .fetch_one(&copy)
        .await?,
        2
    );
    assert_eq!(
        sqlx::query_scalar::<_, String>(
            "SELECT last_error FROM maintenance_jobs WHERE maintenance_job_id=?"
        )
        .bind(added.maintenance_job_id.0.to_string())
        .fetch_one(&copy)
        .await?
        .contains("retained post-upgrade fact"),
        true
    );
    copy.close().await;
    assert_eq!(digest(&before)?, before_hash);
    println!("T51 current fenced baseline: backup, partial DDL, reopen/repeat, post-upgrade writes + unknown outcomes preserved in read-only recovery copy; no old backup restored over live state");
    Ok(())
}

#[tokio::test]
async fn v024_t51_two_claimers_and_stale_completion_are_fenced() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let url = database(&dir);
    let left = SqliteRuntimeStateStore::connect(&url).await?;
    let right = SqliteRuntimeStateStore::connect(&url).await?;
    let now = OffsetDateTime::UNIX_EPOCH;
    let original = left
        .create_maintenance_job(job("memory_fts.backfill", "{}", now))
        .await?;
    let duplicate = right
        .create_maintenance_job(job("memory_fts.backfill", "{}", now))
        .await?;
    assert_eq!(original.maintenance_job_id, duplicate.maintenance_job_id);
    let (a, b) = tokio::join!(
        left.claim_due_maintenance_jobs(now, "left", Duration::seconds(5), 10),
        right.claim_due_maintenance_jobs(now, "right", Duration::seconds(5), 10)
    );
    let mut claims = a?;
    claims.extend(b?);
    assert_eq!(
        claims.len(),
        1,
        "only one independent connection owns this job"
    );
    let first = claims.remove(0);
    assert_eq!(first.fencing_token, 1);
    assert_eq!(
        left.run_due_maintenance_jobs_once(now + Duration::seconds(1))
            .await?,
        0,
        "an unexpired claim cannot be stolen by the helper"
    );
    assert_eq!(
        right
            .recover_expired_maintenance_jobs(now + Duration::seconds(1), 10)
            .await?
            .requeued_count,
        0
    );
    let success = || {
        Ok(MaintenanceSuccess {
            output_json: r#"{"ready":true}"#.into(),
            continuation: None,
        })
    };
    let mut forged = first.clone();
    forged.holder_id = "not-the-owner".into();
    assert_eq!(
        right
            .finish_maintenance_claim(&forged, success(), now)
            .await?,
        SchedulerMutationOutcome::StaleFence
    );
    assert_eq!(
        left.renew_maintenance_claim(
            &first,
            now + Duration::seconds(1),
            now + Duration::seconds(10)
        )
        .await?,
        SchedulerMutationOutcome::Applied
    );
    assert_eq!(
        left.finish_maintenance_claim(&first, success(), now + Duration::seconds(10))
            .await?,
        SchedulerMutationOutcome::StaleFence
    );
    assert_eq!(
        left.renew_maintenance_claim(
            &first,
            now + Duration::seconds(10),
            now + Duration::seconds(20)
        )
        .await?,
        SchedulerMutationOutcome::StaleFence
    );
    assert_eq!(
        right
            .recover_expired_maintenance_jobs(now + Duration::seconds(10), 10)
            .await?
            .requeued_count,
        1
    );
    let second = right
        .claim_due_maintenance_jobs(
            now + Duration::seconds(10),
            "new-owner",
            Duration::seconds(5),
            1,
        )
        .await?
        .remove(0);
    assert!(second.fencing_token > first.fencing_token);
    assert_eq!(
        left.finish_maintenance_claim(&first, success(), now + Duration::seconds(11))
            .await?,
        SchedulerMutationOutcome::StaleFence
    );
    assert_eq!(
        right
            .finish_maintenance_claim(&second, success(), now + Duration::seconds(11))
            .await?,
        SchedulerMutationOutcome::Applied
    );
    assert_eq!(
        left.finish_maintenance_claim(&second, success(), now + Duration::seconds(12))
            .await?,
        SchedulerMutationOutcome::InvalidState
    );
    let mut missing = second;
    missing.job.maintenance_job_id = MaintenanceJobId(uuid::Uuid::new_v4());
    assert_eq!(
        left.finish_maintenance_claim(&missing, success(), now)
            .await?,
        SchedulerMutationOutcome::NotFound
    );
    Ok(())
}

#[tokio::test]
async fn v024_t51_running_backfill_recovers_but_unknown_effect_does_not() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let url = database(&dir);
    let store = SqliteRuntimeStateStore::connect(&url).await?;
    let now = OffsetDateTime::UNIX_EPOCH;
    let backfill = store
        .create_maintenance_job(job("memory_fts.backfill", "{}", now))
        .await?;
    let unknown = store
        .create_maintenance_job(job("fixture.unknown_effect", "{}", now))
        .await?;
    let pool = SqlitePool::connect(&url).await?;
    store
        .create_memory(zen_agent_domain::MemoryRecord::new_workspace(
            "default".into(),
            "retained".into(),
            "index repair".into(),
            now,
        ))
        .await?;
    sqlx::query("DELETE FROM memory_fts_v2")
        .execute(&pool)
        .await?;
    // Fixture rows model the current baseline RUNNING format without a lease.
    sqlx::query("UPDATE maintenance_jobs SET lifecycle_state='RUNNING', started_at=due_at")
        .execute(&pool)
        .await?;
    pool.close().await;
    drop(store);
    let reopened = SqliteRuntimeStateStore::connect(&url).await?;
    let pool = SqlitePool::connect(&url).await?;
    assert_eq!(sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM maintenance_jobs WHERE job_type='memory_fts.backfill' AND lifecycle_state IN ('PENDING','RUNNING')").fetch_one(&pool).await?, 1, "reopen cannot enqueue a parallel backfill beside RUNNING");
    reopened
        .run_due_maintenance_jobs_once(now + Duration::hours(1))
        .await?;
    assert_ne!(
        reopened
            .get_maintenance_job(&backfill.maintenance_job_id)
            .await?
            .unwrap()
            .lifecycle_state
            .as_str(),
        "RUNNING",
        "safe backfill must not remain stranded after reopen"
    );
    assert_eq!(
        reopened
            .get_maintenance_job(&unknown.maintenance_job_id)
            .await?
            .unwrap()
            .lifecycle_state
            .as_str(),
        "RECOVERY_REQUIRED"
    );
    Ok(())
}

#[tokio::test]
async fn v024_t51_malformed_payload_is_terminal_and_batch_continues() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let url = database(&dir);
    let store = SqliteRuntimeStateStore::connect(&url).await?;
    let now = OffsetDateTime::UNIX_EPOCH;
    let malformed = store
        .create_maintenance_job(job("memory_fts.backfill", "{malformed", now))
        .await?;
    let unsupported = store
        .create_maintenance_job(job("fixture.unsupported", "{}", now + Duration::seconds(1)))
        .await?;
    let result = store
        .run_due_maintenance_jobs_once(now + Duration::seconds(2))
        .await;
    assert!(
        result.is_ok(),
        "malformed input must fail its job and continue the batch"
    );
    assert_eq!(result?, 0, "failed jobs are not successful completions");
    for id in [
        &malformed.maintenance_job_id,
        &unsupported.maintenance_job_id,
    ] {
        let record = store.get_maintenance_job(id).await?.unwrap();
        assert_eq!(record.lifecycle_state.as_str(), "FAILED");
        assert!(record.finished_at.is_some());
        assert!(record.last_error.is_some());
    }
    let ready = store
        .create_maintenance_job(job("memory_fts.backfill", "{}", now))
        .await?;
    assert_eq!(
        store
            .run_due_maintenance_jobs_once(now + Duration::seconds(3))
            .await?,
        1
    );
    assert_eq!(
        store
            .get_maintenance_job(&ready.maintenance_job_id)
            .await?
            .unwrap()
            .lifecycle_state
            .as_str(),
        "SUCCEEDED"
    );
    let blocked = store
        .create_maintenance_job(job("memory_fts.backfill", "{}", now))
        .await?;
    let pool = SqlitePool::connect(&url).await?;
    sqlx::query("DROP TABLE memory_fts_v2_metadata")
        .execute(&pool)
        .await?;
    assert!(
        store
            .run_due_maintenance_jobs_once(now + Duration::seconds(4))
            .await
            .is_err(),
        "storage faults must not become business success"
    );
    assert_eq!(
        store
            .get_maintenance_job(&blocked.maintenance_job_id)
            .await?
            .unwrap()
            .lifecycle_state
            .as_str(),
        "RUNNING"
    );
    Ok(())
}

#[tokio::test]
async fn v024_t51_continuation_is_atomic_and_incomplete_is_not_success() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let url = database(&dir);
    let store = SqliteRuntimeStateStore::connect(&url).await?;
    let now = OffsetDateTime::UNIX_EPOCH;
    let original = store
        .create_maintenance_job(job("fixture.chunked", "{}", now))
        .await?;
    let claim = store
        .claim_due_maintenance_jobs(now, "worker", Duration::seconds(30), 10)
        .await?
        .remove(0);
    let continuation = job("fixture.chunked", "{}", now);
    let success = || {
        Ok(MaintenanceSuccess {
            output_json: r#"{"ready":false}"#.into(),
            continuation: Some(continuation.clone()),
        })
    };
    let pool = SqlitePool::connect(&url).await?;
    sqlx::query("CREATE TRIGGER t51_insert_fault BEFORE INSERT ON maintenance_jobs WHEN NEW.job_type='fixture.chunked' BEGIN SELECT RAISE(ABORT,'injected enqueue failure'); END").execute(&pool).await?;
    assert!(store
        .finish_maintenance_claim(&claim, success(), now)
        .await
        .is_err());
    assert_eq!(
        store
            .get_maintenance_job(&original.maintenance_job_id)
            .await?
            .unwrap()
            .lifecycle_state
            .as_str(),
        "RUNNING"
    );
    assert!(store
        .get_maintenance_job(&continuation.maintenance_job_id)
        .await?
        .is_none());
    sqlx::query("DROP TRIGGER t51_insert_fault")
        .execute(&pool)
        .await?;
    assert_eq!(
        store
            .finish_maintenance_claim(&claim, success(), now)
            .await?,
        SchedulerMutationOutcome::Applied
    );
    assert_eq!(
        store
            .get_maintenance_job(&original.maintenance_job_id)
            .await?
            .unwrap()
            .lifecycle_state
            .as_str(),
        "CONTINUED"
    );
    assert_eq!(
        store
            .finish_maintenance_claim(&claim, success(), now)
            .await?,
        SchedulerMutationOutcome::InvalidState
    );
    assert_eq!(
        store.list_runnable_maintenance_jobs(now, 10).await?.len(),
        1
    );
    let next = store
        .claim_due_maintenance_jobs(now, "next", Duration::seconds(10), 1)
        .await?
        .remove(0);
    assert_eq!(
        store
            .finish_maintenance_claim(
                &next,
                Err(MaintenanceFailure {
                    code: MaintenanceFailureCode::RetryableDependency,
                    message: "synthetic unavailable dependency".into()
                }),
                now
            )
            .await?,
        SchedulerMutationOutcome::Applied
    );
    assert!(store
        .claim_due_maintenance_jobs(
            now + Duration::seconds(1),
            "early",
            Duration::seconds(10),
            1
        )
        .await?
        .is_empty());
    let retry = store
        .claim_due_maintenance_jobs(
            now + Duration::seconds(30),
            "retry",
            Duration::seconds(10),
            1,
        )
        .await?
        .remove(0);
    assert!(retry.fencing_token > next.fencing_token);
    assert_eq!(
        store
            .finish_maintenance_claim(
                &retry,
                Err(MaintenanceFailure {
                    code: MaintenanceFailureCode::OutcomeUnknown,
                    message: "effect unproven".into()
                }),
                now + Duration::seconds(30)
            )
            .await?,
        SchedulerMutationOutcome::Applied
    );
    assert_eq!(
        store
            .get_maintenance_job(&continuation.maintenance_job_id)
            .await?
            .unwrap()
            .lifecycle_state
            .as_str(),
        "RECOVERY_REQUIRED"
    );
    assert!(store
        .claim_due_maintenance_jobs(
            now + Duration::hours(1),
            "never-replay",
            Duration::seconds(10),
            10
        )
        .await?
        .is_empty());
    Ok(())
}

#[tokio::test]
async fn v024_t51_baseline_malformed_running_is_terminal() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let url = database(&dir);
    let store = SqliteRuntimeStateStore::connect(&url).await?;
    let now = OffsetDateTime::UNIX_EPOCH;
    let malformed = store
        .create_maintenance_job(job("memory_fts.backfill", "{malformed", now))
        .await?;
    let pool = SqlitePool::connect(&url).await?;
    sqlx::query("UPDATE maintenance_jobs SET lifecycle_state='RUNNING',started_at=due_at WHERE maintenance_job_id=?")
        .bind(malformed.maintenance_job_id.0.to_string()).execute(&pool).await?;
    let summary = store
        .recover_expired_maintenance_jobs(now + Duration::seconds(1), 10)
        .await?;
    assert_eq!(summary.failed_count, 1);
    assert_eq!(summary.requeued_count, 0);
    let record = store
        .get_maintenance_job(&malformed.maintenance_job_id)
        .await?
        .unwrap();
    assert_eq!(record.lifecycle_state.as_str(), "FAILED");
    assert!(record.last_error.unwrap().starts_with("INVALID_INPUT:"));
    assert!(record.finished_at.is_some());
    assert!(store
        .claim_due_maintenance_jobs(
            now + Duration::hours(1),
            "no-retry",
            Duration::seconds(30),
            10
        )
        .await?
        .is_empty());
    Ok(())
}
