//! Production reduction pipeline dispatch lives here in M3.
//!
//! M1 intentionally does not execute microcompact or autocompact stages.

use anyhow::Result;
use zen_agent_domain::{ContextReductionStats, ReductionOutcome};

use super::orchestrator::{ReductionInput, ReductionResult};
use super::{guard, legacy};
use super::SourceSequenceRange;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ReplaySequenceGuardDecision {
    pub allowed: bool,
    pub stage: String,
    pub reason: String,
}

pub(crate) fn evaluate_replay_sequence_guard(
    replay_baseline_ranges: &[SourceSequenceRange],
    source_sequence_start: i64,
    source_sequence_end: i64,
) -> ReplaySequenceGuardDecision {
    let covered = replay_baseline_ranges.iter().any(|range| {
        source_sequence_start >= range.source_first_sequence_no
            && source_sequence_end <= range.source_last_sequence_no
    });

    if covered {
        return ReplaySequenceGuardDecision {
            allowed: false,
            stage: "replay_sequence_guard".to_owned(),
            reason: "replay_baseline_respected".to_owned(),
        };
    }

    ReplaySequenceGuardDecision {
        allowed: true,
        stage: "replay_sequence_guard".to_owned(),
        reason: "eligible_call_time_range".to_owned(),
    }
}

pub(crate) async fn reduce_with_guard_linked_pipeline(
    input: ReductionInput,
) -> Result<ReductionResult> {
    let used_units = input.pressure.calibrated_used_units.unwrap_or(0);
    let guard_state = input
        .production_context
        .as_ref()
        .and_then(|context| context.guard_state.as_ref());
    let guard_decision = guard::evaluate_context_guard(guard_state, &input.policy, used_units, 100);

    if matches!(
        guard_decision.outcome,
        ReductionOutcome::ContextExhausted { .. }
    ) {
        return Ok(ReductionResult {
            outcome: guard_decision.outcome,
            messages: input.messages,
            stats: ContextReductionStats {
                invocation_count: 1,
                noop_count: 0,
                bytes_freed: 0,
            },
        });
    }

    Ok(legacy::reduce_legacy_preserved(input))
}
