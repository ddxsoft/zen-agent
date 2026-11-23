use anyhow::Result;
use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};
use std::path::PathBuf;
use std::str::FromStr;
use time::{macros::datetime, Duration, OffsetDateTime};
use uuid::Uuid;
use zen_agent_adapters::SqliteRuntimeStateStore;
use zen_agent_domain::{
    BackgroundJobId, BackgroundJobLifecycleState, BackgroundJobRecord, SchedulerExecutionState,
    SchedulerFailureClass, SchedulerMutationOutcome, SchedulerRetryDisposition, SessionId,
    SessionLifecycleState, SessionRecord, TaskId, TaskLifecycleState, TaskRecord,
};
use zen_agent_ports::{
    BackgroundJobClaimRequest, BackgroundJobCompletionRequest, BackgroundJobFailureRequest,
    BackgroundJobLeaseRenewRequest, BackgroundJobRecoveryRequest, BackgroundJobRecoverySummary,
    BackgroundJobStorePort, ClaimedBackgroundJob, SessionStorePort, TaskStorePort,
};

#[tokio::test]
async fn legacy_running_without_lease_is_migrated_to_recovery_required() -> Result<()> {
    let db_url = temp_sqlite_database_url("scheduler-legacy-running");
    let options = SqliteConnectOptions::from_str(&db_url)?.create_if_missing(true);
    let seed_pool = SqlitePoolOptions::new().connect_with(options).await?;
    let session_id = Uuid::from_u128(1);
    let task_id = Uuid::from_u128(2);
    let job_id = BackgroundJobId(Uuid::from_u128(3));
    let statements = [
        "CREATE TABLE sessions (session_id TEXT PRIMARY KEY, owner_id TEXT NOT NULL, workspace_id TEXT NOT NULL, lifecycle_state TEXT NOT NULL, created_at TEXT NOT NULL, updated_at TEXT NOT NULL)",
        "CREATE TABLE tasks (task_id TEXT PRIMARY KEY, session_id TEXT NOT NULL, workspace_id TEXT NOT NULL, input_text TEXT NOT NULL, lifecycle_state TEXT NOT NULL, created_at TEXT NOT NULL, updated_at TEXT NOT NULL)",
        "CREATE TABLE background_jobs (background_job_id TEXT PRIMARY KEY, task_id TEXT NOT NULL, session_id TEXT NOT NULL, job_type TEXT NOT NULL, payload_json TEXT NOT NULL, due_at TEXT NOT NULL, lifecycle_state TEXT NOT NULL, output_json TEXT, last_error TEXT, created_at TEXT NOT NULL, updated_at TEXT NOT NULL, started_at TEXT, finished_at TEXT)",
    ];
    for statement in statements {
        sqlx::query(statement).execute(&seed_pool).await?;
    }
    sqlx::query("INSERT INTO sessions VALUES (?1, '00000000-0000-0000-0000-000000000000', 'default', 'IDLE', ?2, ?2)")
        .bind(session_id.to_string())
        .bind("2026-07-15T00:00:00Z")
        .execute(&seed_pool)
        .await?;
    sqlx::query("INSERT INTO tasks VALUES (?1, ?2, 'default', 'background:echo legacy', 'EXECUTING', ?3, ?3)")
        .bind(task_id.to_string())
        .bind(session_id.to_string())
        .bind("2026-07-15T00:00:00Z")
        .execute(&seed_pool)
        .await?;
    sqlx::query("INSERT INTO background_jobs VALUES (?1, ?2, ?3, 'background:echo', '{\"text\":\"legacy\"}', ?4, 'RUNNING', NULL, NULL, ?4, ?4, ?4, NULL)")
        .bind(job_id.0.to_string())
        .bind(task_id.to_string())
        .bind(session_id.to_string())
        .bind("2026-07-15T00:00:00Z")
        .execute(&seed_pool)
        .await?;
    seed_pool.close().await;

    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let execution = store
        .get_background_job_execution(&job_id)
        .await?
        .expect("execution projection");
    assert_eq!(
        execution.execution_state,
        SchedulerExecutionState::RecoveryRequired
    );
    assert_eq!(execution.attempt_count, 0);
    assert_eq!(execution.fencing_token, 0);
    assert_eq!(
        execution.recovery_note.as_deref(),
        Some("scheduler.recovery.legacy_running_without_lease")
    );
    Ok(())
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
async fn atomic_claim_allows_exactly_one_holder() -> Result<()> {
    let db_url = temp_sqlite_database_url("scheduler-atomic-claim");
    let first = SqliteRuntimeStateStore::connect(&db_url).await?;
    let second = SqliteRuntimeStateStore::connect(&db_url).await?;
    let now = datetime!(2026-07-15 01:00:00 UTC);
    let job = seed_pending_job(&first, now).await?;

    let (left, right) = tokio::join!(
        first.claim_due_background_jobs(claim_request("holder-a", now, 1)),
        second.claim_due_background_jobs(claim_request("holder-b", now, 1)),
    );
    let mut claims = left?.into_iter().chain(right?).collect::<Vec<_>>();
    assert_eq!(claims.len(), 1);
    let current = claims.pop().expect("single claim");
    assert_eq!(current.job.background_job_id, job.background_job_id);
    assert_eq!(current.claim.attempt_no, 1);
    assert_eq!(current.claim.fencing_token, 1);
    assert_eq!(current.execution.attempt_count, 1);
    assert_eq!(current.execution.fencing_token, 1);
    Ok(())
}

#[tokio::test]
async fn expired_at_a_whole_second_cannot_renew_at_a_fractional_second() -> Result<()> {
    let db_url = temp_sqlite_database_url("scheduler-expiry-precision");
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let now = datetime!(2026-07-16 09:00:00 UTC);
    let job = seed_pending_job(&store, now).await?;
    let claim = claim_with_ttl(&store, "worker", now, 1).await?;
    let expired = now + Duration::milliseconds(1500);
    assert_ne!(
        store
            .renew_background_job_lease(BackgroundJobLeaseRenewRequest {
                claim: claim.claim,
                now: expired,
                renewed_until: expired + Duration::seconds(30),
            })
            .await?,
        SchedulerMutationOutcome::Applied
    );
    // Pre-fix writers stored the same instant using a variable-precision UTC timestamp.
    let pool = sqlx::SqlitePool::connect(&db_url).await?;
    sqlx::query("UPDATE background_jobs SET lease_expires_at=?1 WHERE background_job_id=?2")
        .bind("2026-07-16T09:00:01Z")
        .bind(job.background_job_id.0.to_string())
        .execute(&pool)
        .await?;
    pool.close().await;
    drop(store);
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let recovered = store
        .recover_expired_background_jobs(BackgroundJobRecoveryRequest {
            now: expired,
            limit: 1,
        })
        .await?;
    assert_eq!(recovered.retry_scheduled_count, 1);
    assert_eq!(
        execution_state(&store, &job.background_job_id).await?,
        SchedulerExecutionState::RetryScheduled
    );
    Ok(())
}

#[tokio::test]
async fn stale_fence_is_rejected_and_current_claim_completion_succeeds() -> Result<()> {
    let store = SqliteRuntimeStateStore::connect(&temp_sqlite_database_url(
        "scheduler-stale-fence-completion",
    ))
    .await?;
    let now = datetime!(2026-07-15 02:00:00 UTC);
    let job = seed_pending_job(&store, now).await?;
    let current = store
        .claim_due_background_jobs(claim_request("holder-a", now, 1))
        .await?
        .pop()
        .expect("claim");
    let mut stale = current.claim.clone();
    stale.fencing_token += 1;

    assert_eq!(
        store
            .begin_background_job_execution(stale.clone(), now)
            .await?,
        SchedulerMutationOutcome::StaleFence
    );
    assert_eq!(
        store
            .renew_background_job_lease(BackgroundJobLeaseRenewRequest {
                claim: stale.clone(),
                now,
                renewed_until: now + Duration::seconds(20),
            })
            .await?,
        SchedulerMutationOutcome::StaleFence
    );
    assert_eq!(
        store
            .complete_background_job(BackgroundJobCompletionRequest {
                claim: stale.clone(),
                completed_at: now,
                output_json: "{}".to_owned(),
            })
            .await?,
        SchedulerMutationOutcome::StaleFence
    );
    assert_eq!(
        store
            .fail_background_job(BackgroundJobFailureRequest {
                claim: stale,
                failed_at: now,
                error_code: "scheduler.test.stale".to_owned(),
                sanitized_error: "stale".to_owned(),
                failure_class: SchedulerFailureClass::PermanentInput,
                retry_disposition: SchedulerRetryDisposition::DeadLettered,
                next_attempt_at: None,
                recovery_note: None,
            })
            .await?,
        SchedulerMutationOutcome::StaleFence
    );

    assert_eq!(
        store
            .begin_background_job_execution(current.claim.clone(), now)
            .await?,
        SchedulerMutationOutcome::Applied
    );
    assert_eq!(
        store
            .renew_background_job_lease(BackgroundJobLeaseRenewRequest {
                claim: current.claim.clone(),
                now,
                renewed_until: now + Duration::minutes(6),
            })
            .await?,
        SchedulerMutationOutcome::InvalidState
    );
    assert_eq!(
        store
            .renew_background_job_lease(BackgroundJobLeaseRenewRequest {
                claim: current.claim.clone(),
                now,
                renewed_until: now + Duration::seconds(20),
            })
            .await?,
        SchedulerMutationOutcome::Applied
    );
    assert_eq!(
        store
            .complete_background_job(BackgroundJobCompletionRequest {
                claim: current.claim,
                completed_at: now + Duration::seconds(1),
                output_json: r#"{"ok":true}"#.to_owned(),
            })
            .await?,
        SchedulerMutationOutcome::Applied
    );
    assert_eq!(
        store
            .get_background_job_execution(&job.background_job_id)
            .await?
            .expect("execution")
            .execution_state,
        SchedulerExecutionState::Succeeded
    );
    assert_eq!(
        store
            .get_background_job(&job.background_job_id)
            .await?
            .expect("job")
            .lifecycle_state,
        BackgroundJobLifecycleState::Succeeded
    );
    Ok(())
}

#[tokio::test]
async fn claim_request_validation_rejects_invalid_bounds() -> Result<()> {
    let store =
        SqliteRuntimeStateStore::connect(&temp_sqlite_database_url("scheduler-claim-validation"))
            .await?;
    let now = datetime!(2026-07-15 03:00:00 UTC);
    seed_pending_job(&store, now).await?;

    assert!(store
        .claim_due_background_jobs(claim_request("   ", now, 1))
        .await
        .is_err());
    assert!(store
        .claim_due_background_jobs(claim_request("holder-a", now, 0))
        .await
        .is_err());
    let mut zero_lease = claim_request("holder-a", now, 1);
    zero_lease.lease_ttl = Duration::ZERO;
    assert!(store.claim_due_background_jobs(zero_lease).await.is_err());
    let mut zero_timeout = claim_request("holder-a", now, 1);
    zero_timeout.execution_timeout = Duration::ZERO;
    assert!(store.claim_due_background_jobs(zero_timeout).await.is_err());
    let mut zero_attempts = claim_request("holder-a", now, 1);
    zero_attempts.max_attempts = 0;
    assert!(store
        .claim_due_background_jobs(zero_attempts)
        .await
        .is_err());
    Ok(())
}

#[tokio::test]
async fn configured_attempt_budget_is_frozen_on_first_claim() -> Result<()> {
    let store = SqliteRuntimeStateStore::connect(&temp_sqlite_database_url(
        "scheduler-claim-attempt-budget",
    ))
    .await?;
    let now = datetime!(2026-07-15 03:30:00 UTC);
    seed_pending_job(&store, now).await?;

    let mut first_request = claim_request("holder-a", now, 1);
    first_request.max_attempts = 5;
    let first = store
        .claim_due_background_jobs(first_request)
        .await?
        .pop()
        .expect("first claim");
    assert_eq!(first.execution.max_attempts, 5);
    fail_for_retry(&store, first, now, now + Duration::seconds(1), "retry").await?;

    let mut second_request = claim_request("holder-b", now + Duration::seconds(1), 1);
    second_request.max_attempts = 2;
    let second = store
        .claim_due_background_jobs(second_request)
        .await?
        .pop()
        .expect("second claim");
    assert_eq!(second.execution.max_attempts, 5);
    Ok(())
}

fn claim_request(holder_id: &str, now: OffsetDateTime, limit: usize) -> BackgroundJobClaimRequest {
    BackgroundJobClaimRequest {
        holder_id: holder_id.to_owned(),
        due_before: now,
        now,
        limit,
        max_attempts: 3,
        lease_ttl: Duration::seconds(30),
        execution_timeout: Duration::minutes(5),
    }
}

async fn seed_pending_job(
    store: &SqliteRuntimeStateStore,
    now: OffsetDateTime,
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
        input_text: "background:echo hello".to_owned(),
        lifecycle_state: TaskLifecycleState::Planned,
        created_at: now,
        updated_at: now,
    };
    let job = BackgroundJobRecord {
        background_job_id: BackgroundJobId(Uuid::new_v4()),
        task_id: task.task_id.clone(),
        session_id: session.session_id.clone(),
        job_type: "background:echo".to_owned(),
        payload_json: r#"{"text":"hello"}"#.to_owned(),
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

#[tokio::test]
async fn recovery_matrix_handles_expired_and_active_leases() -> Result<()> {
    let store =
        SqliteRuntimeStateStore::connect(&temp_sqlite_database_url("scheduler-recovery-matrix"))
            .await?;
    let now = datetime!(2026-07-15 04:00:00 UTC);

    let expired_claimed_job = seed_pending_job(&store, now).await?;
    let expired_claimed = claim_with_ttl(&store, "expired-claimed", now, 1).await?;
    assert_eq!(
        expired_claimed.job.background_job_id,
        expired_claimed_job.background_job_id
    );

    let expired_executing_job = seed_pending_job(&store, now + Duration::seconds(1)).await?;
    let expired_executing =
        claim_with_ttl(&store, "expired-executing", now + Duration::seconds(1), 1).await?;
    assert_eq!(
        expired_executing.job.background_job_id,
        expired_executing_job.background_job_id
    );
    assert_eq!(
        store
            .begin_background_job_execution(
                expired_executing.claim.clone(),
                now + Duration::seconds(1),
            )
            .await?,
        SchedulerMutationOutcome::Applied
    );

    let active_claimed_job = seed_pending_job(&store, now + Duration::seconds(2)).await?;
    let active_claimed = store
        .claim_due_background_jobs(claim_request(
            "active-claimed",
            now + Duration::seconds(2),
            1,
        ))
        .await?
        .pop()
        .expect("active claimed");
    assert_eq!(
        active_claimed.job.background_job_id,
        active_claimed_job.background_job_id
    );

    let active_executing_job = seed_pending_job(&store, now + Duration::seconds(3)).await?;
    let active_executing = store
        .claim_due_background_jobs(claim_request(
            "active-executing",
            now + Duration::seconds(3),
            1,
        ))
        .await?
        .pop()
        .expect("active executing");
    assert_eq!(
        active_executing.job.background_job_id,
        active_executing_job.background_job_id
    );
    assert_eq!(
        store
            .begin_background_job_execution(
                active_executing.claim.clone(),
                now + Duration::seconds(3),
            )
            .await?,
        SchedulerMutationOutcome::Applied
    );

    let summary = store
        .recover_expired_background_jobs(BackgroundJobRecoveryRequest {
            now: now + Duration::seconds(3),
            limit: 10,
        })
        .await?;
    assert_eq!(summary.retry_scheduled_count, 1);
    assert_eq!(summary.recovery_required_count, 1);
    assert_eq!(summary.dead_lettered_count, 0);
    assert_eq!(
        execution_state(&store, &expired_claimed_job.background_job_id).await?,
        SchedulerExecutionState::RetryScheduled
    );
    let unknown = store
        .get_background_job_execution(&expired_executing_job.background_job_id)
        .await?
        .expect("expired executing projection");
    assert_eq!(
        unknown.execution_state,
        SchedulerExecutionState::RecoveryRequired
    );
    assert_eq!(
        unknown.failure_class,
        Some(SchedulerFailureClass::OutcomeUnknown)
    );
    assert_eq!(
        execution_state(&store, &active_claimed_job.background_job_id).await?,
        SchedulerExecutionState::Claimed
    );
    assert_eq!(
        execution_state(&store, &active_executing_job.background_job_id).await?,
        SchedulerExecutionState::Executing
    );
    Ok(())
}

#[tokio::test]
async fn recovery_is_idempotent_across_reopen() -> Result<()> {
    let db_url = temp_sqlite_database_url("scheduler-recovery-reopen");
    let now = datetime!(2026-07-15 05:00:00 UTC);
    let first = SqliteRuntimeStateStore::connect(&db_url).await?;
    let job = seed_pending_job(&first, now).await?;
    claim_with_ttl(&first, "reopen-holder", now, 1).await?;
    drop(first);

    let reopened = SqliteRuntimeStateStore::connect(&db_url).await?;
    let request = BackgroundJobRecoveryRequest {
        now: now + Duration::seconds(2),
        limit: 10,
    };
    assert_eq!(
        reopened
            .recover_expired_background_jobs(request.clone())
            .await?,
        BackgroundJobRecoverySummary {
            retry_scheduled_count: 1,
            recovery_required_count: 0,
            dead_lettered_count: 0,
        }
    );
    assert_eq!(
        reopened.recover_expired_background_jobs(request).await?,
        BackgroundJobRecoverySummary::default()
    );
    assert_eq!(
        execution_state(&reopened, &job.background_job_id).await?,
        SchedulerExecutionState::RetryScheduled
    );
    Ok(())
}

#[tokio::test]
async fn recovery_dead_letters_expired_exhausted_claim() -> Result<()> {
    let store =
        SqliteRuntimeStateStore::connect(&temp_sqlite_database_url("scheduler-recovery-exhausted"))
            .await?;
    let now = datetime!(2026-07-15 06:00:00 UTC);
    let job = seed_pending_job(&store, now).await?;
    let first = store
        .claim_due_background_jobs(claim_request("exhausted", now, 1))
        .await?
        .pop()
        .expect("first claim");
    fail_for_retry(&store, first, now, now + Duration::seconds(1), "first").await?;
    let second = store
        .claim_due_background_jobs(claim_request("exhausted", now + Duration::seconds(1), 1))
        .await?
        .pop()
        .expect("second claim");
    fail_for_retry(
        &store,
        second,
        now + Duration::seconds(1),
        now + Duration::seconds(2),
        "second",
    )
    .await?;
    let third = claim_with_ttl(&store, "exhausted", now + Duration::seconds(2), 1).await?;
    assert_eq!(third.claim.attempt_no, 3);

    let summary = store
        .recover_expired_background_jobs(BackgroundJobRecoveryRequest {
            now: now + Duration::seconds(4),
            limit: 10,
        })
        .await?;
    assert_eq!(summary.dead_lettered_count, 1);
    let execution = store
        .get_background_job_execution(&job.background_job_id)
        .await?
        .expect("exhausted execution");
    assert_eq!(
        execution.execution_state,
        SchedulerExecutionState::DeadLettered
    );
    assert_eq!(execution.attempt_count, 3);
    assert_eq!(
        execution.last_error_code.as_deref(),
        Some("scheduler.lease.expired")
    );
    Ok(())
}

#[tokio::test]
async fn retry_exhaustion_preserves_terminal_error() -> Result<()> {
    let store =
        SqliteRuntimeStateStore::connect(&temp_sqlite_database_url("scheduler-retry-exhaustion"))
            .await?;
    let now = datetime!(2026-07-15 07:00:00 UTC);
    let job = seed_pending_job(&store, now).await?;
    let first = store
        .claim_due_background_jobs(claim_request("retry-holder", now, 1))
        .await?
        .pop()
        .expect("first claim");
    fail_for_retry(&store, first, now, now + Duration::seconds(1), "first").await?;
    let second = store
        .claim_due_background_jobs(claim_request("retry-holder", now + Duration::seconds(1), 1))
        .await?
        .pop()
        .expect("second claim");
    fail_for_retry(
        &store,
        second,
        now + Duration::seconds(1),
        now + Duration::seconds(2),
        "second",
    )
    .await?;
    let third = store
        .claim_due_background_jobs(claim_request("retry-holder", now + Duration::seconds(2), 1))
        .await?
        .pop()
        .expect("third claim");
    assert_eq!(third.claim.attempt_no, 3);
    assert_eq!(
        store
            .fail_background_job(BackgroundJobFailureRequest {
                claim: third.claim,
                failed_at: now + Duration::seconds(2),
                error_code: "scheduler.test.third".to_owned(),
                sanitized_error: "third terminal failure".to_owned(),
                failure_class: SchedulerFailureClass::PermanentInput,
                retry_disposition: SchedulerRetryDisposition::DeadLettered,
                next_attempt_at: None,
                recovery_note: None,
            })
            .await?,
        SchedulerMutationOutcome::Applied
    );
    let execution = store
        .get_background_job_execution(&job.background_job_id)
        .await?
        .expect("terminal execution");
    assert_eq!(
        execution.execution_state,
        SchedulerExecutionState::DeadLettered
    );
    assert_eq!(execution.attempt_count, 3);
    assert_eq!(
        execution.last_error_code.as_deref(),
        Some("scheduler.test.third")
    );
    Ok(())
}

async fn claim_with_ttl(
    store: &SqliteRuntimeStateStore,
    holder: &str,
    now: OffsetDateTime,
    lease_seconds: i64,
) -> Result<ClaimedBackgroundJob> {
    let mut request = claim_request(holder, now, 1);
    request.lease_ttl = Duration::seconds(lease_seconds);
    Ok(store
        .claim_due_background_jobs(request)
        .await?
        .pop()
        .expect("claim"))
}

async fn fail_for_retry(
    store: &SqliteRuntimeStateStore,
    claimed: ClaimedBackgroundJob,
    failed_at: OffsetDateTime,
    next_attempt_at: OffsetDateTime,
    code: &str,
) -> Result<()> {
    assert_eq!(
        store
            .fail_background_job(BackgroundJobFailureRequest {
                claim: claimed.claim,
                failed_at,
                error_code: format!("scheduler.test.{code}"),
                sanitized_error: code.to_owned(),
                failure_class: SchedulerFailureClass::RetryableDependency,
                retry_disposition: SchedulerRetryDisposition::RetryScheduled,
                next_attempt_at: Some(next_attempt_at),
                recovery_note: None,
            })
            .await?,
        SchedulerMutationOutcome::Applied
    );
    Ok(())
}

async fn execution_state(
    store: &SqliteRuntimeStateStore,
    job_id: &BackgroundJobId,
) -> Result<SchedulerExecutionState> {
    Ok(store
        .get_background_job_execution(job_id)
        .await?
        .expect("execution projection")
        .execution_state)
}
