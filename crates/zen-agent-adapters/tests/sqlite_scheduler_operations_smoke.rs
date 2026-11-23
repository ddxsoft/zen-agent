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
    ScheduledAutomationClaimRequest, ScheduledAutomationLeaseRenewRequest,
    SchedulerMutationRequest, SchedulerOperationsStorePort, SchedulerQueueQuery,
    SchedulerRecoveryPreviewRequest, SessionStorePort, StewardshipStorePort, TaskStorePort,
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
async fn manual_recovery_preserves_native_dead_letter_state() -> Result<()> {
    let store = SqliteRuntimeStateStore::connect("sqlite::memory:").await?;
    let now = datetime!(2026-07-16 03:00:00 UTC);
    let job = seed_job(&store, now, "exhausted claim").await?;
    store
        .claim_due_background_jobs(BackgroundJobClaimRequest {
            lease_ttl: Duration::seconds(1),
            max_attempts: 1,
            ..claim_request("expired-holder", now)
        })
        .await?;
    let now = now + Duration::milliseconds(1500);
    let previews = store
        .preview_stale_scheduler_work(SchedulerRecoveryPreviewRequest {
            kind: None,
            now,
            expires_at: now + Duration::minutes(1),
            limit: 1,
        })
        .await?;
    assert_eq!(
        previews[0].proposed_disposition,
        SchedulerRetryDisposition::DeadLettered
    );
    let result = store
        .apply_stale_scheduler_recovery(&previews[0].preview_token, "expired with no retries", now)
        .await?;
    assert_eq!(result.code, SchedulerOperationResultCode::Applied);
    let native = store
        .get_background_job(&job.background_job_id)
        .await?
        .expect("job");
    assert_eq!(native.lifecycle_state, BackgroundJobLifecycleState::Failed);
    assert_eq!(native.finished_at, Some(now));
    let execution = store
        .get_background_job_execution(&job.background_job_id)
        .await?
        .expect("execution");
    assert_eq!(execution.dead_lettered_at, Some(now));
    assert_eq!(
        execution.last_error_code.as_deref(),
        Some("scheduler.lease.expired")
    );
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
            due_before: now + Duration::seconds(2),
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
        .begin_scheduled_automation_action(claim.claim.clone(), now + Duration::seconds(2))
        .await?;
    let previewed_at = now + Duration::milliseconds(3500);
    assert_ne!(
        store
            .renew_scheduled_automation_lease(ScheduledAutomationLeaseRenewRequest {
                claim: claim.claim,
                now: previewed_at,
                renewed_until: previewed_at + Duration::seconds(1),
            })
            .await?,
        zen_agent_domain::SchedulerMutationOutcome::Applied,
    );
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
    let recovered = applied.observed.expect("review state");
    assert_eq!(
        recovered.execution_state,
        SchedulerExecutionState::RecoveryRequired
    );
    assert_eq!(
        recovered.action_state_code.as_deref(),
        Some("OUTCOME_UNKNOWN")
    );
    assert_eq!(
        recovered.last_error_code.as_deref(),
        Some("scheduler.execution.outcome_unknown")
    );
    Ok(())
}

fn claim_request(holder_id: &str, now: OffsetDateTime) -> BackgroundJobClaimRequest {
    BackgroundJobClaimRequest {
        holder_id: holder_id.to_owned(),
        due_before: now,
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

#[tokio::test]
async fn m3_t33_cross_store_interruption_recovery_and_operational_view_drill() -> Result<()> {
    use sqlx::Row;
    use zen_agent_domain::{MaintenanceJobLifecycleState, MaintenanceJobRecord};
    use zen_agent_ports::{
        BackgroundJobRecoveryRequest, MaintenanceJobStorePort, ScheduledAutomationRecoveryRequest,
    };

    let db_url = temp_sqlite_database_url("m3-t33-cross-store-drill");
    let now = datetime!(2026-07-16 09:00:00 UTC);
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;

    // 1. Seed background_jobs: CLAIMED (expired), EXECUTING (expired), and legacy pseudo-task READY.
    let claimed_job = seed_job(&store, now, "claimed-before-crash").await?;
    let executing_job =
        seed_job(&store, now + Duration::seconds(1), "executing-before-crash").await?;
    let claimed_batch = store
        .claim_due_background_jobs(BackgroundJobClaimRequest {
            limit: 2,
            lease_ttl: Duration::seconds(1),
            ..claim_request("crashed-bg-worker", now + Duration::seconds(1))
        })
        .await?;
    assert_eq!(claimed_batch.len(), 2);
    let exec_claim = claimed_batch
        .iter()
        .find(|item| item.job.background_job_id == executing_job.background_job_id)
        .expect("executing job claim");
    store
        .begin_background_job_execution(exec_claim.claim.clone(), now + Duration::seconds(1))
        .await?;

    // Seed a legacy persisted pseudo-task row (memory archivist threshold evaluation).
    let legacy_session = store
        .create_session(SessionRecord {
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
        })
        .await?;
    let source_task = store
        .create_task(TaskRecord {
            task_id: TaskId(Uuid::new_v4()),
            session_id: legacy_session.session_id.clone(),
            turn_id: "source-turn".to_owned(),
            workspace_id: "default".to_owned(),
            input_text: "source prompt".to_owned(),
            lifecycle_state: TaskLifecycleState::Completed,
            created_at: now - Duration::seconds(1),
            updated_at: now - Duration::seconds(1),
        })
        .await?;
    let legacy_task = store
        .create_task(TaskRecord {
            task_id: TaskId(Uuid::new_v4()),
            session_id: legacy_session.session_id.clone(),
            turn_id: String::new(),
            workspace_id: "default".to_owned(),
            input_text: "memory archivist threshold evaluation".to_owned(),
            lifecycle_state: TaskLifecycleState::Planned,
            created_at: now,
            updated_at: now,
        })
        .await?;
    let legacy_job = store
        .create_background_job(BackgroundJobRecord {
            background_job_id: BackgroundJobId(Uuid::new_v4()),
            task_id: legacy_task.task_id.clone(),
            session_id: legacy_session.session_id.clone(),
            job_type: "memory_deposition.threshold_check".to_owned(),
            payload_json: serde_json::json!({
                "schema_version": "v0.8.5-m3-threshold-check-v1",
                "workspace_id": "default",
                "session_id": legacy_session.session_id.0.to_string(),
            })
            .to_string(),
            due_at: now,
            lifecycle_state: BackgroundJobLifecycleState::Pending,
            output_json: None,
            last_error: None,
            created_at: now,
            updated_at: now,
            started_at: None,
            finished_at: None,
        })
        .await?;

    // 2. Seed scheduled_automation_runs: EXECUTING (expired).
    let automation_run = seed_reserved_run(&store, now, "crashed-automation").await?;
    let auto_claim = store
        .claim_scheduled_automation_runs(ScheduledAutomationClaimRequest {
            workspace_id: Some("default".to_owned()),
            holder_id: "crashed-auto-worker".to_owned(),
            due_before: now,
            now,
            limit: 1,
            max_attempts: 3,
            lease_ttl: Duration::seconds(1),
            execution_timeout: Duration::minutes(1),
        })
        .await?
        .pop()
        .expect("automation claim");
    store
        .begin_scheduled_automation_action(auto_claim.claim, now)
        .await?;

    // 3. Seed maintenance_jobs: RUNNING idempotent backfill (expired) + RUNNING unknown effect (expired).
    let backfill_job = store
        .create_maintenance_job(MaintenanceJobRecord::pending(
            "memory_fts.backfill".to_owned(),
            "{}".to_owned(),
            now,
        ))
        .await?;
    let unknown_maint_job = store
        .create_maintenance_job(MaintenanceJobRecord::pending(
            "fixture.unknown_effect".to_owned(),
            "{}".to_owned(),
            now + Duration::seconds(1),
        ))
        .await?;
    let maint_claims = store
        .claim_due_maintenance_jobs(
            now + Duration::seconds(1),
            "crashed-maint-worker",
            Duration::seconds(1),
            10,
        )
        .await?;
    assert_eq!(maint_claims.len(), 2);

    // Simulate process interruption by dropping the store and reopening from disk.
    drop(store);
    let reopened = SqliteRuntimeStateStore::connect(&db_url).await?;
    assert_eq!(
        reopened
            .get_latest_task_for_session(&legacy_session.session_id)
            .await?
            .expect("source task")
            .task_id,
        source_task.task_id,
    );
    assert!(reopened.get_task(&legacy_task.task_id).await?.is_some());
    let after_crash = now + Duration::seconds(10);

    // 4. Verify FK graphs on all 3 tables (evidence against naive single-table merge).
    let pool = sqlx::SqlitePool::connect(&db_url).await?;
    let fk_tables = |table: &'static str| {
        let pool = pool.clone();
        async move {
            let rows = sqlx::query(&format!("PRAGMA foreign_key_list({table})"))
                .fetch_all(&pool)
                .await?;
            let mut targets = rows
                .into_iter()
                .map(|r| r.get::<String, _>("table"))
                .collect::<Vec<_>>();
            targets.sort();
            targets.dedup();
            Ok::<Vec<String>, anyhow::Error>(targets)
        }
    };
    let bg_fks = fk_tables("background_jobs").await?;
    let auto_fks = fk_tables("scheduled_automation_runs").await?;
    let maint_fks = fk_tables("maintenance_jobs").await?;
    assert_eq!(bg_fks, vec!["sessions".to_owned(), "tasks".to_owned()]);
    assert_eq!(
        auto_fks,
        vec![
            "follow_up_tasks".to_owned(),
            "stewardship_goals".to_owned(),
            "watch_triggers".to_owned(),
        ]
    );
    assert!(maint_fks.is_empty());

    // 5. Verify the production operational view after reopening.
    let started = std::time::Instant::now();
    let metrics = reopened.scheduler_queue_metrics(after_crash).await?;
    let metrics_elapsed_us = started.elapsed().as_micros();
    assert_eq!(metrics.due_count, 1); // legacy_job READY
    assert_eq!(metrics.running_count, 3); // claimed_job + executing_job + automation_run
    assert_eq!(metrics.expired_lease_count, 3);

    let queue = reopened
        .list_scheduler_queue(SchedulerQueueQuery {
            kind: None,
            execution_state: None,
            now: after_crash,
            limit: 20,
        })
        .await?;
    // Operational view covers background_jobs + scheduled_automation_runs (4 rows);
    // maintenance_jobs stays verified via native MaintenanceJobStorePort.
    assert_eq!(queue.len(), 4);

    println!(
        "M3-T3.3 DRILL metrics_elapsed_us={} bg_fks={:?} auto_fks={:?} maint_fks={:?}",
        metrics_elapsed_us, bg_fks, auto_fks, maint_fks
    );
    // Grow only completed history while exercising the public query entry points.
    let mut previous = 0_i64;
    for history_per_table in [1_000_i64, 10_000] {
        sqlx::query(
            "WITH RECURSIVE history(n) AS (VALUES(?1) UNION ALL SELECT n+1 FROM history WHERE n<?2)
             INSERT INTO background_jobs (
                 background_job_id, task_id, session_id, job_type, payload_json, due_at,
                 lifecycle_state, created_at, updated_at, execution_state, owner_id, project_id)
             SELECT 'history-bg-' || n, task_id, session_id, job_type, payload_json, due_at,
                    'SUCCEEDED', created_at, updated_at, 'SUCCEEDED', owner_id, project_id
             FROM history CROSS JOIN background_jobs WHERE background_job_id=?3",
        )
        .bind(previous + 1)
        .bind(history_per_table)
        .bind(claimed_job.background_job_id.0.to_string())
        .execute(&pool)
        .await?;
        sqlx::query(
            "WITH RECURSIVE history(n) AS (VALUES(?1) UNION ALL SELECT n+1 FROM history WHERE n<?2)
             INSERT INTO scheduled_automation_runs (
                 scheduled_automation_run_id, workspace_id, goal_id, follow_up_task_id,
                 watch_trigger_id, trigger_run_count, kind, state, dedupe_key, action_summary,
                 autonomy_level, autonomy_decision_kind, scheduler_gate_policy, scheduler_gate_reason,
                 prompt_guard_verdict, created_at, updated_at, action_state, execution_state)
             SELECT 'history-auto-' || n, workspace_id, goal_id, follow_up_task_id,
                    watch_trigger_id, trigger_run_count + n, kind, 'OBSERVED', 'history-auto-' || n,
                    action_summary, autonomy_level, autonomy_decision_kind, scheduler_gate_policy,
                    scheduler_gate_reason, prompt_guard_verdict, created_at, updated_at, 'COMPLETED', 'SUCCEEDED'
             FROM history CROSS JOIN scheduled_automation_runs WHERE scheduled_automation_run_id=?3",
        )
        .bind(previous + 1)
        .bind(history_per_table)
        .bind(automation_run.scheduled_automation_run_id.0.to_string())
        .execute(&pool)
        .await?;
        previous = history_per_table;

        let metric_time = std::time::Instant::now();
        let actual = reopened.scheduler_queue_metrics(after_crash).await?;
        let metric_us = metric_time.elapsed().as_micros();
        assert_eq!(actual.due_count, metrics.due_count);
        assert_eq!(actual.running_count, metrics.running_count);
        assert_eq!(actual.expired_lease_count, metrics.expired_lease_count);

        let mut list_us = [0; 2];
        for (index, state) in [Some(SchedulerExecutionState::Ready), None]
            .into_iter()
            .enumerate()
        {
            let list_time = std::time::Instant::now();
            let page = reopened
                .list_scheduler_queue(SchedulerQueueQuery {
                    kind: None,
                    execution_state: state,
                    now: after_crash,
                    limit: 20,
                })
                .await?;
            list_us[index] = list_time.elapsed().as_micros();
            if state.is_some() {
                assert_eq!(page.len(), 1);
                assert_eq!(
                    page[0].work.work_id,
                    legacy_job.background_job_id.0.to_string()
                );
            } else {
                assert_eq!(page.len(), 20);
            }
        }
        println!(
            "M3-T3.3 history_per_table={history_per_table} metrics_us={metric_us} filtered_list_us={} unfiltered_list_us={}",
            list_us[0], list_us[1],
        );
    }
    pool.close().await;

    // 6. Execute consistent recovery across all 3 stores after reopen.
    let bg_recovery = reopened
        .recover_expired_background_jobs(BackgroundJobRecoveryRequest {
            now: after_crash,
            limit: 10,
        })
        .await?;
    assert_eq!(bg_recovery.retry_scheduled_count, 1);
    assert_eq!(bg_recovery.recovery_required_count, 1);
    assert_eq!(
        reopened
            .get_background_job_execution(&claimed_job.background_job_id)
            .await?
            .expect("claimed job execution")
            .execution_state,
        SchedulerExecutionState::RetryScheduled
    );
    assert_eq!(
        reopened
            .get_background_job_execution(&executing_job.background_job_id)
            .await?
            .expect("executing job execution")
            .execution_state,
        SchedulerExecutionState::RecoveryRequired
    );
    assert_eq!(
        reopened
            .get_background_job_execution(&legacy_job.background_job_id)
            .await?
            .expect("legacy job execution")
            .execution_state,
        SchedulerExecutionState::Ready
    );

    let auto_recovery = reopened
        .recover_expired_scheduled_automation_runs(ScheduledAutomationRecoveryRequest {
            now: after_crash,
            limit: 10,
        })
        .await?;
    assert_eq!(auto_recovery.recovery_required_count, 1);
    assert_eq!(
        reopened
            .get_scheduled_automation_execution(&automation_run.scheduled_automation_run_id)
            .await?
            .expect("automation execution")
            .execution_state,
        SchedulerExecutionState::RecoveryRequired
    );

    let maint_recovery = reopened
        .recover_expired_maintenance_jobs(after_crash, 10)
        .await?;
    assert_eq!(maint_recovery.requeued_count, 1);
    assert_eq!(maint_recovery.recovery_required_count, 1);
    assert_eq!(
        reopened
            .get_maintenance_job(&backfill_job.maintenance_job_id)
            .await?
            .expect("backfill job")
            .lifecycle_state,
        MaintenanceJobLifecycleState::Pending
    );
    assert_eq!(
        reopened
            .get_maintenance_job(&unknown_maint_job.maintenance_job_id)
            .await?
            .expect("unknown maint job")
            .lifecycle_state,
        MaintenanceJobLifecycleState::RecoveryRequired
    );
    Ok(())
}
