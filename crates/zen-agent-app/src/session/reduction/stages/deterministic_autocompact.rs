use anyhow::Result;
use zen_agent_domain::{
    CompactionCheckpointRecord, ReductionOutcome, RuntimeEventRecord, SessionId,
};

use crate::session::reduction::{pipeline, SourceSequenceRange};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DeterministicAutocompactStageResult {
    pub outcome: ReductionOutcome,
    pub bytes_freed: u64,
    pub checkpoint: Option<CompactionCheckpointRecord>,
    pub decision_summary_text: String,
    pub source_sequence_start: i64,
    pub source_sequence_end: i64,
}

pub(crate) fn run_deterministic_autocompact_stage(
    session_id: Option<SessionId>,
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

    let checkpoint = session_id
        .map(|session_id| {
            crate::session::workflow::compression::checkpoint_record_from_decision(
                session_id, &decision, None,
            )
        })
        .transpose()?;
    let checkpoint_id = checkpoint
        .as_ref()
        .map(|record| record.evidence.checkpoint_id.0.to_string())
        .unwrap_or_else(|| "call_time_deterministic".to_owned());
    Ok(Some(DeterministicAutocompactStageResult {
        outcome: ReductionOutcome::DeterministicCompactionApplied { checkpoint_id },
        bytes_freed: decision.input_bytes.saturating_sub(decision.output_bytes) as u64,
        checkpoint,
        decision_summary_text: decision.summary_text,
        source_sequence_start: decision.source_sequence_start,
        source_sequence_end: decision.source_sequence_end,
    }))
}
