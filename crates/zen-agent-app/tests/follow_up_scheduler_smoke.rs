use time::{Duration, OffsetDateTime};
use zen_agent_app::{
    CreateFollowUpRequest, CreateStewardshipGoalRequest, CreateWatchTriggerRequest,
    build_sqlite_backed_app_service,
};

#[tokio::test]
async fn scheduler_tick_marks_due_time_followup_ready_without_running_autonomous_action()
-> anyhow::Result<()> {
    let service = build_sqlite_backed_app_service().await?;
    let session = service.start_session().await?;
    let goal = service
        .create_stewardship_goal(CreateStewardshipGoalRequest {
            title: "Track reply".to_owned(),
            success_criteria: "Draft when due.".to_owned(),
            stewardship_scope: "Draft only.".to_owned(),
        })
        .await?;
    let follow_up = service
        .create_follow_up(CreateFollowUpRequest {
            goal_id: goal.goal_id.clone(),
            session_id: session.session_id.clone(),
            action_summary: "Prepare draft".to_owned(),
        })
        .await?;
    let now = OffsetDateTime::now_utc();
    service
        .create_watch_trigger(CreateWatchTriggerRequest {
            goal_id: goal.goal_id.clone(),
            follow_up_task_id: follow_up.follow_up_task_id.clone(),
            kind: "TIME".to_owned(),
            due_at: Some(now - Duration::minutes(1)),
            channel_adapter_id: None,
            external_thread_id: None,
            task_id: None,
        })
        .await?;

    let tick = service.evaluate_follow_up_triggers(now, 10).await?;
    assert_eq!(tick.fired_trigger_count, 1);
    assert_eq!(tick.ready_follow_up_count, 1);

    let ready = service
        .get_follow_up(&follow_up.follow_up_task_id)
        .await?
        .expect("follow-up");
    assert_eq!(ready.state, "READY");
    assert!(ready.ready_reason.contains("TIME"));
    assert!(
        service
            .list_ready_follow_ups(10)
            .await?
            .iter()
            .any(|item| item.follow_up_task_id == follow_up.follow_up_task_id)
    );
    Ok(())
}
