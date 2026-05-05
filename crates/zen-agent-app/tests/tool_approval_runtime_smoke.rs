use anyhow::Result;

#[tokio::test]
async fn tool_prompt_persists_policy_gated_approval_before_tool_activity() -> Result<()> {
    let service = zen_agent_app::build_sqlite_backed_app_service().await?;

    let started = service.start_session().await?;
    let reply = service
        .submit_prompt(
            started.session_id.clone(),
            "tool:legacy.echo hello world".to_owned(),
        )
        .await?;
    let task = service
        .get_task(reply.task_id.clone())
        .await?
        .expect("task should exist");
    let tool_calls = service.list_task_tool_calls(reply.task_id.clone()).await?;

    assert_eq!(reply.task_lifecycle_state, "WAITING_APPROVAL");
    assert_eq!(task.lifecycle_state, "WAITING_APPROVAL");
    assert_eq!(tool_calls.len(), 0);
    assert_eq!(reply.approval_request_state.as_deref(), Some("PENDING"));
    Ok(())
}

#[tokio::test]
async fn retired_echo_alias_returns_migration_error() -> Result<()> {
    let service = zen_agent_app::build_sqlite_backed_app_service().await?;
    let started = service.start_session().await?;

    let err = service
        .submit_prompt(
            started.session_id.clone(),
            "tool:echo hello world".to_owned(),
        )
        .await
        .expect_err("echo alias should be retired");

    assert!(err.to_string().contains("tool:legacy.echo"));
    assert!(err.to_string().contains("tool:native.echo"));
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
    let task = service
        .get_task(waiting.task_id.clone())
        .await?
        .expect("task should exist");
    let approval = service
        .get_approval_request(waiting.approval_request_id.clone().expect("approval id"))
        .await?
        .expect("approval should exist");

    assert_eq!(waiting.task_lifecycle_state, "WAITING_APPROVAL");
    assert_eq!(
        session.latest_task_lifecycle_state.as_deref(),
        Some("WAITING_APPROVAL")
    );
    assert_eq!(
        session.latest_approval_request_state.as_deref(),
        Some("PENDING")
    );
    assert_eq!(
        task.latest_approval_request_state.as_deref(),
        Some("PENDING")
    );
    assert_eq!(approval.approval_state, "PENDING");
    Ok(())
}

#[tokio::test]
async fn cancel_task_turns_waiting_approval_task_into_canceled() -> Result<()> {
    let service = zen_agent_app::build_sqlite_backed_app_service().await?;

    let started = service.start_session().await?;
    let waiting = service
        .submit_prompt(
            started.session_id.clone(),
            "approval:deploy prod".to_owned(),
        )
        .await?;

    let canceled = service
        .cancel_task(waiting.task_id.clone(), "operator canceled".to_owned())
        .await?;
    let approval = service
        .get_approval_request(waiting.approval_request_id.expect("approval id"))
        .await?
        .expect("approval should exist");

    assert_eq!(canceled.lifecycle_state, "CANCELED");
    assert_eq!(approval.approval_state, "DENIED");
    Ok(())
}

#[tokio::test]
async fn model_requested_tool_approval_can_resume_to_final_answer() -> Result<()> {
    let service = zen_agent_app::build_sqlite_backed_app_service().await?;
    let started = service.start_session().await?;

    let waiting = service
        .submit_prompt(
            started.session_id.clone(),
            "please request approval to echo hello".to_owned(),
        )
        .await?;

    let approved = service
        .respond_approval(
            waiting.approval_request_id.expect("approval id"),
            "approve".to_owned(),
            "ok".to_owned(),
        )
        .await?;
    let transcript = service
        .get_session_transcript(started.session_id.clone())
        .await?;

    assert_eq!(approved.task_lifecycle_state, "COMPLETED");
    assert!(transcript
        .items
        .iter()
        .any(|item| item.text == "approved-tool-finished: hello"));
    Ok(())
}
