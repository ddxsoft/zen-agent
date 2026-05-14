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

#[test]
fn non_time_watch_triggers_validate_required_signal_evidence() {
    let now = OffsetDateTime::now_utc();
    let goal_id = StewardshipGoalId(Uuid::new_v4());
    let follow_up_task_id = FollowUpTaskId(Uuid::new_v4());

    let mut channel_trigger = WatchTrigger {
        watch_trigger_id: zen_agent_domain::WatchTriggerId(Uuid::new_v4()),
        goal_id: goal_id.clone(),
        follow_up_task_id: follow_up_task_id.clone(),
        kind: WatchTriggerKind::ChannelMessage,
        state: WatchTriggerState::Active,
        due_at: None,
        channel_adapter_id: "email.default".to_owned(),
        external_thread_id: "subject:renewal".to_owned(),
        task_id: None,
        fire_reason: String::new(),
        cancel_reason: String::new(),
        created_at: now,
        updated_at: now,
    };
    assert!(channel_trigger.validate().is_ok());
    channel_trigger.external_thread_id.clear();
    assert!(channel_trigger.validate().is_err());

    let task_trigger = WatchTrigger {
        watch_trigger_id: zen_agent_domain::WatchTriggerId(Uuid::new_v4()),
        goal_id,
        follow_up_task_id,
        kind: WatchTriggerKind::TaskOutcome,
        state: WatchTriggerState::Active,
        due_at: None,
        channel_adapter_id: String::new(),
        external_thread_id: String::new(),
        task_id: Some(TaskId(Uuid::new_v4())),
        fire_reason: String::new(),
        cancel_reason: String::new(),
        created_at: now,
        updated_at: now,
    };
    assert!(task_trigger.validate().is_ok());
}
