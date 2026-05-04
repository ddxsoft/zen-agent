use anyhow::Result;
use std::path::PathBuf;
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_adapters::SqliteRuntimeStateStore;
use zen_agent_domain::{
    RuntimeEventId, RuntimeEventKind, RuntimeEventRecord, SessionId, SessionLifecycleState,
    SessionRecord,
};
use zen_agent_ports::{RuntimeEventStorePort, SessionStorePort};

#[tokio::test]
async fn sqlite_store_persists_session_and_initial_event_across_reopen() -> Result<()> {
    let db_url = temp_sqlite_database_url("runtime_state");

    let first = SqliteRuntimeStateStore::connect(&db_url).await?;
    let session = make_idle_session();
    first.create_session(session.clone()).await?;
    first
        .append_event(make_session_started_event(&session, 1))
        .await?;
    drop(first);

    let reopened = SqliteRuntimeStateStore::connect(&db_url).await?;
    let loaded = reopened.get_session(&session.session_id).await?;
    let events = reopened.list_session_events(&session.session_id).await?;

    assert!(loaded.is_some());
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].event_kind, RuntimeEventKind::SessionStarted);
    Ok(())
}

#[tokio::test]
async fn sqlite_store_updates_persisted_session_lifecycle_across_reopen() -> Result<()> {
    let db_url = temp_sqlite_database_url("runtime_state_update");

    let first = SqliteRuntimeStateStore::connect(&db_url).await?;
    let mut session = make_idle_session();
    first.create_session(session.clone()).await?;
    session.lifecycle_state = SessionLifecycleState::Interrupted;
    session.updated_at = OffsetDateTime::now_utc();
    first.update_session(session.clone()).await?;
    drop(first);

    let reopened = SqliteRuntimeStateStore::connect(&db_url).await?;
    let loaded = reopened
        .get_session(&session.session_id)
        .await?
        .expect("session should persist");

    assert_eq!(loaded.lifecycle_state, SessionLifecycleState::Interrupted);
    Ok(())
}

fn temp_sqlite_database_url(name: &str) -> String {
    let mut path = std::env::temp_dir();
    path.push(format!("zen-agent-{name}-{}.sqlite3", Uuid::new_v4()));
    sqlite_url_from_path(path)
}

fn sqlite_url_from_path(path: PathBuf) -> String {
    let normalized = path.to_string_lossy().replace('\\', "/");
    format!("sqlite://{normalized}")
}

fn make_idle_session() -> SessionRecord {
    let now = OffsetDateTime::now_utc();
    SessionRecord {
        session_id: SessionId(Uuid::new_v4()),
        workspace_id: "default".to_owned(),
        lifecycle_state: SessionLifecycleState::Idle,
        created_at: now,
        updated_at: now,
    }
}

fn make_session_started_event(session: &SessionRecord, sequence_no: i64) -> RuntimeEventRecord {
    RuntimeEventRecord {
        event_id: RuntimeEventId(Uuid::new_v4()),
        session_id: session.session_id.clone(),
        sequence_no,
        event_kind: RuntimeEventKind::SessionStarted,
        payload_json: "{}".to_owned(),
        recorded_at: OffsetDateTime::now_utc(),
    }
}
