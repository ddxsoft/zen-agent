use zen_agent_domain::{ContextReductionStats, ReductionApplyMetadata, ReductionOutcome};

use super::orchestrator::{ReductionInput, ReductionResult};

pub(crate) fn reduce_legacy_preserved(input: ReductionInput) -> ReductionResult {
    let apply_metadata =
        ReductionApplyMetadata::no_apply(super::final_pressure_recheck(&input.messages));
    ReductionResult {
        outcome: ReductionOutcome::LegacyDeterministicPreserved,
        messages: input.messages,
        apply_metadata,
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
