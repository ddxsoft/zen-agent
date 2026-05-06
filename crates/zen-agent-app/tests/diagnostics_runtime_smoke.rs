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

#[tokio::test]
async fn inspect_session_surfaces_denied_approval_resolution_note() -> Result<()> {
    let service = zen_agent_app::build_memory_aware_test_service().await?;
    let started = service.start_session().await?;
    let waiting = service
        .submit_prompt(started.session_id.clone(), "approval:deploy prod".to_owned())
        .await?;

    service
        .respond_approval(
            waiting.approval_request_id.expect("approval id"),
            "deny".to_owned(),
            "not safe".to_owned(),
        )
        .await?;

    let snapshot = service.inspect_session(started.session_id, 0, 12).await?;

    let approval = snapshot.latest_approval.expect("latest approval");
    assert_eq!(approval.approval_state, "DENIED");
    assert_eq!(approval.resolution_note.as_deref(), Some("not safe"));
    assert_eq!(
        snapshot.latest_task.expect("latest task").lifecycle_state,
        "CANCELED"
    );
    Ok(())
}

#[tokio::test]
async fn diagnostics_surface_failed_model_tool_loop_reason() -> Result<()> {
    let service = zen_agent_app::build_sqlite_backed_app_service().await?;
    let started = service.start_session().await?;

    let err = service
        .submit_prompt(
            started.session_id.clone(),
            "please call a failing tool".to_owned(),
        )
        .await
        .expect_err("failing tool should fail");

    assert!(err.to_string().contains("missing field"));
    let session = service
        .get_session(started.session_id.clone())
        .await?
        .expect("session should exist");
    let task_id = session.latest_task_id.expect("task id");
    let snapshot = service.inspect_task(task_id, 0, 12).await?;

    assert_eq!(snapshot.task.lifecycle_state, "FAILED");
    assert!(snapshot
        .tool_calls
        .iter()
        .any(|call| call.lifecycle_state == "FAILED"));
    assert!(snapshot.task_events.iter().any(|event| {
        event.event_kind == "TaskTransitioned"
            && event.payload_json.contains("tool execution failed")
    }));
    Ok(())
}

#[tokio::test]
async fn inspect_session_reports_latest_streaming_cursor_and_event_type() -> Result<()> {
    let service = zen_agent_app::build_sqlite_backed_app_service().await?;
    let started = service.start_session().await?;
    service
        .submit_prompt(started.session_id.clone(), "hello diagnostics".to_owned())
        .await?;

    let snapshot = service.inspect_session(started.session_id, 0, 20).await?;

    assert!(snapshot.latest_runtime_sequence_no >= 1);
    assert_eq!(
        snapshot.latest_streaming_event_type.as_deref(),
        Some("TaskStateChanged")
    );
    assert!(snapshot
        .runtime_events
        .iter()
        .any(|event| event.event_kind == "AssistantDelta"));
    Ok(())
}

#[tokio::test]
async fn memory_write_failure_is_visible_in_diagnostics_without_blocking_turn() -> Result<()> {
    let service = zen_agent_app::build_memory_write_failing_test_service().await?;
    let started = service.start_session().await?;

    let submitted = service
        .submit_prompt(
            started.session_id.clone(),
            "remember this after final answer".to_owned(),
        )
        .await?;
    service
        .attempt_session_memory_write_for_test(
            started.session_id.clone(),
            submitted.task_id.clone(),
            "post-turn".to_owned(),
            "remember this after final answer".to_owned(),
        )
        .await?;

    assert_eq!(submitted.task_lifecycle_state, "COMPLETED");
    let diagnostics = service.inspect_session(started.session_id, 0, 20).await?;
    assert_eq!(diagnostics.memory_write_state.as_deref(), Some("DEGRADED"));
    Ok(())
}

#[tokio::test]
async fn inspect_session_reports_m3_context_memory_compression_recovery_state() -> Result<()> {
    let service = zen_agent_app::build_memory_aware_test_service().await?;
    let started = service.start_session().await?;
    service
        .remember_user_memory(
            "preference".to_owned(),
            "Prefer explicit recovery notes.".to_owned(),
        )
        .await?;
    for turn in 0..6 {
        service
            .submit_prompt(started.session_id.clone(), format!("turn-{turn}"))
            .await?;
    }

    let snapshot = service.inspect_session(started.session_id, 0, 32).await?;

    assert_eq!(snapshot.latest_context_pressure_state.as_deref(), Some("OK"));
    assert!(snapshot.latest_context_used_units.unwrap_or_default() > 0);
    assert_eq!(snapshot.memory_recall_state.as_deref(), Some("OK"));
    assert!(snapshot.memory_recall_count.unwrap_or_default() >= 1);
    assert_eq!(snapshot.recovery_projection_state.as_deref(), Some("PERSISTED"));
    assert!(snapshot
        .latest_compression_summary
        .as_deref()
        .unwrap_or("")
        .contains("threshold_exceeded"));
    Ok(())
}
