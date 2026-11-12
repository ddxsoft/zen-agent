use anyhow::Result;
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_adapters::SqliteRuntimeStateStore;
use zen_agent_domain::{
    BudgetChargeId, BudgetChargeRecord, SessionId, SessionLifecycleState, SessionRecord, TaskId,
    TaskLifecycleState, TaskRecord,
};
use zen_agent_ports::{BudgetLedgerPort, BudgetUsageQuery, SessionStorePort, TaskStorePort};

#[tokio::test]
async fn sqlite_budget_ledger_persists_charges_across_reopen() -> Result<()> {
    let db_url = temp_sqlite_database_url("budget-ledger");

    let first = SqliteRuntimeStateStore::connect(&db_url).await?;
    let (session, task) = persist_session_and_task(&first).await?;
    first
        .record_budget_charge(BudgetChargeRecord {
            budget_charge_id: BudgetChargeId(Uuid::new_v4()),
            workspace_id: session.workspace_id.clone(),
            session_id: session.session_id.0.to_string(),
            task_id: task.task_id.0.to_string(),
            tool_name: "native.echo".to_owned(),
            tool_units: 1,
            created_at: OffsetDateTime::now_utc(),
        })
        .await?;
    drop(first);

    let reopened = SqliteRuntimeStateStore::connect(&db_url).await?;
    let usage = reopened
        .get_budget_usage(BudgetUsageQuery::session(&session.session_id.0.to_string()))
        .await?;

    assert_eq!(usage.consumed_tool_units, 1);
    Ok(())
}

async fn persist_session_and_task(
    store: &SqliteRuntimeStateStore,
) -> Result<(SessionRecord, TaskRecord)> {
    let now = OffsetDateTime::now_utc();
    let session = SessionRecord {
        owner_id: zen_agent_domain::UserId::local_single_user(),
        project_id: None,
        repository_binding_id: None,
        repository_binding_version: None,
        base_sha: None,
        head_branch: None,
        session_id: SessionId(Uuid::new_v4()),
        workspace_id: "workspace-1".to_owned(),
        authorization_root: std::env::temp_dir(),
        working_directory: std::env::temp_dir(),
        lifecycle_state: SessionLifecycleState::Idle,
        created_at: now,
        updated_at: now,
    };
    let session = store.create_session(session).await?;
    let task = TaskRecord {
        task_id: TaskId(Uuid::new_v4()),
        session_id: session.session_id.clone(),
        turn_id: String::new(),
        workspace_id: session.workspace_id.clone(),
        input_text: "tool:native.echo".to_owned(),
        lifecycle_state: TaskLifecycleState::Completed,
        created_at: now,
        updated_at: now,
    };
    let task = store.create_task(task).await?;
    Ok((session, task))
}

fn temp_sqlite_database_url(name: &str) -> String {
    let mut path = std::env::temp_dir();
    path.push(format!("zen-agent-{name}-{}.sqlite3", uuid::Uuid::new_v4()));
    let normalized = path.to_string_lossy().replace('\\', "/");
    format!("sqlite://{normalized}")
}
