//! Production reduction pipeline dispatch lives here in M3.
//!
//! M1 intentionally does not execute microcompact or autocompact stages.

use anyhow::Result;
use time::OffsetDateTime;
use zen_agent_domain::{
    ContextGuardState, ContextReductionPolicy, ContextReductionStats, ReductionOutcome,
    RuntimeEventRecord,
};

use super::orchestrator::{ReductionInput, ReductionResult};
use super::stages::{deterministic_autocompact, microcompact};
use super::guard;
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
    let guard_state_update = input.production_context.as_ref().map(|context| {
        let now = OffsetDateTime::now_utc();
        let state = context
            .guard_state
            .clone()
            .unwrap_or_else(|| ContextGuardState::new(context.session_id.clone(), now));
        match &guard_decision.outcome {
            ReductionOutcome::ContextExhausted { .. } => state.record_compaction_failure(
                &input.policy,
                guard_decision.utilization_pct,
                &guard_decision.reason,
                now,
            ),
            _ => state.record_observation(guard_decision.utilization_pct, now),
        }
    });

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
            guard_state_update,
            stage: Some("guard".to_owned()),
        });
    }

    let replay_baseline_ranges = input
        .production_context
        .as_ref()
        .map(|context| context.replay_baseline_ranges.as_slice())
        .unwrap_or(&[]);

    if used_units >= u32::from(input.policy.compaction_trigger_percent) {
        if input.policy.microcompact_enabled {
            if let Some(result) =
                microcompact::run_microcompact_stage(&input.runtime_events, replay_baseline_ranges)?
            {
                return Ok(ReductionResult {
                    outcome: result.outcome,
                    messages: input.messages,
                    stats: ContextReductionStats {
                        invocation_count: 1,
                        noop_count: 0,
                        bytes_freed: result.bytes_freed,
                    },
                    guard_state_update,
                    stage: Some("microcompact".to_owned()),
                });
            }
        }
        if input.policy.deterministic_autocompact_enabled {
            let stage_result = deterministic_autocompact::run_deterministic_autocompact_stage(
                &input.runtime_events,
                replay_baseline_ranges,
            )?;
            let (outcome, bytes_freed) = stage_result
                .map(|result| (result.outcome, result.bytes_freed))
                .unwrap_or((
                    ReductionOutcome::DeterministicCompactionApplied {
                        checkpoint_id: "call_time_deterministic".to_owned(),
                    },
                    0,
                ));
            return Ok(ReductionResult {
                outcome,
                messages: input.messages,
                stats: ContextReductionStats {
                    invocation_count: 1,
                    noop_count: 0,
                    bytes_freed,
                },
                guard_state_update,
                stage: Some("deterministic_autocompact".to_owned()),
            });
        }
    }

    Ok(ReductionResult {
        outcome: ReductionOutcome::NoOp,
        messages: input.messages,
        stats: ContextReductionStats {
            invocation_count: 1,
            noop_count: 1,
            bytes_freed: 0,
        },
        guard_state_update,
        stage: Some("guard".to_owned()),
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct GuardLinkedPipelineFixtureResult {
    pub outcome: ReductionOutcome,
    pub stage: String,
    pub bytes_freed: u64,
    pub guard_last_utilization_pct: Option<u8>,
}

pub(crate) fn reduce_fixture_for_test(
    policy: ContextReductionPolicy,
    utilization_pct: u8,
    replay_baseline_ranges: Vec<SourceSequenceRange>,
    events: Vec<RuntimeEventRecord>,
) -> Result<GuardLinkedPipelineFixtureResult> {
    if policy.microcompact_enabled && utilization_pct >= policy.compaction_trigger_percent {
        if let Some(result) =
            microcompact::run_microcompact_stage(&events, &replay_baseline_ranges)?
        {
            return Ok(GuardLinkedPipelineFixtureResult {
                outcome: result.outcome,
                stage: "microcompact".to_owned(),
                bytes_freed: result.bytes_freed,
                guard_last_utilization_pct: Some(utilization_pct),
            });
        }
    }
    if policy.deterministic_autocompact_enabled
        && utilization_pct >= policy.compaction_trigger_percent
    {
        if let Some(result) =
            deterministic_autocompact::run_deterministic_autocompact_stage(
                &events,
                &replay_baseline_ranges,
            )?
        {
            return Ok(GuardLinkedPipelineFixtureResult {
                outcome: result.outcome,
                stage: "deterministic_autocompact".to_owned(),
                bytes_freed: result.bytes_freed,
                guard_last_utilization_pct: Some(utilization_pct),
            });
        }
    }

    Ok(GuardLinkedPipelineFixtureResult {
        outcome: ReductionOutcome::NoOp,
        stage: "guard".to_owned(),
        bytes_freed: 0,
        guard_last_utilization_pct: Some(utilization_pct),
    })
}
