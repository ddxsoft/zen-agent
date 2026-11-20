use anyhow::Result;
use zen_agent_domain::{
    FrontierSkipReason, FrontierTerminalReason, MessageIndexSpan, ReplayFrame, SourceSequenceRange,
};

use crate::session::workflow::replay_frames::validate_frontier_prefix;

#[derive(Debug, Clone, Copy)]
#[doc(hidden)]
pub struct FrontierSelectionInput<'a> {
    pub frames: &'a [ReplayFrame],
    pub expected_start_sequence_no: i64,
    pub before_request_units: u32,
    pub soft_trigger_units: u32,
    pub keep_recent_target_units: u32,
    pub frontier_high_water_units: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[doc(hidden)]
pub struct FrontierPrefixSelection {
    pub selected_frame_count: usize,
    pub selected_range: SourceSequenceRange,
    pub selected_message_span: MessageIndexSpan,
    pub selected_units: u32,
    pub remaining_replay_units: u32,
    pub protected_floor: Option<SourceSequenceRange>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[doc(hidden)]
pub enum FrontierSelectionDecision {
    Selected(FrontierPrefixSelection),
    Skipped(FrontierSkipReason),
    Terminal {
        reason: FrontierTerminalReason,
        protected_floor: Option<SourceSequenceRange>,
    },
}

#[cfg(test)]
impl FrontierSelectionDecision {
    fn selected(&self) -> Option<&FrontierPrefixSelection> {
        match self {
            Self::Selected(selected) => Some(selected),
            Self::Skipped(_) | Self::Terminal { .. } => None,
        }
    }
}

#[doc(hidden)]
pub fn select_frontier_prefix(
    input: FrontierSelectionInput<'_>,
) -> Result<FrontierSelectionDecision> {
    if input.expected_start_sequence_no < 1 {
        return Ok(FrontierSelectionDecision::Terminal {
            reason: FrontierTerminalReason::InvalidBaseIdentity,
            protected_floor: None,
        });
    }
    let total_replay_units = input
        .frames
        .iter()
        .filter(|frame| frame.coverage.durable_range.is_some())
        .try_fold(0_u32, |sum, frame| {
            sum.checked_add(frame.estimated_units)
                .ok_or_else(|| anyhow::anyhow!("frontier replay unit overflow"))
        })?;
    if input.before_request_units < input.soft_trigger_units
        && total_replay_units <= input.frontier_high_water_units
    {
        return Ok(FrontierSelectionDecision::Skipped(
            FrontierSkipReason::NotTriggered,
        ));
    }
    if input.frames.is_empty() {
        return Ok(FrontierSelectionDecision::Skipped(
            FrontierSkipReason::NoFoldablePrefix,
        ));
    }
    if total_replay_units <= input.keep_recent_target_units {
        return Ok(FrontierSelectionDecision::Skipped(
            FrontierSkipReason::ReplayAlreadyWithinTarget,
        ));
    }

    let mut selected = Vec::<ReplayFrame>::new();
    let mut selected_units = 0_u32;
    for frame in input.frames {
        let range = frame.coverage.durable_range;
        if !frame.is_frontier_eligible() {
            return Ok(FrontierSelectionDecision::Terminal {
                reason: FrontierTerminalReason::ProtectedFloorBeforeTarget,
                protected_floor: range,
            });
        }
        if selected.is_empty()
            && range.is_some_and(|range| range.start != input.expected_start_sequence_no)
        {
            return Ok(FrontierSelectionDecision::Terminal {
                reason: FrontierTerminalReason::NonContiguousReplay,
                protected_floor: range,
            });
        }
        if let Some(previous) = selected.last() {
            let previous_range = previous.coverage.durable_range.expect("eligible range");
            let next_range = range.expect("eligible range");
            let previous_span = previous.message_span.expect("eligible message span");
            let next_span = frame.message_span.expect("eligible message span");
            if !previous_range.is_immediately_before(next_range)
                || previous_span.end_exclusive != next_span.start
            {
                return Ok(FrontierSelectionDecision::Terminal {
                    reason: FrontierTerminalReason::NonContiguousReplay,
                    protected_floor: range,
                });
            }
        }
        selected_units = selected_units
            .checked_add(frame.estimated_units)
            .ok_or_else(|| anyhow::anyhow!("frontier selected unit overflow"))?;
        selected.push(frame.clone());
        let remaining = total_replay_units
            .checked_sub(selected_units)
            .ok_or_else(|| anyhow::anyhow!("frontier remaining unit underflow"))?;
        if remaining <= input.keep_recent_target_units {
            validate_frontier_prefix(&selected)?;
            let first = selected.first().expect("selected prefix is non-empty");
            let last = selected.last().expect("selected prefix is non-empty");
            let protected_floor = input
                .frames
                .iter()
                .skip(selected.len())
                .find(|candidate| !candidate.is_frontier_eligible())
                .and_then(|candidate| candidate.coverage.durable_range);
            return Ok(FrontierSelectionDecision::Selected(
                FrontierPrefixSelection {
                    selected_frame_count: selected.len(),
                    selected_range: SourceSequenceRange::new(
                        first.coverage.durable_range.expect("eligible range").start,
                        last.coverage.durable_range.expect("eligible range").end,
                    )?,
                    selected_message_span: MessageIndexSpan::new(
                        first.message_span.expect("eligible message span").start,
                        last.message_span
                            .expect("eligible message span")
                            .end_exclusive,
                    )?,
                    selected_units,
                    remaining_replay_units: remaining,
                    protected_floor,
                },
            ));
        }
    }
    Ok(FrontierSelectionDecision::Skipped(
        FrontierSkipReason::NoFoldablePrefix,
    ))
}

#[cfg(test)]
mod tests {
    use super::{select_frontier_prefix, FrontierSelectionDecision, FrontierSelectionInput};
    use anyhow::Result;
    use zen_agent_domain::{
        FrontierSkipReason, FrontierTerminalReason, InvocationMessageSpan, MessageIndexSpan,
        ReplayFrame, ReplayFrameCoverage, ReplayFrameKind, ReplayProtection,
        ReplayProtectionReason, SourceSequenceRange,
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

    fn invocation_local(
        message_start: usize,
        message_end: usize,
        units: u32,
    ) -> Result<ReplayFrame> {
        Ok(ReplayFrame {
            coverage: ReplayFrameCoverage::invocation_only(InvocationMessageSpan::new(0, 1)?),
            kind: ReplayFrameKind::ActiveToolChain,
            estimated_units: units,
            protection: ReplayProtection::Protected(ReplayProtectionReason::ActiveToolChain),
            message_span: Some(MessageIndexSpan::new(message_start, message_end)?),
        })
    }

    fn input<'a>(frames: &'a [ReplayFrame]) -> FrontierSelectionInput<'a> {
        FrontierSelectionInput {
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
        let decision = select_frontier_prefix(FrontierSelectionInput {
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
        let not_triggered = select_frontier_prefix(FrontierSelectionInput {
            before_request_units: 700,
            keep_recent_target_units: 100,
            frontier_high_water_units: 300,
            ..input(&frames)
        })?;
        assert_eq!(
            not_triggered,
            FrontierSelectionDecision::Skipped(FrontierSkipReason::NotTriggered)
        );

        let within = vec![foldable(1, 2, 0, 1, 100)?];
        assert_eq!(
            select_frontier_prefix(input(&within))?,
            FrontierSelectionDecision::Skipped(FrontierSkipReason::ReplayAlreadyWithinTarget)
        );

        let empty: Vec<ReplayFrame> = Vec::new();
        assert_eq!(
            select_frontier_prefix(FrontierSelectionInput {
                keep_recent_target_units: 0,
                ..input(&empty)
            })?,
            FrontierSelectionDecision::Skipped(FrontierSkipReason::NoFoldablePrefix)
        );
        Ok(())
    }

    #[test]
    fn selector_rejects_wrong_start_sequence_and_internal_gaps() -> Result<()> {
        let wrong_start = vec![foldable(2, 3, 0, 1, 200)?];
        assert!(matches!(
            select_frontier_prefix(input(&wrong_start))?,
            FrontierSelectionDecision::Terminal {
                reason: FrontierTerminalReason::NonContiguousReplay,
                ..
            }
        ));

        let range_gap = vec![foldable(1, 2, 0, 1, 100)?, foldable(4, 5, 1, 2, 100)?];
        assert!(matches!(
            select_frontier_prefix(FrontierSelectionInput {
                keep_recent_target_units: 0,
                ..input(&range_gap)
            })?,
            FrontierSelectionDecision::Terminal {
                reason: FrontierTerminalReason::NonContiguousReplay,
                ..
            }
        ));

        let message_gap = vec![foldable(1, 2, 0, 1, 100)?, foldable(3, 4, 2, 3, 100)?];
        assert!(matches!(
            select_frontier_prefix(FrontierSelectionInput {
                keep_recent_target_units: 0,
                ..input(&message_gap)
            })?,
            FrontierSelectionDecision::Terminal {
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
            let decision = select_frontier_prefix(FrontierSelectionInput {
                keep_recent_target_units: 0,
                ..input(&frames)
            })?;
            assert_eq!(
                decision,
                FrontierSelectionDecision::Terminal {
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
        let decision = select_frontier_prefix(FrontierSelectionInput {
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
        let selected = select_frontier_prefix(FrontierSelectionInput {
            keep_recent_target_units: 0,
            ..input(&frames)
        })?;
        let selected = selected.selected().expect("tool exchange is selected");
        assert_eq!(selected.selected_frame_count, 1);
        assert_eq!(selected.selected_message_span, MessageIndexSpan::new(0, 3)?);

        let overflow = vec![foldable(1, 1, 0, 1, u32::MAX)?, foldable(2, 2, 1, 2, 1)?];
        assert!(select_frontier_prefix(input(&overflow)).is_err());
        Ok(())
    }
}
