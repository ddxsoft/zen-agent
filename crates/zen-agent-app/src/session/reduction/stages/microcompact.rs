use anyhow::Result;
use zen_agent_domain::{ReductionOutcome, RuntimeEventRecord};

use crate::session::reduction::{pipeline, SourceSequenceRange};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct MicrocompactStageResult {
    pub outcome: ReductionOutcome,
    pub bytes_freed: u64,
}

pub(crate) fn run_microcompact_stage(
    events: &[RuntimeEventRecord],
    replay_baseline_ranges: &[SourceSequenceRange],
) -> Result<Option<MicrocompactStageResult>> {
    let Some(decision) =
        crate::session::workflow::compression::build_microcompact_decision(events)?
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

    Ok(Some(MicrocompactStageResult {
        outcome: ReductionOutcome::MicrocompactProjectionUpdated {
            envelopes_cleared: decision.dropped_noise_count as u32,
            checkpoint_id: None,
        },
        bytes_freed: decision.input_bytes.saturating_sub(decision.output_bytes) as u64,
    }))
}
