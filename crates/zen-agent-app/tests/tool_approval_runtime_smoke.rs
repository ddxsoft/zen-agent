use anyhow::Result;

#[tokio::test]
async fn tool_prompt_persists_tool_activity_and_completes_inline_task() -> Result<()> {
    let service = zen_agent_app::build_sqlite_backed_app_service().await?;

    let started = service.start_session().await?;
    let reply = service
        .submit_prompt(
            started.session_id.clone(),
            "tool:echo hello world".to_owned(),
        )
        .await?;
    let task = service
        .get_task(reply.task_id.clone())
        .await?
        .expect("task should exist");
    let tool_calls = service.list_task_tool_calls(reply.task_id.clone()).await?;

    assert_eq!(reply.task_lifecycle_state, "COMPLETED");
    assert_eq!(task.lifecycle_state, "COMPLETED");
    assert_eq!(tool_calls.len(), 1);
    assert_eq!(tool_calls[0].tool_name, "echo");
    assert_eq!(tool_calls[0].lifecycle_state, "SUCCEEDED");
    Ok(())
}

#[tokio::test]
async fn approval_prompt_persists_pending_request_and_waits_for_response() -> Result<()> {
    let service = zen_agent_app::build_sqlite_backed_app_service().await?;

    let started = service.start_session().await?;
    let waiting = service
        .submit_prompt(
            started.session_id.clone(),
            "approval:deploy prod".to_owned(),
        )
        .await?;
    let session = service
        .get_session(started.session_id.clone())
        .await?
        .expect("session should exist");
    let approval = service
        .get_approval_request(waiting.approval_request_id.clone().expect("approval id"))
        .await?
        .expect("approval should exist");

    assert_eq!(waiting.task_lifecycle_state, "WAITING_APPROVAL");
    assert_eq!(
        session.latest_task_lifecycle_state.as_deref(),
        Some("WAITING_APPROVAL")
    );
    assert_eq!(approval.approval_state, "PENDING");
    Ok(())
}
