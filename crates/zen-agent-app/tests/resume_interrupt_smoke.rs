use anyhow::Result;

#[tokio::test]
async fn interrupt_session_persists_interrupted_state_and_emits_runtime_event() -> Result<()> {
    let service = zen_agent_app::build_sqlite_backed_app_service().await?;

    let started = service.start_session().await?;
    let interrupted = service
        .interrupt_session(started.session_id.clone())
        .await?;
    let fetched = service
        .get_session(started.session_id.clone())
        .await?
        .expect("session should exist");
    let events = service
        .list_runtime_events_after(started.session_id.clone(), 1)
        .await?;

    assert_eq!(interrupted.lifecycle_state, "INTERRUPTED");
    assert_eq!(fetched.lifecycle_state, "INTERRUPTED");
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].event_kind, "SessionInterrupted");
    Ok(())
}

#[tokio::test]
async fn interrupted_session_rejects_submit_prompt_until_resumed() -> Result<()> {
    let service = zen_agent_app::build_sqlite_backed_app_service().await?;

    let started = service.start_session().await?;
    service
        .interrupt_session(started.session_id.clone())
        .await?;

    let err = service
        .submit_prompt(started.session_id.clone(), "hello world".to_owned())
        .await
        .expect_err("submit should be blocked while interrupted");
    assert!(err.to_string().contains("session interrupted"));

    let resumed = service.resume_session(started.session_id.clone()).await?;
    assert_eq!(resumed.lifecycle_state, "IDLE");

    let reply = service
        .submit_prompt(started.session_id.clone(), "hello world".to_owned())
        .await?;
    assert_eq!(reply.assistant_text, "stub-echo: hello world");
    Ok(())
}

#[tokio::test]
async fn interrupt_and_resume_do_not_clear_pending_approval() -> Result<()> {
    let service = zen_agent_app::build_sqlite_backed_app_service().await?;

    let started = service.start_session().await?;
    let waiting = service
        .submit_prompt(
            started.session_id.clone(),
            "approval:deploy prod".to_owned(),
        )
        .await?;

    let interrupted = service
        .interrupt_session(started.session_id.clone())
        .await?;
    assert_eq!(interrupted.lifecycle_state, "INTERRUPTED");

    let resumed = service.resume_session(started.session_id.clone()).await?;
    assert_eq!(resumed.lifecycle_state, "IDLE");

    let session = service
        .get_session(started.session_id.clone())
        .await?
        .expect("session should exist");
    let approval = service
        .get_approval_request(
            waiting
                .approval_request_id
                .clone()
                .expect("approval request should exist"),
        )
        .await?
        .expect("approval should still exist");
    let resolved = service
        .respond_approval(
            waiting.approval_request_id.expect("approval request id"),
            "approve".to_owned(),
            "ship it".to_owned(),
        )
        .await?;

    assert_eq!(
        session.latest_approval_request_state.as_deref(),
        Some("PENDING")
    );
    assert_eq!(approval.approval_state, "PENDING");
    assert_eq!(resolved.approval_state, "APPROVED");
    assert_eq!(resolved.task_lifecycle_state, "COMPLETED");
    Ok(())
}

#[tokio::test]
async fn interrupt_after_background_submission_does_not_cancel_registered_job() -> Result<()> {
    use time::OffsetDateTime;

    let service = zen_agent_app::build_sqlite_backed_app_service().await?;

    let started = service.start_session().await?;
    let submitted = service
        .submit_prompt(
            started.session_id.clone(),
            "background:echo hello world".to_owned(),
        )
        .await?;

    let interrupted = service
        .interrupt_session(started.session_id.clone())
        .await?;
    assert_eq!(interrupted.lifecycle_state, "INTERRUPTED");

    let ran = service
        .run_due_background_jobs_once(OffsetDateTime::now_utc())
        .await?;
    let task = service
        .get_task(submitted.task_id.clone())
        .await?
        .expect("task should exist");
    let jobs = service
        .list_task_background_jobs(submitted.task_id.clone())
        .await?;

    assert_eq!(ran.executed_job_count, 1);
    assert_eq!(task.lifecycle_state, "COMPLETED");
    assert_eq!(jobs.len(), 1);
    assert_eq!(jobs[0].lifecycle_state, "SUCCEEDED");
    Ok(())
}
