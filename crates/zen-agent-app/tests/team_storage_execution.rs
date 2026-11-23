use anyhow::{ensure, Result};
use async_trait::async_trait;
use sqlx::sqlite::SqlitePoolOptions;
use std::sync::{
    atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering},
    Arc,
};
use tokio_util::sync::CancellationToken;
use zen_agent_app::workspace::WorkspaceService;
use zen_agent_ports::{
    SessionCommand, SessionCommandOutput, SessionContainerObservation, SessionContainerPort,
    SessionContainerSpec, SessionWorkspaceStorePort,
};

#[path = "support/session_workspace.rs"]
mod session_workspace;

#[derive(Default)]
struct MeteredContainer {
    bytes: AtomicU64,
    write_bytes: AtomicU64,
    unknown: AtomicBool,
    unavailable: AtomicBool,
    executions: AtomicUsize,
    stops: AtomicUsize,
}
#[async_trait]
impl SessionContainerPort for MeteredContainer {
    async fn check_available(&self) -> Result<()> {
        ensure!(
            !self.unavailable.load(Ordering::SeqCst),
            "fixture.backend_unavailable"
        );
        Ok(())
    }

    async fn measure_workspace(&self, _: &SessionContainerSpec) -> Result<u64> {
        ensure!(!self.unknown.load(Ordering::SeqCst), "fixture.meter_failed");
        Ok(self.bytes.load(Ordering::SeqCst))
    }
    async fn ensure_running(&self, _: &SessionContainerSpec) -> Result<()> {
        Ok(())
    }
    async fn reconcile(&self, _: &SessionContainerSpec) -> Result<SessionContainerObservation> {
        Ok(SessionContainerObservation::Stopped)
    }
    async fn stop(&self, _: &SessionContainerSpec) -> Result<()> {
        self.stops.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }
    async fn exec(
        &self,
        _: &SessionContainerSpec,
        _: SessionCommand,
    ) -> Result<SessionCommandOutput> {
        self.executions.fetch_add(1, Ordering::SeqCst);
        self.bytes
            .store(self.write_bytes.load(Ordering::SeqCst), Ordering::SeqCst);
        Ok(SessionCommandOutput {
            exit_code: 0,
            stdout: vec![],
            stderr: vec![],
        })
    }
}
fn command() -> SessionCommand {
    SessionCommand {
        argv: vec!["fixture-program".into()],
        cwd: "/workspace".into(),
        stdin: vec![],
        timeout_secs: 1,
        max_output_bytes: 1024,
    }
}

#[tokio::test]
async fn metering_stops_overage_and_unknown_usage_before_more_execution() -> Result<()> {
    let (temp, store, actor, _) = session_workspace::fixture().await?;
    let port = Arc::new(MeteredContainer::default());
    let files = WorkspaceService::new(store.clone(), temp.path().join("users"))?
        .with_session_containers(port.clone());
    files.ensure_default(&actor).await?;
    let session = files.create_session(&actor, None, None).await?.session_id;
    let url = format!(
        "sqlite://{}",
        temp.path().join("state.db/runtime-v0200.sqlite3").display()
    );
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect(&url)
        .await?;
    sqlx::query("UPDATE team_users SET max_storage_bytes=100 WHERE user_id=?")
        .bind(actor.user_id().0.to_string())
        .execute(&pool)
        .await?;
    port.write_bytes.store(200, Ordering::SeqCst);
    assert!(files
        .execute_session_command(&actor, &session, command(), CancellationToken::new())
        .await
        .is_err());
    assert_eq!(port.executions.load(Ordering::SeqCst), 1);
    assert!(port.stops.load(Ordering::SeqCst) > 0);
    assert!(files
        .execute_session_command(&actor, &session, command(), CancellationToken::new())
        .await
        .is_err());
    assert_eq!(
        port.executions.load(Ordering::SeqCst),
        1,
        "overage must prevent the next program"
    );
    let actual: i64 =
        sqlx::query_scalar("SELECT bytes FROM session_storage_measurements WHERE session_id=?")
            .bind(session.0.to_string())
            .fetch_one(&pool)
            .await?;
    assert_eq!(actual, 200);
    port.unknown.store(true, Ordering::SeqCst);
    assert!(files
        .execute_session_command(&actor, &session, command(), CancellationToken::new())
        .await
        .is_err());
    assert_eq!(port.executions.load(Ordering::SeqCst), 1);
    assert!(
        store
            .session_workspace(&actor.user_id(), &session)
            .await?
            .unwrap()
            .needs_attention
    );
    // Explicit stop is still allowed and retains unknown bytes.
    files.stop_session_container(&actor, &session).await?;
    port.unknown.store(false, Ordering::SeqCst);
    port.bytes.store(0, Ordering::SeqCst);
    port.write_bytes.store(0, Ordering::SeqCst);
    files
        .execute_session_command(&actor, &session, command(), CancellationToken::new())
        .await?;
    assert_eq!(port.executions.load(Ordering::SeqCst), 2);
    Ok(())
}

#[tokio::test]
async fn unknown_meter_keeps_workspace_after_retention_deadline() -> Result<()> {
    let (temp, store, actor, _) = session_workspace::fixture().await?;
    let port = Arc::new(MeteredContainer::default());
    let files = WorkspaceService::new(store.clone(), temp.path().join("users"))?
        .with_session_containers(port.clone());
    files.ensure_default(&actor).await?;
    let record = files.create_session(&actor, None, None).await?;
    files
        .prepare_session(&actor, &record.session_id, &[])
        .await?;
    for _ in 0..101 {
        let other = files.create_session(&actor, None, None).await?;
        store
            .freeze_session_inputs(&actor.user_id(), &other.session_id, &[], u64::MAX)
            .await?;
        store
            .set_session_needs_attention(&actor.user_id(), &other.session_id)
            .await?;
    }
    let first_page = store.session_workspace_maintenance("").await?;
    assert_eq!(
        first_page.len(),
        100,
        "maintenance must bound each page even when many old records are protected"
    );
    let after = first_page.last().unwrap().session_id.0.to_string();
    assert_eq!(store.session_workspace_maintenance(&after).await?.len(), 2);
    port.unknown.store(true, Ordering::SeqCst);
    files
        .maintain_session_containers(time::OffsetDateTime::now_utc().unix_timestamp() + 8 * 86400)
        .await?;
    assert!(
        port.stops.load(Ordering::SeqCst) >= 102,
        "protected rows must not hide later pages"
    );
    let retained = store
        .session_workspace(&actor.user_id(), &record.session_id)
        .await?
        .unwrap();
    assert_ne!(
        retained.state, "Cleaned",
        "unknown usage must protect even an apparently empty old workspace"
    );
    assert!(retained.needs_attention);
    assert!(record.authorization_root.join("workspace").exists());
    Ok(())
}

#[tokio::test]
async fn startup_reconciles_other_sessions_when_one_workspace_path_is_unusable() -> Result<()> {
    let (temp, store, actor, _) = session_workspace::fixture().await?;
    let port = Arc::new(MeteredContainer::default());
    let files = WorkspaceService::new(store.clone(), temp.path().join("users"))?
        .with_session_containers(port.clone());

    let mut sessions = [
        files.create_session(&actor, None, None).await?,
        files.create_session(&actor, None, None).await?,
    ];
    sessions.sort_by_key(|s| s.session_id.0);
    let [bad, good] = sessions;
    for session in [&bad, &good] {
        store
            .freeze_session_inputs(&actor.user_id(), &session.session_id, &[], 1024)
            .await?;
        store
            .reserve_session_container(&actor.user_id(), &session.session_id)
            .await?;
        std::fs::create_dir(session.authorization_root.join("workspace"))?;
    }
    let bad_workspace = bad.authorization_root.join("workspace");
    std::fs::remove_dir(&bad_workspace)?;
    std::fs::write(&bad_workspace, "not a directory")?;

    files.reconcile_session_containers().await?;
    let bad_state = store
        .session_workspace(&actor.user_id(), &bad.session_id)
        .await?
        .unwrap();
    assert_eq!(bad_state.state, "Failed");
    assert_eq!(
        store
            .session_recovery_error(&actor.user_id(), &bad.session_id)
            .await?
            .as_deref(),
        Some("session.recovery_path_invalid")
    );
    assert!(
        bad_state.slot_reserved,
        "the previous container is still unverified"
    );
    assert!(
        !store
            .session_workspace(&actor.user_id(), &good.session_id)
            .await?
            .unwrap()
            .slot_reserved
    );

    std::fs::remove_file(&bad_workspace)?;
    std::fs::create_dir(&bad_workspace)?;
    assert!(files
        .authorized_container_spec(&actor, &bad.session_id)
        .await
        .is_err());
    files.retry_session_container_recovery().await?;
    assert!(files
        .authorized_container_spec(&actor, &bad.session_id)
        .await
        .is_ok());
    assert!(
        !store
            .session_workspace(&actor.user_id(), &bad.session_id)
            .await?
            .unwrap()
            .slot_reserved
    );
    port.unavailable.store(true, Ordering::SeqCst);
    files.reconcile_session_containers().await?;
    assert_eq!(
        store
            .session_recovery_error(&actor.user_id(), &good.session_id)
            .await?
            .as_deref(),
        Some("session.recovery_backend_unavailable")
    );
    files.retry_session_container_recovery().await?;
    assert!(files
        .authorized_container_spec(&actor, &good.session_id)
        .await
        .is_err());
    port.unavailable.store(false, Ordering::SeqCst);
    files.retry_session_container_recovery().await?;
    assert!(files
        .authorized_container_spec(&actor, &good.session_id)
        .await
        .is_ok());
    assert_eq!(port.executions.load(Ordering::SeqCst), 0);
    Ok(())
}
