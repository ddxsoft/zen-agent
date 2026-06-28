use anyhow::Result;
use zen_agent_domain::{ReductionOutcome, RuntimeEventRecord};

use crate::session::reduction::{pipeline, SourceSequenceRange};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DeterministicAutocompactStageResult {
    pub outcome: ReductionOutcome,
    pub bytes_freed: u64,
}

pub(crate) fn run_deterministic_autocompact_stage(
    events: &[RuntimeEventRecord],
    replay_baseline_ranges: &[SourceSequenceRange],
) -> Result<Option<DeterministicAutocompactStageResult>> {
    let Some(decision) =
        crate::session::workflow::compression::build_session_memory_checkpoint_decision(events)?
    else {
        return Ok(None);
    };
    let replay_decision = pipeline::evaluate_replay_sequence_guard(
        replay_baseline_ranges,
        decision.source_sequence_start,
        decision.source_sequence_end,
    );
    if !replay_decision.allowed {
        return Ok(None);
    }

    Ok(Some(DeterministicAutocompactStageResult {
        outcome: ReductionOutcome::DeterministicCompactionApplied {
            checkpoint_id: "call_time_deterministic".to_owned(),
        },
        bytes_freed: decision.input_bytes.saturating_sub(decision.output_bytes) as u64,
    }))
}
