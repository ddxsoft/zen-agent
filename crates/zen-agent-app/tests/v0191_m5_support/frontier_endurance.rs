use std::sync::atomic::{AtomicUsize, Ordering};

use anyhow::{bail, Result};
use async_trait::async_trait;
use sha2::{Digest, Sha256};
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_adapters::SqliteRuntimeStateStore;
use zen_agent_app::{
    ensure_tool_loop_active_chain_for_test, evaluate_final_hard_limit_for_test,
    freeze_frontier_invocation_for_test, ReplayLoadStopReason, ReplayProjectionDecodeStatus,
    ReplayProjectionPayload, ReplayWindowLoadRequest, ReplayWindowLoader, RuntimeTestBuilder,
    StoreReplayWindowLoader,
};
use zen_agent_domain::{
    AssistantTurnCompletedPayload, ContextBudgetEnvelope, FrontierRuntimeMode,
    FrontierRuntimePolicyOverride, ModelMessage, ModelToolCall, ReplayInvocationLoadContext,
    ReplayLoadBudget, ReplayLoadSnapshot, ReplayLoadState, ReplayLoadTarget, RuntimeEventId,
    RuntimeEventKind, RuntimeEventRecord, SessionContextProjectionId, SessionId,
    SourceSequenceRange, UserPromptSubmittedPayload,
};
use zen_agent_ports::{
    ContextProjectionStorePort, RuntimeEventReplayMetadata, RuntimeEventStorePort,
    SessionProjectionRowToken, SessionRuntimeEventSummary,
};

const TURN_COUNTS: [usize; 5] = [0, 1, 32, 256, 2_048];
const TOOL_COUNTS: [usize; 4] = [0, 1, 8, 64];
const PROVIDER_WINDOWS: [u32; 3] = [256, 8_000, 128_000];
const PAGE_EDGE: usize = 4_096;
const PAYLOAD_BUDGET: usize = 8_192;

pub async fn assert_truth_immutable() -> Result<()> {
    assert_frontier_state_matrix()?;
    let (app, database_url, session_id, workspace_id) = product_fixture("truth", 32).await?;
    let store = SqliteRuntimeStateStore::connect(&database_url).await?;
    let session = SessionId(Uuid::parse_str(&session_id)?);
    let before = store.list_session_events(&session).await?;
    let before_digest = truth_digest(&before)?;

    enable_bounded(&app, workspace_id).await?;
    app.submit_prompt_and_capture_messages(session_id, "current-user".into())
        .await?;
    assert!(store
        .get_latest_session_projection_row_envelope(&session)
        .await?
        .is_some());

    // A submit appends new events. Every event covered by the fold must
    // retain its exact identity, payload and position.
    let submitted = store.list_session_events(&session).await?;
    let after = &submitted[..before.len()];
    assert_eq!(after.len(), before.len());
    assert_eq!(truth_digest(after)?, before_digest);
    assert_eq!(
        after
            .iter()
            .map(|event| event.sequence_no)
            .collect::<Vec<_>>(),
        before
            .iter()
            .map(|event| event.sequence_no)
            .collect::<Vec<_>>()
    );
    Ok(())
}

pub async fn assert_monotonic_product_frontier() -> Result<()> {
    let (app, database_url, session_id, workspace_id) = product_fixture("monotonic", 32).await?;
    enable_bounded(&app, workspace_id).await?;
    let session = SessionId(Uuid::parse_str(&session_id)?);
    let store = SqliteRuntimeStateStore::connect(&database_url).await?;

    app.submit_prompt_and_capture_messages(session_id.clone(), "first".into())
        .await?;
    let first = store
        .get_latest_session_projection_row_envelope(&session)
        .await?
        .expect("first frontier")
        .token
        .through_sequence_no;
    seed_history(&database_url, &session_id, 16).await?;
    app.submit_prompt_and_capture_messages(session_id, "second".into())
        .await?;
    let second = store
        .get_latest_session_projection_row_envelope(&session)
        .await?
        .expect("second frontier")
        .token
        .through_sequence_no;
    assert!(
        second > first,
        "frontier must advance strictly: {first} -> {second}"
    );
    Ok(())
}

pub async fn assert_warm_projection_budget() -> Result<()> {
    let (app, database_url, session_id, workspace_id) = product_fixture("warm", 32).await?;
    enable_bounded(&app, workspace_id).await?;
    let session = SessionId(Uuid::parse_str(&session_id)?);
    let store = SqliteRuntimeStateStore::connect(&database_url).await?;

    for ordinal in 0..3 {
        app.submit_prompt_and_capture_messages(
            session_id.clone(),
            format!("warm-current-{ordinal}"),
        )
        .await?;
        seed_history(&database_url, &session_id, 8).await?;
    }
    let projection = store
        .get_latest_session_projection_row_envelope(&session)
        .await?
        .expect("warm projection");
    assert!(projection.encoded_payload.len() <= 4_096);
    assert!(zen_agent_app::estimate_text_units_for_test(&projection.encoded_payload) <= 1_024);
    Ok(())
}

pub async fn assert_one_ledger_across_recomputes() -> Result<()> {
    let snapshot = ReplayLoadSnapshot::new(
        None,
        ReplayLoadTarget::Through(6),
        ReplayLoadBudget::new(6, 3, 96, 48)?,
    )?;
    let mut invocation = ReplayInvocationLoadContext::new(snapshot);
    for recompute in 0..=2 {
        invocation.charge_metadata_page()?;
        for _ in 0..2 {
            invocation.charge_event(8, 4)?;
        }
        assert_eq!(invocation.ledger().consumed_pages(), recompute + 1);
    }
    assert_eq!(invocation.ledger().consumed_events(), 6);
    assert_eq!(invocation.ledger().consumed_payload_bytes(), 48);
    assert_eq!(invocation.ledger().consumed_estimated_units(), 24);
    assert!(invocation.charge_metadata_page().is_err());
    Ok(())
}

pub async fn assert_oversized_rejected_before_materialization() -> Result<()> {
    for payload_bytes in [
        0,
        1,
        PAGE_EDGE - 1,
        PAGE_EDGE,
        PAYLOAD_BUDGET,
        PAYLOAD_BUDGET + 1,
    ] {
        let payload = "x".repeat(payload_bytes);
        let store = FixedStore::new(vec![fixed_event(1, payload)]);
        let loader = StoreReplayWindowLoader::new(&store);
        let mut invocation = replay_invocation(1, PAYLOAD_BUDGET, 4_096)?;
        let output = loader
            .load_window(
                &mut invocation,
                ReplayWindowLoadRequest::new(session_id(), None, 1),
            )
            .await?;
        if payload_bytes > PAYLOAD_BUDGET {
            assert_eq!(output.state, ReplayLoadState::Deferred);
            assert!(matches!(
                output.stop_reason,
                Some(ReplayLoadStopReason::OversizedReplayEvent { .. })
            ));
            assert_eq!(store.materialize_calls.load(Ordering::SeqCst), 0);
            assert_eq!(invocation.ledger().consumed_events(), 0);
        } else {
            assert_eq!(output.state, ReplayLoadState::CaughtUp);
            assert_eq!(store.materialize_calls.load(Ordering::SeqCst), 1);
        }
        assert!(invocation.ledger().consumed_payload_bytes() <= PAYLOAD_BUDGET);
        assert!(invocation.ledger().consumed_estimated_units() <= 4_096);
    }
    Ok(())
}

pub async fn assert_covered_prefix_zero_reload() -> Result<()> {
    let store = FixedStore::new(
        (1..=4)
            .map(|sequence| fixed_event(sequence, "{}".into()))
            .collect(),
    );
    let loader = StoreReplayWindowLoader::new(&store);
    let snapshot = ReplayLoadSnapshot::new(
        Some(4),
        ReplayLoadTarget::Through(4),
        ReplayLoadBudget::new(4, 2, 64, 32)?,
    )?;
    let mut invocation = ReplayInvocationLoadContext::new(snapshot);
    let output = loader
        .load_window(
            &mut invocation,
            ReplayWindowLoadRequest::new(session_id(), Some(4), 2),
        )
        .await?;
    assert_eq!(output.state, ReplayLoadState::CaughtUp);
    assert!(output.durable_events.is_empty());
    assert_eq!(store.metadata_calls.load(Ordering::SeqCst), 0);
    assert_eq!(store.materialize_calls.load(Ordering::SeqCst), 0);
    Ok(())
}

pub fn assert_active_chain_and_final_guard() -> Result<()> {
    for tool_count in TOOL_COUNTS {
        let mut active = Vec::new();
        for ordinal in 0..tool_count {
            let mut assistant = ModelMessage::assistant(format!("call-{ordinal}"));
            assistant.tool_calls.push(ModelToolCall {
                tool_call_id: format!("id-{ordinal}"),
                tool_name: "fixture".to_owned(),
                arguments_json: "{}".to_owned(),
            });
            active.push(assistant);
            active.push(ModelMessage::tool(
                format!("id-{ordinal}"),
                Some("fixture".to_owned()),
                "ok",
            ));
        }
        if active.is_empty() {
            assert!(ensure_tool_loop_active_chain_for_test(
                &[ModelMessage::system("frontier")],
                &active,
            )
            .is_err());
            continue;
        }
        let mut selected = vec![ModelMessage::system("frontier")];
        selected.extend(active.clone());
        ensure_tool_loop_active_chain_for_test(&selected, &active)?;
        let active_units = zen_agent_app::estimate_messages_units_for_test(&active);
        assert!(active_units > 0);
        let guard = evaluate_final_hard_limit_for_test(active_units, envelope(active_units), 0, 0);
        assert_eq!(guard.state, "safe");
    }
    Ok(())
}

pub async fn assert_provider_window_independent_bound() -> Result<()> {
    let mut case_count = 0usize;
    for provider_window in PROVIDER_WINDOWS {
        for turn_count in TURN_COUNTS {
            let max_events = 256usize;
            let events = (1..=turn_count)
                .map(|sequence| fixed_event(sequence as i64, "{}".into()))
                .collect::<Vec<_>>();
            let store = FixedStore::new(events);
            if turn_count == 0 {
                assert_eq!(store.events.len(), 0);
                case_count += 1;
                continue;
            }
            let target = turn_count as i64;
            let loader = StoreReplayWindowLoader::new(&store);
            let mut invocation = ReplayInvocationLoadContext::new(ReplayLoadSnapshot::new(
                None,
                ReplayLoadTarget::Through(target),
                ReplayLoadBudget::new(max_events, 16, 4_096, 2_048)?,
            )?);
            let output = loader
                .load_window(
                    &mut invocation,
                    ReplayWindowLoadRequest::new(session_id(), None, 32),
                )
                .await?;
            assert_eq!(
                output.loaded_range,
                Some(SourceSequenceRange::new(
                    1,
                    turn_count.min(max_events) as i64
                )?)
            );
            assert_eq!(
                output.state,
                if turn_count > max_events {
                    ReplayLoadState::Deferred
                } else {
                    ReplayLoadState::CaughtUp
                }
            );
            assert!(invocation.ledger().consumed_events() <= max_events);
            assert!(invocation.ledger().consumed_pages() <= 16);
            assert!(provider_window >= 256);
            case_count += 1;
        }
    }
    assert_eq!(case_count, PROVIDER_WINDOWS.len() * TURN_COUNTS.len());
    Ok(())
}

async fn product_fixture(
    name: &str,
    turns: usize,
) -> Result<(
    zen_agent_app::MemoryAwareZenAgentApp,
    String,
    String,
    String,
)> {
    let database_url = temp_database_url(name);
    let app = RuntimeTestBuilder::sqlite()
        .with_database_url(database_url.clone())
        .build_memory_aware()
        .await?;
    let started = app.session().start_session().await?;
    seed_history(&database_url, &started.session_id, turns).await?;
    Ok((app, database_url, started.session_id, started.workspace_id))
}

async fn enable_bounded(
    app: &zen_agent_app::MemoryAwareZenAgentApp,
    workspace_id: String,
) -> Result<()> {
    app.upsert_workspace_frontier_runtime_policy_override(
        workspace_id,
        FrontierRuntimePolicyOverride {
            mode: FrontierRuntimeMode::Bounded,
        },
        "operator:endurance".to_owned(),
    )
    .await?;
    Ok(())
}

async fn seed_history(database_url: &str, raw_session_id: &str, turns: usize) -> Result<()> {
    let store = SqliteRuntimeStateStore::connect(database_url).await?;
    let session = SessionId(Uuid::parse_str(raw_session_id)?);
    let mut sequence = store
        .summarize_session_events(&session)
        .await?
        .last_sequence_no
        .unwrap_or(0)
        + 1;
    for turn in 0..turns {
        store
            .append_event(RuntimeEventRecord {
                event_id: RuntimeEventId(Uuid::from_u128(10_000 + sequence as u128)),
                session_id: session.clone(),
                sequence_no: sequence,
                event_kind: RuntimeEventKind::UserPromptSubmitted,
                payload_json: serde_json::to_string(&UserPromptSubmittedPayload {
                    turn_id: format!("turn-{turn}-{sequence}"),
                    prompt_text: format!("history-{turn}-{}", "x".repeat(512)),
                })?,
                recorded_at: fixed_time(sequence),
            })
            .await?;
        sequence += 1;
        store
            .append_event(RuntimeEventRecord {
                event_id: RuntimeEventId(Uuid::from_u128(10_000 + sequence as u128)),
                session_id: session.clone(),
                sequence_no: sequence,
                event_kind: RuntimeEventKind::AssistantTurnCompleted,
                payload_json: serde_json::to_string(&AssistantTurnCompletedPayload {
                    task_id: format!("task-{turn}-{sequence}"),
                    turn_id: format!("turn-{turn}-{sequence}"),
                    assistant_text: format!("answer-{turn}-{}", "y".repeat(512)),
                })?,
                recorded_at: fixed_time(sequence),
            })
            .await?;
        sequence += 1;
    }
    Ok(())
}

fn truth_digest(events: &[RuntimeEventRecord]) -> Result<Vec<u8>> {
    let mut hasher = Sha256::new();
    hasher.update(serde_json::to_vec(events)?);
    Ok(hasher.finalize().to_vec())
}

fn assert_frontier_state_matrix() -> Result<()> {
    let budget = || ReplayLoadBudget::new(16, 4, 4_096, 1_024);
    let summary = |last: i64| SessionRuntimeEventSummary {
        event_count: usize::try_from(last).expect("fixture count"),
        last_sequence_no: Some(last),
        last_event_kind: None,
        last_recorded_at: Some(fixed_time(last)),
    };
    let token = |through_sequence_no: i64| SessionProjectionRowToken {
        session_id: session_id(),
        workspace_id: "default".to_owned(),
        projection_id: SessionContextProjectionId(Uuid::from_u128(500)),
        through_sequence_no,
    };
    let decoded = |through_sequence_no: i64| ReplayProjectionDecodeStatus::Decoded {
        token: token(through_sequence_no),
        payload: ReplayProjectionPayload::LegacyTranscript("safe legacy baseline".to_owned()),
        source_first_sequence_no: 1,
        source_event_count: usize::try_from(through_sequence_no).expect("fixture count"),
    };
    let states = [
        freeze_frontier_invocation_for_test(
            FrontierRuntimeMode::Bounded,
            session_id(),
            summary(1),
            ReplayProjectionDecodeStatus::Absent,
            budget()?,
        )?,
        freeze_frontier_invocation_for_test(
            FrontierRuntimeMode::Bounded,
            session_id(),
            summary(4),
            decoded(4),
            budget()?,
        )?,
        freeze_frontier_invocation_for_test(
            FrontierRuntimeMode::Bounded,
            session_id(),
            summary(8),
            decoded(4),
            budget()?,
        )?,
        freeze_frontier_invocation_for_test(
            FrontierRuntimeMode::Bounded,
            session_id(),
            summary(8),
            ReplayProjectionDecodeStatus::Quarantined {
                token: token(4),
                reason_code: "fixture_quarantine",
            },
            budget()?,
        )?,
    ];
    assert_eq!(states.len(), 4);
    assert_eq!(states[0].snapshot.initial_base_frontier(), None);
    assert_eq!(states[1].snapshot.initial_base_frontier(), Some(4));
    assert_eq!(states[1].snapshot.target(), ReplayLoadTarget::Through(4));
    assert_eq!(states[2].snapshot.target(), ReplayLoadTarget::Through(8));
    assert!(matches!(
        states[3].projection,
        ReplayProjectionDecodeStatus::Quarantined { .. }
    ));
    Ok(())
}

fn replay_invocation(
    target: i64,
    max_payload_bytes: usize,
    max_units: u32,
) -> Result<ReplayInvocationLoadContext> {
    Ok(ReplayInvocationLoadContext::new(ReplayLoadSnapshot::new(
        None,
        ReplayLoadTarget::Through(target),
        ReplayLoadBudget::new(1, 1, max_payload_bytes, max_units)?,
    )?))
}

fn envelope(hard_limit: u32) -> ContextBudgetEnvelope {
    ContextBudgetEnvelope {
        provider_window_units: hard_limit.saturating_add(1),
        effective_window_units: hard_limit.saturating_add(1),
        requested_output_units: 0,
        output_reserve_units: 0,
        provider_input_capacity_units: hard_limit.saturating_add(1),
        tool_schema_reserve_units: 0,
        protocol_overhead_units: 0,
        safety_margin_units: 0,
        hard_input_limit_units: hard_limit,
        candidate_capacity_units: hard_limit,
        soft_trigger_units: hard_limit.saturating_sub(1),
        estimator_revision: 1,
        degraded_reason: None,
    }
}

fn fixed_event(sequence_no: i64, payload_json: String) -> RuntimeEventRecord {
    RuntimeEventRecord {
        event_id: RuntimeEventId(Uuid::from_u128(sequence_no as u128)),
        session_id: session_id(),
        sequence_no,
        event_kind: RuntimeEventKind::AssistantDelta,
        payload_json,
        recorded_at: fixed_time(sequence_no),
    }
}

fn fixed_time(sequence_no: i64) -> OffsetDateTime {
    OffsetDateTime::from_unix_timestamp(1_800_000_000 + sequence_no).expect("fixed time")
}

fn session_id() -> SessionId {
    SessionId(Uuid::from_u128(1))
}

fn temp_database_url(name: &str) -> String {
    let path = std::env::temp_dir().join(format!("zen-agent-m5-{name}-{}.sqlite3", Uuid::new_v4()));
    format!("sqlite://{}", path.to_string_lossy().replace('\\', "/"))
}

struct FixedStore {
    events: Vec<RuntimeEventRecord>,
    metadata_calls: AtomicUsize,
    materialize_calls: AtomicUsize,
}

impl FixedStore {
    fn new(events: Vec<RuntimeEventRecord>) -> Self {
        Self {
            events,
            metadata_calls: AtomicUsize::new(0),
            materialize_calls: AtomicUsize::new(0),
        }
    }
}

#[async_trait]
impl RuntimeEventStorePort for FixedStore {
    async fn append_event(&self, _event: RuntimeEventRecord) -> Result<RuntimeEventRecord> {
        bail!("append unused")
    }

    async fn list_session_events(
        &self,
        _session_id: &SessionId,
    ) -> Result<Vec<RuntimeEventRecord>> {
        bail!("unbounded read forbidden")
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
        bail!("unbounded tail forbidden")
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
        Ok(self
            .events
            .iter()
            .filter(|event| {
                event.session_id == *requested_session_id && event_ids.contains(&event.event_id)
            })
            .cloned()
            .collect())
    }
}
