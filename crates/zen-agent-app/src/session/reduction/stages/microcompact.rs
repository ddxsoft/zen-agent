use anyhow::Result;
use zen_agent_domain::{
    CompactionCheckpointRecord, ReductionOutcome, RuntimeEventRecord, SessionId,
};

use crate::session::reduction::{pipeline, SourceSequenceRange};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct MicrocompactStageResult {
    pub outcome: ReductionOutcome,
    pub bytes_freed: u64,
    pub checkpoint: Option<CompactionCheckpointRecord>,
}

pub(crate) fn run_microcompact_stage(
    session_id: Option<SessionId>,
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

    let checkpoint = session_id
        .map(|session_id| {
            crate::session::workflow::compression::checkpoint_record_from_decision(
                session_id, &decision, None,
            )
        })
        .transpose()?;
    let checkpoint_id = checkpoint
        .as_ref()
        .map(|record| record.evidence.checkpoint_id.0.to_string());
    Ok(Some(MicrocompactStageResult {
        outcome: ReductionOutcome::MicrocompactProjectionUpdated {
            envelopes_cleared: decision.dropped_noise_count as u32,
            checkpoint_id,
        },
        bytes_freed: decision.input_bytes.saturating_sub(decision.output_bytes) as u64,
        checkpoint,
    }))
}
