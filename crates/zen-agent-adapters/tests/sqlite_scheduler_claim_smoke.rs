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
    BackgroundJobLeaseRenewRequest, BackgroundJobStorePort, SessionStorePort, TaskStorePort,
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
        "CREATE TABLE sessions (session_id TEXT PRIMARY KEY, workspace_id TEXT NOT NULL, lifecycle_state TEXT NOT NULL, created_at TEXT NOT NULL, updated_at TEXT NOT NULL)",
        "CREATE TABLE tasks (task_id TEXT PRIMARY KEY, session_id TEXT NOT NULL, workspace_id TEXT NOT NULL, input_text TEXT NOT NULL, lifecycle_state TEXT NOT NULL, created_at TEXT NOT NULL, updated_at TEXT NOT NULL)",
        "CREATE TABLE background_jobs (background_job_id TEXT PRIMARY KEY, task_id TEXT NOT NULL, session_id TEXT NOT NULL, job_type TEXT NOT NULL, payload_json TEXT NOT NULL, due_at TEXT NOT NULL, lifecycle_state TEXT NOT NULL, output_json TEXT, last_error TEXT, created_at TEXT NOT NULL, updated_at TEXT NOT NULL, started_at TEXT, finished_at TEXT)",
    ];
    for statement in statements {
        sqlx::query(statement).execute(&seed_pool).await?;
    }
    sqlx::query("INSERT INTO sessions VALUES (?1, 'default', 'IDLE', ?2, ?2)")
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
    Ok(())
}

fn claim_request(holder_id: &str, now: OffsetDateTime, limit: usize) -> BackgroundJobClaimRequest {
    BackgroundJobClaimRequest {
        holder_id: holder_id.to_owned(),
        now,
        limit,
        lease_ttl: Duration::seconds(30),
        execution_timeout: Duration::minutes(5),
    }
}

async fn seed_pending_job(
    store: &SqliteRuntimeStateStore,
    now: OffsetDateTime,
) -> Result<BackgroundJobRecord> {
    let session = SessionRecord {
        session_id: SessionId(Uuid::new_v4()),
        workspace_id: "default".to_owned(),
        lifecycle_state: SessionLifecycleState::Idle,
        created_at: now,
        updated_at: now,
    };
    let task = TaskRecord {
        task_id: TaskId(Uuid::new_v4()),
        session_id: session.session_id.clone(),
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
