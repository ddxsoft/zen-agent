use anyhow::Result;

#[tokio::test]
async fn inspect_session_surfaces_budget_and_recent_runtime_events() -> Result<()> {
    let service = zen_agent_app::build_memory_aware_test_service().await?;
    let started = service.start_session().await?;

    let submitted = service
        .submit_prompt(
            started.session_id.clone(),
            "tool:native.echo {\"text\":\"hello diagnostics\"}".to_owned(),
        )
        .await?;

    let snapshot = service.inspect_session(started.session_id.clone(), 1, 8).await?;

    assert_eq!(snapshot.session.session_id, started.session_id);
    assert_eq!(
        snapshot.latest_task.as_ref().expect("latest task").task_id,
        submitted.task_id
    );
    assert!(snapshot.budget_usage.consumed_tool_units >= 1);
    assert!(snapshot
        .runtime_events
        .iter()
        .any(|event| event.event_kind == "ToolCallCompleted"));
    Ok(())
}

#[tokio::test]
async fn inspect_task_surfaces_latest_approval_and_task_events() -> Result<()> {
    let service = zen_agent_app::build_memory_aware_test_service().await?;
    let started = service.start_session().await?;
    let waiting = service
        .submit_prompt(started.session_id.clone(), "tool:legacy.echo hello".to_owned())
        .await?;

    let snapshot = service.inspect_task(waiting.task_id.clone(), 0, 8).await?;

    assert_eq!(snapshot.task.task_id, waiting.task_id);
    assert_eq!(
        snapshot
            .latest_approval
            .as_ref()
            .map(|approval| approval.approval_state.as_str()),
        Some("PENDING")
    );
    assert!(snapshot.tool_calls.is_empty());
    assert!(snapshot
        .task_events
        .iter()
        .any(|event| event.event_kind == "TaskTransitioned"));
    Ok(())
}

#[tokio::test]
async fn inspect_task_surfaces_completed_tool_calls() -> Result<()> {
    let service = zen_agent_app::build_memory_aware_test_service().await?;
    let started = service.start_session().await?;
    let completed = service
        .submit_prompt(
            started.session_id.clone(),
            "tool:native.echo {\"text\":\"hello diagnostics\"}".to_owned(),
        )
        .await?;

    let snapshot = service.inspect_task(completed.task_id.clone(), 0, 8).await?;

    assert_eq!(snapshot.task.task_id, completed.task_id);
    assert!(snapshot
        .tool_calls
        .iter()
        .any(|call| call.tool_name == "native.echo"));
    assert!(snapshot.background_jobs.is_empty());
    Ok(())
}
