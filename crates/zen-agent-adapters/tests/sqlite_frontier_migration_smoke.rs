use std::path::PathBuf;
use std::str::FromStr;

use anyhow::Result;
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_adapters::SqliteRuntimeStateStore;
use zen_agent_domain::{
    CompactionCheckpointEvidence, CompactionCheckpointId, CompactionCheckpointRecord,
    CompressionLayer, SessionContextProjectionId, SessionId, SessionLifecycleState, SessionRecord,
};
use zen_agent_ports::{
    ContextProjectionStorePort, SessionProjectionPayloadEncoding, SessionStorePort,
};

#[tokio::test]
async fn old_projection_schema_migrates_repeatably_and_preserves_legacy_row() -> Result<()> {
    let db_url = temp_sqlite_database_url("v0191-m3-old-schema");
    let options = sqlx::sqlite::SqliteConnectOptions::from_str(&db_url)?.create_if_missing(true);
    let pool = sqlx::SqlitePool::connect_with(options).await?;
    sqlx::query(
        "CREATE TABLE session_context_projections (
            projection_id TEXT PRIMARY KEY,
            session_id TEXT NOT NULL UNIQUE,
            workspace_id TEXT NOT NULL,
            through_sequence_no INTEGER NOT NULL,
            source_first_sequence_no INTEGER NOT NULL,
            source_last_sequence_no INTEGER NOT NULL,
            source_event_count INTEGER NOT NULL,
            compression_reason TEXT NOT NULL,
            compressed_transcript TEXT NOT NULL,
            created_at TEXT NOT NULL,
            updated_at TEXT NOT NULL
        )",
    )
    .execute(&pool)
    .await?;
    sqlx::query(
        "INSERT INTO session_context_projections
         VALUES (?1, ?2, 'workspace-m3', 4, 1, 4, 4,
                 'legacy_projection', 'legacy', ?3, ?3)",
    )
    .bind(Uuid::from_u128(1).to_string())
    .bind(Uuid::from_u128(2).to_string())
    .bind("1970-01-01T00:00:00Z")
    .execute(&pool)
    .await?;
    drop(pool);

    let first = SqliteRuntimeStateStore::connect(&db_url).await?;
    let envelope = first
        .get_latest_session_projection_row_envelope(&SessionId(Uuid::from_u128(2)))
        .await?
        .expect("legacy row");
    assert_eq!(
        envelope.payload_encoding,
        SessionProjectionPayloadEncoding::LegacyTranscriptV0190
    );
    let inspection_pool = sqlx::SqlitePool::connect(&db_url).await?;
    let columns = sqlx::query_scalar::<_, String>(
        "SELECT name FROM pragma_table_info('session_context_projections') ORDER BY cid",
    )
    .fetch_all(&inspection_pool)
    .await?;
    assert!(columns.iter().any(|column| column == "payload_encoding"));
    drop(first);
    let _second = SqliteRuntimeStateStore::connect(&db_url).await?;
    Ok(())
}

#[tokio::test]
async fn frontier_checkpoint_lookup_uses_projection_identity_not_newest_time() -> Result<()> {
    let db_url = temp_sqlite_database_url("v0191-m3-exact-checkpoint");
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let session = fixed_session();
    store.create_session(session.clone()).await?;
    let target_projection = SessionContextProjectionId(Uuid::from_u128(10));
    let target = checkpoint(20, &session.session_id, &target_projection, 4, 4);
    let unrelated_projection = SessionContextProjectionId(Uuid::from_u128(11));
    let unrelated = checkpoint(21, &session.session_id, &unrelated_projection, 8, 99);
    store.insert_compaction_checkpoint(target.clone()).await?;
    store.insert_compaction_checkpoint(unrelated).await?;

    assert_eq!(
        store
            .get_frontier_checkpoint_by_projection_id(&target_projection)
            .await?,
        Some(target)
    );
    Ok(())
}

fn fixed_session() -> SessionRecord {
    SessionRecord {
        owner_id: zen_agent_domain::UserId::local_single_user(),
        project_id: None,
        repository_binding_id: None,
        repository_binding_version: None,
        base_sha: None,
        head_branch: None,
        session_id: SessionId(Uuid::from_u128(3)),
        workspace_id: "workspace-m3".to_owned(),
        authorization_root: std::env::temp_dir(),
        working_directory: std::env::temp_dir(),
        lifecycle_state: SessionLifecycleState::Idle,
        created_at: OffsetDateTime::UNIX_EPOCH,
        updated_at: OffsetDateTime::UNIX_EPOCH,
    }
}

fn checkpoint(
    id: u128,
    session_id: &SessionId,
    projection_id: &SessionContextProjectionId,
    frontier: i64,
    created_ordinal: i64,
) -> CompactionCheckpointRecord {
    CompactionCheckpointRecord {
        evidence: CompactionCheckpointEvidence {
            checkpoint_id: CompactionCheckpointId(Uuid::from_u128(id)),
            session_id: session_id.clone(),
            layer: CompressionLayer::PromptReplay,
            trigger_reason: "deterministic_frontier_v1".to_owned(),
            source_sequence_start: 1,
            source_sequence_end: frontier,
            input_bytes: 100,
            output_bytes: 50,
            input_units: 25,
            output_units: 10,
            retention_policy: "retain_frontier".to_owned(),
            dropped_policy: "drop_folded_delta".to_owned(),
            source_projection_id: Some(projection_id.0.to_string()),
            retry_attempt_id: None,
            created_at: OffsetDateTime::UNIX_EPOCH + time::Duration::seconds(created_ordinal),
        },
    }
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
