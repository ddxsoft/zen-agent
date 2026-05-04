use anyhow::Result;
use std::path::PathBuf;
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_adapters::SqliteRuntimeStateStore;
use zen_agent_domain::{MemoryRecord, SessionId, SessionLifecycleState, SessionRecord};
use zen_agent_ports::{MemoryStorePort, SessionStorePort};

#[tokio::test]
async fn sqlite_store_persists_and_filters_memory_by_context() -> Result<()> {
    let db_url = temp_sqlite_database_url("memory-runtime");
    let first = SqliteRuntimeStateStore::connect(&db_url).await?;
    let first_session = make_idle_session();
    let second_session = make_idle_session();

    first.create_session(first_session.clone()).await?;
    first.create_session(second_session.clone()).await?;

    first
        .create_memory(make_user_memory("name", "ddxso"))
        .await?;
    first
        .create_memory(make_workspace_memory("default", "repo", "zen-agent"))
        .await?;
    first
        .create_memory(make_session_memory(
            "default",
            first_session.session_id.clone(),
            "focus",
            "p4-m1",
        ))
        .await?;
    first
        .create_memory(make_session_memory(
            "default",
            second_session.session_id.clone(),
            "focus",
            "other-session",
        ))
        .await?;
    drop(first);

    let reopened = SqliteRuntimeStateStore::connect(&db_url).await?;
    let records = reopened
        .list_memories_for_context("default", Some(&first_session.session_id))
        .await?;

    assert_eq!(
        records
            .iter()
            .map(|item| item.scope.as_str())
            .collect::<Vec<_>>(),
        vec!["USER", "WORKSPACE", "SESSION"]
    );
    assert!(records.iter().all(|item| item.content != "other-session"));
    Ok(())
}

#[tokio::test]
async fn sqlite_store_rejects_invalid_scope_link_combinations() -> Result<()> {
    let db_url = temp_sqlite_database_url("memory-invalid");
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let now = OffsetDateTime::now_utc();
    let mut invalid = MemoryRecord::new_user("broken".to_owned(), "bad".to_owned(), now);
    invalid.workspace_id = Some("default".to_owned());

    let err = store
        .create_memory(invalid)
        .await
        .expect_err("invalid memory should be rejected");

    assert!(err.to_string().contains("USER memory"));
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

fn make_user_memory(title: &str, content: &str) -> MemoryRecord {
    MemoryRecord::new_user(
        title.to_owned(),
        content.to_owned(),
        OffsetDateTime::now_utc(),
    )
}

fn make_session_memory(
    workspace_id: &str,
    session_id: SessionId,
    title: &str,
    content: &str,
) -> MemoryRecord {
    MemoryRecord::new_session(
        workspace_id.to_owned(),
        session_id,
        None,
        title.to_owned(),
        content.to_owned(),
        OffsetDateTime::now_utc(),
    )
}

fn make_workspace_memory(workspace_id: &str, title: &str, content: &str) -> MemoryRecord {
    MemoryRecord::new_workspace(
        workspace_id.to_owned(),
        title.to_owned(),
        content.to_owned(),
        OffsetDateTime::now_utc(),
    )
}
