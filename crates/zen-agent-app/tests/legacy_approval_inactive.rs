//! T3.3 Step 7: migrated-away legacy approvals must not leave their task
//! stranded in WAITING_APPROVAL, and any retry must produce a fresh Once request.

use anyhow::Result;
use std::path::Path;
use std::str::FromStr;
use time::OffsetDateTime;
use zen_agent_adapters::{
    migrate_approval_authority_v0200, SqliteApprovalAuthorityStore, SqliteRuntimeStateStore,
};
use zen_agent_app::{ExpirePendingApprovalsInput, RuntimeBuilder};
use zen_agent_domain::ApprovalTtlPolicy;
use zen_agent_ports::{ApprovalAuthorityStorePort, TaskStorePort};

fn sqlite_url(path: &Path) -> String {
    format!("sqlite://{}", path.to_string_lossy().replace('\\', "/"))
}

fn ttl_policy() -> Result<ApprovalTtlPolicy> {
    ApprovalTtlPolicy::new(600, 28_800, 86_400)
}

/// Seed a pre-v0.20 database whose task is waiting on a legacy pending approval.
/// The schema and states match what `migrate_approval_authority_v0200` reads.
async fn write_legacy_seed(path: &Path) -> Result<()> {
    let options =
        sqlx::sqlite::SqliteConnectOptions::from_str(&sqlite_url(path))?.create_if_missing(true);
    let pool = sqlx::sqlite::SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(options)
        .await?;
    for statement in [
        "CREATE TABLE sessions (session_id TEXT PRIMARY KEY, workspace_id TEXT NOT NULL, lifecycle_state TEXT NOT NULL, created_at TEXT NOT NULL, updated_at TEXT NOT NULL)",
        "CREATE TABLE tasks (task_id TEXT PRIMARY KEY, session_id TEXT NOT NULL, workspace_id TEXT NOT NULL, input_text TEXT NOT NULL, lifecycle_state TEXT NOT NULL, created_at TEXT NOT NULL, updated_at TEXT NOT NULL, FOREIGN KEY(session_id) REFERENCES sessions(session_id))",
        "CREATE TABLE remembered_approval_decisions (remembered_approval_id TEXT PRIMARY KEY, profile_id TEXT NOT NULL, pattern_key TEXT NOT NULL, decision TEXT NOT NULL, note TEXT NOT NULL, created_at TEXT NOT NULL)",
        "CREATE TABLE approval_requests (approval_request_id TEXT PRIMARY KEY, task_id TEXT NOT NULL, session_id TEXT NOT NULL, requested_action TEXT NOT NULL, reason TEXT NOT NULL, approval_state TEXT NOT NULL, resolution_note TEXT, created_at TEXT NOT NULL, updated_at TEXT NOT NULL, resolved_at TEXT, safety_context_json TEXT, approval_pattern_key TEXT, operator_explanation TEXT, tool_call_id TEXT, approval_source TEXT, expires_at TEXT, mcp_approval_binding_digest TEXT, mcp_approval_expires_at TEXT, mcp_approval_consumed_at TEXT, mcp_mutation INTEGER NOT NULL DEFAULT 0, FOREIGN KEY(task_id) REFERENCES tasks(task_id), FOREIGN KEY(session_id) REFERENCES sessions(session_id))",
        "INSERT INTO sessions VALUES ('00000000-0000-0000-0000-000000000192', 'fixture-workspace', 'IDLE', '2026-09-01T00:00:00Z', '2026-09-01T00:00:00Z')",
        "INSERT INTO tasks VALUES ('10000000-0000-0000-0000-000000000192', '00000000-0000-0000-0000-000000000192', 'fixture-workspace', 'approval:legacy deploy', 'WAITING_APPROVAL', '2026-09-01T00:00:00Z', '2026-09-01T00:00:00Z')",
        "INSERT INTO remembered_approval_decisions VALUES ('remembered-approve', 'local', 'tool:read-only', 'approve', 'fixture allow', '2026-09-01T00:00:01Z')",
        "INSERT INTO approval_requests (approval_request_id, task_id, session_id, requested_action, reason, approval_state, resolution_note, created_at, updated_at, resolved_at, tool_call_id, approval_source, expires_at, mcp_mutation) VALUES ('20000000-0000-0000-0000-000000000192', '10000000-0000-0000-0000-000000000192', '00000000-0000-0000-0000-000000000192', '{\"tool\":\"legacy.pending\"}', 'fixture pending request', 'PENDING', NULL, '2026-09-01T00:00:03Z', '2026-09-01T00:00:03Z', NULL, 'fixture-call-pending', 'EXISTING_CLIENT', '2026-09-01T00:10:03Z', 0)",
    ] {
        sqlx::query(statement).execute(&pool).await?;
    }
    pool.close().await;
    Ok(())
}

#[tokio::test]
async fn legacy_pending_task_is_terminated_and_explicit_retry_creates_new_once_request(
) -> Result<()> {
    let temp = tempfile::tempdir()?;
    let workspace = temp.path().join("workspace");
    std::fs::create_dir_all(&workspace)?;
    let configured = temp.path().join("state.sqlite3");
    write_legacy_seed(&configured).await?;

    // Upgrade the legacy store; the pending legacy approval becomes
    // DENIED/v0200_legacy_inactive and the task row is carried across untouched.
    migrate_approval_authority_v0200(&configured).await?;
    let authority_store =
        SqliteApprovalAuthorityStore::connect_v0200_fenced(&configured, ttl_policy()?).await?;
    let runtime_store =
        SqliteRuntimeStateStore::connect_v0200_fenced(&configured, ttl_policy()?).await?;

    let legacy_task_id = zen_agent_domain::TaskId(uuid::Uuid::parse_str(
        "10000000-0000-0000-0000-000000000192",
    )?);
    assert_eq!(
        runtime_store
            .get_task(&legacy_task_id)
            .await?
            .map(|task| task.lifecycle_state.as_str().to_owned()),
        Some("WAITING_APPROVAL".to_owned())
    );

    let app = RuntimeBuilder::sqlite_defaults()
        .with_database_url(sqlite_url(&configured))
        .with_sqlite_runtime_state_store(runtime_store.clone())
        .with_workspace_root(workspace)
        .build()
        .await?;

    // Startup reconciliation terminates the stranded legacy task.
    let sweep = app
        .task()
        .reconcile_fail_closed_approvals(ExpirePendingApprovalsInput {
            now: OffsetDateTime::now_utc(),
            limit: 100,
        })
        .await?;
    assert!(sweep.completed_count >= 1, "legacy task must be reconciled");
    let reconciled = runtime_store
        .get_task(&legacy_task_id)
        .await?
        .expect("legacy task survives");
    assert_ne!(reconciled.lifecycle_state.as_str(), "WAITING_APPROVAL");

    // The approval row itself stays DENIED/v0200_legacy_inactive; it is history.
    let legacy_approval_id = zen_agent_domain::ApprovalRequestId(uuid::Uuid::parse_str(
        "20000000-0000-0000-0000-000000000192",
    )?);
    let legacy = app
        .task()
        .get_approval_request(legacy_approval_id.0.to_string())
        .await?
        .expect("legacy approval history readable");
    assert_eq!(legacy.approval_state, "DENIED");
    assert_eq!(
        legacy.resolution_note.as_deref(),
        Some("v0200_legacy_inactive")
    );

    // Idempotent: a second reconcile neither re-terminates nor adds events.
    let events_before = app
        .session()
        .list_runtime_events_after("00000000-0000-0000-0000-000000000192".to_owned(), 0)
        .await?
        .len();
    let second = app
        .task()
        .reconcile_fail_closed_approvals(ExpirePendingApprovalsInput {
            now: OffsetDateTime::now_utc(),
            limit: 100,
        })
        .await?;
    assert_eq!(second.completed_count, 0);
    assert_eq!(
        app.session()
            .list_runtime_events_after("00000000-0000-0000-0000-000000000192".to_owned(), 0)
            .await?
            .len(),
        events_before
    );

    // An explicit retry by the user creates a brand-new Once request, not a
    // reuse of the deauthorized legacy row.
    let retry_session = app.session().start_session().await?;
    let retried = app
        .session()
        .submit_prompt(
            retry_session.session_id.clone(),
            "approval:deploy prod".to_owned(),
        )
        .await?;
    assert_eq!(retried.task_lifecycle_state, "WAITING_APPROVAL");
    let new_id = retried.approval_request_id.expect("new prompt approval");
    assert_ne!(new_id, legacy_approval_id.0.to_string());
    let fresh = app
        .task()
        .get_approval_request(new_id.clone())
        .await?
        .expect("fresh prompt approval visible");
    assert_eq!(fresh.approval_state, "PENDING");
    assert_eq!(fresh.remembered_decision_state, "SCOPED_AUTHORITY");
    let scoped = authority_store
        .get_scoped_request(&zen_agent_domain::ScopedApprovalRequestId::parse(&new_id)?)
        .await?
        .expect("retry request is on the scoped authority");
    assert_eq!(
        scoped.legal_scopes,
        std::collections::BTreeSet::from([zen_agent_domain::ApprovalScope::Once])
    );
    assert_eq!(
        scoped.state,
        zen_agent_domain::ApprovalRequestLifecycle::Pending
    );
    Ok(())
}

/// A default local profile fences its SQLite store and confirms explicit
/// prompts through the same scoped Once authority without Docker.
#[tokio::test]
async fn default_runtime_fences_store_and_serves_scoped_explicit_prompt() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let workspace = temp.path().join("workspace");
    std::fs::create_dir_all(&workspace)?;
    let database = temp.path().join("state.sqlite3");
    // The default builder fences a new database before creating approvals.
    let app = RuntimeBuilder::sqlite_defaults()
        .with_database_url(sqlite_url(&database))
        .with_workspace_root(workspace)
        .build()
        .await?;
    assert_default_prompt_uses_scoped_once(app).await
}

#[tokio::test]
async fn default_memory_runtime_serves_scoped_explicit_prompt() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let app = RuntimeBuilder::sqlite_defaults()
        .with_database_url("sqlite::memory:")
        .with_workspace_root(temp.path().join("workspace"))
        .build()
        .await?;
    assert_default_prompt_uses_scoped_once(app).await
}

async fn assert_default_prompt_uses_scoped_once(app: zen_agent_app::ZenAgentApp) -> Result<()> {
    let session = app.session().start_session().await?;
    let waiting = app
        .session()
        .submit_prompt(
            session.session_id.clone(),
            "approval:deploy prod".to_owned(),
        )
        .await?;
    assert_eq!(waiting.task_lifecycle_state, "WAITING_APPROVAL");
    let approval_id = waiting
        .approval_request_id
        .clone()
        .expect("prompt approval id");
    let snapshot = app
        .task()
        .get_approval_request(approval_id.clone())
        .await?
        .expect("prompt approval visible");
    assert_eq!(snapshot.approval_state, "PENDING");
    // Default prompts use the same scoped ledger and human-facing action.
    assert_eq!(snapshot.requested_action, "deploy prod");
    assert!(snapshot.sandbox_approval.is_some());
    let decided = app
        .task()
        .respond_approval(approval_id, "approve".to_owned(), "ok".to_owned())
        .await?;
    assert_ne!(decided.task_lifecycle_state, "WAITING_APPROVAL");
    Ok(())
}
