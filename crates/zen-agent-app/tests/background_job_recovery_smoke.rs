use anyhow::Result;
use time::{Duration, OffsetDateTime};
use uuid::Uuid;
use zen_agent_adapters::SqliteRuntimeStateStore;
use zen_agent_app::{
    SchedulerRetryConfig, SchedulerRuntimeConfig, SchedulerWorkerConfig, SchedulerWorkerKind,
};
use zen_agent_domain::{
    BackgroundJobId, BackgroundJobLifecycleState, SchedulerExecutionState, SchedulerMutationOutcome,
};
use zen_agent_ports::{
    BackgroundJobClaimRequest, BackgroundJobCompletionRequest, BackgroundJobRecoveryRequest,
    BackgroundJobStorePort,
};

#[tokio::test]
async fn configured_runner_honors_batch_limit_and_attempt_budget() -> Result<()> {
    let db_url = temp_sqlite_database_url("app-configured-runner");
    let app = build_app(&db_url).await?;
    let started = app.session().start_session().await?;
    for index in 0..3 {
        app.session()
            .submit_prompt(
                started.session_id.clone(),
                format!("background:echo configured {index}"),
            )
            .await?;
    }
    let worker = SchedulerWorkerConfig {
        enabled: true,
        interval: std::time::Duration::from_millis(100),
        batch_limit: 2,
        max_concurrency: 1,
        lease_ttl: Duration::seconds(30),
        execution_timeout: Duration::minutes(5),
    };
    let runtime = SchedulerRuntimeConfig {
        maintenance: SchedulerRuntimeConfig::manual_background_defaults().maintenance,
        enabled: true,
        holder_id: "configured-test".to_owned(),
        shutdown_grace: std::time::Duration::from_secs(5),
        background_jobs: worker.clone(),
        stewardship_enabled: false,
        stewardship_triggers: worker.clone(),
        scheduled_automations: worker,
        retry: SchedulerRetryConfig {
            max_attempts: 5,
            base_delay: Duration::seconds(2),
            max_delay: Duration::seconds(20),
        },
    };
    let now = OffsetDateTime::now_utc() + Duration::seconds(1);
    let first = app
        .run_scheduler_worker_once(SchedulerWorkerKind::BackgroundJob, &runtime, now)
        .await?;
    assert_eq!(first.claimed_count, 2);
    let second = app
        .run_scheduler_worker_once(SchedulerWorkerKind::BackgroundJob, &runtime, now)
        .await?;
    assert_eq!(second.claimed_count, 1);
    Ok(())
}

#[tokio::test]
async fn delayed_tick_gives_each_claim_a_fresh_lease_without_moving_the_due_cutoff() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let url = format!("sqlite://{}", dir.path().join("state.db").display()).replace('\\', "/");
    let app = build_app(&url).await?;
    let session = app.session().start_session().await?;
    let mut tasks = Vec::new();
    for index in 0..3 {
        tasks.push(
            app.session()
                .submit_prompt(
                    session.session_id.clone(),
                    format!("background:echo {index}"),
                )
                .await?,
        );
    }

    let cutoff = OffsetDateTime::now_utc() - Duration::minutes(2);
    let pool = sqlx::SqlitePool::connect(&url).await?;
    for task in &tasks[..2] {
        sqlx::query("UPDATE background_jobs SET due_at=?1 WHERE task_id=?2")
            .bind("2020-01-01T00:00:00Z")
            .bind(&task.task_id)
            .execute(&pool)
            .await?;
    }

    let mut runtime = SchedulerRuntimeConfig::manual_background_defaults();
    runtime.background_jobs.batch_limit = 3;
    runtime.background_jobs.max_concurrency = 1;
    let summary = app
        .run_scheduler_worker_once(SchedulerWorkerKind::BackgroundJob, &runtime, cutoff)
        .await?;
    assert_eq!(summary.claimed_count, 2);
    assert_eq!(summary.stale_fence_count, 0);
    for (task, expected) in tasks.into_iter().zip(["SUCCEEDED", "SUCCEEDED", "PENDING"]) {
        let jobs = app.task().list_task_background_jobs(task.task_id).await?;
        assert_eq!(jobs[0].lifecycle_state, expected);
    }
    Ok(())
}

#[tokio::test]
async fn two_runtimes_share_database_and_execute_one_job_once() -> Result<()> {
    let db_url = temp_sqlite_database_url("app-two-runtimes");
    let first = build_app(&db_url).await?;
    let started = first.session().start_session().await?;
    let submitted = first
        .session()
        .submit_prompt(
            started.session_id,
            "background:echo exactly once".to_owned(),
        )
        .await?;
    let second = build_app(&db_url).await?;
    let now = OffsetDateTime::now_utc() + Duration::seconds(1);

    let first_task = first.task();
    let second_task = second.task();
    let (left, right) = tokio::join!(
        first_task.run_due_background_jobs_once(now),
        second_task.run_due_background_jobs_once(now),
    );
    let left = left?;
    let right = right?;
    assert_eq!(left.executed_job_count + right.executed_job_count, 1);
    assert_eq!(left.claimed_job_count + right.claimed_job_count, 1);
    let jobs = first
        .task()
        .list_task_background_jobs(submitted.task_id)
        .await?;
    assert_eq!(jobs.len(), 1);
    assert_eq!(jobs[0].lifecycle_state, "SUCCEEDED");
    Ok(())
}

#[tokio::test]
async fn expired_claim_is_recovered_after_reopen() -> Result<()> {
    let db_url = temp_sqlite_database_url("app-expired-claim");
    let app = build_app(&db_url).await?;
    let started = app.session().start_session().await?;
    let submitted = app
        .session()
        .submit_prompt(started.session_id, "background:echo recover me".to_owned())
        .await?;
    let job_id = BackgroundJobId(Uuid::parse_str(
        submitted
            .background_job_id
            .as_deref()
            .expect("background job id"),
    )?);
    let claim_time = OffsetDateTime::now_utc() + Duration::seconds(1);
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let first_claim = store
        .claim_due_background_jobs(short_claim("holder-before-reopen", claim_time))
        .await?
        .pop()
        .expect("first claim");
    assert_eq!(first_claim.claim.attempt_no, 1);
    drop(store);
    drop(app);

    let reopened = build_app(&db_url).await?;
    let tick = reopened
        .task()
        .run_due_background_jobs_once(claim_time + Duration::seconds(2))
        .await?;
    assert_eq!(tick.retry_scheduled_count, 1);
    assert_eq!(tick.executed_job_count, 1);
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let execution = store
        .get_background_job_execution(&job_id)
        .await?
        .expect("execution");
    assert_eq!(execution.attempt_count, 2);
    assert_eq!(
        execution.execution_state,
        SchedulerExecutionState::Succeeded
    );
    Ok(())
}

#[tokio::test]
async fn expired_executing_job_requires_recovery_and_is_not_replayed() -> Result<()> {
    let db_url = temp_sqlite_database_url("app-expired-executing");
    let app = build_app(&db_url).await?;
    let started = app.session().start_session().await?;
    let submitted = app
        .session()
        .submit_prompt(started.session_id, "background:echo unknown".to_owned())
        .await?;
    let job_id = BackgroundJobId(Uuid::parse_str(
        submitted
            .background_job_id
            .as_deref()
            .expect("background job id"),
    )?);
    let claim_time = OffsetDateTime::now_utc() + Duration::seconds(1);
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let claimed = store
        .claim_due_background_jobs(short_claim("executing-before-reopen", claim_time))
        .await?
        .pop()
        .expect("claim");
    assert_eq!(
        store
            .begin_background_job_execution(claimed.claim, claim_time)
            .await?,
        SchedulerMutationOutcome::Applied
    );
    drop(store);
    drop(app);

    let reopened = build_app(&db_url).await?;
    let tick = reopened
        .task()
        .run_due_background_jobs_once(claim_time + Duration::seconds(2))
        .await?;
    assert_eq!(tick.recovery_required_count, 1);
    assert_eq!(tick.executed_job_count, 0);
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    assert_eq!(
        store
            .get_background_job_execution(&job_id)
            .await?
            .expect("execution")
            .execution_state,
        SchedulerExecutionState::RecoveryRequired
    );
    Ok(())
}

#[tokio::test]
async fn permanent_failure_does_not_abort_later_job() -> Result<()> {
    let db_url = temp_sqlite_database_url("app-batch-isolation");
    let app = build_app(&db_url).await?;
    let started = app.session().start_session().await?;
    let failed = app
        .session()
        .submit_prompt(
            started.session_id.clone(),
            "background:unsupported first".to_owned(),
        )
        .await?;
    let succeeded = app
        .session()
        .submit_prompt(
            started.session_id,
            "background:echo later still runs".to_owned(),
        )
        .await?;

    let tick = app
        .task()
        .run_due_background_jobs_once(OffsetDateTime::now_utc() + Duration::seconds(1))
        .await?;
    assert_eq!(tick.executed_job_count, 2);
    assert_eq!(tick.failed_job_count, 1);
    assert_eq!(tick.dead_lettered_count, 1);
    let failed_jobs = app.task().list_task_background_jobs(failed.task_id).await?;
    let succeeded_jobs = app
        .task()
        .list_task_background_jobs(succeeded.task_id)
        .await?;
    assert_eq!(failed_jobs[0].lifecycle_state, "FAILED");
    assert_eq!(succeeded_jobs[0].lifecycle_state, "SUCCEEDED");
    Ok(())
}

#[tokio::test]
async fn stale_fence_cannot_report_success() -> Result<()> {
    let db_url = temp_sqlite_database_url("app-stale-fence");
    let app = build_app(&db_url).await?;
    let started = app.session().start_session().await?;
    let submitted = app
        .session()
        .submit_prompt(started.session_id, "background:echo fenced".to_owned())
        .await?;
    let job_id = BackgroundJobId(Uuid::parse_str(
        submitted
            .background_job_id
            .as_deref()
            .expect("background job id"),
    )?);
    let now = OffsetDateTime::now_utc() + Duration::seconds(1);
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let first = store
        .claim_due_background_jobs(short_claim("first-holder", now))
        .await?
        .pop()
        .expect("first claim");
    store
        .recover_expired_background_jobs(BackgroundJobRecoveryRequest {
            now: now + Duration::seconds(2),
            limit: 1,
        })
        .await?;
    let second = store
        .claim_due_background_jobs(claim_request("second-holder", now + Duration::seconds(2)))
        .await?
        .pop()
        .expect("second claim");
    assert_eq!(second.claim.attempt_no, 2);
    assert_eq!(
        store
            .complete_background_job(BackgroundJobCompletionRequest {
                claim: first.claim,
                completed_at: now + Duration::seconds(2),
                output_json: "{}".to_owned(),
            })
            .await?,
        SchedulerMutationOutcome::StaleFence
    );
    assert_eq!(
        store
            .begin_background_job_execution(second.claim.clone(), now + Duration::seconds(2))
            .await?,
        SchedulerMutationOutcome::Applied
    );
    assert_eq!(
        store
            .complete_background_job(BackgroundJobCompletionRequest {
                claim: second.claim,
                completed_at: now + Duration::seconds(3),
                output_json: r#"{"ok":true}"#.to_owned(),
            })
            .await?,
        SchedulerMutationOutcome::Applied
    );
    assert_eq!(
        store
            .get_background_job(&job_id)
            .await?
            .expect("job")
            .lifecycle_state,
        BackgroundJobLifecycleState::Succeeded
    );
    Ok(())
}

async fn build_app(database_url: &str) -> Result<zen_agent_app::ZenAgentApp> {
    zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_database_url(database_url)
        .build_app()
        .await
}

#[tokio::test]
async fn recovery_fences_task_completion_and_assistant_event() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let url = format!("sqlite://{}", dir.path().join("state.db").display()).replace('\\', "/");
    let app = build_app(&url).await?;
    let session = app.session().start_session().await?;
    let task = app
        .session()
        .submit_prompt(
            session.session_id.clone(),
            "background:echo synthetic".into(),
        )
        .await?;
    let pool = sqlx::SqlitePool::connect(&url).await?;
    sqlx::query(
        r#"
        CREATE TRIGGER recover_after_background_start AFTER INSERT ON runtime_events
        WHEN NEW.event_kind='BackgroundJobStarted'
        BEGIN
            UPDATE background_jobs SET execution_state='RECOVERY_REQUIRED',
                claimed_by=NULL, lease_expires_at=NULL, execution_timeout_at=NULL
            WHERE background_job_id=json_extract(NEW.payload_json,'$.background_job_id')
              AND execution_state='EXECUTING';
        END;
    "#,
    )
    .execute(&pool)
    .await?;
    let tick = app
        .task()
        .run_due_background_jobs_once(OffsetDateTime::now_utc() + Duration::seconds(1))
        .await?;
    assert_eq!(tick.stale_fence_count, 1);
    let observed = app.task().get_task(task.task_id).await?.expect("task");
    assert_ne!(observed.lifecycle_state, "COMPLETED");
    let events = app
        .session()
        .list_runtime_events_after(session.session_id, 0)
        .await?;
    assert!(!events
        .iter()
        .any(|event| event.event_kind == "AssistantTurnCompleted"));
    Ok(())
}

#[tokio::test]
async fn completion_audit_failure_rolls_back_task_job_and_assistant_event() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let url = format!("sqlite://{}", dir.path().join("state.db").display()).replace('\\', "/");
    let app = build_app(&url).await?;
    let session = app.session().start_session().await?;
    let task = app
        .session()
        .submit_prompt(
            session.session_id.clone(),
            "background:echo synthetic".into(),
        )
        .await?;
    let pool = sqlx::SqlitePool::connect(&url).await?;
    sqlx::query(
        r#"
        CREATE TRIGGER reject_completion_audit BEFORE INSERT ON runtime_events
        WHEN NEW.event_kind='BackgroundJobCompleted'
        BEGIN SELECT RAISE(ABORT, 'completion audit unavailable'); END
    "#,
    )
    .execute(&pool)
    .await?;

    let tick = app
        .task()
        .run_due_background_jobs_once(OffsetDateTime::now_utc() + Duration::seconds(1))
        .await?;
    assert_eq!(tick.failed_job_count, 1);
    let observed = app
        .task()
        .get_task(task.task_id.clone())
        .await?
        .expect("task");
    assert_eq!(observed.lifecycle_state, "EXECUTING");
    assert_eq!(
        app.task().list_task_background_jobs(task.task_id).await?[0].lifecycle_state,
        "RUNNING"
    );
    let events = app
        .session()
        .list_runtime_events_after(session.session_id, 0)
        .await?;
    assert!(!events
        .iter()
        .any(|event| event.event_kind == "AssistantTurnCompleted"));
    Ok(())
}

fn short_claim(holder_id: &str, now: OffsetDateTime) -> BackgroundJobClaimRequest {
    let mut request = claim_request(holder_id, now);
    request.lease_ttl = Duration::seconds(1);
    request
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

fn temp_sqlite_database_url(name: &str) -> String {
    let path = std::env::temp_dir().join(format!("zen-agent-{name}-{}.sqlite3", Uuid::new_v4()));
    format!("sqlite://{}", path.to_string_lossy().replace('\\', "/"))
}
