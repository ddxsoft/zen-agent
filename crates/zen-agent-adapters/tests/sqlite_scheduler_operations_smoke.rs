use anyhow::Result;
use std::path::PathBuf;
use time::{macros::datetime, Duration, OffsetDateTime};
use uuid::Uuid;
use zen_agent_adapters::SqliteRuntimeStateStore;
use zen_agent_domain::{
    AutonomyLevel, BackgroundJobId, BackgroundJobLifecycleState, BackgroundJobRecord, FollowUpTask,
    FollowUpTaskId, ScheduleIntent, ScheduleIntentId, ScheduleIntentRecurrence,
    ScheduleIntentTargetAction, ScheduledAutomationRun, ScheduledAutomationRunId,
    ScheduledAutomationRunKind, ScheduledAutomationRunState, SchedulerExecutionState,
    SchedulerFailureClass, SchedulerOperationResultCode, SchedulerRetryDisposition,
    SchedulerWorkKind, SchedulerWorkRef, SessionId, SessionLifecycleState, SessionRecord,
    StewardshipGoal, StewardshipGoalId, TaskId, TaskLifecycleState, TaskRecord, WatchTrigger,
};
use zen_agent_ports::{
    BackgroundJobClaimRequest, BackgroundJobFailureRequest, BackgroundJobStorePort,
    RecurringTriggerOccurrenceReservationOutcome, RecurringTriggerOccurrenceReservationRequest,
    ScheduledAutomationClaimRequest, SchedulerMutationRequest, SchedulerOperationsStorePort,
    SchedulerQueueQuery, SchedulerRecoveryPreviewRequest, SessionStorePort, StewardshipStorePort,
    TaskStorePort,
};

#[tokio::test]
async fn queue_metrics_and_projection_are_stable_and_private() -> Result<()> {
    let store =
        SqliteRuntimeStateStore::connect(&temp_sqlite_database_url("scheduler-ops-read")).await?;
    let now = datetime!(2026-07-16 01:00:00 UTC);
    let job = seed_job(&store, now, "SECRET_PAYLOAD").await?;

    let metrics = store.scheduler_queue_metrics(now).await?;
    assert_eq!(metrics.due_count, 1);
    assert_eq!(metrics.running_count, 0);
    assert_eq!(metrics.oldest_due_at, Some(now));

    let rows = store
        .list_scheduler_queue(SchedulerQueueQuery {
            kind: None,
            execution_state: None,
            now,
            limit: 100,
        })
        .await?;
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].work.work_id, job.background_job_id.0.to_string());
    assert_eq!(rows[0].execution_state, SchedulerExecutionState::Ready);
    assert!(!format!("{rows:?}").contains("SECRET_PAYLOAD"));

    let inspected = store
        .inspect_scheduler_work(&SchedulerWorkRef::new(
            SchedulerWorkKind::BackgroundJob,
            job.background_job_id.0.to_string(),
        )?)
        .await?
        .expect("scheduler work detail");
    assert_eq!(inspected.updated_at, now);
    assert!(inspected.safe_summary.is_none());
    Ok(())
}

#[tokio::test]
async fn retry_cancel_and_stale_expectation_are_cas_safe() -> Result<()> {
    let db_url = temp_sqlite_database_url("scheduler-ops-mutation");
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let now = datetime!(2026-07-16 02:00:00 UTC);
    let retry_job = seed_job(&store, now, "retry").await?;
    let claim = store
        .claim_due_background_jobs(claim_request("retry-holder", now))
        .await?
        .pop()
        .expect("claim");
    let failed_at = now + Duration::seconds(1);
    store
        .fail_background_job(BackgroundJobFailureRequest {
            claim: claim.claim,
            failed_at,
            error_code: "scheduler.test.retry".to_owned(),
            sanitized_error: "retry".to_owned(),
            failure_class: SchedulerFailureClass::RetryableDependency,
            retry_disposition: SchedulerRetryDisposition::RetryScheduled,
            next_attempt_at: Some(now + Duration::hours(1)),
            recovery_note: None,
        })
        .await?;

    let retried = store
        .retry_scheduler_work(SchedulerMutationRequest {
            work: SchedulerWorkRef::new(
                SchedulerWorkKind::BackgroundJob,
                retry_job.background_job_id.0.to_string(),
            )?,
            expected_state: SchedulerExecutionState::RetryScheduled,
            expected_updated_at: failed_at,
            operator_reason: "incident retry".to_owned(),
            now: now + Duration::seconds(2),
        })
        .await?;
    assert_eq!(retried.code, SchedulerOperationResultCode::Applied);
    assert_eq!(
        retried.observed.expect("retried row").execution_state,
        SchedulerExecutionState::Ready
    );

    let cancel_job = seed_job(&store, now + Duration::seconds(3), "cancel").await?;
    let canceled = store
        .cancel_scheduler_work(SchedulerMutationRequest {
            work: SchedulerWorkRef::new(
                SchedulerWorkKind::BackgroundJob,
                cancel_job.background_job_id.0.to_string(),
            )?,
            expected_state: SchedulerExecutionState::Ready,
            expected_updated_at: cancel_job.updated_at,
            operator_reason: "operator canceled".to_owned(),
            now: now + Duration::seconds(4),
        })
        .await?;
    assert_eq!(canceled.code, SchedulerOperationResultCode::Applied);
    assert_eq!(
        canceled.observed.expect("canceled row").execution_state,
        SchedulerExecutionState::Canceled
    );

    let stale = store
        .cancel_scheduler_work(SchedulerMutationRequest {
            work: SchedulerWorkRef::new(
                SchedulerWorkKind::BackgroundJob,
                retry_job.background_job_id.0.to_string(),
            )?,
            expected_state: SchedulerExecutionState::Ready,
            expected_updated_at: OffsetDateTime::UNIX_EPOCH,
            operator_reason: "stale request".to_owned(),
            now: now + Duration::seconds(5),
        })
        .await?;
    assert_eq!(stale.code, SchedulerOperationResultCode::StaleExpectation);

    assert_eq!(audit_count(&db_url).await?, 3);
    Ok(())
}

#[tokio::test]
async fn stale_recovery_preview_is_expiring_single_use_and_audited() -> Result<()> {
    let db_url = temp_sqlite_database_url("scheduler-ops-recovery");
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let now = datetime!(2026-07-16 03:00:00 UTC);
    seed_job(&store, now, "recover").await?;
    store
        .claim_due_background_jobs(BackgroundJobClaimRequest {
            lease_ttl: Duration::seconds(1),
            ..claim_request("expired-holder", now)
        })
        .await?
        .pop()
        .expect("claim");
    let previewed_at = now + Duration::seconds(2);
    let candidates = store
        .preview_stale_scheduler_work(SchedulerRecoveryPreviewRequest {
            kind: Some(SchedulerWorkKind::BackgroundJob),
            now: previewed_at,
            expires_at: previewed_at + Duration::minutes(5),
            limit: 10,
        })
        .await?;
    assert_eq!(candidates.len(), 1);
    let token = candidates[0].preview_token.clone();

    let applied = store
        .apply_stale_scheduler_recovery(&token, "recover expired claim", previewed_at)
        .await?;
    assert_eq!(applied.code, SchedulerOperationResultCode::Applied);
    assert_eq!(
        applied.observed.expect("recovered row").execution_state,
        SchedulerExecutionState::RetryScheduled
    );
    let repeated = store
        .apply_stale_scheduler_recovery(
            &token,
            "repeat must fail",
            previewed_at + Duration::seconds(1),
        )
        .await?;
    assert_eq!(repeated.code, SchedulerOperationResultCode::PreviewExpired);
    assert_eq!(audit_count(&db_url).await?, 3);
    Ok(())
}

#[tokio::test]
async fn retrying_exhausted_dead_letter_preserves_attempts_and_grants_one_more() -> Result<()> {
    let db_url = temp_sqlite_database_url("scheduler-ops-dead-letter-retry");
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let now = datetime!(2026-07-16 04:00:00 UTC);
    let job = seed_job(&store, now, "dead-letter").await?;
    let pool = sqlx::SqlitePool::connect(&db_url).await?;
    sqlx::query("UPDATE background_jobs SET lifecycle_state='FAILED', execution_state='DEAD_LETTERED', attempt_count=3, max_attempts=3, updated_at=?2 WHERE background_job_id=?1")
        .bind(job.background_job_id.0.to_string())
        .bind("2026-07-16T04:00:01Z")
        .execute(&pool)
        .await?;
    pool.close().await;
    let result = store
        .retry_scheduler_work(SchedulerMutationRequest {
            work: SchedulerWorkRef::new(
                SchedulerWorkKind::BackgroundJob,
                job.background_job_id.0.to_string(),
            )?,
            expected_state: SchedulerExecutionState::DeadLettered,
            expected_updated_at: now + Duration::seconds(1),
            operator_reason: "grant one reviewed attempt".to_owned(),
            now: now + Duration::seconds(2),
        })
        .await?;
    let observed = result.observed.expect("retried dead letter");
    assert_eq!(result.code, SchedulerOperationResultCode::Applied);
    assert_eq!(observed.attempt_count, 3);
    assert_eq!(observed.max_attempts, 4);
    Ok(())
}

#[tokio::test]
async fn executing_unknown_outcome_recovers_to_review_not_retry() -> Result<()> {
    let db_url = temp_sqlite_database_url("scheduler-ops-unknown-outcome");
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let now = datetime!(2026-07-16 05:00:00 UTC);
    seed_job(&store, now, "unknown").await?;
    let claim = store
        .claim_due_background_jobs(BackgroundJobClaimRequest {
            lease_ttl: Duration::seconds(1),
            ..claim_request("unknown-holder", now)
        })
        .await?
        .pop()
        .expect("claim");
    store
        .begin_background_job_execution(claim.claim, now)
        .await?;
    let previewed_at = now + Duration::seconds(2);
    let candidate = store
        .preview_stale_scheduler_work(SchedulerRecoveryPreviewRequest {
            kind: Some(SchedulerWorkKind::BackgroundJob),
            now: previewed_at,
            expires_at: previewed_at + Duration::minutes(5),
            limit: 10,
        })
        .await?
        .pop()
        .expect("unknown outcome preview");
    assert_eq!(
        candidate.proposed_disposition,
        SchedulerRetryDisposition::RecoveryRequired
    );
    let result = store
        .apply_stale_scheduler_recovery(
            &candidate.preview_token,
            "acknowledge unknown outcome",
            previewed_at,
        )
        .await?;
    assert_eq!(result.code, SchedulerOperationResultCode::Applied);
    assert_eq!(
        result.observed.expect("review state").execution_state,
        SchedulerExecutionState::RecoveryRequired
    );
    Ok(())
}

#[tokio::test]
async fn audit_failure_rolls_back_operator_mutation() -> Result<()> {
    let db_url = temp_sqlite_database_url("scheduler-ops-audit-rollback");
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let now = datetime!(2026-07-16 06:00:00 UTC);
    let job = seed_job(&store, now, "rollback").await?;
    let pool = sqlx::SqlitePool::connect(&db_url).await?;
    sqlx::query("CREATE TRIGGER reject_scheduler_audit BEFORE INSERT ON scheduler_operator_audit_events BEGIN SELECT RAISE(ABORT, 'audit unavailable'); END")
        .execute(&pool).await?;
    pool.close().await;
    let error = store
        .cancel_scheduler_work(SchedulerMutationRequest {
            work: SchedulerWorkRef::new(
                SchedulerWorkKind::BackgroundJob,
                job.background_job_id.0.to_string(),
            )?,
            expected_state: SchedulerExecutionState::Ready,
            expected_updated_at: now,
            operator_reason: "must roll back".to_owned(),
            now: now + Duration::seconds(1),
        })
        .await
        .expect_err("audit insert failure must abort mutation");
    assert!(error.to_string().contains("audit unavailable"));
    let observed = store
        .inspect_scheduler_work(&SchedulerWorkRef::new(
            SchedulerWorkKind::BackgroundJob,
            job.background_job_id.0.to_string(),
        )?)
        .await?
        .expect("rolled back work");
    assert_eq!(observed.execution_state, SchedulerExecutionState::Ready);
    Ok(())
}

#[tokio::test]
async fn scheduled_automation_uses_safe_projection_cancel_and_unknown_outcome_review() -> Result<()>
{
    let db_url = temp_sqlite_database_url("scheduler-ops-scheduled");
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let now = datetime!(2026-07-16 07:00:00 UTC);
    let cancel_run = seed_reserved_run(&store, now, "cancel scheduled action").await?;
    let queue = store
        .list_scheduler_queue(SchedulerQueueQuery {
            kind: Some(SchedulerWorkKind::ScheduledAutomation),
            execution_state: Some(SchedulerExecutionState::Ready),
            now,
            limit: 10,
        })
        .await?;
    assert_eq!(queue.len(), 1);
    assert_eq!(
        queue[0].safe_summary.as_deref(),
        Some("cancel scheduled action")
    );
    let canceled = store
        .cancel_scheduler_work(SchedulerMutationRequest {
            work: SchedulerWorkRef::new(
                SchedulerWorkKind::ScheduledAutomation,
                cancel_run.scheduled_automation_run_id.0.to_string(),
            )?,
            expected_state: SchedulerExecutionState::Ready,
            expected_updated_at: now,
            operator_reason: "cancel reviewed automation".to_owned(),
            now: now + Duration::seconds(1),
        })
        .await?;
    let canceled = canceled.observed.expect("canceled automation");
    assert_eq!(canceled.execution_state, SchedulerExecutionState::Canceled);
    assert_eq!(canceled.business_state_code, "BLOCKED");

    let executing_run =
        seed_reserved_run(&store, now + Duration::seconds(2), "unknown action").await?;
    let claim = store
        .claim_scheduled_automation_runs(ScheduledAutomationClaimRequest {
            workspace_id: Some("default".to_owned()),
            holder_id: "scheduled-holder".to_owned(),
            now: now + Duration::seconds(2),
            limit: 1,
            max_attempts: 3,
            lease_ttl: Duration::seconds(1),
            execution_timeout: Duration::minutes(5),
        })
        .await?
        .into_iter()
        .find(|claim| {
            claim.run.scheduled_automation_run_id == executing_run.scheduled_automation_run_id
        })
        .expect("scheduled claim");
    store
        .begin_scheduled_automation_action(claim.claim, now + Duration::seconds(2))
        .await?;
    let previewed_at = now + Duration::seconds(4);
    let candidate = store
        .preview_stale_scheduler_work(SchedulerRecoveryPreviewRequest {
            kind: Some(SchedulerWorkKind::ScheduledAutomation),
            now: previewed_at,
            expires_at: previewed_at + Duration::minutes(5),
            limit: 10,
        })
        .await?
        .pop()
        .expect("scheduled recovery preview");
    assert_eq!(
        candidate.proposed_disposition,
        SchedulerRetryDisposition::RecoveryRequired
    );
    let applied = store
        .apply_stale_scheduler_recovery(
            &candidate.preview_token,
            "review unknown scheduled outcome",
            previewed_at,
        )
        .await?;
    assert_eq!(
        applied.observed.expect("review state").execution_state,
        SchedulerExecutionState::RecoveryRequired
    );
    Ok(())
}

fn claim_request(holder_id: &str, now: OffsetDateTime) -> BackgroundJobClaimRequest {
    BackgroundJobClaimRequest {
        holder_id: holder_id.to_owned(),
        now,
        limit: 1,
        max_attempts: 3,
        lease_ttl: Duration::seconds(30),
        execution_timeout: Duration::minutes(5),
    }
}

async fn seed_job(
    store: &SqliteRuntimeStateStore,
    now: OffsetDateTime,
    payload: &str,
) -> Result<BackgroundJobRecord> {
    let session = SessionRecord {
        owner_id: zen_agent_domain::UserId::local_single_user(),
        project_id: None,
        repository_binding_id: None,
        repository_binding_version: None,
        base_sha: None,
        head_branch: None,
        session_id: SessionId(Uuid::new_v4()),
        workspace_id: "default".to_owned(),
        authorization_root: std::env::temp_dir(),
        working_directory: std::env::temp_dir(),
        lifecycle_state: SessionLifecycleState::Idle,
        created_at: now,
        updated_at: now,
    };
    let task = TaskRecord {
        task_id: TaskId(Uuid::new_v4()),
        session_id: session.session_id.clone(),
        turn_id: String::new(),
        workspace_id: "default".to_owned(),
        input_text: "background:echo".to_owned(),
        lifecycle_state: TaskLifecycleState::Planned,
        created_at: now,
        updated_at: now,
    };
    let job = BackgroundJobRecord {
        background_job_id: BackgroundJobId(Uuid::new_v4()),
        task_id: task.task_id.clone(),
        session_id: session.session_id.clone(),
        job_type: "background:echo".to_owned(),
        payload_json: format!(r#"{{"text":"{payload}"}}"#),
        due_at: now,
        lifecycle_state: BackgroundJobLifecycleState::Pending,
        output_json: None,
        last_error: None,
        created_at: now,
        updated_at: now,
        started_at: None,
        finished_at: None,
    };
    store.create_session(session).await?;
    store.create_task(task).await?;
    store.create_background_job(job.clone()).await?;
    Ok(job)
}

async fn seed_reserved_run(
    store: &SqliteRuntimeStateStore,
    now: OffsetDateTime,
    action_summary: &str,
) -> Result<ScheduledAutomationRun> {
    let goal = store
        .upsert_goal(StewardshipGoal::new(
            StewardshipGoalId(Uuid::new_v4()),
            "default",
            "Scheduler operations",
            "Operate safely.",
            "schedule",
            now,
        ))
        .await?;
    let follow_up = store
        .upsert_follow_up(FollowUpTask::new(
            FollowUpTaskId(Uuid::new_v4()),
            goal.goal_id.clone(),
            SessionId(Uuid::new_v4()),
            action_summary,
            now,
        ))
        .await?;
    let intent = store
        .upsert_schedule_intent(ScheduleIntent::new(
            ScheduleIntentId(Uuid::new_v4()),
            "default",
            Some(goal.goal_id.clone()),
            "",
            action_summary,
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
    let run = ScheduledAutomationRun {
        scheduled_automation_run_id: ScheduledAutomationRunId(Uuid::new_v4()),
        workspace_id: "default".to_owned(),
        goal_id: goal.goal_id,
        follow_up_task_id: follow_up.follow_up_task_id,
        watch_trigger_id: trigger.watch_trigger_id.clone(),
        origin_schedule_intent_id: Some(intent.schedule_intent_id),
        trigger_run_count: 1,
        kind: ScheduledAutomationRunKind::ObserveOnly,
        state: ScheduledAutomationRunState::Pending,
        dedupe_key: format!("WATCH_TRIGGER:{}:RUN:1", trigger.watch_trigger_id.0),
        action_summary: action_summary.to_owned(),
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

async fn audit_count(db_url: &str) -> Result<i64> {
    let pool = sqlx::SqlitePool::connect(db_url).await?;
    let count =
        sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM scheduler_operator_audit_events")
            .fetch_one(&pool)
            .await?;
    pool.close().await;
    Ok(count)
}

fn temp_sqlite_database_url(name: &str) -> String {
    let mut path = std::env::temp_dir();
    path.push(format!("zen-agent-{name}-{}.sqlite3", Uuid::new_v4()));
    sqlite_url_from_path(path)
}

fn sqlite_url_from_path(path: PathBuf) -> String {
    let normalized = path.to_string_lossy().replace('\\', "/");
    format!("sqlite://{normalized}")
}
