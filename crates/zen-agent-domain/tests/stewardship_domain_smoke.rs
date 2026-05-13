use time::{Duration, OffsetDateTime};
use uuid::Uuid;
use zen_agent_domain::{
    FollowUpTask, FollowUpTaskId, FollowUpTaskState, GoalMemoryLink, GoalMemoryLinkKind, SessionId,
    StewardshipGoal, StewardshipGoalId, StewardshipGoalState, TaskId, WatchTrigger,
    WatchTriggerKind, WatchTriggerState,
};

#[test]
fn stewardship_domain_validates_goal_followup_trigger_and_memory_link_contract() {
    let now = OffsetDateTime::now_utc();
    let goal = StewardshipGoal::new(
        StewardshipGoalId(Uuid::new_v4()),
        "default",
        "Track project reply",
        "Prepare a response when the customer replies.",
        "Draft only; ask before external send.",
        now,
    );
    assert_eq!(goal.state, StewardshipGoalState::Active);
    assert!(goal.validate().is_ok());

    let follow_up = FollowUpTask::new(
        FollowUpTaskId(Uuid::new_v4()),
        goal.goal_id.clone(),
        SessionId(Uuid::new_v4()),
        "Wait for customer reply and draft response",
        now,
    );
    assert_eq!(follow_up.state, FollowUpTaskState::Pending);
    assert!(follow_up.validate().is_ok());

    let trigger = WatchTrigger::time_due(
        Uuid::new_v4(),
        goal.goal_id.clone(),
        follow_up.follow_up_task_id.clone(),
        now + Duration::minutes(30),
        now,
    );
    assert_eq!(trigger.kind, WatchTriggerKind::Time);
    assert_eq!(trigger.state, WatchTriggerState::Active);
    assert!(trigger.validate().is_ok());

    let link = GoalMemoryLink::new(
        Uuid::new_v4(),
        goal.goal_id.clone(),
        GoalMemoryLinkKind::Task,
        TaskId(Uuid::new_v4()),
        "initial task outcome",
        now,
    );
    assert!(link.validate().is_ok());
}
