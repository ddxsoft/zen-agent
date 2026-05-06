use anyhow::Result;

#[tokio::test]
async fn submit_prompt_injects_user_workspace_and_session_memory_into_system_context() -> Result<()>
{
    let service = zen_agent_app::build_memory_aware_test_service().await?;
    let started = service.start_session().await?;

    service
        .remember_user_memory("user-name".to_owned(), "The user is ddxso.".to_owned())
        .await?;
    service
        .remember_workspace_memory(
            started.workspace_id.clone(),
            "workspace".to_owned(),
            "This repository is zen-agent.".to_owned(),
        )
        .await?;
    service
        .remember_session_memory(
            started.session_id.clone(),
            None,
            "current-focus".to_owned(),
            "Current milestone is p4-m1.".to_owned(),
        )
        .await?;

    let captured = service
        .submit_prompt_and_capture_messages(started.session_id, "hello".to_owned())
        .await?;

    assert!(captured[0].content.contains("USER MEMORY"));
    assert!(captured[0].content.contains("WORKSPACE MEMORY"));
    assert!(captured[0].content.contains("SESSION MEMORY"));
    Ok(())
}

#[tokio::test]
async fn submit_prompt_emits_memory_recall_and_context_pressure_trace() -> Result<()> {
    let service = zen_agent_app::build_memory_aware_test_service().await?;
    let started = service.start_session().await?;

    service
        .remember_user_memory("preference".to_owned(), "Prefer concise plans.".to_owned())
        .await?;
    service
        .remember_workspace_memory(
            started.workspace_id.clone(),
            "repo".to_owned(),
            "This repository is zen-agent.".to_owned(),
        )
        .await?;

    service
        .submit_prompt(started.session_id.clone(), "hello".to_owned())
        .await?;
    let diagnostics = service.inspect_session(started.session_id, 0, 16).await?;

    let context_event = diagnostics
        .runtime_events
        .iter()
        .find(|event| event.event_kind == "ContextSignalEmitted")
        .expect("context event");

    assert!(context_event.payload_json.contains("\"used_context_units\":"));
    assert!(!context_event.payload_json.contains("\"used_context_units\":0"));
    assert!(context_event.payload_json.contains("memory=2"));
    Ok(())
}

#[tokio::test]
async fn memory_recall_failure_does_not_block_current_turn() -> Result<()> {
    let service = zen_agent_app::build_memory_recall_failing_test_service().await?;
    let started = service.start_session().await?;

    let submitted = service
        .submit_prompt(
            started.session_id.clone(),
            "hello despite memory failure".to_owned(),
        )
        .await?;

    assert_eq!(submitted.task_lifecycle_state, "COMPLETED");
    let diagnostics = service.inspect_session(started.session_id, 0, 16).await?;
    assert!(diagnostics
        .runtime_events
        .iter()
        .any(|event| event.event_kind == "ContextSignalEmitted"
            && event.payload_json.contains("memory_recall=degraded")));
    Ok(())
}
