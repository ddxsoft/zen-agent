use zen_agent_app::{
    build_sqlite_backed_app_service, CreateFollowUpRequest, CreateStewardshipGoalRequest,
};

#[tokio::test]
async fn completed_runtime_task_can_be_linked_to_goal_memory_without_changing_learning_truth(
) -> anyhow::Result<()> {
    let service = build_sqlite_backed_app_service().await?;
    let session = service.start_session().await?;
    let prompt = service
        .submit_prompt(session.session_id.clone(), "hello goal memory".to_owned())
        .await?;
    let goal = service
        .create_stewardship_goal(CreateStewardshipGoalRequest {
            title: "Remember useful work".to_owned(),
            success_criteria: "Use completed task as evidence.".to_owned(),
            stewardship_scope: "Observation only.".to_owned(),
        })
        .await?;
    let _follow_up = service
        .create_follow_up(CreateFollowUpRequest {
            goal_id: goal.goal_id.clone(),
            session_id: session.session_id.clone(),
            action_summary: "Review completed task".to_owned(),
        })
        .await?;

    let link = service
        .link_task_to_goal_memory(
            &goal.goal_id,
            &prompt.task_id,
            "completed task evidence".to_owned(),
        )
        .await?;
    assert_eq!(link.kind, "TASK");
    assert!(link.source_description.contains("completed task"));

    let links = service.list_goal_memory_links(&goal.goal_id, 10).await?;
    assert_eq!(links.len(), 1);

    let diagnostics = service
        .inspect_session_diagnostics(&session.session_id)
        .await?;
    assert!(
        diagnostics.latest_experience_id.is_some()
            || diagnostics
                .runtime_events
                .iter()
                .any(|event| event.event_kind == "AssistantTurnCompleted")
    );
    Ok(())
}

#[tokio::test]
async fn terminal_task_auto_links_task_and_experience_to_active_goal() -> anyhow::Result<()> {
    let service = build_sqlite_backed_app_service().await?;
    let session = service.start_session().await?;
    let goal = service
        .create_stewardship_goal(CreateStewardshipGoalRequest {
            title: "Auto evidence".to_owned(),
            success_criteria: "Task and experience are linked.".to_owned(),
            stewardship_scope: "session task evidence".to_owned(),
        })
        .await?;
    let _follow_up = service
        .create_follow_up(CreateFollowUpRequest {
            goal_id: goal.goal_id.clone(),
            session_id: session.session_id.clone(),
            action_summary: "Keep this goal active".to_owned(),
        })
        .await?;

    let task = service
        .submit_prompt(session.session_id.clone(), "hello goal memory".to_owned())
        .await?;

    let links = service.list_goal_memory_links(&goal.goal_id, 20).await?;
    assert!(
        links
            .iter()
            .any(|link| link.kind == "TASK" && link.source_id == task.task_id)
    );
    assert!(links.iter().any(|link| link.kind == "EXPERIENCE_RECORD"));

    let before = links.len();
    service.inspect_session(session.session_id.clone(), 0, 16).await?;
    let after = service.list_goal_memory_links(&goal.goal_id, 20).await?.len();
    assert_eq!(before, after);
    Ok(())
}
