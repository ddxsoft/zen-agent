use anyhow::Result;
use time::{Duration, OffsetDateTime};
use uuid::Uuid;
use zen_agent_adapters::SqliteRuntimeStateStore;
use zen_agent_domain::{
    scheduled_action_identity, AutonomyLevel, FollowUpTask, FollowUpTaskId, ScheduleIntent,
    ScheduleIntentId, ScheduleIntentRecurrence, ScheduleIntentTargetAction, ScheduledActionState,
    ScheduledAutomationRun, ScheduledAutomationRunId, ScheduledAutomationRunKind,
    ScheduledAutomationRunState, SchedulerExecutionState, SessionId, StewardshipGoal,
    StewardshipGoalId, WatchTrigger,
};
use zen_agent_ports::{
    RecurringTriggerOccurrenceReservationOutcome, RecurringTriggerOccurrenceReservationRequest,
    StewardshipStorePort,
};

#[tokio::test]
async fn two_holders_reserve_one_occurrence() -> Result<()> {
    let db_url = temp_sqlite_database_url("scheduled-occurrence-reservation");
    let first = SqliteRuntimeStateStore::connect(&db_url).await?;
    let now = OffsetDateTime::now_utc();
    let goal = first
        .upsert_goal(StewardshipGoal::new(
            StewardshipGoalId(Uuid::new_v4()),
            "default",
            "Atomic recurring occurrence",
            "Reserve before executing.",
            "schedule",
            now,
        ))
        .await?;
    let follow_up = first
        .upsert_follow_up(FollowUpTask::new(
            FollowUpTaskId(Uuid::new_v4()),
            goal.goal_id.clone(),
            SessionId(Uuid::new_v4()),
            "observe occurrence",
            now,
        ))
        .await?;
    let intent = first
        .upsert_schedule_intent(ScheduleIntent::new(
            ScheduleIntentId(Uuid::new_v4()),
            "default",
            Some(goal.goal_id.clone()),
            "",
            "observe occurrence",
            ScheduleIntentRecurrence::Daily { hour: 9, minute: 0 },
            "UTC",
            now + Duration::days(1),
            ScheduleIntentTargetAction::ObserveOnly,
            None,
            vec![],
            AutonomyLevel::ObserveOnly,
            "daily observation",
            "ALLOW",
            now,
        ))
        .await?;
    let trigger = first
        .upsert_watch_trigger(WatchTrigger::recurring_time_due(
            Uuid::new_v4(),
            goal.goal_id.clone(),
            follow_up.follow_up_task_id.clone(),
            intent.schedule_intent_id.clone(),
            ScheduleIntentRecurrence::Daily { hour: 9, minute: 0 },
            "UTC",
            now,
            now,
        ))
        .await?;
    let run_id = ScheduledAutomationRunId(Uuid::new_v4());
    let kind = ScheduledAutomationRunKind::ObserveOnly;
    let run = ScheduledAutomationRun {
        scheduled_automation_run_id: run_id.clone(),
        workspace_id: "default".to_owned(),
        goal_id: goal.goal_id.clone(),
        follow_up_task_id: follow_up.follow_up_task_id,
        watch_trigger_id: trigger.watch_trigger_id.clone(),
        origin_schedule_intent_id: Some(intent.schedule_intent_id),
        trigger_run_count: 1,
        kind: kind.clone(),
        state: ScheduledAutomationRunState::Pending,
        dedupe_key: format!("WATCH_TRIGGER:{}:RUN:1", trigger.watch_trigger_id.0),
        action_summary: "observe occurrence".to_owned(),
        autonomy_level: "OBSERVE_ONLY".to_owned(),
        autonomy_decision_kind: "PENDING".to_owned(),
        scheduler_gate_policy: "NORMAL".to_owned(),
        scheduler_gate_reason: "UNKNOWN".to_owned(),
        prompt_guard_verdict: "ALLOW".to_owned(),
        approval_request_id: None,
        delivery_attempt_id: None,
        tool_call_id: None,
        draft_task_id: None,
        audit_event_id: None,
        blocked_reason: String::new(),
        degraded_reason: String::new(),
        created_at: now,
        updated_at: now,
    };
    let request = RecurringTriggerOccurrenceReservationRequest {
        watch_trigger_id: trigger.watch_trigger_id.clone(),
        expected_run_count: 0,
        occurrence_due_at: now,
        next_due_at: now + Duration::days(1),
        fired_at: now,
        fire_reason: "recurring TIME trigger fired".to_owned(),
        degraded_reason: String::new(),
        reservation: run,
    };
    let second = SqliteRuntimeStateStore::connect(&db_url).await?;

    let (left, right) = tokio::join!(
        first.reserve_recurring_trigger_occurrence(request.clone()),
        second.reserve_recurring_trigger_occurrence(request)
    );
    let outcomes = vec![left?, right?];
    assert_eq!(
        outcomes
            .iter()
            .filter(|outcome| matches!(
                outcome,
                RecurringTriggerOccurrenceReservationOutcome::Reserved { .. }
            ))
            .count(),
        1
    );
    assert_eq!(
        outcomes
            .iter()
            .filter(|outcome| matches!(
                outcome,
                RecurringTriggerOccurrenceReservationOutcome::Existing { .. }
            ))
            .count(),
        1
    );

    let persisted_trigger = first
        .get_watch_trigger(&trigger.watch_trigger_id)
        .await?
        .expect("trigger");
    assert_eq!(persisted_trigger.run_count, 1);
    let runs = first
        .list_scheduled_automation_runs_for_goal(&goal.goal_id, 10)
        .await?;
    assert_eq!(runs.len(), 1);
    let execution = first
        .get_scheduled_automation_execution(&runs[0].scheduled_automation_run_id)
        .await?
        .expect("execution");
    assert_eq!(execution.execution_state, SchedulerExecutionState::Ready);
    assert_eq!(execution.action_state, ScheduledActionState::Reserved);
    assert_eq!(
        execution.action_identity,
        scheduled_action_identity(&runs[0].scheduled_automation_run_id, &kind)
    );
    Ok(())
}

fn temp_sqlite_database_url(name: &str) -> String {
    let mut path = std::env::temp_dir();
    path.push(format!("zen-agent-{name}-{}.sqlite3", Uuid::new_v4()));
    format!("sqlite://{}", path.to_string_lossy().replace('\\', "/"))
}
