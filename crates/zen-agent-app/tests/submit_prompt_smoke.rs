use anyhow::Result;

async fn assert_submit_prompt_streaming_turn_loop() -> Result<()> {
    let service = zen_agent_app::build_sqlite_backed_app_service().await?;
    let started = service.start_session().await?;
    let reply = service
        .submit_prompt(started.session_id.clone(), "hello world".to_owned())
        .await?;
    let fetched = service.get_session(started.session_id.clone()).await?;

    assert_eq!(reply.assistant_text, "stub-echo: hello world");
    assert!(reply.runtime_event_count >= 8);
    assert_eq!(reply.last_event_type.as_deref(), Some("TaskStateChanged"));
    assert!(fetched.unwrap().runtime_event_count >= 8);
    let events = service
        .list_runtime_events_after(started.session_id.clone(), 1)
        .await?;
    let event_types: Vec<_> = events
        .iter()
        .map(|event| event.event_kind.as_str())
        .collect();
    assert!(event_types.contains(&"TaskStateChanged"));
    assert!(event_types.contains(&"AssistantDelta"));
    assert!(event_types.contains(&"ModelCallStarted"));
    assert!(event_types.contains(&"ModelCallCompleted"));
    Ok(())
}

#[tokio::test]
async fn submit_prompt_appends_turn_events_and_returns_assistant_reply() -> Result<()> {
    assert_submit_prompt_streaming_turn_loop().await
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
    assert!(second.runtime_event_count >= 13);
    assert_eq!(second.last_event_type.as_deref(), Some("TaskStateChanged"));
    Ok(())
}

#[tokio::test]
async fn submit_prompt_records_streaming_model_and_assistant_delta_events() -> Result<()> {
    let service = zen_agent_app::build_sqlite_backed_app_service().await?;
    let started = service.start_session().await?;

    let reply = service
        .submit_prompt(started.session_id.clone(), "hello world".to_owned())
        .await?;
    let events = service
        .list_runtime_events_after(started.session_id.clone(), 1)
        .await?;

    let event_types: Vec<_> = events
        .iter()
        .map(|event| event.event_kind.as_str())
        .collect();
    assert!(event_types.contains(&"UserPromptSubmitted"));
    assert!(event_types.contains(&"TaskStateChanged"));
    assert!(event_types.contains(&"ContextSignalEmitted"));
    assert!(event_types.contains(&"ModelCallStarted"));
    assert!(event_types.contains(&"AssistantDelta"));
    assert!(event_types.contains(&"ModelCallCompleted"));
    assert!(event_types.contains(&"AssistantTurnCompleted"));
    assert_eq!(reply.assistant_text, "stub-echo: hello world");

    let delta = events
        .iter()
        .find(|event| event.event_kind == "AssistantDelta")
        .expect("assistant delta");
    assert!(delta.payload_json.contains("stub-echo: hello world"));
    Ok(())
}

#[tokio::test]
async fn streaming_turn_loop_smoke() -> Result<()> {
    assert_submit_prompt_streaming_turn_loop().await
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
