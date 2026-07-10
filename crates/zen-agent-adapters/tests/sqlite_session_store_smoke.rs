use anyhow::Result;
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_adapters::SqliteRuntimeStateStore;
use zen_agent_domain::{SessionId, SessionLifecycleState, SessionRecord};
use zen_agent_ports::{SessionListQuery, SessionStorePort, SESSION_LIST_LIMIT_MAX};

#[tokio::test]
async fn sqlite_session_store_lists_recent_sessions_with_limit_and_filter() -> Result<()> {
    let store =
        SqliteRuntimeStateStore::connect(&temp_sqlite_database_url("session-list-store")).await?;
    let old = session(
        "00000000-0000-0000-0000-000000000001",
        SessionLifecycleState::Idle,
        "2026-07-09T00:00:00Z",
    )?;
    let interrupted = session(
        "00000000-0000-0000-0000-000000000002",
        SessionLifecycleState::Interrupted,
        "2026-07-09T00:02:00Z",
    )?;
    let recent = session(
        "00000000-0000-0000-0000-000000000003",
        SessionLifecycleState::Idle,
        "2026-07-09T00:03:00Z",
    )?;
    store.create_session(old).await?;
    store.create_session(interrupted.clone()).await?;
    store.create_session(recent.clone()).await?;

    let listed = store
        .list_sessions(SessionListQuery {
            limit: 2,
            status_filter: None,
        })
        .await?;
    assert_eq!(
        listed
            .iter()
            .map(|item| item.session_id.clone())
            .collect::<Vec<_>>(),
        vec![recent.session_id.clone(), interrupted.session_id.clone()]
    );

    let idle = store
        .list_sessions(SessionListQuery {
            limit: SESSION_LIST_LIMIT_MAX + 1,
            status_filter: Some(SessionLifecycleState::Idle),
        })
        .await?;
    assert_eq!(idle.len(), 2);
    assert!(idle
        .iter()
        .all(|item| item.lifecycle_state == SessionLifecycleState::Idle));
    Ok(())
}

fn session(id: &str, state: SessionLifecycleState, updated_at: &str) -> Result<SessionRecord> {
    let updated_at =
        OffsetDateTime::parse(updated_at, &time::format_description::well_known::Rfc3339)?;
    Ok(SessionRecord {
        session_id: SessionId(Uuid::parse_str(id)?),
        workspace_id: "bootstrap".to_owned(),
        lifecycle_state: state,
        created_at: updated_at,
        updated_at,
    })
}

fn temp_sqlite_database_url(name: &str) -> String {
    let mut path = std::env::temp_dir();
    path.push(format!("zen-agent-{name}-{}.sqlite3", Uuid::new_v4()));
    let normalized = path.to_string_lossy().replace('\\', "/");
    format!("sqlite://{normalized}")
}
