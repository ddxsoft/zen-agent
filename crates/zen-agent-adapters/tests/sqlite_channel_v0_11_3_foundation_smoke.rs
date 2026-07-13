use anyhow::Result;
use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};
use sqlx::Row;
use std::str::FromStr;
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_adapters::SqliteRuntimeStateStore;
use zen_agent_domain::{
    Channel, ChannelCapability, ChannelId, ChannelKind, ChannelRiskClass, ChannelTraceId,
    ChannelTraceRecord, DeliveryAttemptState,
};
use zen_agent_ports::{ChannelStorePort, ChannelTraceQuery, ChannelTraceStorePort};

fn temp_sqlite_database_url(name: &str) -> String {
    let mut path = std::env::temp_dir();
    path.push(format!("zen-agent-{name}-{}.sqlite3", uuid::Uuid::new_v4()));
    format!("sqlite://{}", path.to_string_lossy().replace('\\', "/"))
}

async fn column_exists(pool: &sqlx::SqlitePool, table: &str, column: &str) -> Result<bool> {
    let rows = sqlx::query(&format!("PRAGMA table_info({table})"))
        .fetch_all(pool)
        .await?;
    Ok(rows
        .iter()
        .any(|row| row.get::<String, _>("name") == column))
}

#[tokio::test]
async fn schema_adds_v0_11_3_foundation_without_sensitive_columns() -> Result<()> {
    let db_url = temp_sqlite_database_url("channel-v0-11-3-schema");
    let _store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let pool = sqlx::SqlitePool::connect(&db_url).await?;

    let expected_tables = [
        "channel_traces",
        "channel_pairing_challenges",
        "channel_delivery_rate_windows",
        "channel_delivery_quota_charges",
    ];
    for table in expected_tables {
        let row = sqlx::query("SELECT sql FROM sqlite_master WHERE type = 'table' AND name = ?1")
            .bind(table)
            .fetch_optional(&pool)
            .await?;
        let sql = row
            .as_ref()
            .map(|row| row.get::<String, _>("sql"))
            .unwrap_or_default()
            .to_ascii_lowercase();
        assert!(!sql.is_empty(), "missing table {table}");
        for forbidden in [
            "raw_code",
            "pairing_code",
            "prompt",
            "assistant_response",
            "provider_payload",
            "token",
            "secret",
        ] {
            assert!(
                !sql.contains(forbidden),
                "table {table} contains forbidden column token {forbidden}: {sql}"
            );
        }
    }

    for (table, column) in [
        ("channel_ingress_events", "channel_trace_id"),
        ("channel_egress_events", "channel_trace_id"),
        ("channel_egress_events", "delivery_purpose"),
        ("channel_egress_events", "delivery_reference_id"),
        ("channel_binding_decisions", "channel_trace_id"),
        ("channel_ingress_diagnostics", "channel_trace_id"),
        ("channel_delivery_attempts", "channel_trace_id"),
        ("channel_delivery_attempts", "governance_decision"),
        ("channel_delivery_attempts", "governance_reason_code"),
        ("channel_delivery_attempts", "next_eligible_at"),
    ] {
        assert!(
            column_exists(&pool, table, column).await?,
            "missing column {table}.{column}"
        );
    }
    Ok(())
}

#[tokio::test]
async fn legacy_channel_schema_migrates_additively_and_preserves_rows() -> Result<()> {
    let db_url = temp_sqlite_database_url("channel-v0-11-3-legacy");
    let options = SqliteConnectOptions::from_str(&db_url)?.create_if_missing(true);
    let seed_pool = SqlitePoolOptions::new().connect_with(options).await?;
    let statements = [
        "CREATE TABLE channels (channel_id TEXT PRIMARY KEY, kind TEXT NOT NULL, adapter_id TEXT NOT NULL UNIQUE, state TEXT NOT NULL, risk_class TEXT NOT NULL, capabilities_json TEXT NOT NULL, created_at TEXT NOT NULL, updated_at TEXT NOT NULL)",
        "CREATE TABLE channel_ingress_events (ingress_event_id TEXT PRIMARY KEY, channel_id TEXT NOT NULL, kind TEXT NOT NULL, external_message_id TEXT NOT NULL, external_thread_id TEXT NOT NULL, external_user_id TEXT NOT NULL, text TEXT NOT NULL, attachments_json TEXT NOT NULL, created_at TEXT NOT NULL, UNIQUE(channel_id, external_message_id))",
        "CREATE TABLE channel_egress_events (egress_event_id TEXT PRIMARY KEY, channel_id TEXT NOT NULL, thread_binding_id TEXT NOT NULL, kind TEXT NOT NULL, body_text TEXT NOT NULL, created_at TEXT NOT NULL)",
        "CREATE TABLE channel_delivery_attempts (delivery_attempt_id TEXT PRIMARY KEY, egress_event_id TEXT NOT NULL, state TEXT NOT NULL, details TEXT NOT NULL, retry_count INTEGER NOT NULL DEFAULT 0, max_attempts INTEGER NOT NULL DEFAULT 3, next_attempt_at TEXT, last_error TEXT, terminal_reason TEXT, adapter_payload_hash TEXT, created_at TEXT NOT NULL, updated_at TEXT NOT NULL)",
        "INSERT INTO channels VALUES ('00000000-0000-0000-0000-000000000001', 'FEISHU', 'feishu.legacy', 'ENABLED', 'TEAM_COLLABORATION', '[\"INBOUND_TEXT\",\"OUTBOUND_TEXT\"]', '2026-07-13T00:00:00Z', '2026-07-13T00:00:00Z')",
        "INSERT INTO channel_ingress_events VALUES ('00000000-0000-0000-0000-000000000002', '00000000-0000-0000-0000-000000000001', 'MESSAGE_RECEIVED', 'legacy-message', 'legacy-thread', 'legacy-user', 'legacy text', '[]', '2026-07-13T00:00:00Z')",
        "INSERT INTO channel_egress_events VALUES ('00000000-0000-0000-0000-000000000003', '00000000-0000-0000-0000-000000000001', '00000000-0000-0000-0000-000000000004', 'ASSISTANT_RESPONSE', 'legacy reply', '2026-07-13T00:00:00Z')",
        "INSERT INTO channel_delivery_attempts VALUES ('00000000-0000-0000-0000-000000000005', '00000000-0000-0000-0000-000000000003', 'QUEUED', '', 0, 3, NULL, NULL, NULL, NULL, '2026-07-13T00:00:00Z', '2026-07-13T00:00:00Z')",
    ];
    for statement in statements {
        sqlx::query(statement).execute(&seed_pool).await?;
    }
    seed_pool.close().await;

    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let channel_id = ChannelId(uuid::Uuid::parse_str(
        "00000000-0000-0000-0000-000000000001",
    )?);
    let loaded_ingress = store
        .get_ingress_event_by_external_message_id(&channel_id, "legacy-message")
        .await?
        .expect("legacy ingress event");
    assert_eq!(loaded_ingress.external_message_id, "legacy-message");
    assert_eq!(
        store.list_delivery_attempts(10).await?[0].state,
        DeliveryAttemptState::Queued
    );

    let pool = sqlx::SqlitePool::connect(&db_url).await?;
    for column in [
        "channel_trace_id",
        "governance_decision",
        "governance_reason_code",
        "next_eligible_at",
    ] {
        assert!(
            column_exists(&pool, "channel_delivery_attempts", column).await?,
            "legacy migration missing channel_delivery_attempts.{column}"
        );
    }
    let row_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM channel_delivery_attempts")
        .fetch_one(&pool)
        .await?;
    assert_eq!(row_count, 1);
    Ok(())
}

async fn create_trace_test_channel(
    store: &SqliteRuntimeStateStore,
    adapter_id: &str,
    now: OffsetDateTime,
) -> Result<Channel> {
    store
        .upsert_channel(Channel::new(
            ChannelId(Uuid::new_v4()),
            ChannelKind::Feishu,
            adapter_id,
            ChannelRiskClass::TeamCollaboration,
            vec![
                ChannelCapability::InboundText,
                ChannelCapability::OutboundText,
            ],
            now,
        ))
        .await
}

#[tokio::test]
async fn trace_record_recovers_first_identity_across_reopen() -> Result<()> {
    let db_url = temp_sqlite_database_url("channel-v0-11-3-trace-reopen");
    let now = OffsetDateTime::now_utc();
    let first = SqliteRuntimeStateStore::connect(&db_url).await?;
    let channel = create_trace_test_channel(&first, "feishu.trace-reopen", now).await?;
    let first_trace = ChannelTraceRecord {
        channel_trace_id: ChannelTraceId(Uuid::new_v4()),
        channel_id: channel.channel_id.clone(),
        external_message_id: "message-1".to_owned(),
        created_at: now,
        updated_at: now,
    };
    let stored = first.record_channel_trace(first_trace.clone()).await?;
    assert_eq!(stored, first_trace);

    let duplicate_proposal = ChannelTraceRecord {
        channel_trace_id: ChannelTraceId(Uuid::new_v4()),
        updated_at: now + time::Duration::seconds(1),
        ..first_trace.clone()
    };
    let recovered = first.record_channel_trace(duplicate_proposal).await?;
    assert_eq!(recovered.channel_trace_id, first_trace.channel_trace_id);
    drop(first);

    let reopened = SqliteRuntimeStateStore::connect(&db_url).await?;
    assert_eq!(
        reopened
            .get_channel_trace(&first_trace.channel_trace_id)
            .await?
            .expect("trace by id"),
        first_trace
    );
    assert_eq!(
        reopened
            .get_channel_trace_by_ingress_identity(&channel.channel_id, "message-1")
            .await?
            .expect("trace by ingress identity")
            .channel_trace_id,
        first_trace.channel_trace_id
    );
    Ok(())
}

#[tokio::test]
async fn trace_list_is_deterministic_and_clamped_to_one_hundred() -> Result<()> {
    let db_url = temp_sqlite_database_url("channel-v0-11-3-trace-list");
    let now = OffsetDateTime::now_utc();
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let channel = create_trace_test_channel(&store, "feishu.trace-list", now).await?;

    for index in 0..105 {
        store
            .record_channel_trace(ChannelTraceRecord {
                channel_trace_id: ChannelTraceId(Uuid::new_v4()),
                channel_id: channel.channel_id.clone(),
                external_message_id: format!("message-{index:03}"),
                created_at: now + time::Duration::seconds(index),
                updated_at: now + time::Duration::seconds(index),
            })
            .await?;
    }

    let traces = store
        .list_channel_traces(ChannelTraceQuery {
            channel_id: Some(channel.channel_id),
            limit: usize::MAX,
        })
        .await?;
    assert_eq!(traces.len(), 100);
    assert_eq!(traces[0].external_message_id, "message-104");
    assert_eq!(traces[99].external_message_id, "message-005");
    Ok(())
}
