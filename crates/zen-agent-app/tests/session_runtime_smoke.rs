use anyhow::Result;

#[tokio::test]
async fn start_session_creates_persisted_session_with_initial_event() -> Result<()> {
    let service = zen_agent_app::build_sqlite_backed_app_service().await?;

    let snapshot = service.start_session().await?;

    assert_eq!(snapshot.lifecycle_state, "IDLE");
    assert_eq!(snapshot.runtime_event_count, 1);
    assert_eq!(snapshot.last_event_type.as_deref(), Some("SessionStarted"));
    Ok(())
}

#[tokio::test]
async fn get_session_returns_same_backend_state_created_by_start_session() -> Result<()> {
    let service = zen_agent_app::build_sqlite_backed_app_service().await?;

    let started = service.start_session().await?;
    let fetched = service.get_session(started.session_id.clone()).await?;

    assert_eq!(
        Some(started.session_id),
        fetched.map(|item| item.session_id)
    );
    Ok(())
}
