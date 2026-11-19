use anyhow::Result;
use std::sync::Arc;
use time::OffsetDateTime;
use zen_agent_adapters::SqliteRuntimeStateStore;
use zen_agent_app::{
    RuntimeBuilder, SchedulerRuntimeConfig, SchedulerSupervisor, SchedulerWorkerState,
};
use zen_agent_domain::{MaintenanceJobRecord, MemoryRecord};
use zen_agent_ports::{MaintenanceJobStorePort, MemoryStorePort};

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
    sqlx::query("DELETE FROM memory_fts").execute(&pool).await?;
    store
        .create_maintenance_job(MaintenanceJobRecord::pending(
            "memory_fts.backfill".into(),
            r#"{"batch_size":1}"#.into(),
            OffsetDateTime::now_utc(),
        ))
        .await?;
    let handle = SchedulerSupervisor::start(app, runtime())?;
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(2);
    let repaired = loop {
        if sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM memory_fts")
            .fetch_one(&pool)
            .await?
            == 3
        {
            break true;
        }
        if tokio::time::Instant::now() >= deadline {
            break false;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    };
    let snapshot = handle.snapshot();
    handle.shutdown().await?;
    assert!(repaired, "real production composition must repair FTS through its scheduler without a manual helper tick");
    let worker = snapshot
        .workers
        .iter()
        .find(|w| w.kind.as_str() == "maintenance")
        .expect("maintenance worker snapshot");
    assert!(worker.completed_tick_count >= 2);
    assert!(worker.executed_count >= 1);
    Ok(())
}

#[tokio::test]
async fn v024_t52_disabled_or_missing_backend_is_truthful() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let (_, _, app) = fixture(&dir).await?;
    let mut config = runtime();
    config.enabled = false;
    let handle = SchedulerSupervisor::start(app, config)?;
    let state = handle
        .snapshot()
        .workers
        .iter()
        .find(|w| w.kind.as_str() == "maintenance")
        .map(|w| w.state);
    handle.shutdown().await?;
    assert_eq!(
        state,
        Some(SchedulerWorkerState::Disabled),
        "configured capability must report disabled rather than disappear"
    );
    Ok(())
}
