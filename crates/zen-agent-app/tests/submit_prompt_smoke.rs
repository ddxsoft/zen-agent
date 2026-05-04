use anyhow::Result;

#[tokio::test]
async fn submit_prompt_appends_turn_events_and_returns_assistant_reply() -> Result<()> {
    let service = zen_agent_app::build_sqlite_backed_app_service().await?;

    let started = service.start_session().await?;
    let reply = service
        .submit_prompt(started.session_id.clone(), "hello world".to_owned())
        .await?;
    let fetched = service.get_session(started.session_id.clone()).await?;

    assert_eq!(reply.assistant_text, "stub-echo: hello world");
    assert_eq!(reply.runtime_event_count, 3);
    assert_eq!(
        reply.last_event_type.as_deref(),
        Some("AssistantTurnCompleted")
    );
    assert_eq!(fetched.unwrap().runtime_event_count, 3);
    Ok(())
}

#[tokio::test]
async fn submit_prompt_rebuilds_history_from_runtime_events() -> Result<()> {
    let service = zen_agent_app::build_sqlite_backed_app_service().await?;

    let started = service.start_session().await?;
    let first = service
        .submit_prompt(started.session_id.clone(), "first".to_owned())
        .await?;
    let second = service
        .submit_prompt(started.session_id.clone(), "second".to_owned())
        .await?;

    assert_eq!(first.assistant_text, "stub-echo: first");
    assert_eq!(second.assistant_text, "stub-echo: second");
    assert_eq!(second.runtime_event_count, 5);
    assert_eq!(
        second.last_event_type.as_deref(),
        Some("AssistantTurnCompleted")
    );
    Ok(())
}

#[tokio::test]
async fn submit_prompt_rejects_interrupted_session() -> Result<()> {
    let service = zen_agent_app::build_sqlite_backed_app_service().await?;

    let started = service.start_session().await?;
    service
        .interrupt_session(started.session_id.clone())
        .await?;

    let err = service
        .submit_prompt(started.session_id.clone(), "blocked".to_owned())
        .await
        .expect_err("submit should fail while interrupted");

    assert!(err.to_string().contains("session interrupted"));
    Ok(())
}
