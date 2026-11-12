use anyhow::Result;
use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};
use std::str::FromStr;
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_adapters::SqliteRuntimeStateStore;
use zen_agent_domain::{SessionId, SessionLifecycleState, SessionRecord};
use zen_agent_ports::{SessionListQuery, SessionStorePort, SESSION_LIST_LIMIT_MAX};

#[tokio::test]
async fn sqlite_session_store_workspace_binding_round_trips_and_reopens() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let root = temp.path().canonicalize()?;
    let working_directory = root.join("project-a");
    std::fs::create_dir(&working_directory)?;
    let working_directory = working_directory.canonicalize()?;
    let database_url = sqlite_database_url(&root.join("sessions.sqlite3"));
    let store = SqliteRuntimeStateStore::connect(&database_url).await?;
    let record = SessionRecord {
        owner_id: zen_agent_domain::UserId::local_single_user(),
        project_id: None,
        repository_binding_id: None,
        repository_binding_version: None,
        base_sha: None,
        head_branch: None,
        session_id: SessionId(Uuid::new_v4()),
        workspace_id: "workspace-binding".to_owned(),
        authorization_root: root.clone(),
        working_directory: working_directory.clone(),
        lifecycle_state: SessionLifecycleState::Idle,
        created_at: OffsetDateTime::UNIX_EPOCH,
        updated_at: OffsetDateTime::UNIX_EPOCH,
    };

    store.create_session(record.clone()).await?;
    drop(store);

    let reopened = SqliteRuntimeStateStore::connect(&database_url).await?;
    let loaded = reopened
        .get_session(&record.session_id)
        .await?
        .expect("persisted session");
    assert_eq!(loaded.authorization_root, root);
    assert_eq!(loaded.working_directory, working_directory);
    Ok(())
}

#[tokio::test]
async fn sqlite_session_store_workspace_binding_backfills_legacy_blank_columns_once() -> Result<()>
{
    let temp = tempfile::tempdir()?;
    let root = temp.path().canonicalize()?;
    let database_url = sqlite_database_url(&root.join("legacy.sqlite3"));
    let session_id = SessionId(Uuid::new_v4());
    let options = SqliteConnectOptions::from_str(&database_url)?.create_if_missing(true);
    let pool = SqlitePoolOptions::new().connect_with(options).await?;
    sqlx::query(
        r#"
        CREATE TABLE sessions (
            session_id TEXT PRIMARY KEY,
            owner_id TEXT NOT NULL,
            workspace_id TEXT NOT NULL,
            lifecycle_state TEXT NOT NULL,
            created_at TEXT NOT NULL,
            updated_at TEXT NOT NULL
        )
        "#,
    )
    .execute(&pool)
    .await?;
    sqlx::query(
        r#"
        INSERT INTO sessions (session_id, owner_id, workspace_id, lifecycle_state, created_at, updated_at)
        VALUES (?1, '00000000-0000-0000-0000-000000000000', 'legacy', 'IDLE', '1970-01-01T00:00:00Z', '1970-01-01T00:00:00Z')
        "#,
    )
    .bind(session_id.0.to_string())
    .execute(&pool)
    .await?;
    drop(pool);

    let store = SqliteRuntimeStateStore::connect(&database_url).await?;

    assert_eq!(store.backfill_session_workspace_bindings(&root).await?, 1);
    assert_eq!(store.backfill_session_workspace_bindings(&root).await?, 0);
    let loaded = store
        .get_session(&session_id)
        .await?
        .expect("backfilled legacy session");
    assert_eq!(loaded.authorization_root, root);
    assert_eq!(loaded.working_directory, loaded.authorization_root);
    Ok(())
}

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
        owner_id: zen_agent_domain::UserId::local_single_user(),
        project_id: None,
        repository_binding_id: None,
        repository_binding_version: None,
        base_sha: None,
        head_branch: None,
        session_id: SessionId(Uuid::parse_str(id)?),
        workspace_id: "bootstrap".to_owned(),
        authorization_root: std::env::temp_dir().canonicalize()?,
        working_directory: std::env::temp_dir().canonicalize()?,
        lifecycle_state: state,
        created_at: updated_at,
        updated_at,
    })
}

fn sqlite_database_url(path: &std::path::Path) -> String {
    let rendered = path.to_string_lossy();
    let rendered = rendered.strip_prefix(r"\\?\").unwrap_or(&rendered);
    format!("sqlite://{}", rendered.replace('\\', "/"))
}

fn temp_sqlite_database_url(name: &str) -> String {
    let mut path = std::env::temp_dir();
    path.push(format!("zen-agent-{name}-{}.sqlite3", Uuid::new_v4()));
    let normalized = path.to_string_lossy().replace('\\', "/");
    format!("sqlite://{normalized}")
}
