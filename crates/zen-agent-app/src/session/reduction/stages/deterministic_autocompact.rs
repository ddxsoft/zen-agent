use anyhow::Result;
use zen_agent_domain::{
    CompactionCheckpointRecord, ModelMessage, ReductionApplyMode, ReductionOutcome,
    ReductionSkipReason, ReductionStageId, RuntimeEventRecord, SessionId,
};

use crate::session::reduction::{
    pipeline,
    stage::{stage_execution_from_error, StageControl, StageExecution},
    SourceSequenceRange,
};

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

pub(crate) fn adapt_deterministic_autocompact_stage(
    messages: Vec<ModelMessage>,
    session_id: Option<SessionId>,
    events: &[RuntimeEventRecord],
    replay_baseline_ranges: &[SourceSequenceRange],
) -> Result<StageExecution> {
    let result =
        match run_deterministic_autocompact_stage(session_id, events, replay_baseline_ranges) {
            Ok(result) => result,
            Err(error) => {
                return stage_execution_from_error(
                    ReductionStageId::DeterministicAutocompact,
                    messages,
                    error,
                )
            }
        };
    let Some(result) = result else {
        let units = crate::session::reduction::final_pressure_recheck(&messages);
        return Ok(StageExecution {
            stage_id: ReductionStageId::DeterministicAutocompact,
            control: StageControl::Skip {
                reason: ReductionSkipReason::NoEligibleInput,
            },
            messages,
            apply_metadata: zen_agent_domain::ReductionApplyMetadata::no_apply(units),
            checkpoint_update: None,
            outcome: ReductionOutcome::NoOp,
            source_range: None,
            degraded_reason: None,
        });
    };
    let source_range = SourceSequenceRange {
        source_first_sequence_no: result.source_sequence_start,
        source_last_sequence_no: result.source_sequence_end,
    };
    let Some(plan) = pipeline::build_reduction_apply_plan(
        &messages,
        result.source_sequence_start,
        result.source_sequence_end,
        None,
        replay_baseline_ranges,
    ) else {
        let units = crate::session::reduction::final_pressure_recheck(&messages);
        return Ok(StageExecution {
            stage_id: ReductionStageId::DeterministicAutocompact,
            control: StageControl::Skip {
                reason: ReductionSkipReason::ReplayRangeCovered,
            },
            messages,
            apply_metadata: zen_agent_domain::ReductionApplyMetadata::no_apply(units),
            checkpoint_update: None,
            outcome: ReductionOutcome::NoOp,
            source_range: Some(source_range),
            degraded_reason: None,
        });
    };
    let applied_messages = pipeline::apply_deterministic_autocompact_to_messages(
        &messages,
        &plan,
        &result.decision_summary_text,
    );
    let apply_metadata = applied_messages
        .as_ref()
        .map(|applied| pipeline::applied_metadata(&messages, applied, plan.clone()))
        .unwrap_or_else(|| pipeline::degraded_apply_metadata(&messages, plan));
    let changed = apply_metadata.apply_mode == ReductionApplyMode::InPlaceMutate;
    let applied_messages = if changed {
        applied_messages.unwrap_or_else(|| messages.clone())
    } else {
        messages
    };
    Ok(StageExecution {
        stage_id: ReductionStageId::DeterministicAutocompact,
        control: if changed {
            StageControl::Continue { changed: true }
        } else {
            StageControl::Skip {
                reason: ReductionSkipReason::NoEligibleInput,
            }
        },
        messages: applied_messages,
        apply_metadata,
        checkpoint_update: result.checkpoint,
        outcome: result.outcome,
        source_range: Some(source_range),
        degraded_reason: None,
    })
}
