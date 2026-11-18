use anyhow::Result;
use sqlx::SqlitePool;
use time::{Duration, OffsetDateTime};
use zen_agent_adapters::SqliteRuntimeStateStore;
use zen_agent_domain::{MaintenanceJobLifecycleState, MaintenanceJobRecord};
use zen_agent_ports::MaintenanceJobStorePort;

fn database(dir: &tempfile::TempDir) -> String {
    format!("sqlite://{}", dir.path().join("runtime.db").display()).replace('\\', "/")
}
fn job(kind: &str, payload: &str, now: OffsetDateTime) -> MaintenanceJobRecord {
    MaintenanceJobRecord::pending(kind.into(), payload.into(), now)
}

#[tokio::test]
async fn v024_t51_two_claimers_and_stale_completion_are_fenced() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let url = database(&dir);
    let left = SqliteRuntimeStateStore::connect(&url).await?;
    let right = SqliteRuntimeStateStore::connect(&url).await?;
    let now = OffsetDateTime::UNIX_EPOCH;
    left.create_maintenance_job(job("memory_fts.backfill", "{}", now))
        .await?;
    // Controlled reproduction of the current helper's read→raw-update claim
    // sequence through two real independent SQLite connections.
    let (a, b) = tokio::join!(
        left.list_runnable_maintenance_jobs(now, 10),
        right.list_runnable_maintenance_jobs(now, 10)
    );
    let mut a = a?.remove(0);
    let mut b = b?.remove(0);
    a.lifecycle_state = MaintenanceJobLifecycleState::Running;
    b.lifecycle_state = MaintenanceJobLifecycleState::Running;
    left.update_maintenance_job(a.clone()).await?;
    right.update_maintenance_job(b).await?;
    a.lifecycle_state = MaintenanceJobLifecycleState::Succeeded;
    assert!(
        left.update_maintenance_job(a).await.is_err(),
        "stale raw completion must not overwrite another worker's claim"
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
    // Fixture rows model the current baseline RUNNING format without a lease.
    sqlx::query("UPDATE maintenance_jobs SET lifecycle_state='RUNNING', started_at=due_at")
        .execute(&pool)
        .await?;
    pool.close().await;
    drop(store);
    let reopened = SqliteRuntimeStateStore::connect(&url).await?;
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
    Ok(())
}
