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
    let projections = ProjectionSpy::BeyondSummary;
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

#[tokio::test]
async fn shadow_inspection_uses_one_frozen_boundary_without_storage_writes() -> Result<()> {
    let events = SubmitEventSpy::default();
    let policy = zen_agent_domain::resolve_frontier_runtime_policy(
        zen_agent_domain::FrontierRuntimeResolutionInput {
            release_default: FrontierRuntimeMode::Shadow,
            workspace_override: None,
            workspace_override_malformed: false,
            workspace_override_unsupported: false,
            kill_switch: false,
        },
    )?;
    let context =
        zen_agent_context::workflow::replay::load_read_only_prompt_context_for_frontier_policy(
            policy,
            &session_id(),
            "workspace",
            &events,
            &ProjectionSpy::CorruptJson,
            &zen_agent_core::ContextCompressionPolicy::for_p4_m2(),
            None,
        )
        .await?;
    assert_eq!(events.summary_calls.load(Ordering::SeqCst), 1);
    assert_eq!(events.append_calls.load(Ordering::SeqCst), 0);
    assert_eq!(context.latest_sequence_no, 6);
    assert!(!context.used_persisted_projection);
    assert_eq!(context.through_sequence_no, Some(2));
    assert_eq!(context.replay_events.last().unwrap().sequence_no, 6);
    assert!(context.frontier_invocation.is_none());
    Ok(())
}

#[tokio::test]
async fn legacy_inspection_rejects_projection_past_frozen_events() -> Result<()> {
    let events = SubmitEventSpy::default();
    let context =
        zen_agent_context::workflow::replay::load_legacy_session_prompt_context_read_only(
            &session_id(),
            "workspace",
            &events,
            &ProjectionSpy::BeyondSummary,
            &zen_agent_core::ContextCompressionPolicy::for_p4_m2(),
        )
        .await?;
    assert_eq!(context.latest_sequence_no, 6);
    assert_eq!(context.projection_source, "degraded");
    assert!(context.compressed_block.is_none());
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
        // The seventh event arrived after the initial summary.
        Ok((1..=7).map(runtime_event).collect())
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

// A newer row is visible via the legacy getter after the frozen envelope read.
enum ProjectionSpy {
    BeyondSummary,
    CorruptJson,
}

#[async_trait]
impl ContextProjectionStorePort for ProjectionSpy {
    async fn get_latest_session_projection_row_envelope(
        &self,
        _session_id: &SessionId,
    ) -> Result<Option<SessionProjectionRowEnvelope>> {
        Ok(None)
    }
    async fn upsert_latest_session_projection(
        &self,
        _: SessionContextProjectionRecord,
    ) -> Result<SessionContextProjectionRecord> {
        panic!("unexpected projection write")
    }
    async fn get_latest_session_projection(
        &self,
        session_id: &SessionId,
    ) -> Result<Option<SessionContextProjectionRecord>> {
        let (end, reason) = match self {
            Self::BeyondSummary => (7, "threshold_exceeded"),
            Self::CorruptJson => (2, "deterministic_frontier_v1"),
        };
        Ok(Some(SessionContextProjectionRecord::new_for_compression(
            session_id.clone(),
            "workspace".into(),
            1,
            end,
            end as usize,
            reason.into(),
            "PRIVATE_INVALID_PROJECTION".into(),
            OffsetDateTime::UNIX_EPOCH,
        )))
    }
    async fn insert_tool_output_projection(
        &self,
        _: ToolOutputContextProjectionRecord,
    ) -> Result<ToolOutputContextProjectionRecord> {
        panic!("unexpected tool projection write")
    }
    async fn get_tool_output_projection(
        &self,
        _tool_call_id: &str,
    ) -> Result<Option<ToolOutputContextProjectionRecord>> {
        Ok(None)
    }
    async fn insert_compaction_checkpoint(
        &self,
        _: CompactionCheckpointRecord,
    ) -> Result<CompactionCheckpointRecord> {
        panic!("unexpected checkpoint write")
    }
    async fn compare_and_advance_session_frontier(
        &self,
        _: zen_agent_ports::FrontierCommitCommand,
    ) -> Result<zen_agent_ports::FrontierCommitOutcome> {
        panic!("unexpected frontier commit")
    }
    async fn compare_and_repair_session_projection(
        &self,
        _: zen_agent_ports::ProjectionRepairCommand,
    ) -> Result<zen_agent_ports::ProjectionRepairOutcome> {
        panic!("unexpected projection repair")
    }
    async fn upsert_frontier_store_breaker(
        &self,
        _: zen_agent_domain::FrontierStoreBreakerRecord,
    ) -> Result<zen_agent_domain::FrontierStoreBreakerRecord> {
        panic!("unexpected frontier breaker write")
    }
    async fn insert_frontier_store_failure(
        &self,
        _: zen_agent_domain::FrontierStoreFailureEvidence,
    ) -> Result<zen_agent_domain::FrontierStoreFailureEvidence> {
        panic!("unexpected frontier failure write")
    }
    async fn upsert_llm_compaction_breaker(
        &self,
        _: zen_agent_domain::LlmCompactionBreakerRecord,
    ) -> Result<zen_agent_domain::LlmCompactionBreakerRecord> {
        panic!("unexpected compaction breaker write")
    }
    async fn insert_llm_compaction_attempt(
        &self,
        _: zen_agent_domain::LlmCompactionAttemptRecord,
    ) -> Result<zen_agent_domain::LlmCompactionAttemptRecord> {
        panic!("unexpected compaction attempt")
    }
    async fn upsert_semantic_fold_breaker(
        &self,
        _: zen_agent_domain::SemanticFoldBreakerRecord,
    ) -> Result<zen_agent_domain::SemanticFoldBreakerRecord> {
        panic!("unexpected semantic fold breaker write")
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
        payload_json: format!(r#"{{"turn_id":"turn-{sequence_no}","prompt_text":"test"}}"#),
        recorded_at: OffsetDateTime::from_unix_timestamp(sequence_no).expect("time"),
    }
}

fn session_id() -> SessionId {
    SessionId(Uuid::from_u128(1))
}
