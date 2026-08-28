use anyhow::Result;
use uuid::Uuid;
use zen_agent_domain::{
    InvocationMessageSpan, MessageIndexSpan, MessageOrigin, ReplayFrame, ReplayFrameCoverage,
    ReplayFrameKind, ReplayFrameRejectionReason, ReplayInvocationLoadContext, ReplayLoadBudget,
    ReplayLoadChargeError, ReplayLoadLedger, ReplayLoadSnapshot, ReplayLoadTarget,
    ReplayProtection, ReplayProtectionReason, SessionContextProjectionId, SourceSequenceRange,
};

#[test]
fn durable_ranges_are_positive_ordered_and_explicitly_adjacent() -> Result<()> {
    let first = SourceSequenceRange::new(2, 5)?;
    let second = SourceSequenceRange::new(6, 8)?;

    assert!(first.is_immediately_before(second));
    assert!(!second.is_immediately_before(first));
    assert!(SourceSequenceRange::new(0, 1).is_err());
    assert!(SourceSequenceRange::new(-1, 1).is_err());
    assert!(SourceSequenceRange::new(8, 7).is_err());
    Ok(())
}

#[test]
fn invocation_spans_never_need_fake_durable_sequences() -> Result<()> {
    let span = InvocationMessageSpan::new(0, 3)?;
    let coverage = ReplayFrameCoverage::invocation_only(span);

    assert_eq!(coverage.durable_range, None);
    assert_eq!(coverage.invocation_span, Some(span));
    assert!(ReplayFrameCoverage::new(None, None).is_err());
    assert!(InvocationMessageSpan::new(2, 2).is_err());
    assert!(MessageIndexSpan::new(4, 3).is_err());
    Ok(())
}

#[test]
fn validation_rejects_public_field_construction_that_bypasses_constructors() {
    let invalid_range = ReplayFrameCoverage {
        durable_range: Some(SourceSequenceRange { start: 0, end: 2 }),
        invocation_span: None,
    };
    assert!(invalid_range.validate().is_err());

    let invalid_invocation = ReplayFrameCoverage {
        durable_range: None,
        invocation_span: Some(InvocationMessageSpan {
            start: 3,
            end_exclusive: 3,
        }),
    };
    assert!(invalid_invocation.validate().is_err());

    let invalid_message = ReplayFrame {
        coverage: ReplayFrameCoverage::durable_only(SourceSequenceRange { start: 1, end: 1 }),
        kind: ReplayFrameKind::CompletedTurn,
        estimated_units: 1,
        protection: ReplayProtection::Foldable,
        message_span: Some(MessageIndexSpan {
            start: 2,
            end_exclusive: 2,
        }),
    };
    assert!(invalid_message.validate().is_err());
}

#[test]
fn message_origins_validate_without_guessing_coordinates() -> Result<()> {
    let projection = MessageOrigin::Projection {
        projection_id: SessionContextProjectionId(Uuid::nil()),
        through_sequence_no: 9,
    };
    projection.validate()?;
    assert_eq!(projection.durable_range(), None);
    assert!(!projection.is_invocation_local());

    let runtime = MessageOrigin::RuntimeEvents {
        source_start: 2,
        source_end: 4,
    };
    runtime.validate()?;
    assert_eq!(
        runtime.durable_range(),
        Some(SourceSequenceRange::new(2, 4)?)
    );

    assert!(MessageOrigin::Projection {
        projection_id: SessionContextProjectionId(Uuid::nil()),
        through_sequence_no: 0,
    }
    .validate()
    .is_err());
    assert!(MessageOrigin::RuntimeEvents {
        source_start: 0,
        source_end: 4,
    }
    .validate()
    .is_err());
    assert!(MessageOrigin::CurrentLoop {
        task_id: "  ".to_owned(),
        tool_call_id: None,
    }
    .validate()
    .is_err());
    assert!(MessageOrigin::CurrentUser.is_invocation_local());
    assert!(MessageOrigin::SyntheticRequired.is_invocation_local());
    Ok(())
}

#[test]
fn hybrid_and_protected_kinds_cannot_enter_frontier() -> Result<()> {
    let durable = SourceSequenceRange::new(2, 4)?;
    let local = InvocationMessageSpan::new(0, 1)?;
    let hybrid = ReplayFrame {
        coverage: ReplayFrameCoverage::new(Some(durable), Some(local))?,
        kind: ReplayFrameKind::ActiveToolChain,
        estimated_units: 12,
        protection: ReplayProtection::Protected(ReplayProtectionReason::InvocationLocal),
        message_span: Some(MessageIndexSpan::new(3, 4)?),
    };
    hybrid.validate()?;
    assert!(!hybrid.is_frontier_eligible());

    for kind in [
        ReplayFrameKind::ProjectionBaseline,
        ReplayFrameKind::ActiveToolChain,
        ReplayFrameKind::ApprovalRecoveryDependency,
        ReplayFrameKind::CurrentInput,
        ReplayFrameKind::SyntheticRequired,
        ReplayFrameKind::Unknown,
    ] {
        let frame = ReplayFrame {
            coverage: ReplayFrameCoverage::durable_only(durable),
            kind,
            estimated_units: 1,
            protection: ReplayProtection::Foldable,
            message_span: Some(MessageIndexSpan::new(0, 1)?),
        };
        assert!(frame.validate().is_err(), "{kind:?} must not be foldable");
        assert!(!frame.is_frontier_eligible());
    }
    Ok(())
}

#[test]
fn only_durable_foldable_completed_frames_are_frontier_eligible() -> Result<()> {
    let mut frame = ReplayFrame {
        coverage: ReplayFrameCoverage::durable_only(SourceSequenceRange::new(2, 4)?),
        kind: ReplayFrameKind::CompletedTurn,
        estimated_units: 8,
        protection: ReplayProtection::Foldable,
        message_span: Some(MessageIndexSpan::new(0, 2)?),
    };
    frame.validate()?;
    assert!(frame.is_frontier_eligible());

    frame.protection = ReplayProtection::Protected(ReplayProtectionReason::RecentCompleteExchange);
    frame.validate()?;
    assert!(!frame.is_frontier_eligible());
    Ok(())
}

#[test]
fn replay_contracts_round_trip_through_json() -> Result<()> {
    let frame = ReplayFrame {
        coverage: ReplayFrameCoverage::durable_only(SourceSequenceRange::new(11, 14)?),
        kind: ReplayFrameKind::CompletedToolExchange,
        estimated_units: 21,
        protection: ReplayProtection::Foldable,
        message_span: Some(MessageIndexSpan::new(2, 5)?),
    };

    let encoded = serde_json::to_string(&frame)?;
    let decoded: ReplayFrame = serde_json::from_str(&encoded)?;
    assert_eq!(decoded, frame);
    Ok(())
}

#[test]
fn rejection_reason_codes_are_canonical() {
    let cases = [
        (ReplayFrameRejectionReason::EmptyCoverage, "empty_coverage"),
        (
            ReplayFrameRejectionReason::InvalidDurableRange,
            "invalid_durable_range",
        ),
        (
            ReplayFrameRejectionReason::InvalidInvocationSpan,
            "invalid_invocation_span",
        ),
        (
            ReplayFrameRejectionReason::InvalidMessageSpan,
            "invalid_message_span",
        ),
        (ReplayFrameRejectionReason::InvalidOrigin, "invalid_origin"),
        (
            ReplayFrameRejectionReason::OriginCoverageMismatch,
            "origin_coverage_mismatch",
        ),
        (
            ReplayFrameRejectionReason::AtomicGroupNonAdjacent,
            "atomic_group_non_adjacent",
        ),
        (
            ReplayFrameRejectionReason::DurableRangeOverlap,
            "durable_range_overlap",
        ),
        (
            ReplayFrameRejectionReason::FrontierPrefixIneligible,
            "frontier_prefix_ineligible",
        ),
    ];

    for (reason, code) in cases {
        assert_eq!(reason.as_str(), code);
    }
}

#[test]
fn replay_load_snapshot_uses_typed_empty_target_and_validates_frontier() -> Result<()> {
    let budget = ReplayLoadBudget::new(8, 2, 1_024, 256)?;
    let empty = ReplayLoadSnapshot::new(None, ReplayLoadTarget::Empty, budget)?;
    assert_eq!(empty.target(), ReplayLoadTarget::Empty);
    assert_eq!(empty.initial_base_frontier(), None);

    assert!(ReplayLoadSnapshot::new(Some(1), ReplayLoadTarget::Empty, budget).is_err());
    assert!(ReplayLoadSnapshot::new(None, ReplayLoadTarget::Through(0), budget).is_err());
    assert!(ReplayLoadSnapshot::new(Some(5), ReplayLoadTarget::Through(4), budget).is_err());
    assert!(ReplayLoadBudget::new(0, 1, 1, 1).is_err());
    assert!(ReplayLoadBudget::new(1, 0, 1, 1).is_err());
    assert!(ReplayLoadBudget::new(1, 1, 0, 1).is_err());
    assert!(ReplayLoadBudget::new(1, 1, 1, 0).is_err());
    Ok(())
}

#[test]
fn replay_load_ledger_rejects_atomically_and_accumulates_across_retries() -> Result<()> {
    let budget = ReplayLoadBudget::new(2, 1, 8, 4)?;
    let mut ledger = ReplayLoadLedger::new(budget);
    ledger.charge_metadata_page()?;
    ledger.charge_event(4, 2)?;

    let before = ledger.clone();
    assert_eq!(
        ledger.charge_event(5, 2),
        Err(ReplayLoadChargeError::PayloadByteLimit)
    );
    assert_eq!(ledger, before, "rejected event charge must be atomic");
    assert_eq!(
        ledger.charge_metadata_page(),
        Err(ReplayLoadChargeError::PageLimit)
    );
    assert_eq!(ledger, before, "rejected page charge must be atomic");
    assert_eq!(ledger.consumed_events(), 1);
    assert_eq!(ledger.consumed_pages(), 1);
    assert_eq!(ledger.consumed_payload_bytes(), 4);
    assert_eq!(ledger.consumed_estimated_units(), 2);
    Ok(())
}

#[test]
fn invocation_load_context_keeps_one_snapshot_and_ledger() -> Result<()> {
    let snapshot = ReplayLoadSnapshot::new(
        Some(2),
        ReplayLoadTarget::Through(8),
        ReplayLoadBudget::new(2, 2, 16, 8)?,
    )?;
    let mut invocation = ReplayInvocationLoadContext::new(snapshot);
    invocation.ledger_mut().charge_metadata_page()?;
    invocation.ledger_mut().charge_event(4, 2)?;
    invocation.ledger_mut().charge_metadata_page()?;
    invocation.ledger_mut().charge_event(4, 2)?;

    assert_eq!(invocation.snapshot().target(), ReplayLoadTarget::Through(8));
    assert_eq!(invocation.ledger().remaining_events(), 0);
    assert_eq!(invocation.ledger().remaining_pages(), 0);
    Ok(())
}
