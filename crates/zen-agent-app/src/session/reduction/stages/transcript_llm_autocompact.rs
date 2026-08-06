use anyhow::Result;
use time::OffsetDateTime;
use zen_agent_domain::{
    CompactionCheckpointRecord, CompressionLayer, ContextReductionPolicy,
    LlmCompactionBreakerPolicy, LlmCompactionMode, LlmCompactionPolicy, ModelMessage,
    ReductionApplyMetadata, ReductionApplyMode, ReductionApplyTarget, RuntimeEventRecord,
    SessionId,
};
use zen_agent_ports::ContextProjectionStorePort;

use crate::session::reduction::{final_pressure_recheck, pipeline, SourceSequenceRange};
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
    let mut llm_policy = LlmCompactionPolicy::default();
    llm_policy.enabled = policy.transcript_llm_autocompact_enabled;
    llm_policy.mode = LlmCompactionMode::LlmAssisted;
    llm_policy.max_input_units = max_input_units;
    llm_policy.max_output_units = max_output_units;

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
    let apply_end = if applied_messages
        .last()
        .is_some_and(|message| message.role == zen_agent_domain::ModelMessageRole::Tool)
    {
        applied_messages.len()
    } else {
        applied_messages.len() - 1
    };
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
            event_sequence_range(runtime_events).unwrap_or((1, 1));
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

fn event_sequence_range(events: &[RuntimeEventRecord]) -> Option<(i64, i64)> {
    let mut sequence_numbers = events.iter().map(|event| event.sequence_no);
    let first = sequence_numbers.next()?;
    let (min, max) = sequence_numbers.fold((first, first), |(min, max), sequence_no| {
        (min.min(sequence_no), max.max(sequence_no))
    });
    Some((min, max))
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
