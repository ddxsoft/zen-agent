use anyhow::Result;
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_adapters::SqliteRuntimeStateStore;
use zen_agent_domain::{
    BudgetChargedPayload, PolicyDecisionRecordedPayload, RuntimeEventId, RuntimeEventKind,
    RuntimeEventRecord, SandboxProfileSelectedPayload, SessionId, SessionLifecycleState,
    SessionRecord,
};
use zen_agent_ports::{RuntimeEventStorePort, SessionStorePort};

#[tokio::test]
async fn sqlite_runtime_event_store_round_trips_policy_budget_and_sandbox_events() -> Result<()> {
    let db_url = temp_sqlite_database_url("runtime-events");
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let session_id = SessionId(Uuid::new_v4());
    store
        .create_session(SessionRecord {
            session_id: session_id.clone(),
            workspace_id: "workspace-1".to_owned(),
            lifecycle_state: SessionLifecycleState::Idle,
            created_at: OffsetDateTime::now_utc(),
            updated_at: OffsetDateTime::now_utc(),
        })
        .await?;

    store
        .append_event(RuntimeEventRecord {
            event_id: RuntimeEventId(Uuid::new_v4()),
            session_id: session_id.clone(),
            sequence_no: 1,
            event_kind: RuntimeEventKind::PolicyDecisionRecorded,
            payload_json: serde_json::to_string(&PolicyDecisionRecordedPayload {
                task_id: "task-1".to_owned(),
                tool_name: "native.echo".to_owned(),
                outcome: "ALLOW".to_owned(),
                reason: "allowlisted".to_owned(),
            })?,
            recorded_at: OffsetDateTime::now_utc(),
        })
        .await?;
    store
        .append_event(RuntimeEventRecord {
            event_id: RuntimeEventId(Uuid::new_v4()),
            session_id: session_id.clone(),
            sequence_no: 2,
            event_kind: RuntimeEventKind::SandboxProfileSelected,
            payload_json: serde_json::to_string(&SandboxProfileSelectedPayload {
                task_id: "task-1".to_owned(),
                tool_name: "native.echo".to_owned(),
                sandbox_profile_name: "NO_EXTERNAL_ACCESS".to_owned(),
            })?,
            recorded_at: OffsetDateTime::now_utc(),
        })
        .await?;
    store
        .append_event(RuntimeEventRecord {
            event_id: RuntimeEventId(Uuid::new_v4()),
            session_id: session_id.clone(),
            sequence_no: 3,
            event_kind: RuntimeEventKind::BudgetCharged,
            payload_json: serde_json::to_string(&BudgetChargedPayload {
                task_id: "task-1".to_owned(),
                tool_name: "native.echo".to_owned(),
                tool_units: 1,
                consumed_tool_units: 1,
            })?,
            recorded_at: OffsetDateTime::now_utc(),
        })
        .await?;
    drop(store);

    let reopened = SqliteRuntimeStateStore::connect(&db_url).await?;
    let events = reopened.list_session_events_after(&session_id, 0).await?;

    assert_eq!(
        events[0].event_kind,
        RuntimeEventKind::PolicyDecisionRecorded
    );
    assert_eq!(
        events[1].event_kind,
        RuntimeEventKind::SandboxProfileSelected
    );
    assert_eq!(events[2].event_kind, RuntimeEventKind::BudgetCharged);
    Ok(())
}

fn temp_sqlite_database_url(name: &str) -> String {
    let mut path = std::env::temp_dir();
    path.push(format!("zen-agent-{name}-{}.sqlite3", uuid::Uuid::new_v4()));
    let normalized = path.to_string_lossy().replace('\\', "/");
    format!("sqlite://{normalized}")
}
