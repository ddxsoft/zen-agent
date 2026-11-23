use anyhow::Result;
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_adapters::SqliteRuntimeStateStore;
use zen_agent_domain::{RuntimeEventId, RuntimeEventKind, RuntimeEventRecord, SessionId};
use zen_agent_ports::RuntimeEventStorePort;

#[tokio::test]
async fn app_session_list_returns_recent_service_owned_items() -> Result<()> {
    let app = zen_agent_app::RuntimeBuilder::sqlite_defaults()
        .with_database_url(temp_sqlite_database_url("app-session-list"))
        .build()
        .await?;
    let first = app.session().start_session().await?;
    let second = app.session().start_session().await?;

    let listed = app.session().list_sessions(10, None).await?;

    assert!(listed.items.len() >= 2);
    assert_eq!(listed.items[0].session_id, second.session_id);
    assert_eq!(listed.items[1].session_id, first.session_id);
    assert_eq!(listed.items[0].lifecycle_state, "IDLE");
    assert_eq!(listed.items[0].runtime_event_count, 1);
    assert_eq!(
        listed.items[0].last_event_type.as_deref(),
        Some("SessionStarted")
    );
    assert!(!listed.items[0].last_activity_at.is_empty());
    assert_eq!(
        listed.items[0].title_summary,
        format!(
            "新会话 · {}",
            second.session_id.chars().take(8).collect::<String>()
        )
    );
    Ok(())
}

#[tokio::test]
async fn app_session_list_summarizes_dense_runtime_history() -> Result<()> {
    let database_url = temp_sqlite_database_url("app-session-list-dense");
    let app = zen_agent_app::RuntimeBuilder::sqlite_defaults()
        .with_database_url(&database_url)
        .build()
        .await?;
    let started = app.session().start_session().await?;
    let session_id = SessionId(Uuid::parse_str(&started.session_id)?);
    let store = open_runtime_store(&database_url).await?;
    for sequence_no in 2..=2_500 {
        store
            .append_event(RuntimeEventRecord {
                event_id: RuntimeEventId(Uuid::new_v4()),
                session_id: session_id.clone(),
                sequence_no,
                event_kind: RuntimeEventKind::AssistantDelta,
                payload_json: r#"{"delta_text":"x"}"#.to_owned(),
                recorded_at: OffsetDateTime::now_utc(),
            })
            .await?;
    }

    let listed = app.session().list_sessions(10, None).await?;

    assert_eq!(listed.items.len(), 1);
    assert_eq!(listed.items[0].session_id, started.session_id);
    assert_eq!(listed.items[0].runtime_event_count, 2_500);
    assert_eq!(
        listed.items[0].last_event_type.as_deref(),
        Some("AssistantDelta")
    );
    assert_eq!(
        listed.items[0].title_summary,
        format!(
            "新会话 · {}",
            started.session_id.chars().take(8).collect::<String>()
        )
    );
    Ok(())
}

#[tokio::test]
async fn app_session_list_title_uses_first_user_prompt() -> Result<()> {
    let database_url = temp_sqlite_database_url("app-session-list-prompt");
    let app = zen_agent_app::RuntimeBuilder::sqlite_defaults()
        .with_database_url(&database_url)
        .build()
        .await?;
    let started = app.session().start_session().await?;
    let session_id = SessionId(Uuid::parse_str(&started.session_id)?);
    let store = open_runtime_store(&database_url).await?;
    store
        .append_event(RuntimeEventRecord {
            event_id: RuntimeEventId(Uuid::new_v4()),
            session_id: session_id.clone(),
            sequence_no: 2,
            event_kind: RuntimeEventKind::UserPromptSubmitted,
            payload_json: r#"{"prompt_text":"你好"}"#.to_owned(),
            recorded_at: OffsetDateTime::now_utc(),
        })
        .await?;
    store
        .append_event(RuntimeEventRecord {
            event_id: RuntimeEventId(Uuid::new_v4()),
            session_id,
            sequence_no: 3,
            event_kind: RuntimeEventKind::UserPromptSubmitted,
            payload_json: r#"{"prompt_text":"后来的提问"}"#.to_owned(),
            recorded_at: OffsetDateTime::now_utc(),
        })
        .await?;

    let listed = app.session().list_sessions(10, None).await?;
    let prefix: String = started.session_id.chars().take(8).collect();
    assert_eq!(listed.items[0].title_summary, format!("你好 · {prefix}"));
    Ok(())
}

async fn open_runtime_store(database_url: &str) -> Result<SqliteRuntimeStateStore> {
    let configured_path = database_url
        .strip_prefix("sqlite://")
        .expect("test SQLite URL");
    let ttl = zen_agent_domain::ApprovalTtlPolicy::new(600, 28_800, 86_400)?;
    SqliteRuntimeStateStore::connect_v0200_fenced(std::path::Path::new(configured_path), ttl).await
}

fn temp_sqlite_database_url(name: &str) -> String {
    let mut path = std::env::temp_dir();
    path.push(format!("zen-agent-{name}-{}.sqlite3", uuid::Uuid::new_v4()));
    let normalized = path.to_string_lossy().replace('\\', "/");
    format!("sqlite://{normalized}")
}
