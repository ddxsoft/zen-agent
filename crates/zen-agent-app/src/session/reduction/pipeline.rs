//! Production reduction pipeline dispatch lives here in M3.
//!
//! M1 intentionally does not execute microcompact or autocompact stages.

use anyhow::Result;
use time::OffsetDateTime;
use zen_agent_domain::{
    utilization_percent, ContextGuardState, ContextReductionPolicy, ContextReductionStats,
    ModelMessage, ReductionApplyMetadata, ReductionOutcome, RuntimeEventRecord,
};

use super::guard;
use super::orchestrator::{ReductionInput, ReductionResult};
use super::stages::{
    deterministic_autocompact, microcompact, tool_projection_reload, transcript_llm_autocompact,
};
use super::SourceSequenceRange;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ReplaySequenceGuardDecision {
    pub allowed: bool,
    pub stage: String,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ReductionApplyPlan {
    pub apply_mode: zen_agent_domain::ReductionApplyMode,
    pub applied_source_range: Option<(i64, i64)>,
    pub apply_target: Option<zen_agent_domain::ReductionApplyTarget>,
    pub degraded_reason: Option<String>,
}

pub(crate) fn evaluate_replay_sequence_guard(
    replay_baseline_ranges: &[SourceSequenceRange],
    source_sequence_start: i64,
    source_sequence_end: i64,
) -> ReplaySequenceGuardDecision {
    let covered = replay_baseline_ranges.iter().any(|range| {
        source_sequence_start >= range.source_first_sequence_no
            && source_sequence_end <= range.source_last_sequence_no
    });

    if covered {
        return ReplaySequenceGuardDecision {
            allowed: false,
            stage: "replay_sequence_guard".to_owned(),
            reason: "replay_baseline_respected".to_owned(),
        };
    }

    ReplaySequenceGuardDecision {
        allowed: true,
        stage: "replay_sequence_guard".to_owned(),
        reason: "eligible_call_time_range".to_owned(),
    }
}

pub(crate) fn build_reduction_apply_plan(
    messages: &[zen_agent_domain::ModelMessage],
    source_sequence_start: i64,
    source_sequence_end: i64,
    tool_call_id: Option<&str>,
    replay_baseline_ranges: &[SourceSequenceRange],
) -> Option<ReductionApplyPlan> {
    let replay_decision = evaluate_replay_sequence_guard(
        replay_baseline_ranges,
        source_sequence_start,
        source_sequence_end,
    );
    if !replay_decision.allowed {
        return None;
    }

    let target = tool_call_id
        .and_then(|id| {
            messages
                .iter()
                .any(|message| message.tool_call_id.as_deref() == Some(id))
                .then(|| zen_agent_domain::ReductionApplyTarget::ToolCallId(id.to_owned()))
        })
        .or_else(|| fallback_tool_message_range(messages));
    let target = target.or_else(|| {
        tool_call_id.is_none().then(|| {
            (messages.len() > 2).then(|| {
                zen_agent_domain::ReductionApplyTarget::MessageIndexRange {
                    start: 1,
                    end: messages.len() - 1,
                }
            })
        })?
    });

    Some(ReductionApplyPlan {
        apply_mode: zen_agent_domain::ReductionApplyMode::NoApply,
        applied_source_range: Some((source_sequence_start, source_sequence_end)),
        degraded_reason: target.is_none().then(|| "apply_target_missing".to_owned()),
        apply_target: target,
    })
}

pub(crate) async fn reduce_with_guard_linked_pipeline(
    input: ReductionInput,
) -> Result<ReductionResult> {
    let used_units = input.pressure.current_used_units.unwrap_or(0);
    let max_units = input.pressure.current_limit_units.unwrap_or(100);
    let current_utilization_percent = utilization_percent(used_units, max_units);
    let guard_state = input
        .production_context
        .as_ref()
        .and_then(|context| context.guard_state.as_ref());
    let guard_decision = guard::evaluate_context_guard(
        guard_state,
        &input.policy,
        u32::from(current_utilization_percent),
        100,
    );
    let guard_state_update = input.production_context.as_ref().map(|context| {
        let now = OffsetDateTime::now_utc();
        let state = context
            .guard_state
            .clone()
            .unwrap_or_else(|| ContextGuardState::new(context.session_id.clone(), now));
        match &guard_decision.outcome {
            ReductionOutcome::ContextExhausted { .. } => state.record_compaction_failure(
                &input.policy,
                guard_decision.utilization_pct,
                &guard_decision.reason,
                now,
            ),
            _ => state.record_observation(guard_decision.utilization_pct, now),
        }
    });

    if matches!(
        guard_decision.outcome,
        ReductionOutcome::ContextExhausted { .. }
    ) {
        return Ok(ReductionResult {
            outcome: guard_decision.outcome,
            apply_metadata: no_apply_metadata(&input.messages),
            messages: input.messages,
            stats: ContextReductionStats {
                invocation_count: 1,
                noop_count: 0,
                bytes_freed: 0,
            },
            guard_state_update,
            checkpoint_update: None,
            stage: Some("guard".to_owned()),
        });
    }

    let replay_baseline_ranges = input
        .production_context
        .as_ref()
        .map(|context| context.replay_baseline_ranges.as_slice())
        .unwrap_or(&[]);

    if current_utilization_percent >= input.policy.compaction_trigger_percent {
        if let Some((source_sequence_start, source_sequence_end)) =
            event_sequence_range(&input.runtime_events)
        {
            let replay_decision = evaluate_replay_sequence_guard(
                replay_baseline_ranges,
                source_sequence_start,
                source_sequence_end,
            );
            if !replay_decision.allowed {
                return Ok(ReductionResult {
                    outcome: ReductionOutcome::NoOp,
                    apply_metadata: no_apply_metadata(&input.messages),
                    messages: input.messages,
                    stats: ContextReductionStats {
                        invocation_count: 1,
                        noop_count: 1,
                        bytes_freed: 0,
                    },
                    guard_state_update: guard_state_update.clone(),
                    checkpoint_update: None,
                    stage: Some("replay_sequence_guard".to_owned()),
                });
            }
        }
        if !input.tool_output_projections.is_empty() {
            let stage_result = tool_projection_reload::run_tool_projection_reload_stage(
                input.messages.clone(),
                input
                    .tool_output_projections
                    .iter()
                    .map(
                        |projection| tool_projection_reload::ToolProjectionReloadProjection {
                            tool_call_id: projection.tool_call_id.clone(),
                            projected_content: projection.compacted_output_json.clone(),
                        },
                    )
                    .collect(),
            );
            if stage_result.apply_metadata.apply_mode
                == zen_agent_domain::ReductionApplyMode::ProjectionReload
            {
                return Ok(ReductionResult {
                    outcome: ReductionOutcome::NoOp,
                    stats: ContextReductionStats {
                        invocation_count: 1,
                        noop_count: 0,
                        bytes_freed: message_content_bytes(&input.messages)
                            .saturating_sub(message_content_bytes(&stage_result.messages))
                            as u64,
                    },
                    apply_metadata: stage_result.apply_metadata,
                    messages: stage_result.messages,
                    guard_state_update: guard_state_update.clone(),
                    checkpoint_update: None,
                    stage: Some(
                        zen_agent_domain::CONTEXT_REDUCTION_STAGE_TOOL_PROJECTION_RELOAD.to_owned(),
                    ),
                });
            }
        }
        if input.policy.microcompact_enabled {
            if let Some(result) = microcompact::run_microcompact_stage(
                input
                    .production_context
                    .as_ref()
                    .map(|context| context.session_id.clone()),
                &input.runtime_events,
                replay_baseline_ranges,
            )? {
                let Some(plan) = build_reduction_apply_plan(
                    &input.messages,
                    result.source_sequence_start,
                    result.source_sequence_end,
                    result.tool_call_id.as_deref(),
                    replay_baseline_ranges,
                ) else {
                    return Ok(ReductionResult {
                        outcome: ReductionOutcome::NoOp,
                        apply_metadata: no_apply_metadata(&input.messages),
                        messages: input.messages,
                        stats: ContextReductionStats {
                            invocation_count: 1,
                            noop_count: 1,
                            bytes_freed: 0,
                        },
                        guard_state_update,
                        checkpoint_update: None,
                        stage: Some("replay_sequence_guard".to_owned()),
                    });
                };
                let applied_messages = apply_microcompact_to_messages(
                    &input.messages,
                    &plan,
                    &result.decision_summary_text,
                );
                let apply_metadata = applied_messages
                    .as_ref()
                    .map(|messages| applied_metadata(&input.messages, messages, plan.clone()))
                    .unwrap_or_else(|| degraded_apply_metadata(&input.messages, plan));
                let bytes_freed = if apply_metadata.apply_mode
                    == zen_agent_domain::ReductionApplyMode::InPlaceMutate
                {
                    result.bytes_freed
                } else {
                    0
                };
                let messages = if apply_metadata.apply_mode
                    == zen_agent_domain::ReductionApplyMode::InPlaceMutate
                {
                    applied_messages.unwrap_or_else(|| input.messages.clone())
                } else {
                    input.messages.clone()
                };
                return Ok(ReductionResult {
                    outcome: result.outcome,
                    apply_metadata,
                    messages,
                    stats: ContextReductionStats {
                        invocation_count: 1,
                        noop_count: 0,
                        bytes_freed,
                    },
                    guard_state_update: guard_state_update.clone(),
                    checkpoint_update: result.checkpoint,
                    stage: Some("microcompact".to_owned()),
                });
            }
        }
        let mut transcript_input_messages = input.messages.clone();
        let mut deterministic_result_for_fallback = None;
        if input.policy.deterministic_autocompact_enabled {
            let stage_result = deterministic_autocompact::run_deterministic_autocompact_stage(
                input
                    .production_context
                    .as_ref()
                    .map(|context| context.session_id.clone()),
                &input.runtime_events,
                replay_baseline_ranges,
            )?;
            if let Some(stage_result) = stage_result {
                let Some(plan) = build_reduction_apply_plan(
                    &input.messages,
                    stage_result.source_sequence_start,
                    stage_result.source_sequence_end,
                    None,
                    replay_baseline_ranges,
                ) else {
                    return Ok(ReductionResult {
                        outcome: ReductionOutcome::NoOp,
                        apply_metadata: no_apply_metadata(&input.messages),
                        messages: input.messages,
                        stats: ContextReductionStats {
                            invocation_count: 1,
                            noop_count: 1,
                            bytes_freed: 0,
                        },
                        guard_state_update,
                        checkpoint_update: None,
                        stage: Some("replay_sequence_guard".to_owned()),
                    });
                };
                let applied_messages = apply_deterministic_autocompact_to_messages(
                    &input.messages,
                    &plan,
                    &stage_result.decision_summary_text,
                );
                let apply_metadata = applied_messages
                    .as_ref()
                    .map(|messages| applied_metadata(&input.messages, messages, plan.clone()))
                    .unwrap_or_else(|| degraded_apply_metadata(&input.messages, plan));
                let bytes_freed = if apply_metadata.apply_mode
                    == zen_agent_domain::ReductionApplyMode::InPlaceMutate
                {
                    stage_result.bytes_freed
                } else {
                    0
                };
                let messages = if apply_metadata.apply_mode
                    == zen_agent_domain::ReductionApplyMode::InPlaceMutate
                {
                    applied_messages.unwrap_or_else(|| input.messages.clone())
                } else {
                    input.messages.clone()
                };
                let reduction_result = ReductionResult {
                    outcome: stage_result.outcome,
                    apply_metadata,
                    messages,
                    stats: ContextReductionStats {
                        invocation_count: 1,
                        noop_count: 0,
                        bytes_freed,
                    },
                    guard_state_update: guard_state_update.clone(),
                    checkpoint_update: stage_result.checkpoint,
                    stage: Some("deterministic_autocompact".to_owned()),
                };
                if !input.policy.transcript_llm_autocompact_enabled
                    || reduction_result.apply_metadata.apply_mode
                        != zen_agent_domain::ReductionApplyMode::InPlaceMutate
                {
                    return Ok(reduction_result);
                }
                let rechecked_units = super::final_pressure_recheck(&reduction_result.messages);
                let rechecked_utilization_percent = utilization_percent(rechecked_units, max_units);
                if rechecked_utilization_percent < input.policy.compaction_trigger_percent {
                    return Ok(reduction_result);
                }
                transcript_input_messages = reduction_result.messages.clone();
                deterministic_result_for_fallback = Some(reduction_result);
            }
        }
        if input.policy.transcript_llm_autocompact_enabled
            && input.policy.transcript_summarizer_threshold_tokens > 0
            && input.policy.transcript_summarizer_max_payload_tokens > 1
        {
            if let (Some(context), Some(projection_store), Some(summarizer)) = (
                input.production_context.as_ref(),
                input.transcript_llm_projection_store.as_ref(),
                input.transcript_llm_summarizer.as_ref(),
            ) {
                let stage_result =
                    transcript_llm_autocompact::run_transcript_llm_autocompact_stage(
                        transcript_input_messages.clone(),
                        context.session_id.clone(),
                        &input.runtime_events,
                        replay_baseline_ranges,
                        projection_store.as_ref(),
                        summarizer.as_ref(),
                        &input.policy,
                        &input.transcript_llm_breaker_policy,
                        input.transcript_llm_provider_label.clone(),
                        input.transcript_llm_model_label.clone(),
                        OffsetDateTime::now_utc(),
                    )
                    .await?;
                let transcript_guard_state_update = transcript_guard_state_update(
                    context,
                    guard_state_update.clone(),
                    &input.policy,
                    guard_decision.utilization_pct,
                    &stage_result.apply_metadata,
                    OffsetDateTime::now_utc(),
                );
                if stage_result.apply_metadata.apply_mode
                    == zen_agent_domain::ReductionApplyMode::InPlaceMutate
                {
                    return Ok(ReductionResult {
                        outcome: ReductionOutcome::NoOp,
                        stats: ContextReductionStats {
                            invocation_count: 1,
                            noop_count: 0,
                            bytes_freed: message_content_bytes(&transcript_input_messages)
                                .saturating_sub(message_content_bytes(&stage_result.messages))
                                as u64,
                        },
                        apply_metadata: stage_result.apply_metadata,
                        messages: stage_result.messages,
                        guard_state_update: transcript_guard_state_update,
                        checkpoint_update: stage_result.checkpoint_update,
                        stage: Some(
                            zen_agent_domain::CONTEXT_REDUCTION_STAGE_TRANSCRIPT_LLM_AUTOCOMPACT
                                .to_owned(),
                        ),
                    });
                }
                if let Some(result) = deterministic_result_for_fallback {
                    return Ok(result);
                }
                return Ok(ReductionResult {
                    outcome: ReductionOutcome::NoOp,
                    stats: ContextReductionStats {
                        invocation_count: 1,
                        noop_count: 1,
                        bytes_freed: 0,
                    },
                    apply_metadata: stage_result.apply_metadata,
                    messages: stage_result.messages,
                    guard_state_update: transcript_guard_state_update,
                    checkpoint_update: stage_result.checkpoint_update,
                    stage: Some(
                        zen_agent_domain::CONTEXT_REDUCTION_STAGE_TRANSCRIPT_LLM_AUTOCOMPACT
                            .to_owned(),
                    ),
                });
            }
        }
    }

    Ok(ReductionResult {
        outcome: ReductionOutcome::NoOp,
        apply_metadata: no_apply_metadata(&input.messages),
        messages: input.messages,
        stats: ContextReductionStats {
            invocation_count: 1,
            noop_count: 1,
            bytes_freed: 0,
        },
        guard_state_update,
        checkpoint_update: None,
        stage: Some("guard".to_owned()),
    })
}

fn no_apply_metadata(messages: &[ModelMessage]) -> ReductionApplyMetadata {
    ReductionApplyMetadata::no_apply(super::final_pressure_recheck(messages))
}

fn fallback_tool_message_range(
    messages: &[ModelMessage],
) -> Option<zen_agent_domain::ReductionApplyTarget> {
    let start = messages
        .iter()
        .position(|message| message.role == zen_agent_domain::ModelMessageRole::Tool)?;
    let end = messages[start..]
        .iter()
        .position(|message| message.role != zen_agent_domain::ModelMessageRole::Tool)
        .map(|offset| start + offset)
        .unwrap_or(messages.len());
    (end > start)
        .then_some(zen_agent_domain::ReductionApplyTarget::MessageIndexRange { start, end })
}

pub(crate) fn apply_microcompact_to_messages(
    messages: &[ModelMessage],
    plan: &ReductionApplyPlan,
    summary_text: &str,
) -> Option<Vec<ModelMessage>> {
    match plan.apply_target.as_ref()? {
        zen_agent_domain::ReductionApplyTarget::ToolCallId(tool_call_id) => {
            let mut applied = messages.to_vec();
            let target = applied
                .iter_mut()
                .find(|message| message.tool_call_id.as_deref() == Some(tool_call_id.as_str()))?;
            target.content = summary_text.to_owned();
            Some(applied)
        }
        zen_agent_domain::ReductionApplyTarget::MessageIndexRange { start, end } => {
            apply_message_range_summary(messages, *start, *end, summary_text)
        }
        zen_agent_domain::ReductionApplyTarget::SourceSequenceRange { .. } => None,
    }
}

pub(crate) fn apply_deterministic_autocompact_to_messages(
    messages: &[ModelMessage],
    plan: &ReductionApplyPlan,
    summary_text: &str,
) -> Option<Vec<ModelMessage>> {
    let zen_agent_domain::ReductionApplyTarget::MessageIndexRange { start, end } =
        plan.apply_target.as_ref()?
    else {
        return None;
    };
    apply_message_range_summary(messages, *start, *end, summary_text)
}

fn apply_message_range_summary(
    messages: &[ModelMessage],
    start: usize,
    end: usize,
    summary_text: &str,
) -> Option<Vec<ModelMessage>> {
    if start == 0 || end <= start || end > messages.len() {
        return None;
    }

    let mut applied = Vec::with_capacity(messages.len() - (end - start) + 1);
    applied.extend_from_slice(&messages[..start]);
    applied.push(ModelMessage::system(summary_text.to_owned()));
    applied.extend_from_slice(&messages[end..]);
    Some(applied)
}

pub(crate) fn applied_metadata(
    original_messages: &[ModelMessage],
    applied_messages: &[ModelMessage],
    mut plan: ReductionApplyPlan,
) -> ReductionApplyMetadata {
    let before = super::final_pressure_recheck(original_messages);
    let after = super::final_pressure_recheck(applied_messages);
    if after < before && plan.degraded_reason.is_none() {
        plan.apply_mode = zen_agent_domain::ReductionApplyMode::InPlaceMutate;
        return ReductionApplyMetadata {
            effective_units_before: before,
            effective_units_after: after,
            apply_mode: plan.apply_mode,
            applied_source_range: plan.applied_source_range,
            apply_target: plan.apply_target,
            degraded_reason: None,
        };
    }

    ReductionApplyMetadata {
        effective_units_before: before,
        effective_units_after: before,
        apply_mode: zen_agent_domain::ReductionApplyMode::NoApply,
        applied_source_range: plan.applied_source_range,
        apply_target: plan.apply_target,
        degraded_reason: plan
            .degraded_reason
            .or_else(|| Some("apply_units_mismatch".to_owned())),
    }
}

pub(crate) fn degraded_apply_metadata(
    messages: &[ModelMessage],
    plan: ReductionApplyPlan,
) -> ReductionApplyMetadata {
    let effective_units = super::final_pressure_recheck(messages);
    ReductionApplyMetadata {
        effective_units_before: effective_units,
        effective_units_after: effective_units,
        apply_mode: zen_agent_domain::ReductionApplyMode::NoApply,
        applied_source_range: plan.applied_source_range,
        apply_target: plan.apply_target,
        degraded_reason: plan
            .degraded_reason
            .or_else(|| Some("apply_target_missing".to_owned())),
    }
}

fn message_content_bytes(messages: &[ModelMessage]) -> usize {
    messages
        .iter()
        .map(|message| message.content.len())
        .sum::<usize>()
}

fn transcript_guard_state_update(
    context: &super::orchestrator::ProductionReductionContext,
    observed: Option<ContextGuardState>,
    policy: &ContextReductionPolicy,
    utilization_percent: u8,
    apply_metadata: &ReductionApplyMetadata,
    now: OffsetDateTime,
) -> Option<ContextGuardState> {
    let state = observed
        .or_else(|| context.guard_state.clone())
        .unwrap_or_else(|| ContextGuardState::new(context.session_id.clone(), now));
    if let Some(reason) = apply_metadata.degraded_reason.as_deref() {
        return Some(state.record_compaction_failure(policy, utilization_percent, reason, now));
    }
    if apply_metadata.apply_mode == zen_agent_domain::ReductionApplyMode::InPlaceMutate {
        return Some(state.record_compaction_success(utilization_percent, now));
    }
    Some(state)
}

fn event_sequence_range(events: &[RuntimeEventRecord]) -> Option<(i64, i64)> {
    let mut sequence_numbers = events.iter().map(|event| event.sequence_no);
    let first = sequence_numbers.next()?;
    let (min, max) = sequence_numbers.fold((first, first), |(min, max), sequence_no| {
        (min.min(sequence_no), max.max(sequence_no))
    });
    Some((min, max))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct GuardLinkedPipelineFixtureResult {
    pub outcome: ReductionOutcome,
    pub stage: String,
    pub bytes_freed: u64,
    pub guard_last_utilization_pct: Option<u8>,
}

pub(crate) fn reduce_fixture_for_test(
    policy: ContextReductionPolicy,
    utilization_percent: u8,
    replay_baseline_ranges: Vec<SourceSequenceRange>,
    events: Vec<RuntimeEventRecord>,
) -> Result<GuardLinkedPipelineFixtureResult> {
    if policy.microcompact_enabled && utilization_percent >= policy.compaction_trigger_percent {
        if let Some(result) =
            microcompact::run_microcompact_stage(None, &events, &replay_baseline_ranges)?
        {
            return Ok(GuardLinkedPipelineFixtureResult {
                outcome: result.outcome,
                stage: "microcompact".to_owned(),
                bytes_freed: result.bytes_freed,
                guard_last_utilization_pct: Some(utilization_percent),
            });
        }
    }
    if policy.deterministic_autocompact_enabled
        && utilization_percent >= policy.compaction_trigger_percent
    {
        if let Some(result) = deterministic_autocompact::run_deterministic_autocompact_stage(
            None,
            &events,
            &replay_baseline_ranges,
        )? {
            return Ok(GuardLinkedPipelineFixtureResult {
                outcome: result.outcome,
                stage: "deterministic_autocompact".to_owned(),
                bytes_freed: result.bytes_freed,
                guard_last_utilization_pct: Some(utilization_percent),
            });
        }
    }

    Ok(GuardLinkedPipelineFixtureResult {
        outcome: ReductionOutcome::NoOp,
        stage: "guard".to_owned(),
        bytes_freed: 0,
        guard_last_utilization_pct: Some(utilization_percent),
    })
}
