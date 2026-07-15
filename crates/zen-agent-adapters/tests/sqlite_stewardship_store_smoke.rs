use anyhow::Result;
use time::{Duration, OffsetDateTime};
use uuid::Uuid;
use zen_agent_adapters::SqliteRuntimeStateStore;
use zen_agent_domain::{
    AutonomyLevel, FollowUpTask, FollowUpTaskId, GoalMemoryLink, GoalMemoryLinkKind,
    ScheduleIntent, ScheduleIntentId, ScheduleIntentRecurrence, ScheduleIntentTargetAction,
    ScheduleMissedRunPolicy, ScheduleRetryPolicy, ScheduledActionState, ScheduledAutomationRun,
    ScheduledAutomationRunId, ScheduledAutomationRunKind, ScheduledAutomationRunState,
    SchedulerExecutionState, SchedulerGatePolicy, SchedulerGateReason, SessionId, StewardshipGoal,
    StewardshipGoalId, TaskId, WatchTrigger, WatchTriggerId, WatchTriggerKind, WatchTriggerState,
};
use zen_agent_ports::StewardshipStorePort;

#[tokio::test]
async fn sqlite_stewardship_store_persists_goal_followup_trigger_and_memory_link() -> Result<()> {
    let db_url = temp_sqlite_database_url("stewardship-store");
    let now = OffsetDateTime::now_utc();
    let first = SqliteRuntimeStateStore::connect(&db_url).await?;

    let goal = first
        .upsert_goal(StewardshipGoal::new(
            StewardshipGoalId(Uuid::new_v4()),
            "default",
            "Track customer reply",
            "Draft response after reply arrives.",
            "Draft only; ask before sending.",
            now,
        ))
        .await?;
    let follow_up = first
        .upsert_follow_up(FollowUpTask::new(
            FollowUpTaskId(Uuid::new_v4()),
            goal.goal_id.clone(),
            SessionId(Uuid::new_v4()),
            "Prepare draft after customer replies",
            now,
        ))
        .await?;
    let trigger = first
        .upsert_watch_trigger(WatchTrigger::time_due(
            Uuid::new_v4(),
            goal.goal_id.clone(),
            follow_up.follow_up_task_id.clone(),
            now + Duration::minutes(15),
            now,
        ))
        .await?;
    first
        .record_goal_memory_link(GoalMemoryLink::new(
            Uuid::new_v4(),
            goal.goal_id.clone(),
            GoalMemoryLinkKind::Task,
            TaskId(Uuid::new_v4()),
            "source task",
            "TASK:source-task",
            100,
            now,
        ))
        .await?;
    drop(first);

    let reopened = SqliteRuntimeStateStore::connect(&db_url).await?;
    assert!(reopened.get_goal(&goal.goal_id).await?.is_some());
    assert!(reopened
        .get_follow_up(&follow_up.follow_up_task_id)
        .await?
        .is_some());
    assert!(reopened
        .get_watch_trigger(&trigger.watch_trigger_id)
        .await?
        .is_some());
    assert_eq!(
        reopened
            .list_goal_memory_links(&goal.goal_id, 10)
            .await?
            .len(),
        1
    );
    assert_eq!(
        reopened
            .list_active_watch_triggers_due_before(now + Duration::hours(1), 10)
            .await?
            .len(),
        1
    );
    Ok(())
}

#[tokio::test]
async fn sqlite_goal_memory_link_record_is_idempotent_by_goal_and_dedupe_key() -> Result<()> {
    let store =
        SqliteRuntimeStateStore::connect(&temp_sqlite_database_url("stewardship-link-dedupe"))
            .await?;
    let now = OffsetDateTime::now_utc();
    let goal = store
        .upsert_goal(StewardshipGoal::new(
            StewardshipGoalId(Uuid::new_v4()),
            "default",
            "Dedupe goal memory",
            "Record one durable link per source.",
            "goal memory",
            now,
        ))
        .await?;
    let source_id = Uuid::new_v4();
    let dedupe_key = format!("TASK:{source_id}");

    let first = store
        .record_goal_memory_link(GoalMemoryLink::new(
            Uuid::new_v4(),
            goal.goal_id.clone(),
            GoalMemoryLinkKind::Task,
            source_id,
            "task outcome".to_owned(),
            dedupe_key.clone(),
            90,
            now,
        ))
        .await?;
    let second = store
        .record_goal_memory_link(GoalMemoryLink::new(
            Uuid::new_v4(),
            goal.goal_id.clone(),
            GoalMemoryLinkKind::Task,
            source_id,
            "task outcome duplicate".to_owned(),
            dedupe_key,
            90,
            now,
        ))
        .await?;

    assert_eq!(first.goal_memory_link_id, second.goal_memory_link_id);
    assert_eq!(
        store.list_goal_memory_links(&goal.goal_id, 10).await?.len(),
        1
    );
    Ok(())
}

#[tokio::test]
async fn sqlite_goal_memory_link_can_reference_memory_evidence_chunk() -> Result<()> {
    let store = SqliteRuntimeStateStore::connect(&temp_sqlite_database_url(
        "stewardship-memory-evidence-link",
    ))
    .await?;
    let now = OffsetDateTime::now_utc();
    let goal = store
        .upsert_goal(StewardshipGoal::new(
            StewardshipGoalId(Uuid::new_v4()),
            "default",
            "Evidence chunk link",
            "Link evidence chunks.",
            "memory evidence",
            now,
        ))
        .await?;

    store
        .record_goal_memory_link(GoalMemoryLink::new(
            Uuid::new_v4(),
            goal.goal_id.clone(),
            GoalMemoryLinkKind::MemoryEvidenceChunk,
            "mev:abc123".to_owned(),
            "memory evidence chunk mev:abc123",
            "MEMORY_EVIDENCE_CHUNK:mev:abc123",
            80,
            now,
        ))
        .await?;

    let links = store.list_goal_memory_links(&goal.goal_id, 10).await?;
    assert_eq!(links[0].kind.as_str(), "MEMORY_EVIDENCE_CHUNK");
    assert_eq!(links[0].source_id, "mev:abc123");
    Ok(())
}

#[tokio::test]
async fn sqlite_stewardship_store_lists_non_time_trigger_signals() -> Result<()> {
    let store = SqliteRuntimeStateStore::connect(&temp_sqlite_database_url(
        "stewardship-non-time-triggers",
    ))
    .await?;
    let now = OffsetDateTime::now_utc();

    let goal = store
        .upsert_goal(StewardshipGoal::new(
            StewardshipGoalId(Uuid::new_v4()),
            "default",
            "Renewal follow-up",
            "ready when customer replies or task completes",
            "channel",
            now,
        ))
        .await?;
    let follow_up = store
        .upsert_follow_up(FollowUpTask::new(
            FollowUpTaskId(Uuid::new_v4()),
            goal.goal_id.clone(),
            SessionId(Uuid::new_v4()),
            "draft reply",
            now,
        ))
        .await?;
    let task_id = TaskId(Uuid::new_v4());

    store
        .upsert_watch_trigger(WatchTrigger {
            watch_trigger_id: WatchTriggerId(Uuid::new_v4()),
            goal_id: goal.goal_id.clone(),
            follow_up_task_id: follow_up.follow_up_task_id.clone(),
            kind: WatchTriggerKind::ChannelMessage,
            state: WatchTriggerState::Active,
            due_at: None,
            origin_schedule_intent_id: None,
            recurrence: None,
            timezone: String::new(),
            next_due_at: None,
            last_fired_at: None,
            run_count: 0,
            failure_count: 0,
            scheduler_gate_policy: SchedulerGatePolicy::Normal,
            scheduler_gate_reason: None,
            pause_reason: String::new(),
            degraded_reason: String::new(),
            channel_adapter_id: "email.default".to_owned(),
            external_thread_id: "subject:renewal".to_owned(),
            task_id: None,
            fire_reason: String::new(),
            cancel_reason: String::new(),
            created_at: now,
            updated_at: now,
        })
        .await?;
    store
        .upsert_watch_trigger(WatchTrigger {
            watch_trigger_id: WatchTriggerId(Uuid::new_v4()),
            goal_id: goal.goal_id,
            follow_up_task_id: follow_up.follow_up_task_id,
            kind: WatchTriggerKind::TaskOutcome,
            state: WatchTriggerState::Active,
            due_at: None,
            origin_schedule_intent_id: None,
            recurrence: None,
            timezone: String::new(),
            next_due_at: None,
            last_fired_at: None,
            run_count: 0,
            failure_count: 0,
            scheduler_gate_policy: SchedulerGatePolicy::Normal,
            scheduler_gate_reason: None,
            pause_reason: String::new(),
            degraded_reason: String::new(),
            channel_adapter_id: String::new(),
            external_thread_id: String::new(),
            task_id: Some(task_id.clone()),
            fire_reason: String::new(),
            cancel_reason: String::new(),
            created_at: now,
            updated_at: now,
        })
        .await?;

    assert_eq!(
        store
            .list_active_channel_message_watch_triggers("email.default", "subject:renewal", 10)
            .await?
            .len(),
        1
    );
    assert_eq!(
        store
            .list_active_task_outcome_watch_triggers(&task_id, 10)
            .await?
            .len(),
        1
    );
    Ok(())
}

#[tokio::test]
async fn sqlite_persists_recurring_watch_trigger_gate_and_recurrence_fields() -> Result<()> {
    let db_url = temp_sqlite_database_url("stewardship-recurring-trigger");
    let now = OffsetDateTime::now_utc();
    let first = SqliteRuntimeStateStore::connect(&db_url).await?;
    let goal = first
        .upsert_goal(StewardshipGoal::new(
            StewardshipGoalId(Uuid::new_v4()),
            "default",
            "Daily recurring report",
            "Keep a recurring report trigger.",
            "schedule",
            now,
        ))
        .await?;
    let follow_up = first
        .upsert_follow_up(FollowUpTask::new(
            FollowUpTaskId(Uuid::new_v4()),
            goal.goal_id.clone(),
            SessionId(Uuid::new_v4()),
            "draft daily report",
            now,
        ))
        .await?;
    let schedule_intent_id = ScheduleIntentId(Uuid::new_v4());
    let mut trigger = WatchTrigger::recurring_time_due(
        Uuid::new_v4(),
        goal.goal_id.clone(),
        follow_up.follow_up_task_id,
        schedule_intent_id.clone(),
        ScheduleIntentRecurrence::Daily { hour: 9, minute: 0 },
        "UTC",
        now + Duration::days(1),
        now,
    );
    trigger.mark_gate_delayed(
        SchedulerGatePolicy::Throttled,
        SchedulerGateReason::HostPressure,
        "host pressure delayed recurring trigger",
        now + Duration::minutes(1),
    );
    trigger.failure_count = 1;
    let saved = first.upsert_watch_trigger(trigger).await?;
    drop(first);

    let reopened = SqliteRuntimeStateStore::connect(&db_url).await?;
    let reloaded = reopened
        .get_watch_trigger(&saved.watch_trigger_id)
        .await?
        .expect("recurring trigger");

    assert_eq!(reloaded.origin_schedule_intent_id, Some(schedule_intent_id));
    assert_eq!(
        reloaded.recurrence.expect("recurrence").summary(),
        "DAILY 09:00"
    );
    assert_eq!(reloaded.timezone, "UTC");
    assert_eq!(reloaded.next_due_at, saved.next_due_at);
    assert_eq!(reloaded.run_count, 0);
    assert_eq!(reloaded.failure_count, 1);
    assert_eq!(
        reloaded.scheduler_gate_policy,
        SchedulerGatePolicy::Throttled
    );
    assert_eq!(
        reloaded.scheduler_gate_reason,
        Some(SchedulerGateReason::HostPressure)
    );
    assert_eq!(
        reopened
            .list_active_watch_triggers_due_before(now + Duration::days(2), 10)
            .await?
            .len(),
        1
    );
    Ok(())
}

#[tokio::test]
async fn sqlite_persists_schedule_intent_without_creating_watch_trigger() -> Result<()> {
    let store =
        SqliteRuntimeStateStore::connect(&temp_sqlite_database_url("schedule-intent")).await?;
    let now = OffsetDateTime::now_utc();
    let goal = store
        .upsert_goal(StewardshipGoal::new(
            StewardshipGoalId(Uuid::new_v4()),
            "default",
            "Daily report",
            "Draft daily report.",
            "schedule",
            now,
        ))
        .await?;
    let intent = ScheduleIntent::new(
        ScheduleIntentId(Uuid::new_v4()),
        "default",
        Some(goal.goal_id.clone()),
        "",
        "daily project report",
        ScheduleIntentRecurrence::Daily { hour: 9, minute: 0 },
        "UTC",
        now + Duration::days(1),
        ScheduleIntentTargetAction::DraftReport,
        None,
        vec!["native.fs.read".to_owned()],
        AutonomyLevel::DraftOnly,
        "daily at 09:00 UTC",
        "ALLOW",
        now,
    );

    let saved = store.upsert_schedule_intent(intent).await?;
    let reloaded = store
        .get_schedule_intent(&saved.schedule_intent_id)
        .await?
        .expect("intent");

    assert_eq!(reloaded.action_summary, "daily project report");
    assert_eq!(reloaded.recurrence.summary(), "DAILY 09:00");
    assert_eq!(
        store
            .list_schedule_intents("default", Some("PENDING_REVIEW"), 10)
            .await?
            .len(),
        1
    );
    assert_eq!(
        store
            .list_schedule_intents_for_goal(&goal.goal_id, 10)
            .await?
            .len(),
        1
    );
    assert_eq!(
        store
            .list_watch_triggers_for_goal(&goal.goal_id, 10)
            .await?
            .len(),
        0
    );
    Ok(())
}

#[tokio::test]
async fn sqlite_scheduled_automation_runs_are_idempotent_and_listed_by_goal() -> Result<()> {
    let store =
        SqliteRuntimeStateStore::connect(&temp_sqlite_database_url("scheduled-run-store")).await?;
    let now = OffsetDateTime::now_utc();
    let goal = store
        .upsert_goal(StewardshipGoal::new(
            StewardshipGoalId(Uuid::new_v4()),
            "default",
            "Daily automation",
            "Record each scheduled run.",
            "schedule",
            now,
        ))
        .await?;
    let follow_up = store
        .upsert_follow_up(FollowUpTask::new(
            FollowUpTaskId(Uuid::new_v4()),
            goal.goal_id.clone(),
            SessionId(Uuid::new_v4()),
            "observe schedule",
            now,
        ))
        .await?;
    let trigger = store
        .upsert_watch_trigger(WatchTrigger::recurring_time_due(
            Uuid::new_v4(),
            goal.goal_id.clone(),
            follow_up.follow_up_task_id.clone(),
            ScheduleIntentId(Uuid::new_v4()),
            ScheduleIntentRecurrence::Daily { hour: 9, minute: 0 },
            "UTC",
            now + Duration::days(1),
            now,
        ))
        .await?;
    let dedupe_key = format!("WATCH_TRIGGER:{}:RUN:1", trigger.watch_trigger_id.0);
    let mut run = scheduled_observe_run(
        goal.goal_id.clone(),
        follow_up.follow_up_task_id,
        trigger.watch_trigger_id,
        trigger.origin_schedule_intent_id,
        dedupe_key.clone(),
        now,
    );

    let first = store.upsert_scheduled_automation_run(run.clone()).await?;
    run.scheduled_automation_run_id = ScheduledAutomationRunId(Uuid::new_v4());
    run.action_summary = "observe schedule duplicate".to_owned();
    let second = store.upsert_scheduled_automation_run(run).await?;

    assert_eq!(
        first.scheduled_automation_run_id,
        second.scheduled_automation_run_id
    );
    assert_eq!(second.action_summary, "observe schedule duplicate");
    assert_eq!(
        store
            .get_scheduled_automation_run_by_dedupe_key(&dedupe_key)
            .await?
            .expect("run")
            .dedupe_key,
        dedupe_key
    );
    let listed = store
        .list_scheduled_automation_runs_for_goal(&goal.goal_id, 10)
        .await?;
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].state, ScheduledAutomationRunState::Observed);
    Ok(())
}

#[tokio::test]
async fn sqlite_scheduled_automation_scheduler_migration_projects_legacy_success() -> Result<()> {
    let store = SqliteRuntimeStateStore::connect(&temp_sqlite_database_url(
        "scheduled-automation-scheduler-migration",
    ))
    .await?;
    let now = OffsetDateTime::now_utc();
    let goal = store
        .upsert_goal(StewardshipGoal::new(
            StewardshipGoalId(Uuid::new_v4()),
            "default",
            "Legacy scheduled run",
            "Preserve completed history.",
            "schedule",
            now,
        ))
        .await?;
    let follow_up = store
        .upsert_follow_up(FollowUpTask::new(
            FollowUpTaskId(Uuid::new_v4()),
            goal.goal_id.clone(),
            SessionId(Uuid::new_v4()),
            "observe history",
            now,
        ))
        .await?;
    let trigger = store
        .upsert_watch_trigger(WatchTrigger::recurring_time_due(
            Uuid::new_v4(),
            goal.goal_id.clone(),
            follow_up.follow_up_task_id.clone(),
            ScheduleIntentId(Uuid::new_v4()),
            ScheduleIntentRecurrence::Daily { hour: 9, minute: 0 },
            "UTC",
            now + Duration::days(1),
            now,
        ))
        .await?;
    let run = store
        .upsert_scheduled_automation_run(scheduled_observe_run(
            goal.goal_id,
            follow_up.follow_up_task_id,
            trigger.watch_trigger_id.clone(),
            trigger.origin_schedule_intent_id,
            format!("WATCH_TRIGGER:{}:RUN:1", trigger.watch_trigger_id.0),
            now,
        ))
        .await?;

    let execution = store
        .get_scheduled_automation_execution(&run.scheduled_automation_run_id)
        .await?
        .expect("execution projection");
    assert_eq!(
        execution.execution_state,
        SchedulerExecutionState::Succeeded
    );
    assert_eq!(execution.action_state, ScheduledActionState::Completed);
    assert_eq!(execution.attempt_count, 0);
    assert_eq!(execution.max_attempts, 3);
    assert!(execution.claimed_by.is_none());
    Ok(())
}
#[tokio::test]
async fn sqlite_schedule_rows_remain_compatible_with_m1_preview_vocabulary() -> Result<()> {
    let db_url = temp_sqlite_database_url("stewardship-v074-m1-compat");
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let now = time::OffsetDateTime::UNIX_EPOCH;
    let goal = StewardshipGoal::new(
        StewardshipGoalId(Uuid::new_v4()),
        "workspace-1",
        "Daily report",
        "Report should remain schedulable.",
        "scheduler compatibility",
        now,
    );
    let goal = store.upsert_goal(goal).await?;
    let intent = ScheduleIntent::new(
        ScheduleIntentId(Uuid::new_v4()),
        "workspace-1",
        Some(goal.goal_id.clone()),
        "",
        "daily report",
        ScheduleIntentRecurrence::Daily { hour: 9, minute: 0 },
        "UTC",
        now + time::Duration::hours(1),
        ScheduleIntentTargetAction::DraftReport,
        None,
        vec!["native.echo".to_owned()],
        zen_agent_domain::AutonomyLevel::DraftOnly,
        "daily at 09:00 UTC daily report",
        "ALLOW",
        now,
    );
    let intent = store.upsert_schedule_intent(intent).await?;
    let follow_up = FollowUpTask::new(
        FollowUpTaskId(Uuid::new_v4()),
        goal.goal_id.clone(),
        SessionId(Uuid::new_v4()),
        "daily report",
        now,
    );
    let follow_up = store.upsert_follow_up(follow_up).await?;
    let trigger = WatchTrigger::recurring_time_due(
        Uuid::new_v4(),
        goal.goal_id.clone(),
        follow_up.follow_up_task_id,
        intent.schedule_intent_id.clone(),
        ScheduleIntentRecurrence::Daily { hour: 9, minute: 0 },
        "UTC",
        now + time::Duration::hours(1),
        now,
    );
    let trigger = store.upsert_watch_trigger(trigger).await?;

    let reopened = SqliteRuntimeStateStore::connect(&db_url).await?;
    let reloaded_intent = reopened
        .get_schedule_intent(&intent.schedule_intent_id)
        .await?
        .expect("intent");
    let reloaded_trigger = reopened
        .get_watch_trigger(&trigger.watch_trigger_id)
        .await?
        .expect("trigger");

    assert_eq!(reloaded_intent.action_summary, "daily report");
    assert_eq!(
        reloaded_trigger.recurrence.as_ref().unwrap().summary(),
        "DAILY 09:00"
    );
    assert_eq!(
        ScheduleMissedRunPolicy::RunLatestOnly.as_str(),
        "RUN_LATEST_ONLY"
    );
    assert_eq!(
        ScheduleRetryPolicy::DegradeAfterLimit.as_str(),
        "DEGRADE_AFTER_LIMIT"
    );
    Ok(())
}

#[tokio::test]
async fn sqlite_lists_scheduled_automation_candidates_without_existing_run() -> Result<()> {
    let store =
        SqliteRuntimeStateStore::connect(&temp_sqlite_database_url("scheduled-run-candidates"))
            .await?;
    let now = OffsetDateTime::now_utc();
    let goal = store
        .upsert_goal(StewardshipGoal::new(
            StewardshipGoalId(Uuid::new_v4()),
            "default",
            "Candidate goal",
            "Find fired recurring trigger evidence.",
            "schedule",
            now,
        ))
        .await?;
    let other_workspace_goal = store
        .upsert_goal(StewardshipGoal::new(
            StewardshipGoalId(Uuid::new_v4()),
            "other",
            "Other workspace",
            "Do not list in default.",
            "schedule",
            now,
        ))
        .await?;
    let follow_up = store
        .upsert_follow_up(FollowUpTask::new(
            FollowUpTaskId(Uuid::new_v4()),
            goal.goal_id.clone(),
            SessionId(Uuid::new_v4()),
            "observe schedule",
            now,
        ))
        .await?;
    let other_follow_up = store
        .upsert_follow_up(FollowUpTask::new(
            FollowUpTaskId(Uuid::new_v4()),
            other_workspace_goal.goal_id.clone(),
            SessionId(Uuid::new_v4()),
            "other schedule",
            now,
        ))
        .await?;
    let mut candidate = WatchTrigger::recurring_time_due(
        Uuid::new_v4(),
        goal.goal_id.clone(),
        follow_up.follow_up_task_id.clone(),
        ScheduleIntentId(Uuid::new_v4()),
        ScheduleIntentRecurrence::Daily { hour: 9, minute: 0 },
        "UTC",
        now + Duration::days(1),
        now,
    );
    candidate.mark_recurring_fired(
        "recurring TIME trigger fired",
        now + Duration::days(2),
        now + Duration::days(1),
    );
    let candidate = store.upsert_watch_trigger(candidate).await?;

    let mut other_candidate = WatchTrigger::recurring_time_due(
        Uuid::new_v4(),
        other_workspace_goal.goal_id,
        other_follow_up.follow_up_task_id,
        ScheduleIntentId(Uuid::new_v4()),
        ScheduleIntentRecurrence::Daily { hour: 9, minute: 0 },
        "UTC",
        now + Duration::days(1),
        now,
    );
    other_candidate.mark_recurring_fired(
        "recurring TIME trigger fired",
        now + Duration::days(2),
        now + Duration::days(1),
    );
    store.upsert_watch_trigger(other_candidate).await?;

    assert_eq!(
        store
            .list_scheduled_automation_candidates("default", 10)
            .await?
            .len(),
        1
    );

    let dedupe_key = format!(
        "WATCH_TRIGGER:{}:RUN:{}",
        candidate.watch_trigger_id.0, candidate.run_count
    );
    store
        .upsert_scheduled_automation_run(scheduled_observe_run(
            goal.goal_id,
            follow_up.follow_up_task_id,
            candidate.watch_trigger_id,
            candidate.origin_schedule_intent_id,
            dedupe_key,
            now,
        ))
        .await?;

    assert_eq!(
        store
            .list_scheduled_automation_candidates("default", 10)
            .await?
            .len(),
        0
    );
    Ok(())
}

fn scheduled_observe_run(
    goal_id: StewardshipGoalId,
    follow_up_task_id: FollowUpTaskId,
    watch_trigger_id: WatchTriggerId,
    origin_schedule_intent_id: Option<ScheduleIntentId>,
    dedupe_key: String,
    now: OffsetDateTime,
) -> ScheduledAutomationRun {
    ScheduledAutomationRun {
        scheduled_automation_run_id: ScheduledAutomationRunId(Uuid::new_v4()),
        workspace_id: "default".to_owned(),
        goal_id,
        follow_up_task_id,
        watch_trigger_id,
        origin_schedule_intent_id,
        trigger_run_count: 1,
        kind: ScheduledAutomationRunKind::ObserveOnly,
        state: ScheduledAutomationRunState::Observed,
        dedupe_key,
        action_summary: "observe schedule".to_owned(),
        autonomy_level: "OBSERVE_ONLY".to_owned(),
        autonomy_decision_kind: "OBSERVE_ONLY".to_owned(),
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
    }
}

fn temp_sqlite_database_url(name: &str) -> String {
    let mut path = std::env::temp_dir();
    path.push(format!("zen-agent-{name}-{}.sqlite3", uuid::Uuid::new_v4()));
    format!("sqlite://{}", path.to_string_lossy().replace('\\', "/"))
}
