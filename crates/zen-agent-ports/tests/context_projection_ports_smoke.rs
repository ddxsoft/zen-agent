use anyhow::Result;
use async_trait::async_trait;
use std::sync::{Arc, Mutex};
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_domain::{
    CompactionCheckpointRecord, CompressionLayer, LlmCompactionAttemptRecord,
    LlmCompactionAttemptState, LlmCompactionBreakerReason, LlmCompactionBreakerRecord,
    LlmCompactionBreakerState, LlmCompactionMode, SessionContextProjectionId,
    SessionContextProjectionRecord, SessionId, ToolOutputCompactionEvidence,
    ToolOutputCompactionRule, ToolOutputContextProjectionRecord,
};
use zen_agent_ports::ContextProjectionStorePort;

#[derive(Clone, Default)]
struct InMemoryProjectionStore {
    projection: Arc<Mutex<Option<SessionContextProjectionRecord>>>,
    tool_projection: Arc<Mutex<Option<ToolOutputContextProjectionRecord>>>,
    checkpoint: Arc<Mutex<Option<CompactionCheckpointRecord>>>,
    breaker: Arc<Mutex<Option<LlmCompactionBreakerRecord>>>,
    attempts: Arc<Mutex<Vec<LlmCompactionAttemptRecord>>>,
}

#[async_trait]
impl ContextProjectionStorePort for InMemoryProjectionStore {
    async fn upsert_latest_session_projection(
        &self,
        projection: SessionContextProjectionRecord,
    ) -> Result<SessionContextProjectionRecord> {
        *self.projection.lock().expect("projection lock poisoned") = Some(projection.clone());
        Ok(projection)
    }

    async fn get_latest_session_projection(
        &self,
        _session_id: &SessionId,
    ) -> Result<Option<SessionContextProjectionRecord>> {
        Ok(self
            .projection
            .lock()
            .expect("projection lock poisoned")
            .clone())
    }

    async fn insert_tool_output_projection(
        &self,
        projection: ToolOutputContextProjectionRecord,
    ) -> Result<ToolOutputContextProjectionRecord> {
        *self
            .tool_projection
            .lock()
            .expect("tool projection lock poisoned") = Some(projection.clone());
        Ok(projection)
    }

    async fn get_tool_output_projection(
        &self,
        _tool_call_id: &str,
    ) -> Result<Option<ToolOutputContextProjectionRecord>> {
        Ok(self
            .tool_projection
            .lock()
            .expect("tool projection lock poisoned")
            .clone())
    }

    async fn insert_compaction_checkpoint(
        &self,
        checkpoint: CompactionCheckpointRecord,
    ) -> Result<CompactionCheckpointRecord> {
        *self.checkpoint.lock().expect("checkpoint lock poisoned") = Some(checkpoint.clone());
        Ok(checkpoint)
    }

    async fn get_latest_compaction_checkpoint(
        &self,
        _session_id: &SessionId,
    ) -> Result<Option<CompactionCheckpointRecord>> {
        Ok(self
            .checkpoint
            .lock()
            .expect("checkpoint lock poisoned")
            .clone())
    }

    async fn upsert_llm_compaction_breaker(
        &self,
        breaker: LlmCompactionBreakerRecord,
    ) -> Result<LlmCompactionBreakerRecord> {
        *self.breaker.lock().expect("breaker lock poisoned") = Some(breaker.clone());
        Ok(breaker)
    }

    async fn get_llm_compaction_breaker(
        &self,
        _session_id: &SessionId,
    ) -> Result<Option<LlmCompactionBreakerRecord>> {
        Ok(self.breaker.lock().expect("breaker lock poisoned").clone())
    }

    async fn insert_llm_compaction_attempt(
        &self,
        attempt: LlmCompactionAttemptRecord,
    ) -> Result<LlmCompactionAttemptRecord> {
        self.attempts
            .lock()
            .expect("attempts lock poisoned")
            .push(attempt.clone());
        Ok(attempt)
    }

    async fn get_latest_llm_compaction_attempt(
        &self,
        _session_id: &SessionId,
    ) -> Result<Option<LlmCompactionAttemptRecord>> {
        Ok(self
            .attempts
            .lock()
            .expect("attempts lock poisoned")
            .last()
            .cloned())
    }
}

#[tokio::test]
async fn projection_store_port_roundtrips_latest_projection() -> Result<()> {
    let store = InMemoryProjectionStore::default();
    let projection = SessionContextProjectionRecord {
        projection_id: SessionContextProjectionId(Uuid::nil()),
        session_id: SessionId(Uuid::from_u128(9)),
        workspace_id: "default".to_owned(),
        through_sequence_no: 8,
        source_first_sequence_no: 1,
        source_last_sequence_no: 8,
        source_event_count: 8,
        compression_reason: "legacy_projection".to_owned(),
        compressed_transcript: "Earlier transcript context".to_owned(),
        created_at: OffsetDateTime::UNIX_EPOCH,
        updated_at: OffsetDateTime::UNIX_EPOCH,
    };

    store
        .upsert_latest_session_projection(projection.clone())
        .await?;
    let loaded = store
        .get_latest_session_projection(&projection.session_id)
        .await?
        .expect("projection should exist");

    assert_eq!(loaded.through_sequence_no, 8);
    assert_eq!(loaded.compressed_transcript, "Earlier transcript context");
    Ok(())
}

#[tokio::test]
async fn projection_store_port_roundtrips_tool_output_projection() -> Result<()> {
    let store = InMemoryProjectionStore::default();
    let projection = ToolOutputContextProjectionRecord::new(
        SessionId(Uuid::from_u128(11)),
        "task-1",
        "tool-call-1",
        "native.shell.run",
        "{\"stdout\":\"full output\"}",
        "{\"summary_kind\":\"shell_head_tail\"}",
        ToolOutputCompactionEvidence::new(
            "tool-call-1",
            "native.shell.run",
            ToolOutputCompactionRule::ShellOutputHeadTail,
            24,
            16,
            None,
        )?,
    )?;

    store
        .insert_tool_output_projection(projection.clone())
        .await?;
    let loaded = store
        .get_tool_output_projection("tool-call-1")
        .await?
        .expect("tool projection should exist");

    assert_eq!(loaded.tool_call_id, "tool-call-1");
    assert_eq!(loaded.tool_name, "native.shell.run");
    assert_eq!(loaded.evidence.rule.as_str(), "shell_output_head_tail");
    Ok(())
}

#[tokio::test]
async fn projection_store_port_roundtrips_compaction_checkpoint() -> Result<()> {
    let store = InMemoryProjectionStore::default();
    let checkpoint = CompactionCheckpointRecord::new(
        SessionId(Uuid::from_u128(17)),
        CompressionLayer::Microcompact,
        "threshold_exceeded",
        2,
        9,
        512,
        192,
        128,
        64,
        "retain recent assistant summary",
        "drop repeated tool noise",
        Some("projection-17".to_owned()),
        None,
    )?;

    store
        .insert_compaction_checkpoint(checkpoint.clone())
        .await?;
    let loaded = store
        .get_latest_compaction_checkpoint(&checkpoint.evidence.session_id)
        .await?
        .expect("checkpoint should exist");

    assert_eq!(loaded.evidence.layer.as_str(), "microcompact");
    assert_eq!(loaded.evidence.source_sequence_start, 2);
    assert_eq!(loaded.evidence.source_sequence_end, 9);
    assert_eq!(
        loaded.evidence.source_projection_id.as_deref(),
        Some("projection-17")
    );
    Ok(())
}

#[tokio::test]
async fn projection_store_port_roundtrips_llm_compaction_breaker_and_latest_attempt() -> Result<()>
{
    let store = InMemoryProjectionStore::default();
    let session_id = SessionId(Uuid::from_u128(23));
    let now = OffsetDateTime::now_utc();
    let closed = LlmCompactionBreakerRecord::new(session_id.clone(), true, now);
    store.upsert_llm_compaction_breaker(closed).await?;

    let mut opened = LlmCompactionBreakerRecord::new(session_id.clone(), true, now);
    opened.state = LlmCompactionBreakerState::Open;
    opened.reason = Some(LlmCompactionBreakerReason::ConsecutiveFailures);
    opened.consecutive_failures = 3;
    opened.opened_at = Some(now);
    store.upsert_llm_compaction_breaker(opened.clone()).await?;

    let first = LlmCompactionAttemptRecord::new(
        session_id.clone(),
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
    let second = LlmCompactionAttemptRecord::new(
        session_id.clone(),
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
        None,
        None,
    )?;
    store.insert_llm_compaction_attempt(first).await?;
    store.insert_llm_compaction_attempt(second.clone()).await?;

    assert_eq!(
        store
            .get_llm_compaction_breaker(&session_id)
            .await?
            .expect("breaker"),
        opened
    );
    assert_eq!(
        store
            .get_latest_llm_compaction_attempt(&session_id)
            .await?
            .expect("latest attempt"),
        second
    );
    Ok(())
}
