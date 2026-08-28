use anyhow::Result;
use zen_agent_app::{
    select_frontier_prefix_for_test, FrontierSelectionDecisionForTest,
    FrontierSelectionInputForTest,
};
use zen_agent_domain::{
    FrontierSkipReason, FrontierTerminalReason, InvocationMessageSpan, MessageIndexSpan,
    ReplayFrame, ReplayFrameCoverage, ReplayFrameKind, ReplayProtection, ReplayProtectionReason,
    SourceSequenceRange,
};

fn foldable(
    start: i64,
    end: i64,
    message_start: usize,
    message_end: usize,
    units: u32,
) -> Result<ReplayFrame> {
    Ok(ReplayFrame {
        coverage: ReplayFrameCoverage::durable_only(SourceSequenceRange::new(start, end)?),
        kind: ReplayFrameKind::CompletedTurn,
        estimated_units: units,
        protection: ReplayProtection::Foldable,
        message_span: Some(MessageIndexSpan::new(message_start, message_end)?),
    })
}

fn protected_durable(
    kind: ReplayFrameKind,
    reason: ReplayProtectionReason,
    start: i64,
    end: i64,
    message_start: usize,
    message_end: usize,
    units: u32,
) -> Result<ReplayFrame> {
    Ok(ReplayFrame {
        coverage: ReplayFrameCoverage::durable_only(SourceSequenceRange::new(start, end)?),
        kind,
        estimated_units: units,
        protection: ReplayProtection::Protected(reason),
        message_span: Some(MessageIndexSpan::new(message_start, message_end)?),
    })
}

fn invocation_local(message_start: usize, message_end: usize, units: u32) -> Result<ReplayFrame> {
    Ok(ReplayFrame {
        coverage: ReplayFrameCoverage::invocation_only(InvocationMessageSpan::new(0, 1)?),
        kind: ReplayFrameKind::ActiveToolChain,
        estimated_units: units,
        protection: ReplayProtection::Protected(ReplayProtectionReason::ActiveToolChain),
        message_span: Some(MessageIndexSpan::new(message_start, message_end)?),
    })
}

fn input<'a>(frames: &'a [ReplayFrame]) -> FrontierSelectionInputForTest<'a> {
    FrontierSelectionInputForTest {
        frames,
        expected_start_sequence_no: 1,
        before_request_units: 900,
        soft_trigger_units: 800,
        keep_recent_target_units: 100,
        frontier_high_water_units: 300,
    }
}

fn protected_recent(
    start: i64,
    end: i64,
    message_start: usize,
    message_end: usize,
    units: u32,
) -> Result<ReplayFrame> {
    Ok(ReplayFrame {
        coverage: ReplayFrameCoverage::durable_only(SourceSequenceRange::new(start, end)?),
        kind: ReplayFrameKind::CompletedTurn,
        estimated_units: units,
        protection: ReplayProtection::Protected(ReplayProtectionReason::RecentCompleteExchange),
        message_span: Some(MessageIndexSpan::new(message_start, message_end)?),
    })
}

#[test]
fn selector_chooses_shortest_oldest_prefix_that_reaches_keep_recent_target() -> Result<()> {
    let frames = vec![
        foldable(1, 2, 0, 2, 100)?,
        foldable(3, 4, 2, 4, 100)?,
        foldable(5, 6, 4, 6, 100)?,
        protected_recent(7, 8, 6, 8, 100)?,
    ];
    let decision = select_frontier_prefix_for_test(FrontierSelectionInputForTest {
        frames: &frames,
        expected_start_sequence_no: 1,
        before_request_units: 900,
        soft_trigger_units: 800,
        keep_recent_target_units: 200,
        frontier_high_water_units: 300,
    })?;
    let selected = decision.selected().expect("a prefix is selected");
    assert_eq!(selected.selected_frame_count, 2);
    assert_eq!(selected.selected_range, SourceSequenceRange::new(1, 4)?);
    assert_eq!(selected.remaining_replay_units, 200);
    Ok(())
}

#[test]
fn selector_applies_trigger_and_keep_recent_hysteresis() -> Result<()> {
    let frames = vec![foldable(1, 2, 0, 1, 200)?];
    let not_triggered = select_frontier_prefix_for_test(FrontierSelectionInputForTest {
        before_request_units: 700,
        keep_recent_target_units: 100,
        frontier_high_water_units: 300,
        ..input(&frames)
    })?;
    assert_eq!(
        not_triggered,
        FrontierSelectionDecisionForTest::Skipped(FrontierSkipReason::NotTriggered)
    );

    let within = vec![foldable(1, 2, 0, 1, 100)?];
    assert_eq!(
        select_frontier_prefix_for_test(input(&within))?,
        FrontierSelectionDecisionForTest::Skipped(FrontierSkipReason::ReplayAlreadyWithinTarget)
    );

    let empty: Vec<ReplayFrame> = Vec::new();
    assert_eq!(
        select_frontier_prefix_for_test(FrontierSelectionInputForTest {
            keep_recent_target_units: 0,
            ..input(&empty)
        })?,
        FrontierSelectionDecisionForTest::Skipped(FrontierSkipReason::NoFoldablePrefix)
    );
    Ok(())
}

#[test]
fn selector_rejects_wrong_start_sequence_and_internal_gaps() -> Result<()> {
    let wrong_start = vec![foldable(2, 3, 0, 1, 200)?];
    assert!(matches!(
        select_frontier_prefix_for_test(input(&wrong_start))?,
        FrontierSelectionDecisionForTest::Terminal {
            reason: FrontierTerminalReason::NonContiguousReplay,
            ..
        }
    ));

    let range_gap = vec![foldable(1, 2, 0, 1, 100)?, foldable(4, 5, 1, 2, 100)?];
    assert!(matches!(
        select_frontier_prefix_for_test(FrontierSelectionInputForTest {
            keep_recent_target_units: 0,
            ..input(&range_gap)
        })?,
        FrontierSelectionDecisionForTest::Terminal {
            reason: FrontierTerminalReason::NonContiguousReplay,
            ..
        }
    ));

    let message_gap = vec![foldable(1, 2, 0, 1, 100)?, foldable(3, 4, 2, 3, 100)?];
    assert!(matches!(
        select_frontier_prefix_for_test(FrontierSelectionInputForTest {
            keep_recent_target_units: 0,
            ..input(&message_gap)
        })?,
        FrontierSelectionDecisionForTest::Terminal {
            reason: FrontierTerminalReason::NonContiguousReplay,
            ..
        }
    ));
    Ok(())
}

#[test]
fn protected_or_unknown_floor_is_never_crossed_before_target() -> Result<()> {
    let cases = [
        (
            ReplayFrameKind::CompletedTurn,
            ReplayProtectionReason::RecentCompleteExchange,
        ),
        (
            ReplayFrameKind::ApprovalRecoveryDependency,
            ReplayProtectionReason::ApprovalRecoveryDependency,
        ),
        (
            ReplayFrameKind::Unknown,
            ReplayProtectionReason::SequenceGap,
        ),
    ];
    for (kind, reason) in cases {
        let frames = vec![
            foldable(1, 2, 0, 1, 100)?,
            protected_durable(kind, reason, 3, 4, 1, 2, 200)?,
        ];
        let decision = select_frontier_prefix_for_test(FrontierSelectionInputForTest {
            keep_recent_target_units: 0,
            ..input(&frames)
        })?;
        assert_eq!(
            decision,
            FrontierSelectionDecisionForTest::Terminal {
                reason: FrontierTerminalReason::ProtectedFloorBeforeTarget,
                protected_floor: Some(SourceSequenceRange::new(3, 4)?),
            }
        );
    }
    Ok(())
}

#[test]
fn invocation_local_units_are_excluded_and_frame_is_never_selected() -> Result<()> {
    let frames = vec![
        foldable(1, 2, 0, 1, 200)?,
        invocation_local(1, 2, u32::MAX)?,
    ];
    let decision = select_frontier_prefix_for_test(FrontierSelectionInputForTest {
        keep_recent_target_units: 0,
        ..input(&frames)
    })?;
    let selected = decision.selected().expect("durable prefix is selected");
    assert_eq!(selected.selected_frame_count, 1);
    assert_eq!(selected.selected_message_span, MessageIndexSpan::new(0, 1)?);
    assert_eq!(selected.remaining_replay_units, 0);
    Ok(())
}

#[test]
fn completed_tool_exchange_is_atomic_and_unit_overflow_fails_closed() -> Result<()> {
    let tool_exchange = ReplayFrame {
        kind: ReplayFrameKind::CompletedToolExchange,
        ..foldable(1, 4, 0, 3, 200)?
    };
    let frames = vec![tool_exchange];
    let selected = select_frontier_prefix_for_test(FrontierSelectionInputForTest {
        keep_recent_target_units: 0,
        ..input(&frames)
    })?;
    let selected = selected.selected().expect("tool exchange is selected");
    assert_eq!(selected.selected_frame_count, 1);
    assert_eq!(selected.selected_message_span, MessageIndexSpan::new(0, 3)?);

    let overflow = vec![foldable(1, 1, 0, 1, u32::MAX)?, foldable(2, 2, 1, 2, 1)?];
    assert!(select_frontier_prefix_for_test(input(&overflow)).is_err());
    Ok(())
}
