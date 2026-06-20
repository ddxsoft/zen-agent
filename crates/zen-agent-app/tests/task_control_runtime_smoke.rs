use anyhow::Result;
use time::OffsetDateTime;

#[tokio::test]
async fn list_tasks_returns_cross_session_snapshots_in_reverse_created_order() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_compat()
        .await?;

    let first = service.start_session().await?;
    let second = service.start_session().await?;
    let older = service
        .submit_prompt(first.session_id.clone(), "hello from first".to_owned())
        .await?;
    let newer = service
        .submit_prompt(second.session_id.clone(), "approval:deploy prod".to_owned())
        .await?;

    let tasks = service.list_tasks().await?;

    assert_eq!(tasks.len(), 2);
    assert_eq!(tasks[0].task_id, newer.task_id);
    assert_eq!(tasks[0].lifecycle_state, "WAITING_APPROVAL");
    assert_eq!(tasks[1].task_id, older.task_id);
    assert_eq!(tasks[1].lifecycle_state, "COMPLETED");
    Ok(())
}

#[tokio::test]
async fn cancel_task_cancels_pending_background_job_before_scheduler_tick() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_compat()
        .await?;

    let started = service.start_session().await?;
    let submitted = service
        .submit_prompt(
            started.session_id.clone(),
            "background:echo do-not-run".to_owned(),
        )
        .await?;

    let canceled = service
        .cancel_task(submitted.task_id.clone(), "operator canceled".to_owned())
        .await?;
    let jobs = service
        .list_task_background_jobs(submitted.task_id.clone())
        .await?;
    let ran = service
        .run_due_background_jobs_once(OffsetDateTime::now_utc())
        .await?;

    assert_eq!(canceled.lifecycle_state, "CANCELED");
    assert_eq!(jobs[0].lifecycle_state, "CANCELED");
    assert_eq!(ran.executed_job_count, 0);
    Ok(())
}

#[tokio::test]
async fn list_task_events_after_returns_incremental_task_deltas() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_compat()
        .await?;
    let started = service.start_session().await?;
    let submitted = service
        .submit_prompt(started.session_id.clone(), "hello world".to_owned())
        .await?;

    let deltas = service
        .list_task_events_after(submitted.task_id.clone(), 1)
        .await?;

    assert_eq!(deltas.len(), 3);
    assert_eq!(deltas[0].event_kind, "TaskTransitioned");
    Ok(())
}
