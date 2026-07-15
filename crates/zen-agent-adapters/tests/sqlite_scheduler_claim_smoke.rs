use anyhow::Result;
use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};
use std::path::PathBuf;
use std::str::FromStr;
use uuid::Uuid;
use zen_agent_adapters::SqliteRuntimeStateStore;
use zen_agent_domain::{BackgroundJobId, SchedulerExecutionState};
use zen_agent_ports::BackgroundJobStorePort;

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
