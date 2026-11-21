use anyhow::Result;
use std::sync::Arc;
use time::OffsetDateTime;
use zen_agent_adapters::SqliteRuntimeStateStore;
use zen_agent_app::{
    RuntimeBuilder, RuntimeMaintenanceDeps, SchedulerRuntimeConfig, SchedulerShutdownOutcome,
    SchedulerSupervisor, SchedulerWorkerConfig, SchedulerWorkerState,
};
use zen_agent_domain::{MaintenanceJobRecord, MemoryRecord};
use zen_agent_ports::{MaintenanceJobStorePort, MemoryFtsMaintenancePort, MemoryStorePort};

async fn fixture(
    dir: &tempfile::TempDir,
) -> Result<(
    SqliteRuntimeStateStore,
    sqlx::SqlitePool,
    zen_agent_app::ZenAgentApp,
)> {
    let configured = dir.path().join("state");
    let store = SqliteRuntimeStateStore::connect_v0200_fenced(
        &configured,
        zen_agent_domain::ApprovalTtlPolicy::new(600, 28800, 86400)?,
    )
    .await?;
    let app = RuntimeBuilder::sqlite_defaults()
        .with_database_url(format!("sqlite://{}", configured.display()))
        .with_sqlite_runtime_state_store(store.clone())
        .with_workspace_root(dir.path().join("workspace"))
        .build()
        .await?;
    let url = format!(
        "sqlite://{}",
        configured.join("runtime-v0200.sqlite3").display()
    )
    .replace('\\', "/");
    let pool = sqlx::SqlitePool::connect(&url).await?;
    Ok((store, pool, app))
}
fn runtime() -> SchedulerRuntimeConfig {
    let mut config = SchedulerRuntimeConfig::manual_background_defaults();
    // Isolate this worker in the test; production's other defaults stay intact.
    config.background_jobs.enabled = false;
    config.maintenance = SchedulerWorkerConfig::maintenance_defaults();
    config.maintenance.interval = std::time::Duration::from_millis(40);
    config.maintenance.batch_limit = 1;
    config
}

#[tokio::test]
async fn v024_t52_production_composition_runs_backfill_without_manual_tick() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let (store, pool, app) = fixture(&dir).await?;
    for text in ["one", "two", "three"] {
        store
            .create_memory(MemoryRecord::new_workspace(
                "default".into(),
                text.into(),
                "synthetic evidence".into(),
                OffsetDateTime::now_utc(),
            ))
            .await?;
    }
    sqlx::query("DELETE FROM memory_fts_v2")
        .execute(&pool)
        .await?;
    store
        .create_maintenance_job(MaintenanceJobRecord::pending(
            "memory_fts.backfill".into(),
            r#"{"batch_size":1}"#.into(),
            OffsetDateTime::now_utc(),
        ))
        .await?;
    let handle = SchedulerSupervisor::start(app, runtime())?;
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(2);
    // The last projection commit is visible before the worker publishes completion.
    let snapshot = loop {
        let snapshot = handle.snapshot();
        if snapshot
            .workers
            .iter()
            .any(|worker| worker.kind.as_str() == "maintenance" && worker.executed_count > 0)
            || tokio::time::Instant::now() >= deadline
        {
            break snapshot;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    };
    handle.shutdown().await?;
    let worker = snapshot
        .workers
        .iter()
        .find(|w| w.kind.as_str() == "maintenance")
        .expect("maintenance worker snapshot");
    assert!(worker.completed_tick_count >= 2);
    assert_eq!(
        worker.executed_count, 1,
        "maintenance must complete the backfill without a manual tick"
    );
    assert_eq!(worker.continued_count, 2);
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM memory_fts_v2")
            .fetch_one(&pool)
            .await?,
        3
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>(
            "SELECT COUNT(*) FROM maintenance_jobs WHERE lifecycle_state='CONTINUED'"
        )
        .fetch_one(&pool)
        .await?,
        2
    );
    Ok(())
}

#[tokio::test]
async fn v024_t52_disabled_or_missing_backend_is_truthful() -> Result<()> {
    for mode in ["global-disabled", "worker-disabled", "missing-backend"] {
        let dir = tempfile::tempdir()?;
        let (store, pool, default_app) = fixture(&dir).await?;
        let app = if mode == "missing-backend" {
            build_with_deps(&dir, store.clone(), None).await?
        } else {
            default_app
        };
        store
            .create_maintenance_job(MaintenanceJobRecord::pending(
                "memory_fts.backfill".into(),
                "{}".into(),
                OffsetDateTime::now_utc(),
            ))
            .await?;
        let mut config = runtime();
        if mode == "global-disabled" {
            config.enabled = false;
        }
        if mode == "worker-disabled" {
            config.maintenance.enabled = false;
        }
        let handle = SchedulerSupervisor::start(app, config)?;
        tokio::time::sleep(std::time::Duration::from_millis(120)).await;
        let snapshot = handle.snapshot();
        handle.shutdown().await?;
        let worker = snapshot
            .workers
            .iter()
            .find(|w| w.kind.as_str() == "maintenance")
            .unwrap();
        assert_eq!(
            worker.state,
            if mode == "missing-backend" {
                SchedulerWorkerState::Unavailable
            } else {
                SchedulerWorkerState::Disabled
            }
        );
        assert_eq!(worker.completed_tick_count, 0);
        assert_eq!(worker.claimed_count, 0);
        assert_eq!(
            sqlx::query_scalar::<_, i64>(
                "SELECT COUNT(*) FROM maintenance_jobs WHERE lifecycle_state='PENDING'"
            )
            .fetch_one(&pool)
            .await?,
            1
        );
        if mode == "missing-backend" {
            assert_eq!(
                worker.last_error_code.as_deref(),
                Some("maintenance.backend_unavailable")
            );
        }
    }
    Ok(())
}

async fn build_with_deps(
    dir: &tempfile::TempDir,
    store: SqliteRuntimeStateStore,
    deps: Option<RuntimeMaintenanceDeps>,
) -> Result<zen_agent_app::ZenAgentApp> {
    RuntimeBuilder::sqlite_defaults()
        .with_database_url(format!("sqlite://{}", dir.path().join("state").display()))
        .with_sqlite_runtime_state_store(store)
        .with_workspace_root(dir.path().join("workspace"))
        .with_maintenance_deps(deps)
        .build()
        .await
}

struct GatedFts {
    store: SqliteRuntimeStateStore,
    calls: std::sync::atomic::AtomicUsize,
    active: Arc<std::sync::atomic::AtomicUsize>,
    peak: std::sync::atomic::AtomicUsize,
    gate: tokio::sync::Semaphore,
}
impl GatedFts {
    fn new(store: SqliteRuntimeStateStore) -> Self {
        Self {
            store,
            calls: Default::default(),
            active: Default::default(),
            peak: Default::default(),
            gate: tokio::sync::Semaphore::new(0),
        }
    }
}
struct Active(Arc<std::sync::atomic::AtomicUsize>);
impl Drop for Active {
    fn drop(&mut self) {
        self.0.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
    }
}
#[async_trait::async_trait]
impl MemoryFtsMaintenancePort for GatedFts {
    async fn backfill_memory_fts(
        &self,
        limit: usize,
    ) -> Result<zen_agent_domain::MemoryFtsBackfillStatus> {
        use std::sync::atomic::Ordering::SeqCst;
        self.calls.fetch_add(1, SeqCst);
        let active = self.active.fetch_add(1, SeqCst) + 1;
        self.peak.fetch_max(active, SeqCst);
        let _active = Active(self.active.clone());
        let _permit = self.gate.acquire().await?;
        self.store.backfill_memory_fts(limit).await
    }
}

#[tokio::test]
async fn v024_t52_heartbeat_concurrency_and_shutdown_preserve_leases() -> Result<()> {
    use std::sync::atomic::Ordering::SeqCst;
    let dir = tempfile::tempdir()?;
    let (store, pool, _) = fixture(&dir).await?;
    let first = store
        .create_maintenance_job(MaintenanceJobRecord::pending(
            "memory_fts.backfill".into(),
            "{}".into(),
            OffsetDateTime::now_utc(),
        ))
        .await?;
    // Preserve a duplicate queue row from the development baseline. New
    // enrollment deduplicates; the worker must still bound existing eligible work.
    sqlx::query("INSERT INTO maintenance_jobs(maintenance_job_id,job_type,payload_json,due_at,lifecycle_state,created_at,updated_at) SELECT ?,job_type,payload_json,due_at,'PENDING',created_at,updated_at FROM maintenance_jobs WHERE maintenance_job_id=?")
        .bind(uuid::Uuid::new_v4().to_string()).bind(first.maintenance_job_id.0.to_string()).execute(&pool).await?;
    let probe = Arc::new(GatedFts::new(store.clone()));
    let app = build_with_deps(
        &dir,
        store.clone(),
        Some(RuntimeMaintenanceDeps {
            store: Arc::new(store.clone()),
            fts: probe.clone(),
        }),
    )
    .await?;
    let mut config = runtime();
    config.maintenance.batch_limit = 10;
    config.maintenance.lease_ttl = time::Duration::milliseconds(900);
    config.shutdown_grace = std::time::Duration::from_millis(50);
    let handle = SchedulerSupervisor::start(app, config.clone())?;
    tokio::time::timeout(std::time::Duration::from_secs(5), async {
        while probe.calls.load(SeqCst) == 0 {
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await?;
    let initial: String = sqlx::query_scalar(
        "SELECT lease_expires_at FROM maintenance_jobs WHERE lifecycle_state='RUNNING'",
    )
    .fetch_one(&pool)
    .await?;
    tokio::time::sleep(std::time::Duration::from_millis(1100)).await;
    let renewed: String = sqlx::query_scalar(
        "SELECT lease_expires_at FROM maintenance_jobs WHERE lifecycle_state='RUNNING'",
    )
    .fetch_one(&pool)
    .await?;
    assert!(renewed > initial);
    assert_eq!(probe.calls.load(SeqCst), 1);
    assert_eq!(probe.peak.load(SeqCst), 1);
    assert_eq!(
        sqlx::query_scalar::<_, i64>(
            "SELECT COUNT(*) FROM maintenance_jobs WHERE lifecycle_state='PENDING'"
        )
        .fetch_one(&pool)
        .await?,
        1,
        "do not lease unstarted work beyond the concurrency budget"
    );
    assert_eq!(
        handle.shutdown().await?,
        SchedulerShutdownOutcome::TimedOutWithLeasesPreserved
    );
    tokio::time::timeout(std::time::Duration::from_secs(1), async {
        while probe.active.load(SeqCst) != 0 {
            tokio::task::yield_now().await;
        }
    })
    .await?;
    assert_eq!(
        sqlx::query_scalar::<_, i64>(
            "SELECT COUNT(*) FROM maintenance_jobs WHERE lifecycle_state='RUNNING'"
        )
        .fetch_one(&pool)
        .await?,
        1
    );
    let expiry = OffsetDateTime::parse(&renewed, &time::format_description::well_known::Rfc3339)?;
    let delay = (expiry - OffsetDateTime::now_utc() + time::Duration::milliseconds(60))
        .max(time::Duration::ZERO);
    tokio::time::sleep(std::time::Duration::try_from(delay)?).await;
    let app = build_with_deps(
        &dir,
        store.clone(),
        Some(RuntimeMaintenanceDeps {
            store: Arc::new(store.clone()),
            fts: Arc::new(store.clone()),
        }),
    )
    .await?;
    config.shutdown_grace = std::time::Duration::from_secs(2);
    let restarted = SchedulerSupervisor::start(app, config)?;
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(5);
    loop {
        if sqlx::query_scalar::<_, i64>(
            "SELECT COUNT(*) FROM maintenance_jobs WHERE lifecycle_state='SUCCEEDED'",
        )
        .fetch_one(&pool)
        .await?
            == 2
        {
            break;
        }
        anyhow::ensure!(
            tokio::time::Instant::now() < deadline,
            "expired safe work did not recover"
        );
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    assert_eq!(
        restarted.shutdown().await?,
        SchedulerShutdownOutcome::Drained
    );
    assert_eq!(
        probe.calls.load(SeqCst),
        1,
        "the cancelled worker cannot continue in the background"
    );
    Ok(())
}

#[tokio::test]
async fn v024_t52_execution_timeout_is_retryable_not_success() -> Result<()> {
    use std::sync::atomic::Ordering::SeqCst;
    let dir = tempfile::tempdir()?;
    let (store, pool, _) = fixture(&dir).await?;
    store
        .create_maintenance_job(MaintenanceJobRecord::pending(
            "memory_fts.backfill".into(),
            "{}".into(),
            OffsetDateTime::now_utc(),
        ))
        .await?;
    let probe = Arc::new(GatedFts::new(store.clone()));
    let app = build_with_deps(
        &dir,
        store.clone(),
        Some(RuntimeMaintenanceDeps {
            store: Arc::new(store.clone()),
            fts: probe.clone(),
        }),
    )
    .await?;
    let mut config = runtime();
    config.maintenance.execution_timeout = time::Duration::milliseconds(120);
    let handle = SchedulerSupervisor::start(app, config)?;
    let reader = handle.snapshot_reader();
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(5);
    loop {
        if sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM maintenance_jobs WHERE lifecycle_state='PENDING' AND last_error LIKE 'RETRYABLE_DEPENDENCY:%'").fetch_one(&pool).await? == 1 { break; }
        anyhow::ensure!(
            tokio::time::Instant::now() < deadline,
            "timed-out backfill was not safely rescheduled"
        );
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    assert_eq!(handle.shutdown().await?, SchedulerShutdownOutcome::Drained);
    let snapshot = reader.snapshot();
    let worker = snapshot
        .workers
        .iter()
        .find(|w| w.kind.as_str() == "maintenance")
        .unwrap();
    assert_eq!(worker.executed_count, 0);
    assert_eq!(worker.retry_scheduled_count, 1);
    assert_eq!(probe.active.load(SeqCst), 0);
    Ok(())
}

#[tokio::test]
async fn v024_t52_shutdown_drain_does_not_claim_next_job() -> Result<()> {
    use std::sync::atomic::Ordering::SeqCst;
    let dir = tempfile::tempdir()?;
    let (store, pool, _) = fixture(&dir).await?;
    let first = store
        .create_maintenance_job(MaintenanceJobRecord::pending(
            "memory_fts.backfill".into(),
            "{}".into(),
            OffsetDateTime::now_utc(),
        ))
        .await?;
    sqlx::query("INSERT INTO maintenance_jobs(maintenance_job_id,job_type,payload_json,due_at,lifecycle_state,created_at,updated_at) SELECT ?,job_type,payload_json,due_at,'PENDING',created_at,updated_at FROM maintenance_jobs WHERE maintenance_job_id=?")
        .bind(uuid::Uuid::new_v4().to_string()).bind(first.maintenance_job_id.0.to_string()).execute(&pool).await?;
    let probe = Arc::new(GatedFts::new(store.clone()));
    let app = build_with_deps(
        &dir,
        store.clone(),
        Some(RuntimeMaintenanceDeps {
            store: Arc::new(store),
            fts: probe.clone(),
        }),
    )
    .await?;
    let mut config = runtime();
    config.maintenance.batch_limit = 10;
    let handle = SchedulerSupervisor::start(app, config)?;
    tokio::time::timeout(std::time::Duration::from_secs(5), async {
        while probe.calls.load(SeqCst) == 0 {
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await?;
    handle.stop_signal().stop();
    probe.gate.add_permits(1);
    assert_eq!(handle.shutdown().await?, SchedulerShutdownOutcome::Drained);
    assert_eq!(probe.calls.load(SeqCst), 1);
    assert_eq!(probe.active.load(SeqCst), 0);
    assert_eq!(
        sqlx::query_scalar::<_, i64>(
            "SELECT COUNT(*) FROM maintenance_jobs WHERE lifecycle_state='PENDING'"
        )
        .fetch_one(&pool)
        .await?,
        1
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>(
            "SELECT COUNT(*) FROM maintenance_jobs WHERE lifecycle_state='SUCCEEDED'"
        )
        .fetch_one(&pool)
        .await?,
        1
    );
    Ok(())
}
