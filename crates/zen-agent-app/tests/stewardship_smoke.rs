use zen_agent_app::{
    CreateFollowUpRequest, CreateStewardshipGoalRequest, build_sqlite_backed_app_service,
};

#[tokio::test]
async fn stewardship_service_creates_lists_cancels_and_explains_goal_followups()
-> anyhow::Result<()> {
    let service = build_sqlite_backed_app_service().await?;
    let started = service.start_session().await?;

    let goal = service
        .create_stewardship_goal(CreateStewardshipGoalRequest {
            title: "Track customer reply".to_owned(),
            success_criteria: "Draft a response when the customer replies.".to_owned(),
            stewardship_scope: "Draft only; ask before external send.".to_owned(),
        })
        .await?;
    let follow_up = service
        .create_follow_up(CreateFollowUpRequest {
            goal_id: goal.goal_id.clone(),
            session_id: started.session_id.clone(),
            action_summary: "Prepare draft after reply arrives".to_owned(),
        })
        .await?;

    assert_eq!(goal.state, "ACTIVE");
    assert_eq!(follow_up.state, "PENDING");
    assert!(
        service
            .list_stewardship_goals(None, 10)
            .await?
            .iter()
            .any(|item| item.goal_id == goal.goal_id)
    );
    assert!(
        service
            .list_follow_ups_for_goal(&goal.goal_id, 10)
            .await?
            .iter()
            .any(|item| item.follow_up_task_id == follow_up.follow_up_task_id)
    );

    let explained = service
        .explain_follow_up(&follow_up.follow_up_task_id)
        .await?;
    assert!(explained.contains("Track customer reply"));
    assert!(explained.contains("Draft only"));

    let canceled = service
        .cancel_follow_up(&follow_up.follow_up_task_id, "operator canceled".to_owned())
        .await?;
    assert_eq!(canceled.state, "CANCELED");
    assert!(canceled.cancel_reason.contains("operator canceled"));
    Ok(())
}
