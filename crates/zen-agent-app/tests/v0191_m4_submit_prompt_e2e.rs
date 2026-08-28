use std::sync::atomic::{AtomicUsize, Ordering};

use anyhow::Result;
use async_trait::async_trait;
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_app::{
    ensure_submit_current_user_once_for_test, prepare_bounded_submit_frontier_for_test,
    ReplayProjectionDecodeStatus,
};
use zen_agent_domain::{
    CompactionCheckpointRecord, FrontierRuntimeMode, ModelMessage, ReplayLoadBudget,
    ReplayLoadTarget, RuntimeEventId, RuntimeEventKind, RuntimeEventRecord,
    SessionContextProjectionRecord, SessionId, ToolOutputContextProjectionRecord,
};
use zen_agent_ports::{
    ContextProjectionStorePort, RuntimeEventReplayMetadata, RuntimeEventStorePort,
    SessionProjectionRowEnvelope, SessionRuntimeEventSummary,
};

#[tokio::test]
async fn bounded_submit_freezes_pre_user_target_without_unbounded_replay() -> Result<()> {
    let events = SubmitEventSpy::default();
    let projections = EmptyProjectionStore;
    let prepared = prepare_bounded_submit_frontier_for_test(
        FrontierRuntimeMode::Bounded,
        &session_id(),
        &events,
        &projections,
        ReplayLoadBudget::new(16, 4, 16_384, 4_096)?,
    )
    .await?;
    assert_eq!(prepared.snapshot.target(), ReplayLoadTarget::Through(6));
    assert!(matches!(
        prepared.projection,
        ReplayProjectionDecodeStatus::Absent
    ));
    assert_eq!(events.summary_calls.load(Ordering::SeqCst), 1);
    assert_eq!(events.unbounded_calls.load(Ordering::SeqCst), 0);

    events.append_event(runtime_event(7)).await?;
    assert_eq!(prepared.snapshot.target(), ReplayLoadTarget::Through(6));
    assert_eq!(events.append_calls.load(Ordering::SeqCst), 1);
    Ok(())
}

#[test]
fn current_user_is_protected_and_present_exactly_once() -> Result<()> {
    let messages = ensure_submit_current_user_once_for_test(
        vec![
            ModelMessage::system("frontier"),
            ModelMessage::assistant("prior"),
        ],
        "current-user",
        false,
    )?;
    assert_eq!(
        messages
            .iter()
            .filter(|message| message.content == "current-user")
            .count(),
        1
    );
    let already_present = ensure_submit_current_user_once_for_test(messages, "current-user", true)?;
    assert_eq!(
        already_present
            .iter()
            .filter(|message| message.content == "current-user")
            .count(),
        1
    );
    let repeated_text = ensure_submit_current_user_once_for_test(
        vec![ModelMessage::user("current-user")],
        "current-user",
        false,
    )?;
    assert_eq!(
        repeated_text.len(),
        2,
        "historical equal text is durable truth"
    );
    assert!(ensure_submit_current_user_once_for_test(
        vec![ModelMessage::assistant("not-current-user")],
        "current-user",
        true,
    )
    .is_err());
    Ok(())
}

#[derive(Default)]
struct SubmitEventSpy {
    summary_calls: AtomicUsize,
    unbounded_calls: AtomicUsize,
    append_calls: AtomicUsize,
}

#[async_trait]
impl RuntimeEventStorePort for SubmitEventSpy {
    async fn append_event(&self, event: RuntimeEventRecord) -> Result<RuntimeEventRecord> {
        self.append_calls.fetch_add(1, Ordering::SeqCst);
        Ok(event)
    }
    async fn list_session_events(
        &self,
        _session_id: &SessionId,
    ) -> Result<Vec<RuntimeEventRecord>> {
        self.unbounded_calls.fetch_add(1, Ordering::SeqCst);
        Ok(Vec::new())
    }
    async fn summarize_session_events(
        &self,
        _session_id: &SessionId,
    ) -> Result<SessionRuntimeEventSummary> {
        self.summary_calls.fetch_add(1, Ordering::SeqCst);
        Ok(SessionRuntimeEventSummary {
            event_count: 6,
            last_sequence_no: Some(6),
            last_event_kind: None,
            last_recorded_at: None,
        })
    }
    async fn list_session_events_after(
        &self,
        _session_id: &SessionId,
        _after_sequence_no: i64,
    ) -> Result<Vec<RuntimeEventRecord>> {
        self.unbounded_calls.fetch_add(1, Ordering::SeqCst);
        Ok(Vec::new())
    }
    async fn list_session_events_after_bounded(
        &self,
        _session_id: &SessionId,
        _after_sequence_no: i64,
        _limit: usize,
    ) -> Result<Vec<RuntimeEventRecord>> {
        Ok(Vec::new())
    }
    async fn list_session_events_by_kinds(
        &self,
        _session_id: &SessionId,
        _event_kinds: &[&str],
    ) -> Result<Vec<RuntimeEventRecord>> {
        Ok(Vec::new())
    }
    async fn list_session_event_replay_metadata_page(
        &self,
        _session_id: &SessionId,
        _after_sequence_no: Option<i64>,
        _through_sequence_no: i64,
        _limit: usize,
    ) -> Result<Vec<RuntimeEventReplayMetadata>> {
        Ok(Vec::new())
    }
    async fn materialize_session_events_by_ids(
        &self,
        _session_id: &SessionId,
        _event_ids: &[RuntimeEventId],
    ) -> Result<Vec<RuntimeEventRecord>> {
        Ok(Vec::new())
    }
}

struct EmptyProjectionStore;

#[async_trait]
impl ContextProjectionStorePort for EmptyProjectionStore {
    async fn get_latest_session_projection_row_envelope(
        &self,
        _session_id: &SessionId,
    ) -> Result<Option<SessionProjectionRowEnvelope>> {
        Ok(None)
    }
    async fn upsert_latest_session_projection(
        &self,
        projection: SessionContextProjectionRecord,
    ) -> Result<SessionContextProjectionRecord> {
        Ok(projection)
    }
    async fn get_latest_session_projection(
        &self,
        _session_id: &SessionId,
    ) -> Result<Option<SessionContextProjectionRecord>> {
        Ok(None)
    }
    async fn insert_tool_output_projection(
        &self,
        projection: ToolOutputContextProjectionRecord,
    ) -> Result<ToolOutputContextProjectionRecord> {
        Ok(projection)
    }
    async fn get_tool_output_projection(
        &self,
        _tool_call_id: &str,
    ) -> Result<Option<ToolOutputContextProjectionRecord>> {
        Ok(None)
    }
    async fn insert_compaction_checkpoint(
        &self,
        checkpoint: CompactionCheckpointRecord,
    ) -> Result<CompactionCheckpointRecord> {
        Ok(checkpoint)
    }
    async fn get_latest_compaction_checkpoint(
        &self,
        _session_id: &SessionId,
    ) -> Result<Option<CompactionCheckpointRecord>> {
        Ok(None)
    }
}

fn runtime_event(sequence_no: i64) -> RuntimeEventRecord {
    RuntimeEventRecord {
        event_id: RuntimeEventId(Uuid::from_u128(sequence_no as u128)),
        session_id: session_id(),
        sequence_no,
        event_kind: RuntimeEventKind::UserPromptSubmitted,
        payload_json: "{}".to_owned(),
        recorded_at: OffsetDateTime::from_unix_timestamp(sequence_no).expect("time"),
    }
}

fn session_id() -> SessionId {
    SessionId(Uuid::from_u128(1))
}
