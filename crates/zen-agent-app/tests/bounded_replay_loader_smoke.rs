use std::sync::atomic::{AtomicUsize, Ordering};

use anyhow::{bail, Result};
use async_trait::async_trait;
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_app::{
    upper_bound_units_for_bytes_for_test, ReplayLoadStopReason, ReplayWindowLoadRequest,
    ReplayWindowLoader, StoreReplayWindowLoader,
};
use zen_agent_domain::{
    ReplayInvocationLoadContext, ReplayLoadBudget, ReplayLoadChargeError, ReplayLoadSnapshot,
    ReplayLoadState, ReplayLoadTarget, RuntimeEventId, RuntimeEventKind, RuntimeEventRecord,
    SessionId, SourceSequenceRange,
};
use zen_agent_ports::{
    RuntimeEventReplayMetadata, RuntimeEventStorePort, SessionRuntimeEventSummary,
};

fn session_id() -> SessionId {
    SessionId(Uuid::from_u128(1))
}

fn event(sequence_no: i64, payload: &str) -> RuntimeEventRecord {
    RuntimeEventRecord {
        event_id: RuntimeEventId(Uuid::from_u128(100 + sequence_no as u128)),
        session_id: session_id(),
        sequence_no,
        event_kind: RuntimeEventKind::AssistantDelta,
        payload_json: payload.to_owned(),
        recorded_at: OffsetDateTime::UNIX_EPOCH + time::Duration::seconds(sequence_no),
    }
}

fn invocation(
    base: Option<i64>,
    target: ReplayLoadTarget,
    budget: ReplayLoadBudget,
) -> Result<ReplayInvocationLoadContext> {
    Ok(ReplayInvocationLoadContext::new(ReplayLoadSnapshot::new(
        base, target, budget,
    )?))
}

struct ScriptedStore {
    events: Vec<RuntimeEventRecord>,
    metadata_calls: AtomicUsize,
    materialize_calls: AtomicUsize,
    unbounded_calls: AtomicUsize,
    corrupt_materialization: bool,
}

impl ScriptedStore {
    fn new(events: Vec<RuntimeEventRecord>) -> Self {
        Self {
            events,
            metadata_calls: AtomicUsize::new(0),
            materialize_calls: AtomicUsize::new(0),
            unbounded_calls: AtomicUsize::new(0),
            corrupt_materialization: false,
        }
    }

    fn corrupt(events: Vec<RuntimeEventRecord>) -> Self {
        Self {
            corrupt_materialization: true,
            ..Self::new(events)
        }
    }
}

#[async_trait]
impl RuntimeEventStorePort for ScriptedStore {
    async fn append_event(&self, _event: RuntimeEventRecord) -> Result<RuntimeEventRecord> {
        bail!("append unused")
    }

    async fn list_session_events(
        &self,
        _session_id: &SessionId,
    ) -> Result<Vec<RuntimeEventRecord>> {
        self.unbounded_calls.fetch_add(1, Ordering::SeqCst);
        Ok(self.events.clone())
    }

    async fn summarize_session_events(
        &self,
        _session_id: &SessionId,
    ) -> Result<SessionRuntimeEventSummary> {
        bail!("summary unused")
    }

    async fn list_session_events_after(
        &self,
        _session_id: &SessionId,
        _after_sequence_no: i64,
    ) -> Result<Vec<RuntimeEventRecord>> {
        self.unbounded_calls.fetch_add(1, Ordering::SeqCst);
        Ok(self.events.clone())
    }

    async fn list_session_events_after_bounded(
        &self,
        _session_id: &SessionId,
        _after_sequence_no: i64,
        _limit: usize,
    ) -> Result<Vec<RuntimeEventRecord>> {
        bail!("legacy bounded read unused")
    }

    async fn list_session_events_by_kinds(
        &self,
        _session_id: &SessionId,
        _event_kinds: &[&str],
    ) -> Result<Vec<RuntimeEventRecord>> {
        bail!("kind read unused")
    }

    async fn list_session_event_replay_metadata_page(
        &self,
        requested_session_id: &SessionId,
        after_sequence_no: Option<i64>,
        through_sequence_no: i64,
        limit: usize,
    ) -> Result<Vec<RuntimeEventReplayMetadata>> {
        self.metadata_calls.fetch_add(1, Ordering::SeqCst);
        Ok(self
            .events
            .iter()
            .filter(|event| {
                event.session_id == *requested_session_id
                    && after_sequence_no.is_none_or(|cursor| event.sequence_no > cursor)
                    && event.sequence_no <= through_sequence_no
            })
            .take(limit)
            .map(|event| RuntimeEventReplayMetadata {
                event_id: event.event_id.clone(),
                sequence_no: event.sequence_no,
                event_kind: event.event_kind.clone(),
                payload_utf8_bytes: event.payload_json.len(),
                recorded_at: event.recorded_at,
            })
            .collect())
    }

    async fn materialize_session_events_by_ids(
        &self,
        requested_session_id: &SessionId,
        event_ids: &[RuntimeEventId],
    ) -> Result<Vec<RuntimeEventRecord>> {
        self.materialize_calls.fetch_add(1, Ordering::SeqCst);
        let mut materialized = self
            .events
            .iter()
            .filter(|event| {
                event.session_id == *requested_session_id && event_ids.contains(&event.event_id)
            })
            .cloned()
            .collect::<Vec<_>>();
        if self.corrupt_materialization {
            materialized[0].payload_json.push('!');
        }
        Ok(materialized)
    }
}

#[tokio::test]
async fn empty_target_reads_nothing_and_is_caught_up() -> Result<()> {
    let store = ScriptedStore::new(Vec::new());
    let loader = StoreReplayWindowLoader::new(&store);
    let mut invocation = invocation(
        None,
        ReplayLoadTarget::Empty,
        ReplayLoadBudget::new(1, 1, 1, 1)?,
    )?;

    let output = loader
        .load_window(
            &mut invocation,
            ReplayWindowLoadRequest::new(session_id(), None, 1),
        )
        .await?;

    assert_eq!(output.state, ReplayLoadState::CaughtUp);
    assert!(output.durable_events.is_empty());
    assert_eq!(store.metadata_calls.load(Ordering::SeqCst), 0);
    assert_eq!(store.materialize_calls.load(Ordering::SeqCst), 0);
    Ok(())
}

#[tokio::test]
async fn metadata_is_charged_before_selected_payload_materialization_across_pages() -> Result<()> {
    let store = ScriptedStore::new(vec![event(3, "aa"), event(4, "bbb"), event(5, "cccc")]);
    let loader = StoreReplayWindowLoader::new(&store);
    let mut invocation = invocation(
        Some(2),
        ReplayLoadTarget::Through(5),
        ReplayLoadBudget::new(3, 2, 64, 32)?,
    )?;

    let output = loader
        .load_window(
            &mut invocation,
            ReplayWindowLoadRequest::new(session_id(), Some(2), 2),
        )
        .await?;

    assert_eq!(output.state, ReplayLoadState::CaughtUp);
    assert_eq!(output.loaded_range, Some(SourceSequenceRange::new(3, 5)?));
    assert_eq!(invocation.ledger().consumed_pages(), 2);
    assert_eq!(invocation.ledger().consumed_events(), 3);
    assert_eq!(store.metadata_calls.load(Ordering::SeqCst), 2);
    assert_eq!(store.materialize_calls.load(Ordering::SeqCst), 1);
    assert_eq!(store.unbounded_calls.load(Ordering::SeqCst), 0);
    Ok(())
}

#[tokio::test]
async fn unicode_payload_upper_bound_is_not_undercharged() -> Result<()> {
    let payload = "太乙🙂";
    let store = ScriptedStore::new(vec![event(1, payload)]);
    let loader = StoreReplayWindowLoader::new(&store);
    let mut invocation = invocation(
        None,
        ReplayLoadTarget::Through(1),
        ReplayLoadBudget::new(1, 1, payload.len(), 32)?,
    )?;

    loader
        .load_window(
            &mut invocation,
            ReplayWindowLoadRequest::new(session_id(), None, 1),
        )
        .await?;

    assert_eq!(invocation.ledger().consumed_payload_bytes(), payload.len());
    assert_eq!(
        invocation.ledger().consumed_estimated_units(),
        upper_bound_units_for_bytes_for_test(payload.len())
    );
    Ok(())
}

#[tokio::test]
async fn gap_returns_unrepairable_without_crossing_it() -> Result<()> {
    let store = ScriptedStore::new(vec![event(1, "one"), event(3, "three")]);
    let loader = StoreReplayWindowLoader::new(&store);
    let mut invocation = invocation(
        None,
        ReplayLoadTarget::Through(3),
        ReplayLoadBudget::new(3, 2, 64, 32)?,
    )?;

    let output = loader
        .load_window(
            &mut invocation,
            ReplayWindowLoadRequest::new(session_id(), None, 3),
        )
        .await?;

    assert_eq!(output.state, ReplayLoadState::UnrepairableGap);
    assert_eq!(output.gap.expect("gap").expected_next, 2);
    assert_eq!(output.durable_events.len(), 1);
    assert_eq!(invocation.ledger().consumed_events(), 1);
    Ok(())
}

#[tokio::test]
async fn event_budget_exhaustion_materializes_only_the_charged_prefix() -> Result<()> {
    let store = ScriptedStore::new(vec![event(1, "one"), event(2, "two"), event(3, "three")]);
    let loader = StoreReplayWindowLoader::new(&store);
    let mut invocation = invocation(
        None,
        ReplayLoadTarget::Through(3),
        ReplayLoadBudget::new(2, 2, 64, 32)?,
    )?;

    let output = loader
        .load_window(
            &mut invocation,
            ReplayWindowLoadRequest::new(session_id(), None, 2),
        )
        .await?;

    assert_eq!(output.state, ReplayLoadState::Deferred);
    assert_eq!(output.durable_events.len(), 2);
    assert_eq!(
        output.stop_reason,
        Some(ReplayLoadStopReason::ReplayLoadBudgetExhausted(
            ReplayLoadChargeError::EventLimit
        ))
    );
    assert_eq!(invocation.ledger().consumed_events(), 2);
    Ok(())
}

#[tokio::test]
async fn oversized_single_event_is_not_materialized() -> Result<()> {
    let store = ScriptedStore::new(vec![event(1, "oversized")]);
    let loader = StoreReplayWindowLoader::new(&store);
    let mut invocation = invocation(
        None,
        ReplayLoadTarget::Through(1),
        ReplayLoadBudget::new(1, 1, 4, 32)?,
    )?;

    let output = loader
        .load_window(
            &mut invocation,
            ReplayWindowLoadRequest::new(session_id(), None, 1),
        )
        .await?;

    assert_eq!(output.state, ReplayLoadState::Deferred);
    assert!(matches!(
        output.stop_reason,
        Some(ReplayLoadStopReason::OversizedReplayEvent { .. })
    ));
    assert_eq!(store.materialize_calls.load(Ordering::SeqCst), 0);
    assert_eq!(invocation.ledger().consumed_events(), 0);
    Ok(())
}

#[tokio::test]
async fn materialized_payload_must_match_precharged_metadata() -> Result<()> {
    let store = ScriptedStore::corrupt(vec![event(1, "one")]);
    let loader = StoreReplayWindowLoader::new(&store);
    let mut invocation = invocation(
        None,
        ReplayLoadTarget::Through(1),
        ReplayLoadBudget::new(1, 1, 8, 8)?,
    )?;

    let error = loader
        .load_window(
            &mut invocation,
            ReplayWindowLoadRequest::new(session_id(), None, 1),
        )
        .await
        .expect_err("mismatched materialization must fail");

    assert!(error.to_string().contains("metadata"));
    Ok(())
}

#[tokio::test]
async fn loader_never_crosses_the_frozen_target() -> Result<()> {
    let store = ScriptedStore::new(vec![event(1, "one"), event(2, "two")]);
    let loader = StoreReplayWindowLoader::new(&store);
    let mut invocation = invocation(
        None,
        ReplayLoadTarget::Through(1),
        ReplayLoadBudget::new(2, 2, 64, 32)?,
    )?;

    let output = loader
        .load_window(
            &mut invocation,
            ReplayWindowLoadRequest::new(session_id(), None, 2),
        )
        .await?;

    assert_eq!(output.loaded_range, Some(SourceSequenceRange::new(1, 1)?));
    assert_eq!(output.durable_events.len(), 1);
    assert_eq!(invocation.ledger().consumed_events(), 1);
    Ok(())
}
