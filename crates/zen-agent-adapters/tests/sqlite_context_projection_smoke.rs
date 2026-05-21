use anyhow::Result;
use std::path::PathBuf;
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_adapters::SqliteRuntimeStateStore;
use zen_agent_domain::{
    CompactionCheckpointRecord, CompressionLayer, SessionContextProjectionId,
    SessionContextProjectionRecord, SessionId, SessionLifecycleState, SessionRecord,
    ToolOutputCompactionEvidence, ToolOutputCompactionRule, ToolOutputContextProjectionRecord,
};
use zen_agent_ports::{ContextProjectionStorePort, SessionStorePort};

#[tokio::test]
async fn sqlite_projection_store_persists_latest_projection_across_reopen() -> Result<()> {
    let db_url = temp_sqlite_database_url("context-projection");
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let session = make_idle_session();

    store.create_session(session.clone()).await?;
    store
        .upsert_latest_session_projection(make_projection(
            &session,
            8,
            "Earlier transcript context",
        ))
        .await?;
    drop(store);

    let reopened = SqliteRuntimeStateStore::connect(&db_url).await?;
    let projection = reopened
        .get_latest_session_projection(&session.session_id)
        .await?
        .expect("projection should exist");

    assert_eq!(projection.through_sequence_no, 8);
    assert!(projection
        .compressed_transcript
        .contains("Earlier transcript context"));
    Ok(())
}

#[tokio::test]
async fn sqlite_context_projection_roundtrips_compression_metadata() -> Result<()> {
    let db_url = temp_sqlite_database_url("m3-context-projection");
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let session = make_idle_session();
    let now = OffsetDateTime::now_utc();

    store.create_session(session.clone()).await?;
    let stored = store
        .upsert_latest_session_projection(SessionContextProjectionRecord::new_for_compression(
            session.session_id.clone(),
            session.workspace_id.clone(),
            2,
            9,
            6,
            "threshold_exceeded".to_owned(),
            "COMPRESSED CONTEXT".to_owned(),
            now,
        ))
        .await?;
    let loaded = store
        .get_latest_session_projection(&session.session_id)
        .await?
        .expect("projection");

    assert_eq!(
        loaded.source_first_sequence_no,
        stored.source_first_sequence_no
    );
    assert_eq!(
        loaded.source_last_sequence_no,
        stored.source_last_sequence_no
    );
    assert_eq!(loaded.source_event_count, stored.source_event_count);
    assert_eq!(loaded.compression_reason, "threshold_exceeded");
    Ok(())
}

#[tokio::test]
async fn sqlite_projection_store_replaces_latest_projection_lifecycle_metadata() -> Result<()> {
    let db_url = temp_sqlite_database_url("v031-m1-projection-replace");
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let session = make_idle_session();
    let now = OffsetDateTime::now_utc();

    store.create_session(session.clone()).await?;
    store
        .upsert_latest_session_projection(SessionContextProjectionRecord::new_for_compression(
            session.session_id.clone(),
            session.workspace_id.clone(),
            1,
            4,
            4,
            "threshold_exceeded".to_owned(),
            "old".to_owned(),
            now,
        ))
        .await?;
    store
        .upsert_latest_session_projection(SessionContextProjectionRecord::new_for_compression(
            session.session_id.clone(),
            session.workspace_id.clone(),
            5,
            9,
            5,
            "threshold_exceeded".to_owned(),
            "new".to_owned(),
            now,
        ))
        .await?;

    let loaded = store
        .get_latest_session_projection(&session.session_id)
        .await?
        .expect("projection");

    assert_eq!(loaded.source_first_sequence_no, 5);
    assert_eq!(loaded.source_last_sequence_no, 9);
    assert_eq!(loaded.through_sequence_no, 9);
    assert_eq!(loaded.source_event_count, 5);
    assert_eq!(loaded.compressed_transcript, "new");
    Ok(())
}

#[tokio::test]
async fn sqlite_projection_boundaries_survive_reopen_for_tail_replay() -> Result<()> {
    let db_url = temp_sqlite_database_url("m4-projection-boundaries");
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let session = make_idle_session();
    let now = OffsetDateTime::now_utc();

    store.create_session(session.clone()).await?;
    store
        .upsert_latest_session_projection(SessionContextProjectionRecord::new_for_compression(
            session.session_id.clone(),
            session.workspace_id.clone(),
            12,
            34,
            23,
            "threshold_exceeded".to_owned(),
            "COMPRESSED CONTEXT".to_owned(),
            now,
        ))
        .await?;
    drop(store);

    let reopened = SqliteRuntimeStateStore::connect(&db_url).await?;
    let projection = reopened
        .get_latest_session_projection(&session.session_id)
        .await?
        .expect("projection");

    assert_eq!(projection.through_sequence_no, 34);
    assert_eq!(projection.source_first_sequence_no, 12);
    assert_eq!(projection.source_last_sequence_no, 34);
    assert_eq!(projection.source_event_count, 23);

    Ok(())
}

#[tokio::test]
async fn sqlite_compaction_evidence_persists_separately_from_original_tool_output() -> Result<()> {
    let db_url = temp_sqlite_database_url("v053-m1-compaction");
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let session = make_idle_session();

    store.create_session(session.clone()).await?;
    let record = ToolOutputContextProjectionRecord::new(
        session.session_id.clone(),
        "task-1",
        "tool-call-1",
        "native.shell.run",
        "{\"stdout\":\"full output\"}",
        "{\"stdout\":\"summary\"}",
        ToolOutputCompactionEvidence::new(
            "tool-call-1",
            "native.shell.run",
            ToolOutputCompactionRule::ShellOutputHeadTail,
            1024,
            128,
            None,
        )?,
    )?;

    store.insert_tool_output_projection(record).await?;
    drop(store);

    let reopened = SqliteRuntimeStateStore::connect(&db_url).await?;
    let loaded = reopened
        .get_tool_output_projection("tool-call-1")
        .await?
        .expect("projection should survive reopen");

    assert_eq!(loaded.original_output_json, "{\"stdout\":\"full output\"}");
    assert_eq!(loaded.compacted_output_json, "{\"stdout\":\"summary\"}");
    assert_eq!(loaded.evidence.rule.as_str(), "shell_output_head_tail");
    Ok(())
}

#[tokio::test]
async fn sqlite_compaction_checkpoint_persists_latest_checkpoint_across_reopen() -> Result<()> {
    let db_url = temp_sqlite_database_url("v0615-m1-checkpoint");
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let session = make_idle_session();

    store.create_session(session.clone()).await?;
    let record = CompactionCheckpointRecord::new(
        session.session_id.clone(),
        CompressionLayer::Microcompact,
        "threshold_warn",
        2,
        8,
        4096,
        1024,
        1200,
        320,
        "retain_decisions",
        "drop_repeated_tool_noise",
        None,
        None,
    )?;
    let checkpoint_id = record.evidence.checkpoint_id.clone();

    store.insert_compaction_checkpoint(record).await?;
    drop(store);

    let reopened = SqliteRuntimeStateStore::connect(&db_url).await?;
    let loaded = reopened
        .get_latest_compaction_checkpoint(&session.session_id)
        .await?
        .expect("checkpoint should survive reopen");

    assert_eq!(loaded.evidence.checkpoint_id, checkpoint_id);
    assert_eq!(loaded.evidence.layer.as_str(), "microcompact");
    assert_eq!(loaded.evidence.trigger_reason, "threshold_warn");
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

fn make_idle_session() -> SessionRecord {
    let now = OffsetDateTime::now_utc();
    SessionRecord {
        session_id: SessionId(Uuid::new_v4()),
        workspace_id: "default".to_owned(),
        lifecycle_state: SessionLifecycleState::Idle,
        created_at: now,
        updated_at: now,
    }
}

fn make_projection(
    session: &SessionRecord,
    through_sequence_no: i64,
    compressed_transcript: &str,
) -> SessionContextProjectionRecord {
    SessionContextProjectionRecord {
        projection_id: SessionContextProjectionId(Uuid::new_v4()),
        session_id: session.session_id.clone(),
        workspace_id: session.workspace_id.clone(),
        through_sequence_no,
        source_first_sequence_no: 1,
        source_last_sequence_no: through_sequence_no,
        source_event_count: through_sequence_no as usize,
        compression_reason: "legacy_projection".to_owned(),
        compressed_transcript: compressed_transcript.to_owned(),
        created_at: OffsetDateTime::now_utc(),
        updated_at: OffsetDateTime::now_utc(),
    }
}
