use zen_agent_domain::{ContextReductionStats, ReductionOutcome};

use super::orchestrator::{ReductionInput, ReductionResult};

pub(crate) fn reduce_legacy_preserved(input: ReductionInput) -> ReductionResult {
    ReductionResult {
        outcome: ReductionOutcome::LegacyDeterministicPreserved,
        messages: input.messages,
        stats: ContextReductionStats {
            invocation_count: 1,
            noop_count: 0,
            bytes_freed: 0,
        },
        guard_state_update: None,
        checkpoint_update: None,
        stage: Some("production".to_owned()),
    }
}
