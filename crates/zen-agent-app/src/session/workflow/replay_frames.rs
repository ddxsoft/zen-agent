use std::{collections::HashSet, error::Error, fmt};

use anyhow::Result;
use zen_agent_domain::{
    MessageIndexSpan, MessageOrigin, ReplayFrame, ReplayFrameCoverage, ReplayFrameKind,
    ReplayFrameRejectionReason, ReplayProtection, ReplayProtectionReason, SourceSequenceRange,
};

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ReplayAtomicGroupKey(pub String);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReplayFrameSeed {
    pub group_key: ReplayAtomicGroupKey,
    pub origin: MessageOrigin,
    pub kind: ReplayFrameKind,
    pub coverage: ReplayFrameCoverage,
    pub estimated_units: u32,
    pub message_span: MessageIndexSpan,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReplayFrameBuildResult {
    pub frames: Vec<ReplayFrame>,
    pub gap_count: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReplayFrameBuildError {
    pub reason: ReplayFrameRejectionReason,
}

impl ReplayFrameBuildError {
    pub fn reason_code(&self) -> &'static str {
        self.reason.as_str()
    }
}

impl fmt::Display for ReplayFrameBuildError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "replay frame build rejected: {}",
            self.reason_code()
        )
    }
}

impl Error for ReplayFrameBuildError {}

#[derive(Debug)]
struct WorkingFrame {
    group_key: ReplayAtomicGroupKey,
    frame: ReplayFrame,
}

pub fn build_replay_frames(seeds: Vec<ReplayFrameSeed>) -> Result<ReplayFrameBuildResult> {
    let mut seen_groups = HashSet::new();
    let mut grouped = Vec::<WorkingFrame>::new();

    for seed in seeds {
        validate_seed(&seed)?;
        if grouped
            .last()
            .is_some_and(|working| working.group_key == seed.group_key)
        {
            merge_seed(grouped.last_mut().expect("last group exists"), seed)?;
            continue;
        }

        if !seen_groups.insert(seed.group_key.clone()) {
            return reject(ReplayFrameRejectionReason::AtomicGroupNonAdjacent);
        }
        grouped.push(WorkingFrame {
            group_key: seed.group_key.clone(),
            frame: frame_from_seed(seed),
        });
    }

    let mut frames = Vec::with_capacity(grouped.len());
    let mut previous_durable_end = None;
    let mut gap_count = 0_usize;
    for working in grouped {
        if let Some(range) = working.frame.coverage.durable_range {
            if let Some(previous_end) = previous_durable_end {
                if range.start <= previous_end {
                    return reject(ReplayFrameRejectionReason::DurableRangeOverlap);
                }
                let expected_next = previous_end
                    .checked_add(1)
                    .ok_or_else(|| build_error(ReplayFrameRejectionReason::InvalidDurableRange))?;
                if range.start > expected_next {
                    let gap_end = range.start.checked_sub(1).ok_or_else(|| {
                        build_error(ReplayFrameRejectionReason::InvalidDurableRange)
                    })?;
                    frames.push(ReplayFrame {
                        coverage: ReplayFrameCoverage::durable_only(SourceSequenceRange::new(
                            expected_next,
                            gap_end,
                        )?),
                        kind: ReplayFrameKind::Unknown,
                        estimated_units: 0,
                        protection: ReplayProtection::Protected(
                            ReplayProtectionReason::SequenceGap,
                        ),
                        message_span: None,
                    });
                    gap_count = gap_count.saturating_add(1);
                }
            }
            previous_durable_end = Some(range.end);
        }
        working.frame.validate()?;
        frames.push(working.frame);
    }

    if let Some(frame) = frames.iter_mut().rev().find(|frame| {
        matches!(
            frame.kind,
            ReplayFrameKind::CompletedTurn | ReplayFrameKind::CompletedToolExchange
        ) && frame.protection == ReplayProtection::Foldable
    }) {
        frame.protection =
            ReplayProtection::Protected(ReplayProtectionReason::RecentCompleteExchange);
    }

    Ok(ReplayFrameBuildResult { frames, gap_count })
}

pub fn validate_frontier_prefix(frames: &[ReplayFrame]) -> Result<()> {
    let mut previous_range: Option<SourceSequenceRange> = None;
    let mut previous_message_span: Option<MessageIndexSpan> = None;
    for frame in frames {
        if !frame.is_frontier_eligible() {
            return reject(ReplayFrameRejectionReason::FrontierPrefixIneligible);
        }
        let range = frame
            .coverage
            .durable_range
            .ok_or_else(|| build_error(ReplayFrameRejectionReason::FrontierPrefixIneligible))?;
        if let Some(previous) = previous_range {
            if !previous.is_immediately_before(range) {
                return reject(ReplayFrameRejectionReason::FrontierPrefixIneligible);
            }
        }
        let message_span = frame
            .message_span
            .ok_or_else(|| build_error(ReplayFrameRejectionReason::InvalidMessageSpan))?;
        validate_message_span(message_span)?;
        if let Some(previous) = previous_message_span {
            if previous.end_exclusive != message_span.start {
                return reject(ReplayFrameRejectionReason::FrontierPrefixIneligible);
            }
        }
        previous_range = Some(range);
        previous_message_span = Some(message_span);
    }
    Ok(())
}

fn validate_seed(seed: &ReplayFrameSeed) -> Result<()> {
    if seed.group_key.0.trim().is_empty() {
        return reject(ReplayFrameRejectionReason::InvalidOrigin);
    }
    seed.origin
        .validate()
        .map_err(|_| build_error(ReplayFrameRejectionReason::InvalidOrigin))?;
    if seed.coverage.durable_range.is_none() && seed.coverage.invocation_span.is_none() {
        return reject(ReplayFrameRejectionReason::EmptyCoverage);
    }
    if seed
        .coverage
        .durable_range
        .is_some_and(|range| range.validate().is_err())
    {
        return reject(ReplayFrameRejectionReason::InvalidDurableRange);
    }
    if seed
        .coverage
        .invocation_span
        .is_some_and(|span| span.validate().is_err())
    {
        return reject(ReplayFrameRejectionReason::InvalidInvocationSpan);
    }
    validate_message_span(seed.message_span)?;

    let matches_origin = match &seed.origin {
        MessageOrigin::Projection {
            through_sequence_no,
            ..
        } => {
            seed.coverage.invocation_span.is_none()
                && seed
                    .coverage
                    .durable_range
                    .is_some_and(|range| range.end == *through_sequence_no)
        }
        MessageOrigin::RuntimeEvents {
            source_start,
            source_end,
        } => {
            seed.coverage.invocation_span.is_none()
                && seed.coverage.durable_range
                    == SourceSequenceRange::new(*source_start, *source_end).ok()
        }
        MessageOrigin::CurrentLoop { .. }
        | MessageOrigin::CurrentUser
        | MessageOrigin::SyntheticRequired => {
            seed.coverage.durable_range.is_none() && seed.coverage.invocation_span.is_some()
        }
    };
    if !matches_origin {
        return reject(ReplayFrameRejectionReason::OriginCoverageMismatch);
    }
    Ok(())
}

fn validate_message_span(span: MessageIndexSpan) -> Result<()> {
    if span.end_exclusive <= span.start {
        return reject(ReplayFrameRejectionReason::InvalidMessageSpan);
    }
    Ok(())
}

fn frame_from_seed(seed: ReplayFrameSeed) -> ReplayFrame {
    let protection = protection_for(seed.kind, seed.coverage);
    ReplayFrame {
        coverage: seed.coverage,
        kind: seed.kind,
        estimated_units: seed.estimated_units,
        protection,
        message_span: Some(seed.message_span),
    }
}

fn merge_seed(working: &mut WorkingFrame, seed: ReplayFrameSeed) -> Result<()> {
    if working.frame.kind != seed.kind {
        return reject(ReplayFrameRejectionReason::AtomicGroupNonAdjacent);
    }

    let durable_range = merge_durable_ranges(
        working.frame.coverage.durable_range,
        seed.coverage.durable_range,
    )?;
    let invocation_span = merge_invocation_spans(
        working.frame.coverage.invocation_span,
        seed.coverage.invocation_span,
    )?;
    let current_message_span = working
        .frame
        .message_span
        .ok_or_else(|| build_error(ReplayFrameRejectionReason::InvalidMessageSpan))?;
    if current_message_span.end_exclusive != seed.message_span.start {
        return reject(ReplayFrameRejectionReason::AtomicGroupNonAdjacent);
    }

    working.frame.coverage = ReplayFrameCoverage::new(durable_range, invocation_span)?;
    working.frame.message_span = Some(MessageIndexSpan::new(
        current_message_span.start,
        seed.message_span.end_exclusive,
    )?);
    working.frame.estimated_units = working
        .frame
        .estimated_units
        .saturating_add(seed.estimated_units);
    working.frame.protection = protection_for(working.frame.kind, working.frame.coverage);
    working.frame.validate()?;
    Ok(())
}

fn merge_durable_ranges(
    current: Option<SourceSequenceRange>,
    next: Option<SourceSequenceRange>,
) -> Result<Option<SourceSequenceRange>> {
    match (current, next) {
        (Some(current), Some(next)) => {
            if next.start <= current.end {
                return reject(ReplayFrameRejectionReason::DurableRangeOverlap);
            }
            if !current.is_immediately_before(next) {
                return reject(ReplayFrameRejectionReason::AtomicGroupNonAdjacent);
            }
            Ok(Some(SourceSequenceRange::new(current.start, next.end)?))
        }
        (Some(range), None) | (None, Some(range)) => Ok(Some(range)),
        (None, None) => Ok(None),
    }
}

fn merge_invocation_spans(
    current: Option<zen_agent_domain::InvocationMessageSpan>,
    next: Option<zen_agent_domain::InvocationMessageSpan>,
) -> Result<Option<zen_agent_domain::InvocationMessageSpan>> {
    match (current, next) {
        (Some(current), Some(next)) => {
            if current.end_exclusive != next.start {
                return reject(ReplayFrameRejectionReason::AtomicGroupNonAdjacent);
            }
            Ok(Some(zen_agent_domain::InvocationMessageSpan::new(
                current.start,
                next.end_exclusive,
            )?))
        }
        (Some(span), None) | (None, Some(span)) => Ok(Some(span)),
        (None, None) => Ok(None),
    }
}

fn protection_for(kind: ReplayFrameKind, coverage: ReplayFrameCoverage) -> ReplayProtection {
    match kind {
        ReplayFrameKind::CurrentInput => {
            ReplayProtection::Protected(ReplayProtectionReason::CurrentUser)
        }
        ReplayFrameKind::ActiveToolChain => {
            ReplayProtection::Protected(ReplayProtectionReason::ActiveToolChain)
        }
        ReplayFrameKind::ApprovalRecoveryDependency => {
            ReplayProtection::Protected(ReplayProtectionReason::ApprovalRecoveryDependency)
        }
        ReplayFrameKind::Unknown | ReplayFrameKind::ProjectionBaseline => {
            ReplayProtection::Protected(ReplayProtectionReason::UnmappedOrigin)
        }
        ReplayFrameKind::SyntheticRequired => {
            ReplayProtection::Protected(ReplayProtectionReason::InvocationLocal)
        }
        ReplayFrameKind::CompletedTurn | ReplayFrameKind::CompletedToolExchange
            if coverage.is_invocation_local() =>
        {
            ReplayProtection::Protected(ReplayProtectionReason::InvocationLocal)
        }
        ReplayFrameKind::CompletedTurn | ReplayFrameKind::CompletedToolExchange => {
            ReplayProtection::Foldable
        }
    }
}

fn build_error(reason: ReplayFrameRejectionReason) -> ReplayFrameBuildError {
    ReplayFrameBuildError { reason }
}

fn reject<T>(reason: ReplayFrameRejectionReason) -> Result<T> {
    Err(build_error(reason).into())
}

#[cfg(test)]
mod tests {
    use super::{
        build_replay_frames, validate_frontier_prefix, ReplayAtomicGroupKey, ReplayFrameBuildError,
        ReplayFrameSeed,
    };
    use anyhow::Result;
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

        let result = build_replay_frames(seeds)?;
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
        let error = build_replay_frames(split).expect_err("split group must fail");
        assert_eq!(
            rejection_reason(&error),
            ReplayFrameRejectionReason::AtomicGroupNonAdjacent
        );

        let overlap = vec![
            durable_seed("turn-1", ReplayFrameKind::CompletedTurn, 2, 5, 0, 1, 1)?,
            durable_seed("turn-2", ReplayFrameKind::CompletedTurn, 5, 7, 1, 2, 1)?,
        ];
        let error = build_replay_frames(overlap).expect_err("overlap must fail");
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

        let error = build_replay_frames(vec![seed]).expect_err("mismatch must fail");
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

        let error = build_replay_frames(vec![invalid]).expect_err("range must fail");
        assert_eq!(
            rejection_reason(&error),
            ReplayFrameRejectionReason::InvalidDurableRange
        );
        Ok(())
    }

    #[test]
    fn empty_input_is_empty_and_unit_merge_saturates() -> Result<()> {
        let empty = build_replay_frames(Vec::new())?;
        assert!(empty.frames.is_empty());
        assert_eq!(empty.gap_count, 0);

        let frames = build_replay_frames(vec![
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
        validate_frontier_prefix(&[first.clone(), second])?;
        validate_frontier_prefix(&[])?;

        let mut protected = first.clone();
        protected.protection =
            ReplayProtection::Protected(ReplayProtectionReason::RecentCompleteExchange);
        let error = validate_frontier_prefix(&[protected]).expect_err("protected must fail");
        assert_eq!(
            rejection_reason(&error),
            ReplayFrameRejectionReason::FrontierPrefixIneligible
        );

        let gap = foldable(5, 6, 1, 2)?;
        let error = validate_frontier_prefix(&[first, gap]).expect_err("gap must fail");
        assert_eq!(
            rejection_reason(&error),
            ReplayFrameRejectionReason::FrontierPrefixIneligible
        );
        Ok(())
    }
}
