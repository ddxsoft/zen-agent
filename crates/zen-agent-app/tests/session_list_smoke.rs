use anyhow::Result;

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
    assert_eq!(listed.items[0].title_summary, "SessionStarted");
    Ok(())
}

fn temp_sqlite_database_url(name: &str) -> String {
    let mut path = std::env::temp_dir();
    path.push(format!("zen-agent-{name}-{}.sqlite3", uuid::Uuid::new_v4()));
    let normalized = path.to_string_lossy().replace('\\', "/");
    format!("sqlite://{normalized}")
}
