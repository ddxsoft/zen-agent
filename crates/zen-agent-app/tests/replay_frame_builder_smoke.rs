use anyhow::Result;
use zen_agent_app::{
    build_replay_frames_for_test, validate_frontier_prefix_for_test, ReplayAtomicGroupKey,
    ReplayFrameBuildError, ReplayFrameSeed,
};
use zen_agent_domain::{
    InvocationMessageSpan, MessageIndexSpan, MessageOrigin, ReplayFrame, ReplayFrameCoverage,
    ReplayFrameKind, ReplayFrameRejectionReason, ReplayProtection, ReplayProtectionReason,
    SourceSequenceRange,
};

fn durable_seed(
    key: &str,
    kind: ReplayFrameKind,
    start: i64,
    end: i64,
    message_start: usize,
    message_end: usize,
    estimated_units: u32,
) -> Result<ReplayFrameSeed> {
    Ok(ReplayFrameSeed {
        group_key: ReplayAtomicGroupKey(key.to_owned()),
        origin: MessageOrigin::RuntimeEvents {
            source_start: start,
            source_end: end,
        },
        kind,
        coverage: ReplayFrameCoverage::durable_only(SourceSequenceRange::new(start, end)?),
        estimated_units,
        message_span: MessageIndexSpan::new(message_start, message_end)?,
    })
}

fn local_seed(
    key: &str,
    origin: MessageOrigin,
    kind: ReplayFrameKind,
    invocation_start: usize,
    invocation_end: usize,
    message_start: usize,
    message_end: usize,
) -> Result<ReplayFrameSeed> {
    Ok(ReplayFrameSeed {
        group_key: ReplayAtomicGroupKey(key.to_owned()),
        origin,
        kind,
        coverage: ReplayFrameCoverage::invocation_only(InvocationMessageSpan::new(
            invocation_start,
            invocation_end,
        )?),
        estimated_units: 4,
        message_span: MessageIndexSpan::new(message_start, message_end)?,
    })
}

fn rejection_reason(error: &anyhow::Error) -> ReplayFrameRejectionReason {
    error
        .downcast_ref::<ReplayFrameBuildError>()
        .expect("typed replay frame build error")
        .reason
}

#[test]
fn builder_preserves_atomic_groups_gaps_and_protected_floor() -> Result<()> {
    let seeds = vec![
        durable_seed(
            "tool-batch-1",
            ReplayFrameKind::CompletedToolExchange,
            2,
            3,
            0,
            1,
            10,
        )?,
        durable_seed(
            "tool-batch-1",
            ReplayFrameKind::CompletedToolExchange,
            4,
            6,
            1,
            3,
            11,
        )?,
        durable_seed("turn-2", ReplayFrameKind::CompletedTurn, 8, 9, 3, 5, 9)?,
        local_seed(
            "active-tool",
            MessageOrigin::CurrentLoop {
                task_id: "task-2".to_owned(),
                tool_call_id: Some("tool-3".to_owned()),
            },
            ReplayFrameKind::ActiveToolChain,
            0,
            2,
            5,
            7,
        )?,
        local_seed(
            "current-user",
            MessageOrigin::CurrentUser,
            ReplayFrameKind::CurrentInput,
            2,
            3,
            7,
            8,
        )?,
    ];

    let result = build_replay_frames_for_test(seeds)?;
    assert_eq!(result.frames.len(), 5);
    assert_eq!(result.gap_count, 1);
    assert_eq!(
        result.frames[0].kind,
        ReplayFrameKind::CompletedToolExchange
    );
    assert_eq!(
        result.frames[0].coverage.durable_range,
        Some(SourceSequenceRange::new(2, 6)?)
    );
    assert_eq!(result.frames[0].estimated_units, 21);
    assert!(matches!(
        result.frames[1].protection,
        ReplayProtection::Protected(ReplayProtectionReason::SequenceGap)
    ));
    assert!(matches!(
        result.frames[2].protection,
        ReplayProtection::Protected(ReplayProtectionReason::RecentCompleteExchange)
    ));
    assert!(matches!(
        result.frames[3].protection,
        ReplayProtection::Protected(ReplayProtectionReason::ActiveToolChain)
    ));
    assert!(matches!(
        result.frames[4].protection,
        ReplayProtection::Protected(ReplayProtectionReason::CurrentUser)
    ));
    Ok(())
}

#[test]
fn builder_rejects_split_atomic_groups_and_overlap() -> Result<()> {
    let split = vec![
        durable_seed(
            "tool",
            ReplayFrameKind::CompletedToolExchange,
            1,
            2,
            0,
            1,
            1,
        )?,
        durable_seed("turn", ReplayFrameKind::CompletedTurn, 3, 4, 1, 2, 1)?,
        durable_seed(
            "tool",
            ReplayFrameKind::CompletedToolExchange,
            5,
            6,
            2,
            3,
            1,
        )?,
    ];
    let error = build_replay_frames_for_test(split).expect_err("split group must fail");
    assert_eq!(
        rejection_reason(&error),
        ReplayFrameRejectionReason::AtomicGroupNonAdjacent
    );

    let overlap = vec![
        durable_seed("turn-1", ReplayFrameKind::CompletedTurn, 2, 5, 0, 1, 1)?,
        durable_seed("turn-2", ReplayFrameKind::CompletedTurn, 5, 7, 1, 2, 1)?,
    ];
    let error = build_replay_frames_for_test(overlap).expect_err("overlap must fail");
    assert_eq!(
        rejection_reason(&error),
        ReplayFrameRejectionReason::DurableRangeOverlap
    );
    Ok(())
}

#[test]
fn builder_rejects_origin_coverage_mismatch() -> Result<()> {
    let mut seed = durable_seed("turn", ReplayFrameKind::CompletedTurn, 2, 3, 0, 1, 1)?;
    seed.origin = MessageOrigin::CurrentUser;

    let error = build_replay_frames_for_test(vec![seed]).expect_err("mismatch must fail");
    assert_eq!(
        rejection_reason(&error),
        ReplayFrameRejectionReason::OriginCoverageMismatch
    );
    Ok(())
}

#[test]
fn builder_classifies_ranges_that_bypass_constructors() -> Result<()> {
    let invalid = ReplayFrameSeed {
        group_key: ReplayAtomicGroupKey("turn".to_owned()),
        origin: MessageOrigin::RuntimeEvents {
            source_start: 2,
            source_end: 3,
        },
        kind: ReplayFrameKind::CompletedTurn,
        coverage: ReplayFrameCoverage {
            durable_range: Some(SourceSequenceRange { start: 0, end: 3 }),
            invocation_span: None,
        },
        estimated_units: 1,
        message_span: MessageIndexSpan {
            start: 0,
            end_exclusive: 1,
        },
    };

    let error = build_replay_frames_for_test(vec![invalid]).expect_err("range must fail");
    assert_eq!(
        rejection_reason(&error),
        ReplayFrameRejectionReason::InvalidDurableRange
    );
    Ok(())
}

#[test]
fn empty_input_is_empty_and_unit_merge_saturates() -> Result<()> {
    let empty = build_replay_frames_for_test(Vec::new())?;
    assert!(empty.frames.is_empty());
    assert_eq!(empty.gap_count, 0);

    let frames = build_replay_frames_for_test(vec![
        durable_seed("turn", ReplayFrameKind::CompletedTurn, 2, 2, 0, 1, u32::MAX)?,
        durable_seed("turn", ReplayFrameKind::CompletedTurn, 3, 3, 1, 2, 1)?,
    ])?;
    assert_eq!(frames.frames[0].estimated_units, u32::MAX);
    Ok(())
}

#[test]
fn frontier_prefix_validation_accepts_only_contiguous_durable_foldable_frames() -> Result<()> {
    let foldable = |start, end, message_start, message_end| -> Result<ReplayFrame> {
        Ok(ReplayFrame {
            coverage: ReplayFrameCoverage::durable_only(SourceSequenceRange::new(start, end)?),
            kind: ReplayFrameKind::CompletedTurn,
            estimated_units: 1,
            protection: ReplayProtection::Foldable,
            message_span: Some(MessageIndexSpan::new(message_start, message_end)?),
        })
    };
    let first = foldable(2, 3, 0, 1)?;
    let second = foldable(4, 5, 1, 2)?;
    validate_frontier_prefix_for_test(&[first.clone(), second])?;
    validate_frontier_prefix_for_test(&[])?;

    let mut protected = first.clone();
    protected.protection =
        ReplayProtection::Protected(ReplayProtectionReason::RecentCompleteExchange);
    let error = validate_frontier_prefix_for_test(&[protected]).expect_err("protected must fail");
    assert_eq!(
        rejection_reason(&error),
        ReplayFrameRejectionReason::FrontierPrefixIneligible
    );

    let gap = foldable(5, 6, 1, 2)?;
    let error = validate_frontier_prefix_for_test(&[first, gap]).expect_err("gap must fail");
    assert_eq!(
        rejection_reason(&error),
        ReplayFrameRejectionReason::FrontierPrefixIneligible
    );
    Ok(())
}
