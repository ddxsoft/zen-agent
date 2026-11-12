use anyhow::Result;
use std::path::PathBuf;
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_adapters::SqliteRuntimeStateStore;
use zen_agent_domain::{
    CompactionCheckpointRecord, CompressionLayer, LlmCompactionAttemptRecord,
    LlmCompactionAttemptState, LlmCompactionBreakerReason, LlmCompactionBreakerRecord,
    LlmCompactionBreakerState, LlmCompactionMode, SessionContextProjectionId,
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
async fn projection_row_envelope_returns_none_or_trusted_legacy_metadata() -> Result<()> {
    let db_url = temp_sqlite_database_url("v0191-projection-row-envelope");
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let session = make_idle_session();
    store.create_session(session.clone()).await?;

    assert!(store
        .get_latest_session_projection_row_envelope(&session.session_id)
        .await?
        .is_none());

    let projection = make_projection(&session, 8, "legacy transcript");
    let projection_id = projection.projection_id.clone();
    store.upsert_latest_session_projection(projection).await?;
    let envelope = store
        .get_latest_session_projection_row_envelope(&session.session_id)
        .await?
        .expect("projection row envelope");

    envelope.validate_metadata()?;
    assert_eq!(envelope.token.session_id, session.session_id);
    assert_eq!(envelope.token.workspace_id, session.workspace_id);
    assert_eq!(envelope.token.projection_id, projection_id);
    assert_eq!(envelope.token.through_sequence_no, 8);
    assert_eq!(
        envelope.payload_encoding,
        zen_agent_ports::SessionProjectionPayloadEncoding::LegacyTranscriptV0190
    );
    assert_eq!(envelope.encoded_payload, "legacy transcript");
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

#[tokio::test]
async fn sqlite_llm_compaction_breaker_upserts_current_state_across_reopen() -> Result<()> {
    let db_url = temp_sqlite_database_url("v082-m2-breaker");
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let session = make_idle_session();
    let now = OffsetDateTime::now_utc();
    store.create_session(session.clone()).await?;

    let mut breaker = LlmCompactionBreakerRecord::new(session.session_id.clone(), true, now);
    store.upsert_llm_compaction_breaker(breaker.clone()).await?;
    breaker.state = LlmCompactionBreakerState::Open;
    breaker.reason = Some(LlmCompactionBreakerReason::ConsecutiveFailures);
    breaker.consecutive_failures = 3;
    breaker.opened_at = Some(now);
    store.upsert_llm_compaction_breaker(breaker.clone()).await?;
    drop(store);

    let reopened = SqliteRuntimeStateStore::connect(&db_url).await?;
    let loaded = reopened
        .get_llm_compaction_breaker(&session.session_id)
        .await?
        .expect("breaker");
    assert_eq!(loaded, breaker);
    Ok(())
}

#[tokio::test]
async fn sqlite_llm_compaction_attempts_are_append_only_and_latest_is_ordered() -> Result<()> {
    let db_url = temp_sqlite_database_url("v082-m2-attempts");
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let session = make_idle_session();
    store.create_session(session.clone()).await?;

    let first = LlmCompactionAttemptRecord::new(
        session.session_id.clone(),
        CompressionLayer::Microcompact,
        LlmCompactionMode::LlmAssisted,
        Some("stub".to_owned()),
        Some("model-a".to_owned()),
        1000,
        100,
        LlmCompactionAttemptState::FellBack,
        Some("provider_timeout".to_owned()),
        None,
        Some(LlmCompactionBreakerReason::ProviderTimeout),
        None,
        None,
    )?;
    let mut second = LlmCompactionAttemptRecord::new(
        session.session_id.clone(),
        CompressionLayer::ReactiveRetryCompaction,
        LlmCompactionMode::Fallback,
        Some("stub".to_owned()),
        Some("model-a".to_owned()),
        800,
        80,
        LlmCompactionAttemptState::FellBack,
        Some("consecutive_failures".to_owned()),
        None,
        Some(LlmCompactionBreakerReason::ConsecutiveFailures),
        Some(99),
        None,
    )?;
    second.created_at = first.created_at + time::Duration::seconds(1);
    store.insert_llm_compaction_attempt(first).await?;
    store.insert_llm_compaction_attempt(second.clone()).await?;
    drop(store);

    let reopened = SqliteRuntimeStateStore::connect(&db_url).await?;
    let loaded = reopened
        .get_latest_llm_compaction_attempt(&session.session_id)
        .await?
        .expect("latest attempt");
    assert_eq!(loaded, second);
    Ok(())
}

#[tokio::test]
async fn sqlite_llm_compaction_attempt_schema_excludes_raw_content_columns() -> Result<()> {
    let db_url = temp_sqlite_database_url("v082-m2-attempt-schema");
    let _store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let pool = sqlx::SqlitePool::connect(&db_url).await?;
    let columns = sqlx::query_scalar::<_, String>(
        "SELECT name FROM pragma_table_info('llm_compaction_attempts') ORDER BY cid",
    )
    .fetch_all(&pool)
    .await?;
    let joined = columns.join(" ").to_ascii_lowercase();
    for forbidden in [
        "summary",
        "prompt",
        "transcript",
        "memory",
        "secret",
        "response",
    ] {
        assert!(!joined.contains(forbidden), "forbidden column: {forbidden}");
    }
    assert!(joined.contains("attempt_id"));
    assert!(joined.contains("breaker_reason"));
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
        owner_id: zen_agent_domain::UserId::local_single_user(),
        project_id: None,
        repository_binding_id: None,
        repository_binding_version: None,
        base_sha: None,
        head_branch: None,
        session_id: SessionId(Uuid::new_v4()),
        workspace_id: "default".to_owned(),
        authorization_root: std::env::temp_dir(),
        working_directory: std::env::temp_dir(),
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
