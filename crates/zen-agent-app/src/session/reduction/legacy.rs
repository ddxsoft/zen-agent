use zen_agent_domain::{ContextReductionStats, ReductionApplyMetadata, ReductionOutcome};

use super::orchestrator::{ReductionInput, ReductionResult};

pub(crate) fn reduce_legacy_preserved(input: ReductionInput) -> ReductionResult {
    let apply_metadata =
        ReductionApplyMetadata::no_apply(super::final_pressure_recheck(&input.messages));
    let final_estimated_input_units = apply_metadata.effective_units_after;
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
        applied_stages: Vec::new(),
        skipped_stages: Vec::new(),
        degraded_stages: Vec::new(),
        final_estimated_input_units,
        remaining_reducible_stage_count: 0,
        stage_remeasure_count: 0,
        request_view_provisional: input.request_view.provisional,
    }
}
