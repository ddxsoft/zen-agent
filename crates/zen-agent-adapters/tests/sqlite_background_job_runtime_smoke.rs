use anyhow::Result;
use std::path::PathBuf;
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_adapters::SqliteRuntimeStateStore;
use zen_agent_domain::{
    BackgroundJobId, BackgroundJobLifecycleState, BackgroundJobRecord, SchedulerExecutionState,
    SessionId, SessionLifecycleState, SessionRecord, TaskId, TaskLifecycleState, TaskRecord,
};
use zen_agent_ports::{BackgroundJobStorePort, SessionStorePort, TaskStorePort};

#[tokio::test]
async fn sqlite_store_persists_background_jobs_across_reopen() -> Result<()> {
    let db_url = temp_sqlite_database_url("background-job-runtime");

    let first = SqliteRuntimeStateStore::connect(&db_url).await?;
    let session = make_idle_session();
    let task = make_planned_task(session.session_id.clone());
    let job = make_pending_background_job(&task);

    first.create_session(session.clone()).await?;
    first.create_task(task.clone()).await?;
    first.create_background_job(job.clone()).await?;
    drop(first);

    let reopened = SqliteRuntimeStateStore::connect(&db_url).await?;
    let loaded = reopened.get_background_job(&job.background_job_id).await?;
    let execution = reopened
        .get_background_job_execution(&job.background_job_id)
        .await?
        .expect("execution projection");
    let runnable = reopened
        .list_runnable_background_jobs(OffsetDateTime::now_utc(), 10)
        .await?;

    assert!(loaded.is_some());
    assert_eq!(runnable.len(), 1);
    assert_eq!(
        runnable[0].lifecycle_state,
        BackgroundJobLifecycleState::Pending
    );
    assert_eq!(execution.execution_state, SchedulerExecutionState::Ready);
    assert_eq!(execution.attempt_count, 0);
    assert_eq!(execution.max_attempts, 3);
    assert!(execution.claimed_by.is_none());
    assert!(execution.lease_expires_at.is_none());
    Ok(())
}

#[tokio::test]
async fn sqlite_lists_only_active_session_jobs_of_exact_type() -> Result<()> {
    let store =
        SqliteRuntimeStateStore::connect(&temp_sqlite_database_url("active-job-type")).await?;
    let session = make_idle_session();
    let first_task = make_planned_task(session.session_id.clone());
    let second_task = make_planned_task(session.session_id.clone());
    store.create_session(session.clone()).await?;
    store.create_task(first_task.clone()).await?;
    store.create_task(second_task.clone()).await?;

    let mut active = make_pending_background_job(&first_task);
    active.job_type = "memory_deposition.threshold_check".to_owned();
    store.create_background_job(active.clone()).await?;
    let mut completed = make_pending_background_job(&second_task);
    completed.job_type = "memory_deposition.threshold_check".to_owned();
    completed.lifecycle_state = BackgroundJobLifecycleState::Succeeded;
    store.create_background_job(completed).await?;
    let unrelated = make_pending_background_job(&second_task);
    store.create_background_job(unrelated).await?;

    let jobs = store
        .list_active_background_jobs_for_session_by_type(
            &session.session_id,
            "memory_deposition.threshold_check",
            4,
        )
        .await?;
    assert_eq!(jobs.len(), 1);
    assert_eq!(jobs[0].background_job_id, active.background_job_id);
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

fn make_idle_session() -> SessionRecord {
    let now = OffsetDateTime::now_utc();
    SessionRecord {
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
    }
}

fn make_planned_task(session_id: SessionId) -> TaskRecord {
    let now = OffsetDateTime::now_utc();
    TaskRecord {
        task_id: TaskId(Uuid::new_v4()),
        session_id,
        turn_id: String::new(),
        workspace_id: "default".to_owned(),
        input_text: "background:echo hello world".to_owned(),
        lifecycle_state: TaskLifecycleState::Planned,
        created_at: now,
        updated_at: now,
    }
}

fn make_pending_background_job(task: &TaskRecord) -> BackgroundJobRecord {
    let now = OffsetDateTime::now_utc();
    BackgroundJobRecord {
        background_job_id: BackgroundJobId(Uuid::new_v4()),
        task_id: task.task_id.clone(),
        session_id: task.session_id.clone(),
        job_type: "background:echo".to_owned(),
        payload_json: r#"{"text":"hello world"}"#.to_owned(),
        due_at: now,
        lifecycle_state: BackgroundJobLifecycleState::Pending,
        output_json: None,
        last_error: None,
        created_at: now,
        updated_at: now,
        started_at: None,
        finished_at: None,
    }
}
