use anyhow::{Error, Result};
use zen_agent_domain::{
    CompactionCheckpointRecord, ModelMessage, ReductionApplyMetadata, ReductionDegradedReason,
    ReductionOutcome, ReductionSkipReason, ReductionStageId,
};

use super::orchestrator::SourceSequenceRange;

#[derive(Debug, Clone, PartialEq, Eq)]
#[allow(dead_code)] // Terminal is consumed when the M3 pipeline loop lands in T3.
pub(crate) enum StageControl {
    Continue { changed: bool },
    Skip { reason: ReductionSkipReason },
    Terminal { outcome: ReductionOutcome },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct StageExecution {
    pub stage_id: ReductionStageId,
    pub control: StageControl,
    pub messages: Vec<ModelMessage>,
    pub apply_metadata: ReductionApplyMetadata,
    pub checkpoint_update: Option<CompactionCheckpointRecord>,
    pub outcome: ReductionOutcome,
    pub source_range: Option<SourceSequenceRange>,
    pub degraded_reason: Option<ReductionDegradedReason>,
}

pub(crate) fn stage_execution_from_error(
    stage_id: ReductionStageId,
    messages: Vec<ModelMessage>,
    error: Error,
) -> Result<StageExecution> {
    if error
        .chain()
        .any(|cause| cause.to_string().contains("turn.cancelled"))
        || error
            .chain()
            .any(|cause| cause.to_string().starts_with("v0.19.0.invariant."))
    {
        return Err(error);
    }

    let units = super::final_pressure_recheck(&messages);
    Ok(StageExecution {
        stage_id,
        control: StageControl::Continue { changed: false },
        messages,
        apply_metadata: ReductionApplyMetadata::no_apply(units),
        checkpoint_update: None,
        outcome: ReductionOutcome::NoOp,
        source_range: None,
        degraded_reason: Some(ReductionDegradedReason::StageFailedContinue),
    })
}
