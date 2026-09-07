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
async fn sqlite_runtime_event_store_batches_first_matching_event_per_session() -> Result<()> {
    let db_url = temp_sqlite_database_url("runtime-events-first-by-kind");
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let now = OffsetDateTime::now_utc();
    let session_ids = [SessionId(Uuid::new_v4()), SessionId(Uuid::new_v4())];

    for session_id in &session_ids {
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
        for prompt_index in 0..3 {
            store
                .append_event(RuntimeEventRecord {
                    event_id: RuntimeEventId(Uuid::new_v4()),
                    session_id: session_id.clone(),
                    sequence_no: i64::from(prompt_index + 1),
                    event_kind: RuntimeEventKind::UserPromptSubmitted,
                    payload_json: format!(r#"{{"prompt_text":"prompt-{prompt_index}"}}"#),
                    recorded_at: now,
                })
                .await?;
        }
    }

    let first = store
        .first_session_events_by_kind(&session_ids, RuntimeEventKind::UserPromptSubmitted.as_str())
        .await?;

    assert_eq!(first.len(), 2);
    for session_id in &session_ids {
        let event = &first[session_id];
        assert_eq!(event.sequence_no, 1);
        assert_eq!(event.payload_json, r#"{"prompt_text":"prompt-0"}"#);
    }
    Ok(())
}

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

#[tokio::test]
async fn replay_metadata_uses_utf8_octets_target_cursor_order_and_limit() -> Result<()> {
    let db_url = temp_sqlite_database_url("replay-metadata");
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

    let payloads = ["ascii", "太乙玄学", "🙂🙂🙂", "tail"];
    for payload in payloads {
        store
            .append_event(RuntimeEventRecord {
                event_id: RuntimeEventId(Uuid::new_v4()),
                session_id: session_id.clone(),
                sequence_no: 1,
                event_kind: RuntimeEventKind::AssistantDelta,
                payload_json: payload.to_owned(),
                recorded_at: now,
            })
            .await?;
    }

    let first_page = store
        .list_session_event_replay_metadata_page(&session_id, None, 3, 2)
        .await?;
    assert_eq!(
        first_page
            .iter()
            .map(|metadata| metadata.sequence_no)
            .collect::<Vec<_>>(),
        vec![1, 2]
    );
    assert_eq!(first_page[0].payload_utf8_bytes, payloads[0].len());
    assert_eq!(first_page[1].payload_utf8_bytes, payloads[1].len());

    let second_page = store
        .list_session_event_replay_metadata_page(&session_id, Some(2), 3, 8)
        .await?;
    assert_eq!(second_page.len(), 1);
    assert_eq!(second_page[0].sequence_no, 3);
    assert_eq!(second_page[0].payload_utf8_bytes, payloads[2].len());

    assert!(store
        .list_session_event_replay_metadata_page(&session_id, None, 0, 1)
        .await
        .is_err());
    assert!(store
        .list_session_event_replay_metadata_page(&session_id, None, 3, usize::MAX)
        .await
        .is_err());
    assert!(store
        .list_session_event_replay_metadata_page(&session_id, None, 3, 0)
        .await?
        .is_empty());
    Ok(())
}

#[tokio::test]
async fn replay_materialization_is_selected_ordered_deduplicated_and_session_scoped() -> Result<()>
{
    let db_url = temp_sqlite_database_url("replay-materialization");
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let now = OffsetDateTime::now_utc();
    let first_session = SessionId(Uuid::new_v4());
    let second_session = SessionId(Uuid::new_v4());
    for session_id in [&first_session, &second_session] {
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
    }

    let mut first_session_events = Vec::new();
    for payload in ["one", "two", "three"] {
        first_session_events.push(
            store
                .append_event(RuntimeEventRecord {
                    event_id: RuntimeEventId(Uuid::new_v4()),
                    session_id: first_session.clone(),
                    sequence_no: 1,
                    event_kind: RuntimeEventKind::AssistantDelta,
                    payload_json: payload.to_owned(),
                    recorded_at: now,
                })
                .await?,
        );
    }
    let foreign = store
        .append_event(RuntimeEventRecord {
            event_id: RuntimeEventId(Uuid::new_v4()),
            session_id: second_session,
            sequence_no: 1,
            event_kind: RuntimeEventKind::AssistantDelta,
            payload_json: "foreign".to_owned(),
            recorded_at: now,
        })
        .await?;

    let materialized = store
        .materialize_session_events_by_ids(
            &first_session,
            &[
                first_session_events[2].event_id.clone(),
                first_session_events[0].event_id.clone(),
                first_session_events[0].event_id.clone(),
                foreign.event_id,
                RuntimeEventId(Uuid::new_v4()),
            ],
        )
        .await?;
    assert_eq!(
        materialized
            .iter()
            .map(|event| event.sequence_no)
            .collect::<Vec<_>>(),
        vec![1, 3]
    );
    assert!(store
        .materialize_session_events_by_ids(&first_session, &[])
        .await?
        .is_empty());
    Ok(())
}

#[tokio::test]
async fn bounded_legacy_replay_rejects_unrepresentable_limit() -> Result<()> {
    let db_url = temp_sqlite_database_url("bounded-limit-conversion");
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let session_id = SessionId(Uuid::new_v4());

    assert!(store
        .list_session_events_after_bounded(&session_id, 0, usize::MAX)
        .await
        .is_err());
    Ok(())
}

fn temp_sqlite_database_url(name: &str) -> String {
    let mut path = std::env::temp_dir();
    path.push(format!("zen-agent-{name}-{}.sqlite3", uuid::Uuid::new_v4()));
    let normalized = path.to_string_lossy().replace('\\', "/");
    format!("sqlite://{normalized}")
}
