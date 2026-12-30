use anyhow::Result;
use sqlx::{sqlite::SqliteConnectOptions, Connection, SqliteConnection};
use tokio_util::sync::CancellationToken;
use zen_agent_adapters::{migrate_approval_authority_v0200, SqliteRuntimeStateStore};
use zen_agent_domain::{ApprovalTtlPolicy, DelegatedTaskPlanDecision, DelegatedTaskPlanState};
use zen_agent_ports::TaskDelegationPlanStorePort;

#[path = "../../zen-agent-adapters/tests/support/v0273_subagents.rs"]
#[allow(dead_code)]
mod support;

#[tokio::test]
async fn v0273_spawn_receipt_replays_persisted_decision_and_respects_cancellation() -> Result<()> {
    let temporary = tempfile::tempdir()?;
    let database = temporary.path().join("runtime.sqlite");
    let fenced = migrate_approval_authority_v0200(&database).await?;
    let store = SqliteRuntimeStateStore::connect_v0200_fenced(
        &database, ApprovalTtlPolicy::new(600, 28_800, 86_400)?,
    ).await?;
    let app = zen_agent_app::RuntimeBuilder::sqlite_defaults()
        .with_sqlite_runtime_state_store(store.clone())
        .with_workspace_root(temporary.path().to_path_buf())
        .build()
        .await?;
    let mut db = SqliteConnection::connect_with(
        &SqliteConnectOptions::new().filename(fenced.database_path),
    ).await?;
    let mut request = support::seed_parent(&mut db, time::OffsetDateTime::now_utc()).await?;
    let pending = store
        .create_delegated_plan_atomically(request.clone())
        .await?;
    let plan_id = pending.plan_id.0.to_string();
    assert!(app.task().approve_delegated_task_plan(plan_id.clone(), "legacy".into()).await.is_err());
    assert!(app.task().reject_delegated_task_plan(plan_id, "legacy".into()).await.is_err());
    let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM tasks").fetch_one(&mut db).await?;
    assert_eq!(count, 1, "legacy review must not create an orphan child");
    let approved = store
        .review_delegated_plan_atomically(support::review_request(
            &request,
            pending.plan_id.clone(),
            DelegatedTaskPlanDecision::Approve,
        ))
        .await?;
    assert_eq!(approved.state, DelegatedTaskPlanState::Approved);
    let child = approved.child_id.as_ref().unwrap().0.to_string();
    let denied = app.task().consume_queued_delegated_subtask(child.clone(), |_, _| async {
        panic!("legacy consumer must not claim a managed child")
    }).await;
    assert!(denied.is_err());
    let state: String = sqlx::query_scalar("SELECT lifecycle_state FROM tasks WHERE task_id=?")
        .bind(child).fetch_one(&mut db).await?;
    assert_eq!(state, "QUEUED");
    assert_eq!(
        app.await_subagent_plan_receipt(&request.parent, pending, CancellationToken::new())
            .await?,
        approved
    );

    request.tool_call_id = "canceled-before-review".into();
    let pending = store
        .create_delegated_plan_atomically(request.clone())
        .await?;
    let cancel = CancellationToken::new();
    cancel.cancel();
    assert_eq!(
        app.await_subagent_plan_receipt(&request.parent, pending, cancel)
            .await
            .unwrap_err()
            .to_string(),
        "turn.cancelled",
    );
    store
        .fence_parent_delegation(&request.parent.task_id, request.now)
        .await?;
    let pending = store
        .create_delegated_plan_atomically(request.clone())
        .await?;
    assert_eq!(pending.state, DelegatedTaskPlanState::Rejected);
    assert!(pending.child_id.is_none());
    assert_eq!(
        pending.reason_code.as_deref(),
        Some("subagent.parent_canceled")
    );
    Ok(())
}
