use anyhow::Result;

#[tokio::test]
async fn submit_prompt_creates_completed_task_and_links_it_to_session() -> Result<()> {
    let service = zen_agent_app::build_sqlite_backed_app_service().await?;

    let started = service.start_session().await?;
    let reply = service
        .submit_prompt(started.session_id.clone(), "hello world".to_owned())
        .await?;
    let session = service
        .get_session(started.session_id.clone())
        .await?
        .expect("session should exist");
    let task = service
        .get_task(reply.task_id.clone())
        .await?
        .expect("task should exist");
    let task_events = service.list_task_events(reply.task_id.clone()).await?;

    assert_eq!(reply.task_lifecycle_state, "COMPLETED");
    assert_eq!(task.lifecycle_state, "COMPLETED");
    assert_eq!(
        session.latest_task_id.as_deref(),
        Some(reply.task_id.as_str())
    );
    assert_eq!(
        task_events
            .iter()
            .map(|event| event.event_kind.as_str())
            .collect::<Vec<_>>(),
        vec![
            "TaskCreated",
            "TaskTransitioned",
            "TaskTransitioned",
            "TaskTransitioned"
        ]
    );
    Ok(())
}
