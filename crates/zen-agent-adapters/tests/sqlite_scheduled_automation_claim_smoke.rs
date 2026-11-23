use anyhow::Result;
use time::{Duration, OffsetDateTime};
use uuid::Uuid;
use zen_agent_adapters::SqliteRuntimeStateStore;
use zen_agent_domain::{
    scheduled_action_identity, AutonomyLevel, FollowUpTask, FollowUpTaskId, ScheduleIntent,
    ScheduleIntentId, ScheduleIntentRecurrence, ScheduleIntentTargetAction, ScheduledActionState,
    ScheduledAutomationRun, ScheduledAutomationRunId, ScheduledAutomationRunKind,
    ScheduledAutomationRunState, SchedulerExecutionState, SchedulerFailureClass,
    SchedulerMutationOutcome, SchedulerRetryDisposition, SessionId, StewardshipGoal,
    StewardshipGoalId, WatchTrigger,
};
use zen_agent_ports::{
    RecurringTriggerOccurrenceReservationOutcome, RecurringTriggerOccurrenceReservationRequest,
    ScheduledAutomationClaimRequest, ScheduledAutomationCompletionRequest,
    ScheduledAutomationFailureRequest, ScheduledAutomationLeaseRenewRequest,
    ScheduledAutomationRecoveryRequest, StewardshipStorePort,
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
    let outcomes = [left?, right?];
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

#[tokio::test]
async fn scheduled_run_claim_is_atomic_and_fenced() -> Result<()> {
    let (store, run, now) = seed_reserved_run(ScheduledAutomationRunKind::ObserveOnly).await?;
    let claimed = store
        .claim_scheduled_automation_runs(ScheduledAutomationClaimRequest {
            workspace_id: Some("default".to_owned()),
            holder_id: "holder-a".to_owned(),
            due_before: now,
            now,
            limit: 1,
            max_attempts: 3,
            lease_ttl: Duration::seconds(30),
            execution_timeout: Duration::minutes(5),
        })
        .await?;
    assert_eq!(claimed.len(), 1);
    let claimed = claimed.into_iter().next().expect("claim");
    assert_eq!(claimed.execution.attempt_count, 1);
    assert_eq!(claimed.execution.fencing_token, 1);
    assert_eq!(
        store
            .begin_scheduled_automation_action(claimed.claim.clone(), now)
            .await?,
        SchedulerMutationOutcome::Applied
    );

    let mut stale = claimed.claim.clone();
    stale.fencing_token = stale.fencing_token.saturating_sub(1);
    assert_eq!(
        store
            .renew_scheduled_automation_lease(ScheduledAutomationLeaseRenewRequest {
                claim: stale,
                now,
                renewed_until: now + Duration::seconds(20),
            })
            .await?,
        SchedulerMutationOutcome::StaleFence
    );

    let mut outcome = run;
    outcome.state = ScheduledAutomationRunState::Observed;
    outcome.autonomy_decision_kind = "OBSERVE_ONLY".to_owned();
    outcome.updated_at = now;
    assert_eq!(
        store
            .complete_scheduled_automation_run(ScheduledAutomationCompletionRequest {
                claim: claimed.claim,
                completed_at: now,
                outcome,
            })
            .await?,
        SchedulerMutationOutcome::Applied
    );
    let execution = store
        .get_scheduled_automation_execution(&claimed.run.scheduled_automation_run_id)
        .await?
        .expect("execution");
    assert_eq!(
        execution.execution_state,
        SchedulerExecutionState::Succeeded
    );
    assert_eq!(execution.action_state, ScheduledActionState::Completed);
    Ok(())
}

#[tokio::test]
async fn scheduled_claim_keeps_due_cutoff_separate_from_lease_start() -> Result<()> {
    let (store, run, due_at) = seed_reserved_run(ScheduledAutomationRunKind::ObserveOnly).await?;
    let claim_at = due_at + Duration::minutes(2);
    let request = ScheduledAutomationClaimRequest {
        workspace_id: Some("default".to_owned()),
        holder_id: "delayed-worker".to_owned(),
        due_before: due_at - Duration::seconds(1),
        now: claim_at,
        limit: 1,
        max_attempts: 3,
        lease_ttl: Duration::seconds(30),
        execution_timeout: Duration::minutes(5),
    };
    assert!(store
        .claim_scheduled_automation_runs(request.clone())
        .await?
        .is_empty());
    let claimed = store
        .claim_scheduled_automation_runs(ScheduledAutomationClaimRequest {
            due_before: due_at,
            ..request
        })
        .await?
        .pop()
        .expect("run is due at the cutoff");
    assert_eq!(
        claimed.run.scheduled_automation_run_id,
        run.scheduled_automation_run_id
    );
    assert_eq!(claimed.claim.attempt_no, 1);
    assert_eq!(
        claimed.claim.lease_expires_at,
        claim_at + Duration::seconds(30)
    );
    assert_eq!(
        store
            .begin_scheduled_automation_action(claimed.claim, claim_at)
            .await?,
        SchedulerMutationOutcome::Applied
    );
    Ok(())
}

#[tokio::test]
async fn two_holders_claim_one_reserved_run() -> Result<()> {
    let (store, _run, now) = seed_reserved_run(ScheduledAutomationRunKind::ObserveOnly).await?;
    let other = store.clone();
    let request = |holder: &str| ScheduledAutomationClaimRequest {
        workspace_id: None,
        holder_id: holder.to_owned(),
        due_before: now,
        now,
        limit: 1,
        max_attempts: 3,
        lease_ttl: Duration::seconds(30),
        execution_timeout: Duration::minutes(5),
    };
    let (left, right) = tokio::join!(
        store.claim_scheduled_automation_runs(request("holder-a")),
        other.claim_scheduled_automation_runs(request("holder-b"))
    );
    assert_eq!(left?.len() + right?.len(), 1);
    Ok(())
}

#[tokio::test]
async fn global_claim_orders_runs_across_workspaces() -> Result<()> {
    let store =
        SqliteRuntimeStateStore::connect(&temp_sqlite_database_url("scheduled-run-global-claim"))
            .await?;
    let now = OffsetDateTime::now_utc();
    let first = seed_reserved_run_in(
        &store,
        "workspace-a",
        ScheduledAutomationRunKind::ObserveOnly,
        now - Duration::seconds(2),
    )
    .await?;
    let second = seed_reserved_run_in(
        &store,
        "workspace-b",
        ScheduledAutomationRunKind::ObserveOnly,
        now - Duration::seconds(1),
    )
    .await?;

    let claimed = store
        .claim_scheduled_automation_runs(ScheduledAutomationClaimRequest {
            workspace_id: None,
            holder_id: "global-holder".to_owned(),
            due_before: now,
            now,
            limit: 2,
            max_attempts: 4,
            lease_ttl: Duration::seconds(30),
            execution_timeout: Duration::minutes(5),
        })
        .await?;
    assert_eq!(claimed.len(), 2);
    assert_eq!(
        claimed[0].run.scheduled_automation_run_id,
        first.scheduled_automation_run_id
    );
    assert_eq!(
        claimed[1].run.scheduled_automation_run_id,
        second.scheduled_automation_run_id
    );
    assert!(claimed
        .iter()
        .all(|claim| claim.execution.max_attempts == 4));
    Ok(())
}

#[tokio::test]
async fn filtered_claim_never_takes_another_workspace() -> Result<()> {
    let store =
        SqliteRuntimeStateStore::connect(&temp_sqlite_database_url("scheduled-run-filtered-claim"))
            .await?;
    let now = OffsetDateTime::now_utc();
    seed_reserved_run_in(
        &store,
        "workspace-b",
        ScheduledAutomationRunKind::ObserveOnly,
        now - Duration::seconds(2),
    )
    .await?;
    seed_reserved_run_in(
        &store,
        "workspace-a",
        ScheduledAutomationRunKind::ObserveOnly,
        now - Duration::seconds(1),
    )
    .await?;

    let claimed = store
        .claim_scheduled_automation_runs(ScheduledAutomationClaimRequest {
            workspace_id: Some("workspace-a".to_owned()),
            holder_id: "filtered-holder".to_owned(),
            due_before: now,
            now,
            limit: 2,
            max_attempts: 3,
            lease_ttl: Duration::seconds(30),
            execution_timeout: Duration::minutes(5),
        })
        .await?;
    assert_eq!(claimed.len(), 1);
    assert_eq!(claimed[0].run.workspace_id, "workspace-a");
    Ok(())
}

#[tokio::test]
async fn scheduled_claim_rejects_invalid_bounds_before_sql() -> Result<()> {
    let (store, _run, now) = seed_reserved_run(ScheduledAutomationRunKind::ObserveOnly).await?;
    let request = |workspace_id: Option<String>, limit: usize, max_attempts: u32| {
        ScheduledAutomationClaimRequest {
            workspace_id,
            holder_id: "holder-a".to_owned(),
            due_before: now,
            now,
            limit,
            max_attempts,
            lease_ttl: Duration::seconds(30),
            execution_timeout: Duration::minutes(5),
        }
    };
    assert!(store
        .claim_scheduled_automation_runs(request(Some("   ".to_owned()), 1, 3))
        .await
        .is_err());
    assert!(store
        .claim_scheduled_automation_runs(request(None, 0, 3))
        .await
        .is_err());
    assert!(store
        .claim_scheduled_automation_runs(request(None, 1, 0))
        .await
        .is_err());
    Ok(())
}

#[tokio::test]
async fn scheduled_attempt_budget_is_frozen_on_first_claim() -> Result<()> {
    let (store, run, now) = seed_reserved_run(ScheduledAutomationRunKind::ObserveOnly).await?;
    let mut first = store
        .claim_scheduled_automation_runs(ScheduledAutomationClaimRequest {
            workspace_id: None,
            holder_id: "holder-a".to_owned(),
            due_before: now,
            now,
            limit: 1,
            max_attempts: 5,
            lease_ttl: Duration::seconds(30),
            execution_timeout: Duration::minutes(5),
        })
        .await?
        .pop()
        .expect("first claim");
    assert_eq!(first.execution.max_attempts, 5);
    assert_eq!(
        store
            .fail_scheduled_automation_run(ScheduledAutomationFailureRequest {
                claim: first.claim,
                failed_at: now,
                retry_policy: zen_agent_domain::ScheduleRetryPolicy::RetryWithBackoff,
                error_code: "scheduler.test.retryable".to_owned(),
                sanitized_error: "temporary failure".to_owned(),
                failure_class: SchedulerFailureClass::RetryableDependency,
                retry_disposition: SchedulerRetryDisposition::RetryScheduled,
                next_attempt_at: Some(now + Duration::seconds(1)),
                recovery_note: None,
            })
            .await?,
        SchedulerMutationOutcome::Applied
    );
    first = store
        .claim_scheduled_automation_runs(ScheduledAutomationClaimRequest {
            workspace_id: None,
            holder_id: "holder-b".to_owned(),
            due_before: now + Duration::seconds(1),
            now: now + Duration::seconds(1),
            limit: 1,
            max_attempts: 2,
            lease_ttl: Duration::seconds(30),
            execution_timeout: Duration::minutes(5),
        })
        .await?
        .pop()
        .expect("second claim");
    assert_eq!(
        first.run.scheduled_automation_run_id,
        run.scheduled_automation_run_id
    );
    assert_eq!(first.execution.max_attempts, 5);
    Ok(())
}

#[tokio::test]
async fn fenced_failure_persists_retry_schedule() -> Result<()> {
    let (store, run, now) = seed_reserved_run(ScheduledAutomationRunKind::ObserveOnly).await?;
    let claim = store
        .claim_scheduled_automation_runs(ScheduledAutomationClaimRequest {
            workspace_id: Some("default".to_owned()),
            holder_id: "holder-a".to_owned(),
            due_before: now,
            now,
            limit: 1,
            max_attempts: 3,
            lease_ttl: Duration::seconds(30),
            execution_timeout: Duration::minutes(5),
        })
        .await?
        .pop()
        .expect("claim")
        .claim;
    assert_eq!(
        store
            .begin_scheduled_automation_action(claim.clone(), now)
            .await?,
        SchedulerMutationOutcome::Applied
    );
    let next_attempt_at = now + Duration::seconds(5);
    assert_eq!(
        store
            .fail_scheduled_automation_run(ScheduledAutomationFailureRequest {
                claim,
                failed_at: now,
                retry_policy: zen_agent_domain::ScheduleRetryPolicy::RetryWithBackoff,
                error_code: "scheduler.test.retryable".to_owned(),
                sanitized_error: "temporary dependency failure".to_owned(),
                failure_class: SchedulerFailureClass::RetryableDependency,
                retry_disposition: SchedulerRetryDisposition::RetryScheduled,
                next_attempt_at: Some(next_attempt_at),
                recovery_note: None,
            })
            .await?,
        SchedulerMutationOutcome::Applied
    );
    let execution = store
        .get_scheduled_automation_execution(&run.scheduled_automation_run_id)
        .await?
        .expect("execution");
    assert_eq!(
        execution.execution_state,
        SchedulerExecutionState::RetryScheduled
    );
    assert_eq!(execution.action_state, ScheduledActionState::Reserved);
    assert_eq!(execution.next_attempt_at, Some(next_attempt_at));
    assert_eq!(
        execution.failure_class,
        Some(SchedulerFailureClass::RetryableDependency)
    );
    Ok(())
}
#[tokio::test]
async fn expired_pre_effect_claim_is_retried_once() -> Result<()> {
    let (store, run, now) = seed_reserved_run(ScheduledAutomationRunKind::ObserveOnly).await?;
    let claimed = store
        .claim_scheduled_automation_runs(ScheduledAutomationClaimRequest {
            workspace_id: Some("default".to_owned()),
            holder_id: "holder-a".to_owned(),
            due_before: now,
            now,
            limit: 1,
            max_attempts: 3,
            lease_ttl: Duration::seconds(1),
            execution_timeout: Duration::minutes(5),
        })
        .await?;
    assert_eq!(claimed.len(), 1);
    let summary = store
        .recover_expired_scheduled_automation_runs(ScheduledAutomationRecoveryRequest {
            now: now + Duration::seconds(2),
            limit: 10,
        })
        .await?;
    assert_eq!(summary.retry_scheduled_count, 1);
    let second = store
        .recover_expired_scheduled_automation_runs(ScheduledAutomationRecoveryRequest {
            now: now + Duration::seconds(2),
            limit: 10,
        })
        .await?;
    assert_eq!(second, Default::default());
    let execution = store
        .get_scheduled_automation_execution(&run.scheduled_automation_run_id)
        .await?
        .expect("execution");
    assert_eq!(
        execution.execution_state,
        SchedulerExecutionState::RetryScheduled
    );
    Ok(())
}

#[tokio::test]
async fn expired_started_tool_action_requires_recovery() -> Result<()> {
    let (store, run, now) =
        seed_reserved_run(ScheduledAutomationRunKind::ScopedToolExecution).await?;
    let claim = store
        .claim_scheduled_automation_runs(ScheduledAutomationClaimRequest {
            workspace_id: Some("default".to_owned()),
            holder_id: "holder-a".to_owned(),
            due_before: now,
            now,
            limit: 1,
            max_attempts: 3,
            lease_ttl: Duration::seconds(1),
            execution_timeout: Duration::minutes(5),
        })
        .await?
        .pop()
        .expect("claim")
        .claim;
    assert_eq!(
        store.begin_scheduled_automation_action(claim, now).await?,
        SchedulerMutationOutcome::Applied
    );
    let summary = store
        .recover_expired_scheduled_automation_runs(ScheduledAutomationRecoveryRequest {
            now: now + Duration::seconds(2),
            limit: 10,
        })
        .await?;
    assert_eq!(summary.recovery_required_count, 1);
    let execution = store
        .get_scheduled_automation_execution(&run.scheduled_automation_run_id)
        .await?
        .expect("execution");
    assert_eq!(
        execution.execution_state,
        SchedulerExecutionState::RecoveryRequired
    );
    assert_eq!(execution.action_state, ScheduledActionState::OutcomeUnknown);
    Ok(())
}

async fn seed_reserved_run(
    kind: ScheduledAutomationRunKind,
) -> Result<(
    SqliteRuntimeStateStore,
    ScheduledAutomationRun,
    OffsetDateTime,
)> {
    let store =
        SqliteRuntimeStateStore::connect(&temp_sqlite_database_url("scheduled-run-claim")).await?;
    let now = OffsetDateTime::now_utc();
    let run = seed_reserved_run_in(&store, "default", kind, now).await?;
    Ok((store, run, now))
}

async fn seed_reserved_run_in(
    store: &SqliteRuntimeStateStore,
    workspace_id: &str,
    kind: ScheduledAutomationRunKind,
    now: OffsetDateTime,
) -> Result<ScheduledAutomationRun> {
    let goal = store
        .upsert_goal(StewardshipGoal::new(
            StewardshipGoalId(Uuid::new_v4()),
            workspace_id,
            "Claim scheduled run",
            "Claim before action.",
            "schedule",
            now,
        ))
        .await?;
    let follow_up = store
        .upsert_follow_up(FollowUpTask::new(
            FollowUpTaskId(Uuid::new_v4()),
            goal.goal_id.clone(),
            SessionId(Uuid::new_v4()),
            "scheduled action",
            now,
        ))
        .await?;
    let intent = store
        .upsert_schedule_intent(ScheduleIntent::new(
            ScheduleIntentId(Uuid::new_v4()),
            workspace_id,
            Some(goal.goal_id.clone()),
            "",
            "scheduled action",
            ScheduleIntentRecurrence::Daily { hour: 9, minute: 0 },
            "UTC",
            now + Duration::days(1),
            ScheduleIntentTargetAction::ObserveOnly,
            None,
            vec![],
            AutonomyLevel::ObserveOnly,
            "daily action",
            "ALLOW",
            now,
        ))
        .await?;
    let trigger = store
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
    let run = ScheduledAutomationRun {
        scheduled_automation_run_id: run_id.clone(),
        workspace_id: workspace_id.to_owned(),
        goal_id: goal.goal_id,
        follow_up_task_id: follow_up.follow_up_task_id,
        watch_trigger_id: trigger.watch_trigger_id.clone(),
        origin_schedule_intent_id: Some(intent.schedule_intent_id),
        trigger_run_count: 1,
        kind: kind.clone(),
        state: ScheduledAutomationRunState::Pending,
        dedupe_key: format!("WATCH_TRIGGER:{}:RUN:1", trigger.watch_trigger_id.0),
        action_summary: "scheduled action".to_owned(),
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
        watch_trigger_id: trigger.watch_trigger_id,
        expected_run_count: 0,
        occurrence_due_at: now,
        next_due_at: now + Duration::days(1),
        fired_at: now,
        fire_reason: "recurring TIME trigger fired".to_owned(),
        degraded_reason: String::new(),
        reservation: run.clone(),
    };
    assert!(matches!(
        store.reserve_recurring_trigger_occurrence(request).await?,
        RecurringTriggerOccurrenceReservationOutcome::Reserved { .. }
    ));
    Ok(run)
}
fn temp_sqlite_database_url(name: &str) -> String {
    let mut path = std::env::temp_dir();
    path.push(format!("zen-agent-{name}-{}.sqlite3", Uuid::new_v4()));
    format!("sqlite://{}", path.to_string_lossy().replace('\\', "/"))
}
