use anyhow::Result;

#[tokio::test]
async fn get_session_transcript_projects_runtime_events_into_ordered_messages() -> Result<()> {
    let service = zen_agent_app::build_sqlite_backed_app_service().await?;

    let started = service.start_session().await?;
    service
        .submit_prompt(started.session_id.clone(), "hello world".to_owned())
        .await?;

    let transcript = service
        .get_session_transcript(started.session_id.clone())
        .await?;

    assert_eq!(transcript.session_id, started.session_id);
    assert_eq!(transcript.items.len(), 2);
    assert_eq!(transcript.items[0].role, "user");
    assert_eq!(transcript.items[0].text, "hello world");
    assert_eq!(transcript.items[1].role, "assistant");
    assert_eq!(transcript.items[1].text, "stub-echo: hello world");
    assert_eq!(transcript.runtime_event_count, 3);
    Ok(())
}

#[tokio::test]
async fn list_runtime_events_after_only_returns_unseen_events() -> Result<()> {
    let service = zen_agent_app::build_sqlite_backed_app_service().await?;

    let started = service.start_session().await?;
    service
        .submit_prompt(started.session_id.clone(), "hello world".to_owned())
        .await?;

    let events = service
        .list_runtime_events_after(started.session_id.clone(), 1)
        .await?;

    assert_eq!(events.len(), 2);
    assert_eq!(events[0].event_kind, "UserPromptSubmitted");
    assert_eq!(events[1].event_kind, "AssistantTurnCompleted");
    Ok(())
}

#[tokio::test]
async fn transcript_projection_ignores_policy_budget_and_sandbox_events() -> Result<()> {
    let service = zen_agent_app::build_sqlite_backed_app_service().await?;

    let started = service.start_session().await?;
    service
        .submit_prompt(
            started.session_id.clone(),
            "tool:native.echo {\"text\":\"hello\"}".to_owned(),
        )
        .await?;

    let transcript = service
        .get_session_transcript(started.session_id.clone())
        .await?;
    let events = service
        .list_runtime_events_after(started.session_id.clone(), 1)
        .await?;

    assert_eq!(transcript.items.len(), 2);
    assert_eq!(transcript.items[0].role, "user");
    assert_eq!(transcript.items[1].role, "assistant");
    assert!(events
        .iter()
        .any(|event| event.event_kind == "PolicyDecisionRecorded"));
    assert!(events
        .iter()
        .any(|event| event.event_kind == "SandboxProfileSelected"));
    assert!(events
        .iter()
        .any(|event| event.event_kind == "BudgetCharged"));
    Ok(())
}
