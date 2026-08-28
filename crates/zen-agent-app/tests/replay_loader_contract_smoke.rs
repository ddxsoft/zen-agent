use anyhow::Result;
use async_trait::async_trait;
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_app::{
    ReplayLoadStopReason, ReplaySequenceGap, ReplayWindowLoadOutput, ReplayWindowLoadRequest,
    ReplayWindowLoader,
};
use zen_agent_domain::{
    ReplayInvocationLoadContext, ReplayLoadBudget, ReplayLoadChargeError, ReplayLoadSnapshot,
    ReplayLoadState, ReplayLoadTarget, RuntimeEventId, RuntimeEventKind, RuntimeEventRecord,
    SessionId, SourceSequenceRange,
};

fn event(session_id: &SessionId, sequence_no: i64) -> RuntimeEventRecord {
    RuntimeEventRecord {
        event_id: RuntimeEventId(Uuid::new_v4()),
        session_id: session_id.clone(),
        sequence_no,
        event_kind: RuntimeEventKind::UserPromptSubmitted,
        payload_json: "{}".to_owned(),
        recorded_at: OffsetDateTime::UNIX_EPOCH,
    }
}

fn invocation(target: ReplayLoadTarget) -> Result<ReplayInvocationLoadContext> {
    Ok(ReplayInvocationLoadContext::new(ReplayLoadSnapshot::new(
        None,
        target,
        ReplayLoadBudget::new(8, 2, 64, 16)?,
    )?))
}

#[test]
fn empty_target_is_caught_up_without_durable_load() -> Result<()> {
    let invocation = invocation(ReplayLoadTarget::Empty)?;
    let request = ReplayWindowLoadRequest::new(SessionId(Uuid::new_v4()), None, 1);
    request.validate(&invocation)?;
    let output = ReplayWindowLoadOutput::new(
        Vec::new(),
        None,
        None,
        false,
        None,
        ReplayLoadState::CaughtUp,
        false,
        false,
        &request,
        invocation.snapshot(),
    )?;

    assert!(output.bounded_steady_state_eligible());
    Ok(())
}

#[test]
fn caught_up_requires_contiguous_coverage_of_frozen_target() -> Result<()> {
    let session_id = SessionId(Uuid::new_v4());
    let invocation = invocation(ReplayLoadTarget::Through(5))?;
    let request = ReplayWindowLoadRequest::new(session_id.clone(), None, 4);

    let incomplete = ReplayWindowLoadOutput::new(
        vec![event(&session_id, 1), event(&session_id, 2)],
        Some(SourceSequenceRange::new(1, 2)?),
        None,
        false,
        None,
        ReplayLoadState::CaughtUp,
        false,
        false,
        &request,
        invocation.snapshot(),
    );
    assert!(incomplete.is_err(), "page end is not the frozen target");

    let complete = ReplayWindowLoadOutput::new(
        (1..=5)
            .map(|sequence| event(&session_id, sequence))
            .collect(),
        Some(SourceSequenceRange::new(1, 5)?),
        None,
        false,
        None,
        ReplayLoadState::CaughtUp,
        false,
        false,
        &request,
        invocation.snapshot(),
    )?;
    assert!(complete.bounded_steady_state_eligible());
    Ok(())
}

#[test]
fn gap_budget_oversized_quarantine_and_floor_states_are_fail_safe() -> Result<()> {
    let session_id = SessionId(Uuid::new_v4());
    let through_invocation = invocation(ReplayLoadTarget::Through(8))?;
    let request = ReplayWindowLoadRequest::new(session_id, None, 4);

    let gap = ReplayWindowLoadOutput::new(
        Vec::new(),
        None,
        Some(ReplaySequenceGap::new(3, 5)?),
        false,
        None,
        ReplayLoadState::UnrepairableGap,
        false,
        false,
        &request,
        through_invocation.snapshot(),
    )?;
    assert!(!gap.bounded_steady_state_eligible());

    for reason in [
        ReplayLoadStopReason::ReplayLoadBudgetExhausted(ReplayLoadChargeError::EventLimit),
        ReplayLoadStopReason::OversizedReplayEvent {
            event_id: RuntimeEventId(Uuid::new_v4()),
            payload_utf8_bytes: 65,
            estimated_units: 17,
        },
    ] {
        let deferred = ReplayWindowLoadOutput::new(
            Vec::new(),
            None,
            None,
            true,
            Some(reason),
            ReplayLoadState::Deferred,
            false,
            false,
            &request,
            through_invocation.snapshot(),
        )?;
        assert!(!deferred.bounded_steady_state_eligible());
    }

    for (state, protected_floor) in [
        (ReplayLoadState::Quarantined, false),
        (ReplayLoadState::BlockedByProtectedFloor, true),
    ] {
        let output = ReplayWindowLoadOutput::new(
            Vec::new(),
            None,
            None,
            false,
            None,
            state,
            false,
            protected_floor,
            &request,
            through_invocation.snapshot(),
        )?;
        assert!(!output.bounded_steady_state_eligible());
    }
    Ok(())
}

#[test]
fn state_evidence_matrix_rejects_cross_classified_outputs() -> Result<()> {
    let session_id = SessionId(Uuid::new_v4());
    let through_invocation = invocation(ReplayLoadTarget::Through(8))?;
    let request = ReplayWindowLoadRequest::new(session_id, None, 4);
    let gap = ReplaySequenceGap::new(3, 5)?;
    let stop = ReplayLoadStopReason::ReplayLoadBudgetExhausted(ReplayLoadChargeError::EventLimit);

    assert!(ReplayWindowLoadOutput::new(
        Vec::new(),
        None,
        Some(gap),
        false,
        None,
        ReplayLoadState::Quarantined,
        false,
        false,
        &request,
        through_invocation.snapshot(),
    )
    .is_err());
    assert!(ReplayWindowLoadOutput::new(
        Vec::new(),
        None,
        None,
        true,
        Some(stop),
        ReplayLoadState::BlockedByProtectedFloor,
        false,
        true,
        &request,
        through_invocation.snapshot(),
    )
    .is_err());

    let empty_invocation = invocation(ReplayLoadTarget::Empty)?;
    let empty_request = ReplayWindowLoadRequest::new(SessionId(Uuid::new_v4()), None, 1);
    assert!(ReplayWindowLoadOutput::new(
        Vec::new(),
        None,
        None,
        true,
        Some(ReplayLoadStopReason::ReplayLoadBudgetExhausted(
            ReplayLoadChargeError::EventLimit,
        )),
        ReplayLoadState::Deferred,
        false,
        false,
        &empty_request,
        empty_invocation.snapshot(),
    )
    .is_err());

    assert!(ReplayWindowLoadOutput::new(
        Vec::new(),
        None,
        None,
        true,
        Some(ReplayLoadStopReason::OversizedReplayEvent {
            event_id: RuntimeEventId(Uuid::new_v4()),
            payload_utf8_bytes: 64,
            estimated_units: 16,
        }),
        ReplayLoadState::Deferred,
        false,
        false,
        &request,
        through_invocation.snapshot(),
    )
    .is_err());
    Ok(())
}

struct ContractProbeLoader;

#[async_trait]
impl ReplayWindowLoader for ContractProbeLoader {
    async fn load_window(
        &self,
        invocation: &mut ReplayInvocationLoadContext,
        request: ReplayWindowLoadRequest,
    ) -> Result<ReplayWindowLoadOutput> {
        request.validate(invocation)?;
        invocation.charge_metadata_page()?;
        invocation.charge_event(1, 1)?;
        ReplayWindowLoadOutput::new(
            Vec::new(),
            None,
            None,
            true,
            Some(ReplayLoadStopReason::ReplayLoadBudgetExhausted(
                ReplayLoadChargeError::EventLimit,
            )),
            ReplayLoadState::Deferred,
            false,
            false,
            &request,
            invocation.snapshot(),
        )
    }
}

#[tokio::test]
async fn retries_share_one_invocation_ledger_and_frozen_target() -> Result<()> {
    let snapshot = ReplayLoadSnapshot::new(
        None,
        ReplayLoadTarget::Through(9),
        ReplayLoadBudget::new(2, 2, 8, 8)?,
    )?;
    let mut invocation = ReplayInvocationLoadContext::new(snapshot);
    let loader = ContractProbeLoader;
    let session_id = SessionId(Uuid::new_v4());

    loader
        .load_window(
            &mut invocation,
            ReplayWindowLoadRequest::new(session_id.clone(), None, 1),
        )
        .await?;
    loader
        .load_window(
            &mut invocation,
            ReplayWindowLoadRequest::new(session_id, Some(1), 1),
        )
        .await?;

    assert_eq!(invocation.snapshot().target(), ReplayLoadTarget::Through(9));
    assert_eq!(invocation.ledger().consumed_pages(), 2);
    assert_eq!(invocation.ledger().consumed_events(), 2);
    Ok(())
}

#[test]
fn events_appended_after_frozen_target_are_rejected_for_this_invocation() -> Result<()> {
    let session_id = SessionId(Uuid::new_v4());
    let invocation = invocation(ReplayLoadTarget::Through(9))?;
    let request = ReplayWindowLoadRequest::new(session_id.clone(), None, 4);

    let output = ReplayWindowLoadOutput::new(
        (1..=10)
            .map(|sequence| event(&session_id, sequence))
            .collect(),
        Some(SourceSequenceRange::new(1, 10)?),
        None,
        true,
        Some(ReplayLoadStopReason::ReplayLoadBudgetExhausted(
            ReplayLoadChargeError::EventLimit,
        )),
        ReplayLoadState::Deferred,
        false,
        false,
        &request,
        invocation.snapshot(),
    );

    assert!(
        output.is_err(),
        "sequence 10 belongs to the next invocation"
    );
    Ok(())
}

#[test]
fn winner_frontier_at_target_is_caught_up_without_resetting_exhausted_ledger() -> Result<()> {
    let snapshot = ReplayLoadSnapshot::new(
        None,
        ReplayLoadTarget::Through(9),
        ReplayLoadBudget::new(1, 1, 8, 8)?,
    )?;
    let mut invocation = ReplayInvocationLoadContext::new(snapshot);
    invocation.charge_metadata_page()?;
    invocation.charge_event(1, 1)?;
    let request = ReplayWindowLoadRequest::new(SessionId(Uuid::new_v4()), Some(9), 1);

    request.validate(&invocation)?;
    let output = ReplayWindowLoadOutput::new(
        Vec::new(),
        None,
        None,
        false,
        None,
        ReplayLoadState::CaughtUp,
        false,
        false,
        &request,
        invocation.snapshot(),
    )?;

    assert!(output.bounded_steady_state_eligible());
    assert_eq!(invocation.ledger().consumed_events(), 1);
    assert_eq!(invocation.ledger().consumed_pages(), 1);
    Ok(())
}
