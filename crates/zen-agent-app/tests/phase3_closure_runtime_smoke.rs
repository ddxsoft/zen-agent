use anyhow::Result;
use time::OffsetDateTime;
use uuid::Uuid;

#[tokio::test]
async fn phase3_runtime_chain_recovers_task_visibility_after_reopen() -> Result<()> {
    let database_url = temp_sqlite_database_url("phase3-closure-runtime");
    let service =
        zen_agent_app::build_sqlite_backed_app_service_with_database_url(&database_url).await?;

    let started = service.start_session().await?;
    let waiting = service
        .submit_prompt(
            started.session_id.clone(),
            "approval:deploy prod".to_owned(),
        )
        .await?;
    service
        .interrupt_session(started.session_id.clone())
        .await?;
    service.resume_session(started.session_id.clone()).await?;
    service
        .respond_approval(
            waiting
                .approval_request_id
                .clone()
                .expect("approval request id"),
            "approve".to_owned(),
            "ship it".to_owned(),
        )
        .await?;

    let background = service
        .submit_prompt(
            started.session_id.clone(),
            "background:echo hello world".to_owned(),
        )
        .await?;
    drop(service);

    let reopened =
        zen_agent_app::build_sqlite_backed_app_service_with_database_url(&database_url).await?;
    let tasks_before_tick = reopened.list_tasks().await?;
    assert_eq!(tasks_before_tick.len(), 2);
    assert_eq!(tasks_before_tick[0].task_id, background.task_id);
    assert_eq!(tasks_before_tick[0].lifecycle_state, "PLANNED");
    assert_eq!(tasks_before_tick[1].task_id, waiting.task_id);
    assert_eq!(tasks_before_tick[1].lifecycle_state, "COMPLETED");

    let ran = reopened
        .run_due_background_jobs_once(OffsetDateTime::now_utc())
        .await?;
    let recovered = reopened
        .get_task(background.task_id.clone())
        .await?
        .expect("background task should exist");
    let deltas = reopened
        .list_task_events_after(background.task_id.clone(), 1)
        .await?;

    assert_eq!(ran.executed_job_count, 1);
    assert_eq!(recovered.lifecycle_state, "COMPLETED");
    assert_eq!(
        recovered.latest_background_job_state.as_deref(),
        Some("SUCCEEDED")
    );
    assert!(deltas
        .iter()
        .any(|event| event.payload_json.contains("\"to_state\":\"COMPLETED\"")));
    Ok(())
}

fn temp_sqlite_database_url(name: &str) -> String {
    let mut path = std::env::temp_dir();
    path.push(format!("zen-agent-{name}-{}.sqlite3", Uuid::new_v4()));
    let normalized = path.to_string_lossy().replace('\\', "/");
    format!("sqlite://{normalized}")
}
