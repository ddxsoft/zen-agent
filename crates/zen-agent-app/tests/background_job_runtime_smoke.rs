use anyhow::Result;
use time::OffsetDateTime;

#[tokio::test]
async fn background_prompt_registers_pending_job_without_inline_completion() -> Result<()> {
    let service = zen_agent_app::build_sqlite_backed_app_service().await?;

    let started = service.start_session().await?;
    let reply = service
        .submit_prompt(
            started.session_id.clone(),
            "background:echo hello world".to_owned(),
        )
        .await?;
    let task = service
        .get_task(reply.task_id.clone())
        .await?
        .expect("task should exist");
    let jobs = service
        .list_task_background_jobs(reply.task_id.clone())
        .await?;

    assert_eq!(reply.assistant_text, "");
    assert_eq!(reply.task_lifecycle_state, "PLANNED");
    assert_eq!(task.lifecycle_state, "PLANNED");
    assert_eq!(jobs.len(), 1);
    assert_eq!(jobs[0].lifecycle_state, "PENDING");
    Ok(())
}

#[tokio::test]
async fn scheduler_tick_completes_due_background_job() -> Result<()> {
    let service = zen_agent_app::build_sqlite_backed_app_service().await?;

    let started = service.start_session().await?;
    let reply = service
        .submit_prompt(
            started.session_id.clone(),
            "background:echo hello world".to_owned(),
        )
        .await?;

    let ran = service
        .run_due_background_jobs_once(OffsetDateTime::now_utc())
        .await?;
    let task = service
        .get_task(reply.task_id.clone())
        .await?
        .expect("task should exist");
    let transcript = service
        .get_session_transcript(started.session_id.clone())
        .await?;

    assert_eq!(ran.executed_job_count, 1);
    assert_eq!(task.lifecycle_state, "COMPLETED");
    assert!(transcript
        .items
        .iter()
        .any(|item| item.text == "stub-background: echoed hello world"));
    Ok(())
}
