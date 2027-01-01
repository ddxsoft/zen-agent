use anyhow::Result;
use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};
use std::str::FromStr;
use uuid::Uuid;
use zen_agent_adapters::SqliteRuntimeStateStore;
use zen_agent_domain::{RuntimeEventKind, SessionId};
use zen_agent_ports::RuntimeEventStorePort;

#[tokio::test]
async fn pre_m4_runtime_rows_migrate_without_context_evidence_schema_or_rewrite() -> Result<()> {
    let mut path = std::env::temp_dir();
    path.push(format!("zen-agent-m4-pre-v2-{}.sqlite3", Uuid::new_v4()));
    let db_url = format!("sqlite://{}", path.to_string_lossy().replace('\\', "/"));
    let options = SqliteConnectOptions::from_str(&db_url)?.create_if_missing(true);
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(options)
        .await?;
    for statement in include_str!("fixtures/v0192_m4_pre_evidence_v2_runtime_events.sql")
        .split(';')
        .map(str::trim)
        .filter(|statement| !statement.is_empty())
    {
        sqlx::query(statement).execute(&pool).await?;
    }
    let before = sqlx::query_scalar::<_, String>(
        "SELECT group_concat(payload_json, char(10)) FROM (SELECT payload_json FROM runtime_events ORDER BY sequence_no)",
    )
    .fetch_one(&pool)
    .await?;
    pool.close().await;

    // This pre-M4 fixture predates owner binding. Use the explicit Personal
    // upgrade; the same unowned rows must still be refused by Team.
    let denied = SqliteRuntimeStateStore::prepare_session_ownership(&path, false)
        .await
        .expect_err("unowned history cannot be adopted by Team");
    assert!(denied.to_string().contains("team.migration_required"));
    assert_eq!(
        SqliteRuntimeStateStore::prepare_session_ownership(&path, true).await?,
        1
    );

    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let session_id = SessionId(Uuid::parse_str("00000000-0000-0000-0000-000000000019")?);
    let events = store.list_session_events_after(&session_id, 0).await?;
    assert_eq!(events.len(), 3);
    assert_eq!(events[0].event_kind, RuntimeEventKind::ContextSignalEmitted);
    assert_eq!(events[1].event_kind, RuntimeEventKind::ModelCallStarted);
    assert_eq!(
        events[2].event_kind,
        RuntimeEventKind::ContextFinalGuardEvaluated
    );
    assert!(events
        .iter()
        .all(|event| !event.payload_json.contains("context_control_evidence_v2")));
    let attempt = store
        .latest_local_context_attempt(&session_id, "legacy-workspace")
        .await?
        .expect("original workspace retained")
        .expect("legacy guard is readable");
    assert_eq!(attempt.estimated_input_units, Some(810));
    assert_eq!(attempt.hard_input_limit_units, Some(6278));
    assert!(attempt.actual_input_tokens.is_none());
    assert!(attempt.source_units.is_none());
    assert!(attempt.saved_units.is_none());
    assert!(attempt.constraint_coverage.is_none());
    assert!(store
        .latest_local_context_attempt(&session_id, "wrong-workspace")
        .await?
        .is_none());
    drop(store);

    let pool = sqlx::SqlitePool::connect(&db_url).await?;
    let after = sqlx::query_scalar::<_, String>(
        "SELECT group_concat(payload_json, char(10)) FROM (SELECT payload_json FROM runtime_events ORDER BY sequence_no)",
    )
    .fetch_one(&pool)
    .await?;
    assert_eq!(
        after, before,
        "migration must not rewrite legacy payload rows"
    );
    let evidence_table_count = sqlx::query_scalar::<_, i64>(
        "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name LIKE '%context_evidence%'",
    )
    .fetch_one(&pool)
    .await?;
    assert_eq!(evidence_table_count, 0);
    Ok(())
}
