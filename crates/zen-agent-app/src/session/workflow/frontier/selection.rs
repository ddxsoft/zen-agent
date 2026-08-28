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

impl FrontierSelectionDecision {
    pub fn selected(&self) -> Option<&FrontierPrefixSelection> {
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
