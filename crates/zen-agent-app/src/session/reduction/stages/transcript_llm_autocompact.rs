use anyhow::Result;
use time::OffsetDateTime;
use zen_agent_domain::{
    CompactionCheckpointRecord, CompressionLayer, ContextReductionPolicy,
    LlmCompactionBreakerPolicy, LlmCompactionMode, LlmCompactionPolicy, ModelMessage,
    ReductionApplyMetadata, ReductionApplyMode, ReductionApplyTarget, ReductionOutcome,
    ReductionSkipReason, ReductionStageId, RuntimeEventRecord, SessionId,
};
use zen_agent_ports::ContextProjectionStorePort;

use crate::session::reduction::{
    final_pressure_recheck, pipeline,
    stage::{stage_execution_from_error, StageControl, StageExecution},
    SourceSequenceRange,
};
use crate::session::workflow::compression::{
    build_session_memory_checkpoint_decision, checkpoint_record_from_decision,
    CompactionSummarizerRequest,
};
use crate::session::workflow::llm_compaction_integration::{
    apply_llm_compaction_summary, ApplyLlmCompactionInput, ApplyLlmCompactionOutput,
    LlmCompactionSummarizer,
};

pub(crate) struct TranscriptLlmAutocompactStageResult {
    pub messages: Vec<ModelMessage>,
    pub apply_metadata: ReductionApplyMetadata,
    pub checkpoint_update: Option<CompactionCheckpointRecord>,
    #[allow(dead_code)] // full apply output available for diagnostics / tests
    pub output: ApplyLlmCompactionOutput,
}

#[allow(clippy::too_many_arguments)]
pub(crate) async fn run_transcript_llm_autocompact_stage<P, S>(
    messages: Vec<ModelMessage>,
    session_id: SessionId,
    runtime_events: &[RuntimeEventRecord],
    replay_baseline_ranges: &[SourceSequenceRange],
    projection_store: &P,
    summarizer: &S,
    policy: &ContextReductionPolicy,
    breaker_policy: &LlmCompactionBreakerPolicy,
    provider_label: Option<String>,
    model_label: Option<String>,
    now: OffsetDateTime,
) -> Result<TranscriptLlmAutocompactStageResult>
where
    P: ContextProjectionStorePort + ?Sized,
    S: LlmCompactionSummarizer + ?Sized,
{
    let before = final_pressure_recheck(&messages);
    let deterministic_output = ApplyLlmCompactionOutput {
        summary_text: "DETERMINISTIC COMPACTION CHECKPOINT".to_owned(),
        mode: LlmCompactionMode::Deterministic,
        attempt_id: None,
        fallback_reason: None,
        validation_failure: None,
    };
    // Summarize only the historical prefix. Neither the input to the
    // summarizer nor its checkpoint may cover the current tool exchange.
    let active_start = pipeline::active_tool_turn_start(&messages);
    let apply_end = active_start.unwrap_or_else(|| messages.len().saturating_sub(1));
    let runtime_events = if active_start.is_some() {
        let end = runtime_events
            .iter()
            .rposition(|event| {
                event.event_kind == zen_agent_domain::RuntimeEventKind::UserPromptSubmitted
            })
            .unwrap_or(0);
        &runtime_events[..end]
    } else {
        runtime_events
    };
    if (active_start.is_some() && (apply_end <= 1 || runtime_events.is_empty()))
        || crate::session::workflow::frontier::transcript_has_constraint(&messages)
    {
        return Ok(TranscriptLlmAutocompactStageResult {
            messages,
            apply_metadata: ReductionApplyMetadata::no_apply(before),
            checkpoint_update: None,
            output: deterministic_output,
        });
    }
    let Some(source) = TranscriptLlmSource::from_events_or_messages(
        session_id.clone(),
        runtime_events,
        &messages,
    )?
    else {
        return Ok(no_apply(
            messages,
            before,
            "apply_target_missing",
            deterministic_output,
        ));
    };
    let replay_decision = pipeline::evaluate_replay_sequence_guard(
        replay_baseline_ranges,
        source.source_sequence_start,
        source.source_sequence_end,
    );
    if !replay_decision.allowed {
        return Ok(no_apply(
            messages,
            before,
            "replay_sequence_guard",
            deterministic_output,
        ));
    }

    let checkpoint_id = source
        .checkpoint
        .as_ref()
        .map(|checkpoint| checkpoint.evidence.checkpoint_id.clone());
    let max_input_units = policy.transcript_summarizer_max_payload_tokens.max(2) as u32;
    let max_output_units = (max_input_units / 2).max(1);
    let request = CompactionSummarizerRequest {
        layer: CompressionLayer::PromptReplay,
        source_sequence_start: source.source_sequence_start,
        source_sequence_end: source.source_sequence_end,
        source_summaries: vec![source.summary_text.clone()],
        retention_policy: "retain_prompt_checkpoint_evidence".to_owned(),
        dropped_policy: "drop_redundant_prompt_context".to_owned(),
        max_input_units,
        max_output_units,
        provider_label: provider_label.clone(),
        model_label: model_label
            .clone()
            .or_else(|| policy.transcript_summarizer_model.clone()),
    };
    let llm_policy = LlmCompactionPolicy {
        enabled: policy.transcript_llm_autocompact_enabled,
        mode: LlmCompactionMode::LlmAssisted,
        max_input_units,
        max_output_units,
        ..LlmCompactionPolicy::default()
    };

    let output = apply_llm_compaction_summary(
        projection_store,
        summarizer,
        ApplyLlmCompactionInput {
            session_id,
            decision_layer: CompressionLayer::PromptReplay,
            checkpoint_id,
            deterministic_summary_text: source.summary_text,
            summarizer_request: request,
            policy: &llm_policy,
            breaker_policy,
            provider_label,
            model_label,
            now,
        },
    )
    .await?;

    let mut applied_messages = messages.clone();
    if applied_messages.len() < 3 {
        return Ok(no_apply(messages, before, "apply_target_missing", output));
    }
    let apply_start = 1;
    applied_messages.splice(
        apply_start..apply_end,
        [ModelMessage::system(output.summary_text.clone())],
    );
    let after = final_pressure_recheck(&applied_messages);
    if after >= before {
        return Ok(no_apply(messages, before, "apply_units_mismatch", output));
    }

    Ok(TranscriptLlmAutocompactStageResult {
        messages: applied_messages,
        apply_metadata: ReductionApplyMetadata {
            effective_units_before: before,
            effective_units_after: after,
            apply_mode: ReductionApplyMode::InPlaceMutate,
            applied_source_range: Some((source.source_sequence_start, source.source_sequence_end)),
            apply_target: Some(ReductionApplyTarget::MessageIndexRange {
                start: apply_start,
                end: apply_end,
            }),
            degraded_reason: output.fallback_reason.clone(),
        },
        checkpoint_update: source.checkpoint,
        output,
    })
}

#[allow(clippy::too_many_arguments)]
#[allow(dead_code)] // Wired into the ordered pipeline in M3-T3.
pub(crate) async fn adapt_transcript_llm_autocompact_stage<P, S>(
    messages: Vec<ModelMessage>,
    session_id: SessionId,
    runtime_events: &[RuntimeEventRecord],
    replay_baseline_ranges: &[SourceSequenceRange],
    projection_store: &P,
    summarizer: &S,
    policy: &ContextReductionPolicy,
    breaker_policy: &LlmCompactionBreakerPolicy,
    provider_label: Option<String>,
    model_label: Option<String>,
    now: OffsetDateTime,
) -> Result<StageExecution>
where
    P: ContextProjectionStorePort + ?Sized,
    S: LlmCompactionSummarizer + ?Sized,
{
    let input_messages = messages.clone();
    match run_transcript_llm_autocompact_stage(
        messages,
        session_id,
        runtime_events,
        replay_baseline_ranges,
        projection_store,
        summarizer,
        policy,
        breaker_policy,
        provider_label,
        model_label,
        now,
    )
    .await
    {
        Ok(result) => Ok(map_transcript_stage_result(
            result.messages,
            result.apply_metadata,
            result.checkpoint_update,
        )),
        Err(error) => stage_execution_from_error(
            ReductionStageId::TranscriptLlmAutocompact,
            input_messages,
            error,
        ),
    }
}

pub(crate) fn map_transcript_stage_result(
    messages: Vec<ModelMessage>,
    apply_metadata: ReductionApplyMetadata,
    checkpoint_update: Option<CompactionCheckpointRecord>,
) -> StageExecution {
    let changed = apply_metadata.apply_mode == ReductionApplyMode::InPlaceMutate;
    let skip_reason = match apply_metadata.degraded_reason.as_deref() {
        Some("breaker_open") => Some(ReductionSkipReason::BreakerOpen),
        Some("replay_sequence_guard") => Some(ReductionSkipReason::ReplayRangeCovered),
        _ if !changed => Some(ReductionSkipReason::NoEligibleInput),
        _ => None,
    };
    let source_range = apply_metadata.applied_source_range.map(
        |(source_first_sequence_no, source_last_sequence_no)| SourceSequenceRange {
            source_first_sequence_no,
            source_last_sequence_no,
        },
    );
    StageExecution {
        stage_id: ReductionStageId::TranscriptLlmAutocompact,
        control: skip_reason.map_or(StageControl::Continue { changed }, |reason| {
            StageControl::Skip { reason }
        }),
        messages,
        apply_metadata,
        checkpoint_update,
        outcome: ReductionOutcome::NoOp,
        source_range,
        degraded_reason: None,
    }
}

struct TranscriptLlmSource {
    source_sequence_start: i64,
    source_sequence_end: i64,
    summary_text: String,
    checkpoint: Option<CompactionCheckpointRecord>,
}

impl TranscriptLlmSource {
    fn from_events_or_messages(
        session_id: SessionId,
        runtime_events: &[RuntimeEventRecord],
        messages: &[ModelMessage],
    ) -> Result<Option<Self>> {
        if let Some(decision) = build_session_memory_checkpoint_decision(runtime_events)? {
            let checkpoint = checkpoint_record_from_decision(session_id, &decision, None)?;
            return Ok(Some(Self {
                source_sequence_start: decision.source_sequence_start,
                source_sequence_end: decision.source_sequence_end,
                summary_text: decision.summary_text,
                checkpoint: Some(checkpoint),
            }));
        }

        if messages.len() < 3 {
            return Ok(None);
        }
        let (source_sequence_start, source_sequence_end) =
            pipeline::event_sequence_range(runtime_events).unwrap_or((1, 1));
        Ok(Some(Self {
            source_sequence_start,
            source_sequence_end,
            summary_text: format!(
                "SESSION MEMORY CHECKPOINT\n- layer=session_memory_checkpoint\n- source_range={source_sequence_start}..{source_sequence_end}\n- current_task_goal=continue current model loop\n- completed_steps=current model message window available\n- retained_fact_count=1",
            ),
            checkpoint: None,
        }))
    }
}

fn no_apply(
    messages: Vec<ModelMessage>,
    before: u32,
    reason: &str,
    output: ApplyLlmCompactionOutput,
) -> TranscriptLlmAutocompactStageResult {
    let mut apply_metadata = ReductionApplyMetadata::no_apply(before);
    apply_metadata.degraded_reason = Some(reason.to_owned());
    TranscriptLlmAutocompactStageResult {
        messages,
        apply_metadata,
        checkpoint_update: None,
        output,
    }
}
