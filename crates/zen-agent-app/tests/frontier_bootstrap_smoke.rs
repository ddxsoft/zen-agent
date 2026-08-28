use anyhow::Result;
use async_trait::async_trait;
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_app::{
    freeze_frontier_invocation_for_test, load_frontier_catch_up_for_test,
    product_error_for_noneligible_for_test, ReplayProjectionDecodeStatus, ReplayWindowLoadOutput,
    ReplayWindowLoadRequest, ReplayWindowLoader,
};
use zen_agent_domain::{
    FrontierProductError, FrontierRuntimeMode, ReplayInvocationLoadContext, ReplayLoadBudget,
    ReplayLoadState, ReplayLoadTarget, RuntimeEventId, RuntimeEventKind, RuntimeEventRecord,
    SessionId, SourceSequenceRange,
};
use zen_agent_ports::{SessionProjectionRowToken, SessionRuntimeEventSummary};

fn session_id() -> SessionId {
    SessionId(Uuid::from_u128(1))
}

fn summary(last_sequence_no: Option<i64>) -> SessionRuntimeEventSummary {
    SessionRuntimeEventSummary {
        event_count: last_sequence_no.map_or(0, |value| value as usize),
        last_sequence_no,
        last_event_kind: last_sequence_no.map(|_| "AssistantTurnCompleted".to_owned()),
        last_recorded_at: None,
    }
}

fn token(frontier: i64) -> SessionProjectionRowToken {
    SessionProjectionRowToken {
        session_id: session_id(),
        workspace_id: "workspace-m4".to_owned(),
        projection_id: zen_agent_domain::SessionContextProjectionId(Uuid::from_u128(2)),
        through_sequence_no: frontier,
    }
}

struct ChargingLoader {
    output_state: ReplayLoadState,
    loaded_range: Option<SourceSequenceRange>,
}

#[async_trait]
impl ReplayWindowLoader for ChargingLoader {
    async fn load_window(
        &self,
        invocation: &mut ReplayInvocationLoadContext,
        request: ReplayWindowLoadRequest,
    ) -> Result<ReplayWindowLoadOutput> {
        request.validate(invocation)?;
        if self.loaded_range.is_some() {
            invocation.charge_metadata_page()?;
            invocation.charge_event(8, 2)?;
        }
        let durable_events = self
            .loaded_range
            .map(|range| {
                (range.start..=range.end)
                    .map(|sequence_no| RuntimeEventRecord {
                        event_id: RuntimeEventId(Uuid::from_u128(100 + sequence_no as u128)),
                        session_id: request.session_id.clone(),
                        sequence_no,
                        event_kind: RuntimeEventKind::AssistantDelta,
                        payload_json: "fixture".to_owned(),
                        recorded_at: OffsetDateTime::UNIX_EPOCH,
                    })
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        ReplayWindowLoadOutput::new(
            durable_events,
            self.loaded_range,
            match self.output_state {
                ReplayLoadState::UnrepairableGap => {
                    Some(zen_agent_app::ReplaySequenceGap::new(9, 10)?)
                }
                _ => None,
            },
            self.output_state != ReplayLoadState::CaughtUp,
            match self.output_state {
                ReplayLoadState::Deferred => Some(
                    zen_agent_app::ReplayLoadStopReason::ReplayLoadBudgetExhausted(
                        zen_agent_domain::ReplayLoadChargeError::EventLimit,
                    ),
                ),
                _ => None,
            },
            self.output_state,
            false,
            false,
            &request,
            invocation.snapshot(),
        )
    }
}

#[test]
fn empty_and_present_targets_freeze_without_creating_a_ledger() -> Result<()> {
    let empty = freeze_frontier_invocation_for_test(
        FrontierRuntimeMode::Bounded,
        session_id(),
        summary(None),
        ReplayProjectionDecodeStatus::Absent,
        ReplayLoadBudget::new(4, 2, 64, 32)?,
    )?;
    assert_eq!(empty.snapshot.target(), ReplayLoadTarget::Empty);
    assert_eq!(empty.snapshot.initial_base_frontier(), None);

    let present = freeze_frontier_invocation_for_test(
        FrontierRuntimeMode::Bounded,
        session_id(),
        summary(Some(12)),
        ReplayProjectionDecodeStatus::Quarantined {
            token: token(8),
            reason_code: "projection_payload_decode_failed",
        },
        ReplayLoadBudget::new(4, 2, 64, 32)?,
    )?;
    assert_eq!(present.snapshot.target(), ReplayLoadTarget::Through(12));
    assert_eq!(present.snapshot.initial_base_frontier(), Some(8));
    Ok(())
}

#[test]
fn frozen_target_rejects_projection_ahead_of_truth() -> Result<()> {
    let result = freeze_frontier_invocation_for_test(
        FrontierRuntimeMode::Bounded,
        session_id(),
        summary(Some(7)),
        ReplayProjectionDecodeStatus::Quarantined {
            token: token(8),
            reason_code: "projection_payload_decode_failed",
        },
        ReplayLoadBudget::new(4, 2, 64, 32)?,
    );
    assert!(result.is_err());
    Ok(())
}

#[tokio::test]
async fn catch_up_creates_one_context_and_reports_shared_ledger_consumption() -> Result<()> {
    let prepared = freeze_frontier_invocation_for_test(
        FrontierRuntimeMode::Bounded,
        session_id(),
        summary(Some(9)),
        ReplayProjectionDecodeStatus::Absent,
        ReplayLoadBudget::new(4, 2, 64, 32)?,
    )?;
    let loaded = load_frontier_catch_up_for_test(
        &prepared,
        &ChargingLoader {
            output_state: ReplayLoadState::CaughtUp,
            loaded_range: Some(SourceSequenceRange::new(1, 9)?),
        },
        4,
        false,
        false,
    )
    .await?;

    assert_eq!(loaded.invocation.ledger().consumed_pages(), 1);
    assert_eq!(loaded.invocation.ledger().consumed_events(), 1);
    assert_eq!(loaded.progress.state, ReplayLoadState::CaughtUp);
    assert!(loaded.progress.bounded_steady_state_eligible);
    Ok(())
}

#[tokio::test]
async fn quarantined_projection_rebuild_starts_from_truth_origin() -> Result<()> {
    let prepared = freeze_frontier_invocation_for_test(
        FrontierRuntimeMode::Bounded,
        session_id(),
        summary(Some(8)),
        ReplayProjectionDecodeStatus::Quarantined {
            token: token(8),
            reason_code: "projection_payload_decode_failed",
        },
        ReplayLoadBudget::new(4, 2, 64, 32)?,
    )?;
    let loaded = load_frontier_catch_up_for_test(
        &prepared,
        &ChargingLoader {
            output_state: ReplayLoadState::CaughtUp,
            loaded_range: Some(SourceSequenceRange::new(1, 8)?),
        },
        4,
        false,
        false,
    )
    .await?;

    assert_eq!(loaded.request.resume_after, None);
    assert_eq!(loaded.progress.state, ReplayLoadState::Quarantined);
    assert!(!loaded.progress.bounded_steady_state_eligible);
    Ok(())
}

#[tokio::test]
async fn protected_floor_over_high_water_blocks_eligibility() -> Result<()> {
    let prepared = freeze_frontier_invocation_for_test(
        FrontierRuntimeMode::Bounded,
        session_id(),
        summary(Some(9)),
        ReplayProjectionDecodeStatus::Absent,
        ReplayLoadBudget::new(4, 2, 64, 32)?,
    )?;
    let loaded = load_frontier_catch_up_for_test(
        &prepared,
        &ChargingLoader {
            output_state: ReplayLoadState::CaughtUp,
            loaded_range: Some(SourceSequenceRange::new(1, 9)?),
        },
        4,
        true,
        true,
    )
    .await?;

    assert_eq!(
        loaded.progress.state,
        ReplayLoadState::BlockedByProtectedFloor
    );
    assert!(!loaded.progress.bounded_steady_state_eligible);
    Ok(())
}

#[test]
fn bounded_only_maps_noneligible_states_to_typed_errors() {
    assert_eq!(
        product_error_for_noneligible_for_test(
            FrontierRuntimeMode::Bounded,
            ReplayLoadState::Deferred,
            false,
        ),
        Some(FrontierProductError::ReplayCatchUpRequired)
    );
    assert_eq!(
        product_error_for_noneligible_for_test(
            FrontierRuntimeMode::Bounded,
            ReplayLoadState::UnrepairableGap,
            false,
        ),
        Some(FrontierProductError::ReplayIntegrityError)
    );
    assert_eq!(
        product_error_for_noneligible_for_test(
            FrontierRuntimeMode::Bounded,
            ReplayLoadState::BlockedByProtectedFloor,
            false,
        ),
        Some(FrontierProductError::ReplayProtectedFloorBlocked)
    );
    assert_eq!(
        product_error_for_noneligible_for_test(
            FrontierRuntimeMode::Shadow,
            ReplayLoadState::Deferred,
            false,
        ),
        None
    );
    assert_eq!(
        product_error_for_noneligible_for_test(
            FrontierRuntimeMode::Bounded,
            ReplayLoadState::CaughtUp,
            true,
        ),
        Some(FrontierProductError::ContextExhausted)
    );
}
