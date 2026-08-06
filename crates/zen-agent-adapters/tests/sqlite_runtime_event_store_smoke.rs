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
            authorization_root: std::env::temp_dir(),
            working_directory: std::env::temp_dir(),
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
                tool_category: "system".to_owned(),
                tool_scope: "model_visible".to_owned(),
                tool_permission_level: "none".to_owned(),
                tool_toolset: "core".to_owned(),
                tool_source: "static_builtin".to_owned(),
                tool_availability: "available".to_owned(),
                requires_approval_hint: false,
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
                required_sandbox_capabilities: Vec::new(),
                tool_permission_level: "none".to_owned(),
                tool_toolset: "core".to_owned(),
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
                tool_toolset: "core".to_owned(),
                tool_source: "static_builtin".to_owned(),
                default_compaction_rule: "builtin_default".to_owned(),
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

#[tokio::test]
async fn sqlite_runtime_event_store_round_trips_streaming_event_kinds() -> Result<()> {
    let db_url = temp_sqlite_database_url("streaming-runtime-events");
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let session_id = SessionId(Uuid::new_v4());
    let now = OffsetDateTime::now_utc();
    store
        .create_session(SessionRecord {
            session_id: session_id.clone(),
            workspace_id: "workspace-1".to_owned(),
            authorization_root: std::env::temp_dir(),
            working_directory: std::env::temp_dir(),
            lifecycle_state: SessionLifecycleState::Idle,
            created_at: now,
            updated_at: now,
        })
        .await?;

    let kinds = vec![
        RuntimeEventKind::ModelCallStarted,
        RuntimeEventKind::AssistantDelta,
        RuntimeEventKind::AssistantThinkingDelta,
        RuntimeEventKind::ProviderUsageRecorded,
        RuntimeEventKind::ProviderCostEstimated,
        RuntimeEventKind::ModelCallCompleted,
        RuntimeEventKind::TaskStateChanged,
        RuntimeEventKind::ContextSignalEmitted,
    ];

    for (index, kind) in kinds.iter().cloned().enumerate() {
        store
            .append_event(RuntimeEventRecord {
                event_id: RuntimeEventId(Uuid::new_v4()),
                session_id: session_id.clone(),
                sequence_no: index as i64 + 1,
                event_kind: kind,
                payload_json: "{}".to_owned(),
                recorded_at: now,
            })
            .await?;
    }

    let replayed = store.list_session_events_after(&session_id, 1).await?;
    assert_eq!(replayed.len(), 7);
    assert_eq!(replayed[0].event_kind, RuntimeEventKind::AssistantDelta);
    assert_eq!(
        replayed[1].event_kind,
        RuntimeEventKind::AssistantThinkingDelta
    );
    assert_eq!(
        replayed[2].event_kind,
        RuntimeEventKind::ProviderUsageRecorded
    );
    assert_eq!(
        replayed[3].event_kind,
        RuntimeEventKind::ProviderCostEstimated
    );
    assert_eq!(
        replayed[6].event_kind,
        RuntimeEventKind::ContextSignalEmitted
    );
    Ok(())
}

#[tokio::test]
async fn sqlite_runtime_events_after_cursor_are_ordered_empty_at_latest_and_empty_beyond_latest(
) -> Result<()> {
    let db_url = temp_sqlite_database_url("runtime-events-cursor-contract");
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let session_id = SessionId(Uuid::new_v4());
    let now = OffsetDateTime::now_utc();
    store
        .create_session(SessionRecord {
            session_id: session_id.clone(),
            workspace_id: "workspace-1".to_owned(),
            authorization_root: std::env::temp_dir(),
            working_directory: std::env::temp_dir(),
            lifecycle_state: SessionLifecycleState::Idle,
            created_at: now,
            updated_at: now,
        })
        .await?;

    for sequence_no in 1..=3 {
        store
            .append_event(RuntimeEventRecord {
                event_id: RuntimeEventId(Uuid::new_v4()),
                session_id: session_id.clone(),
                sequence_no,
                event_kind: RuntimeEventKind::AssistantDelta,
                payload_json: "{}".to_owned(),
                recorded_at: now,
            })
            .await?;
    }

    let replayed = store
        .list_session_events_after_bounded(&session_id, 1, 8)
        .await?;
    assert_eq!(
        replayed
            .iter()
            .map(|event| event.sequence_no)
            .collect::<Vec<_>>(),
        vec![2, 3]
    );

    let at_latest = store
        .list_session_events_after_bounded(&session_id, 3, 8)
        .await?;
    assert!(at_latest.is_empty());

    let beyond_latest = store
        .list_session_events_after_bounded(&session_id, 99, 8)
        .await?;
    assert!(beyond_latest.is_empty());

    Ok(())
}

#[tokio::test]
async fn sqlite_runtime_event_store_round_trips_tool_outcome_payload_after_reopen() -> Result<()> {
    let db_url = temp_sqlite_database_url("m4-tool-outcome-event");
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let session_id = SessionId(Uuid::new_v4());
    let now = OffsetDateTime::now_utc();
    store
        .create_session(SessionRecord {
            session_id: session_id.clone(),
            workspace_id: "workspace-1".to_owned(),
            authorization_root: std::env::temp_dir(),
            working_directory: std::env::temp_dir(),
            lifecycle_state: SessionLifecycleState::Idle,
            created_at: now,
            updated_at: now,
        })
        .await?;

    let output_json = serde_json::json!({
        "contract_kind": "tool_failed",
        "not_executed": false,
        "message": "tool execution failed"
    })
    .to_string();
    store
        .append_event(RuntimeEventRecord {
            event_id: RuntimeEventId(Uuid::new_v4()),
            session_id: session_id.clone(),
            sequence_no: 1,
            event_kind: RuntimeEventKind::ToolCallCompleted,
            payload_json: serde_json::to_string(&zen_agent_domain::ToolCallCompletedPayload {
                task_id: "task-1".to_owned(),
                tool_call_id: "tool-call-1".to_owned(),
                turn_id: String::new(),
                tool_name: "native.fs.write".to_owned(),
                outcome: "FAILED".to_owned(),
                output_json,
                output_projection_json: None,
            })?,
            recorded_at: now,
        })
        .await?;
    drop(store);

    let reopened = SqliteRuntimeStateStore::connect(&db_url).await?;
    let events = reopened.list_session_events_after(&session_id, 0).await?;
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].event_kind, RuntimeEventKind::ToolCallCompleted);
    assert!(events[0].payload_json.contains("\"FAILED\""));
    assert!(events[0].payload_json.contains("tool_failed"));
    assert!(events[0].payload_json.contains("not_executed"));

    Ok(())
}

#[tokio::test]
async fn sqlite_runtime_event_store_reallocates_stale_sequence_instead_of_unique_fail() -> Result<()>
{
    // Callers may pass events.len()+1 after dense sessions or concurrent writers; store is SSOT.
    let db_url = temp_sqlite_database_url("runtime-seq-realloc");
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let session_id = SessionId(Uuid::new_v4());
    store
        .create_session(SessionRecord {
            session_id: session_id.clone(),
            workspace_id: "workspace-1".to_owned(),
            authorization_root: std::env::temp_dir(),
            working_directory: std::env::temp_dir(),
            lifecycle_state: SessionLifecycleState::Idle,
            created_at: OffsetDateTime::now_utc(),
            updated_at: OffsetDateTime::now_utc(),
        })
        .await?;

    let first = store
        .append_event(RuntimeEventRecord {
            event_id: RuntimeEventId(Uuid::new_v4()),
            session_id: session_id.clone(),
            sequence_no: 1,
            event_kind: RuntimeEventKind::SessionStarted,
            payload_json: "{}".to_owned(),
            recorded_at: OffsetDateTime::now_utc(),
        })
        .await?;
    assert_eq!(first.sequence_no, 1);

    // Simulate a stale client reusing sequence 1 (or events.len()+1 collision).
    let second = store
        .append_event(RuntimeEventRecord {
            event_id: RuntimeEventId(Uuid::new_v4()),
            session_id: session_id.clone(),
            sequence_no: 1,
            event_kind: RuntimeEventKind::UserPromptSubmitted,
            payload_json: "{}".to_owned(),
            recorded_at: OffsetDateTime::now_utc(),
        })
        .await?;
    assert_eq!(second.sequence_no, 2, "stale sequence must be reallocated");

    let events = store.list_session_events(&session_id).await?;
    assert_eq!(events.len(), 2);
    assert_eq!(
        events
            .iter()
            .map(|event| event.sequence_no)
            .collect::<Vec<_>>(),
        vec![1, 2]
    );
    Ok(())
}

fn temp_sqlite_database_url(name: &str) -> String {
    let mut path = std::env::temp_dir();
    path.push(format!("zen-agent-{name}-{}.sqlite3", uuid::Uuid::new_v4()));
    let normalized = path.to_string_lossy().replace('\\', "/");
    format!("sqlite://{normalized}")
}
