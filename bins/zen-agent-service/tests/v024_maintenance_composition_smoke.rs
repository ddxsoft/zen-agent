use anyhow::Result;
use zen_agent_domain::{MaintenanceJobRecord, MemoryRecord};
use zen_agent_ports::{MaintenanceJobStorePort, MemoryStorePort};
use zen_agent_proto::control::{
    scheduler_control_client::SchedulerControlClient, GetSchedulerStatusRequest,
};

struct Server {
    stop: Option<tokio::sync::oneshot::Sender<()>>,
    task: Option<tokio::task::JoinHandle<Result<()>>>,
}
impl Drop for Server {
    fn drop(&mut self) {
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
        }
        if let Some(task) = self.task.take() {
            task.abort();
        }
    }
}

#[tokio::test]
async fn v024_t52_actual_service_starts_and_maps_maintenance() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let layout = zen_agent_core::initialize_workspace_local_profile(dir.path())?;
    let mut config = zen_agent_service::config::resolve_service_config(
        None,
        None,
        Some(layout.profile_dir.clone()),
    )?;
    config.scheduler.enabled = true;
    assert!(config.scheduler.maintenance.enabled);
    assert_eq!(config.scheduler.maintenance.interval_ms, 1000);
    assert_eq!(config.scheduler.maintenance.batch_limit, 10);
    assert_eq!(config.scheduler.maintenance.max_concurrency, 1);
    assert_eq!(config.scheduler.maintenance.lease_ttl_ms, 30_000);
    assert_eq!(config.scheduler.maintenance.execution_timeout_ms, 300_000);
    assert!(config.scheduler.background_jobs.enabled);
    assert!(!config.scheduler.stewardship.enabled);
    let grpc = zen_agent_service::grpc::ControlPlaneGrpc::new(&config).await?;
    let store = grpc.retrieval_store_for_test();
    for title in ["one", "two", "three"] {
        store
            .create_memory(MemoryRecord::new_workspace(
                "default".into(),
                title.into(),
                "T52 synthetic indexed text".into(),
                time::OffsetDateTime::now_utc(),
            ))
            .await?;
    }
    let url = format!(
        "sqlite://{}",
        layout.state_db_path.join("runtime-v0200.sqlite3").display()
    )
    .replace('\\', "/");
    let pool = sqlx::SqlitePool::connect(&url).await?;
    sqlx::query("DELETE FROM memory_fts_v2")
        .execute(&pool)
        .await?;
    store
        .create_maintenance_job(MaintenanceJobRecord::pending(
            "memory_fts.backfill".into(),
            r#"{"batch_size":1}"#.into(),
            time::OffsetDateTime::now_utc(),
        ))
        .await?;
    drop(grpc);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let endpoint = format!("http://{}", listener.local_addr()?);
    let (stop, stopped) = tokio::sync::oneshot::channel();
    let task = tokio::spawn(zen_agent_service::run_with_listener_config_shutdown(
        listener,
        config,
        async {
            let _ = stopped.await;
        },
    ));
    let mut server = Server {
        stop: Some(stop),
        task: Some(task),
    };
    let mut client = SchedulerControlClient::connect(endpoint).await?;
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(12);
    let status = loop {
        if let Some(task) = server.task.as_ref() {
            anyhow::ensure!(
                !task.is_finished(),
                "service exited before maintenance readiness"
            );
        }
        let status = client
            .get_scheduler_status(GetSchedulerStatusRequest {})
            .await?
            .into_inner()
            .status
            .unwrap();
        if status
            .workers
            .iter()
            .any(|w| w.kind_code == "maintenance" && w.completed_tick_count >= 2)
        {
            break status;
        }
        anyhow::ensure!(
            tokio::time::Instant::now() < deadline,
            "service maintenance did not tick twice"
        );
        tokio::time::sleep(std::time::Duration::from_millis(40)).await;
    };
    assert_eq!(status.workers.len(), 4);
    assert_eq!(status.process.as_ref().unwrap().executed_count, 1);
    assert_eq!(status.process.as_ref().unwrap().continued_count, 2);
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM memory_fts_v2")
            .fetch_one(&pool)
            .await?,
        3
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>(
            "SELECT COUNT(*) FROM maintenance_jobs WHERE lifecycle_state='SUCCEEDED'"
        )
        .fetch_one(&pool)
        .await?,
        1
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>(
            "SELECT COUNT(*) FROM maintenance_jobs WHERE lifecycle_state='CONTINUED'"
        )
        .fetch_one(&pool)
        .await?,
        2
    );
    let _ = server.stop.take().unwrap().send(());
    tokio::time::timeout(
        std::time::Duration::from_secs(10),
        server.task.as_mut().unwrap(),
    )
    .await???;
    server.task.take();
    println!("T52 actual service/default profile: four distinct workers, maintenance >=2 ticks, real FTS=3, success=1 continued=2, shutdown joined");
    Ok(())
}

#[test]
fn v024_t52_profile_disable_and_validation() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let layout = zen_agent_core::initialize_workspace_local_profile(dir.path())?;
    let mut profile: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&layout.service_config_path)?)?;
    profile["scheduler"]["maintenance"] = serde_json::json!({"enabled":false,"interval_ms":75,"batch_limit":2,"max_concurrency":1,"lease_ttl_ms":900,"execution_timeout_ms":5000});
    std::fs::write(
        &layout.service_config_path,
        serde_json::to_vec_pretty(&profile)?,
    )?;
    let config = zen_agent_service::config::resolve_service_config(
        None,
        None,
        Some(layout.profile_dir.clone()),
    )?;
    assert!(!config.scheduler.maintenance.enabled);
    assert_eq!(config.scheduler.maintenance.interval_ms, 75);
    let mapped: zen_agent_app::SchedulerRuntimeConfig = (&config.scheduler).try_into()?;
    assert!(!mapped.maintenance.enabled);
    assert_eq!(
        mapped.maintenance.lease_ttl,
        time::Duration::milliseconds(900)
    );
    profile["scheduler"]["maintenance"]["max_concurrency"] = serde_json::json!(3);
    std::fs::write(&layout.service_config_path, serde_json::to_vec(&profile)?)?;
    assert!(zen_agent_service::config::resolve_service_config(
        None,
        None,
        Some(layout.profile_dir)
    )
    .is_err());
    Ok(())
}
