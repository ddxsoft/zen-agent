use zen_agent_app::{CreateFollowUpRequest, CreateStewardshipGoalRequest};

#[tokio::test]
async fn stewardship_service_creates_lists_cancels_and_explains_goal_followups(
) -> anyhow::Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app()
        .await?;
    let started = service.session().start_session().await?;

    let goal = service
        .stewardship()
        .create_stewardship_goal(CreateStewardshipGoalRequest {
            title: "Track customer reply".to_owned(),
            success_criteria: "Draft a response when the customer replies.".to_owned(),
            stewardship_scope: "Draft only; ask before external send.".to_owned(),
        })
        .await?;
    let follow_up = service
        .stewardship()
        .create_follow_up(CreateFollowUpRequest {
            goal_id: goal.goal_id.clone(),
            session_id: started.session_id.clone(),
            action_summary: "Prepare draft after reply arrives".to_owned(),
        })
        .await?;

    assert_eq!(goal.state, "ACTIVE");
    assert_eq!(follow_up.state, "PENDING");
    assert!(service
        .stewardship()
        .list_stewardship_goals(None, 10)
        .await?
        .iter()
        .any(|item| item.goal_id == goal.goal_id));
    assert!(service
        .stewardship()
        .list_follow_ups_for_goal(&goal.goal_id, 10)
        .await?
        .iter()
        .any(|item| item.follow_up_task_id == follow_up.follow_up_task_id));

    let explained = service
        .stewardship()
        .explain_follow_up(&follow_up.follow_up_task_id)
        .await?;
    assert!(explained.contains("Track customer reply"));
    assert!(explained.contains("Draft only"));

    let canceled = service
        .stewardship()
        .cancel_follow_up(&follow_up.follow_up_task_id, "operator canceled".to_owned())
        .await?;
    let canceled = canceled.expect("follow-up should exist");
    assert_eq!(canceled.state, "CANCELED");
    assert!(canceled.cancel_reason.contains("operator canceled"));
    Ok(())
}
