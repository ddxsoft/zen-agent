//! Production reduction pipeline dispatch lives here in M3.
//!
//! M1 intentionally does not execute microcompact or autocompact stages.

use anyhow::Result;
use time::OffsetDateTime;
use zen_agent_domain::{
    utilization_percent, ContextGuardState, ContextReductionPolicy, ContextReductionStats,
    ModelMessage, ReductionApplyMetadata, ReductionOutcome, ReductionSkipReason, ReductionStageId,
    RuntimeEventRecord,
};

use super::guard;
use super::orchestrator::{ReductionInput, ReductionRequestView, ReductionResult};
use super::stage::{StageControl, StageExecution};
use super::stages::{
    deterministic_autocompact, microcompact, tool_projection_reload, transcript_llm_autocompact,
};
use super::SourceSequenceRange;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ReductionStageEvidence {
    pub stage_id: ReductionStageId,
    pub reason: String,
    pub before_input_units: u32,
    pub after_input_units: u32,
    pub source_range: Option<SourceSequenceRange>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ReductionPipelineState {
    pub messages: Vec<ModelMessage>,
    pub current_estimated_input_units: u32,
    pub applied_stages: Vec<ReductionStageEvidence>,
    pub skipped_stages: Vec<ReductionStageEvidence>,
    pub degraded_stages: Vec<ReductionStageEvidence>,
    pub covered_source_ranges: Vec<SourceSequenceRange>,
    pub remaining_reducible_stage_count: u32,
    pub last_outcome: ReductionOutcome,
    pub stage_remeasure_count: u32,
    pub request_view_provisional: bool,
}

impl ReductionPipelineState {
    pub(crate) fn new(
        messages: Vec<ModelMessage>,
        current_estimated_input_units: u32,
        covered_source_ranges: Vec<SourceSequenceRange>,
    ) -> Self {
        Self {
            messages,
            current_estimated_input_units,
            applied_stages: Vec::new(),
            skipped_stages: Vec::new(),
            degraded_stages: Vec::new(),
            covered_source_ranges,
            remaining_reducible_stage_count: 4,
            last_outcome: ReductionOutcome::NoOp,
            stage_remeasure_count: 0,
            request_view_provisional: true,
        }
    }

    pub(crate) fn record(&mut self, execution: StageExecution, remaining: u32) {
        let before_input_units = self.current_estimated_input_units;
        let changed = matches!(execution.control, StageControl::Continue { changed: true });
        let after_input_units = if changed {
            execution.apply_metadata.effective_units_after
        } else {
            before_input_units
        };
        let evidence = ReductionStageEvidence {
            stage_id: execution.stage_id,
            reason: match &execution.control {
                StageControl::Continue { changed: true } => {
                    execution.outcome.canonical_name().to_owned()
                }
                StageControl::Continue { changed: false } => execution
                    .degraded_reason
                    .map(|reason| reason.canonical_name().to_owned())
                    .unwrap_or_else(|| "unchanged".to_owned()),
                StageControl::Skip { reason } => reason.canonical_name().to_owned(),
                StageControl::Terminal { outcome } => outcome.canonical_name().to_owned(),
            },
            before_input_units,
            after_input_units,
            source_range: execution.source_range.clone(),
        };

        if execution.degraded_reason.is_some() {
            self.degraded_stages.push(evidence);
        } else if changed {
            self.applied_stages.push(evidence);
        } else {
            self.skipped_stages.push(evidence);
        }

        if changed {
            self.messages = execution.messages;
            self.current_estimated_input_units = after_input_units;
            self.last_outcome = execution.outcome;
            if execution.checkpoint_update.is_some() {
                if let Some(range) = execution.source_range {
                    if !self.covered_source_ranges.contains(&range) {
                        self.covered_source_ranges.push(range);
                    }
                }
            }
        } else if let StageControl::Terminal { outcome } = execution.control {
            self.last_outcome = outcome;
        }
        self.remaining_reducible_stage_count = remaining;
    }
}

pub(crate) fn remeasure_reduction_state(
    state: &mut ReductionPipelineState,
    request_view: &ReductionRequestView,
    estimator: &dyn crate::session::context_planning::estimator::ContextUnitEstimator,
) -> Result<crate::session::context_planning::estimator::ContextUnitEstimate> {
    if estimator.revision() != 1 {
        anyhow::bail!("v0.19.0.invariant.reduction_estimator_revision");
    }
    let request = zen_agent_domain::ChatCompletionRequest {
        messages: state.messages.clone(),
        tools: request_view.tools.clone(),
    };
    let estimate = estimator.estimate_request(&request, request_view.protocol_overhead_units);
    if estimate.estimator_revision != 1 {
        anyhow::bail!("v0.19.0.invariant.reduction_estimate_revision");
    }
    state.current_estimated_input_units = estimate.total_input_units;
    state.stage_remeasure_count = state.stage_remeasure_count.saturating_add(1);
    state.request_view_provisional = request_view.provisional;
    if let Some(last) = state.applied_stages.last_mut() {
        last.after_input_units = estimate.total_input_units;
    }
    Ok(estimate)
}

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

fn is_range_covered_by_replay_baseline(
    replay_baseline_ranges: &[SourceSequenceRange],
    source_sequence_start: i64,
    source_sequence_end: i64,
) -> bool {
    replay_baseline_ranges.iter().any(|range| {
        source_sequence_start >= range.source_first_sequence_no
            && source_sequence_end <= range.source_last_sequence_no
    })
}

pub(crate) fn evaluate_replay_sequence_guard(
    replay_baseline_ranges: &[SourceSequenceRange],
    source_sequence_start: i64,
    source_sequence_end: i64,
) -> ReplaySequenceGuardDecision {
    if is_range_covered_by_replay_baseline(
        replay_baseline_ranges,
        source_sequence_start,
        source_sequence_end,
    ) {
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
            applied_stages: Vec::new(),
            skipped_stages: Vec::new(),
            degraded_stages: Vec::new(),
            final_estimated_input_units: used_units,
            remaining_reducible_stage_count: 0,
            stage_remeasure_count: 0,
            request_view_provisional: input.request_view.provisional,
        });
    }

    let original_messages = input.messages.clone();
    let covered_source_ranges = input
        .production_context
        .as_ref()
        .map(|context| context.replay_baseline_ranges.clone())
        .unwrap_or_default();
    let mut state = ReductionPipelineState::new(
        input.messages.clone(),
        used_units.max(super::final_pressure_recheck(&input.messages)),
        covered_source_ranges,
    );
    state.request_view_provisional = input.request_view.provisional;
    let mut last_apply_metadata = no_apply_metadata(&state.messages);
    let mut checkpoint_update = None;
    let mut final_guard_state_update = guard_state_update;

    let tool_execution = if current_utilization_percent < input.policy.compaction_trigger_percent {
        skipped_execution(
            ReductionStageId::ToolProjectionReload,
            state.messages.clone(),
            ReductionSkipReason::BelowSoftTrigger,
            None,
        )
    } else if input.tool_output_projections.is_empty() {
        skipped_execution(
            ReductionStageId::ToolProjectionReload,
            state.messages.clone(),
            ReductionSkipReason::NoEligibleInput,
            None,
        )
    } else {
        tool_projection_reload::adapt_tool_projection_reload_stage(
            state.messages.clone(),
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
        )
    };
    record_execution(
        &mut state,
        tool_execution,
        3,
        &mut last_apply_metadata,
        &mut checkpoint_update,
        &input.request_view,
    );

    let micro_execution = if !input.policy.microcompact_enabled {
        skipped_execution(
            ReductionStageId::Microcompact,
            state.messages.clone(),
            ReductionSkipReason::DisabledByPolicy,
            None,
        )
    } else if utilization_percent(state.current_estimated_input_units, max_units)
        < input.policy.compaction_trigger_percent
    {
        skipped_execution(
            ReductionStageId::Microcompact,
            state.messages.clone(),
            ReductionSkipReason::BelowSoftTrigger,
            None,
        )
    } else {
        microcompact::adapt_microcompact_stage(
            state.messages.clone(),
            input
                .production_context
                .as_ref()
                .map(|context| context.session_id.clone()),
            &input.runtime_events,
            &state.covered_source_ranges,
        )?
    };
    record_execution(
        &mut state,
        micro_execution,
        2,
        &mut last_apply_metadata,
        &mut checkpoint_update,
        &input.request_view,
    );

    let event_range = event_sequence_range(&input.runtime_events).map(
        |(source_first_sequence_no, source_last_sequence_no)| SourceSequenceRange {
            source_first_sequence_no,
            source_last_sequence_no,
        },
    );
    let deterministic_execution = if !input.policy.deterministic_autocompact_enabled {
        skipped_execution(
            ReductionStageId::DeterministicAutocompact,
            state.messages.clone(),
            ReductionSkipReason::DisabledByPolicy,
            event_range.clone(),
        )
    } else if event_range.as_ref().is_some_and(|range| {
        is_range_covered_by_replay_baseline(
            &state.covered_source_ranges,
            range.source_first_sequence_no,
            range.source_last_sequence_no,
        )
    }) {
        skipped_execution(
            ReductionStageId::DeterministicAutocompact,
            state.messages.clone(),
            ReductionSkipReason::ReplayRangeCovered,
            event_range.clone(),
        )
    } else if utilization_percent(state.current_estimated_input_units, max_units)
        < input.policy.compaction_trigger_percent
    {
        skipped_execution(
            ReductionStageId::DeterministicAutocompact,
            state.messages.clone(),
            ReductionSkipReason::BelowSoftTrigger,
            event_range.clone(),
        )
    } else {
        deterministic_autocompact::adapt_deterministic_autocompact_stage(
            state.messages.clone(),
            input
                .production_context
                .as_ref()
                .map(|context| context.session_id.clone()),
            &input.runtime_events,
            &state.covered_source_ranges,
        )?
    };
    record_execution(
        &mut state,
        deterministic_execution,
        1,
        &mut last_apply_metadata,
        &mut checkpoint_update,
        &input.request_view,
    );

    let transcript_execution = if !input.policy.transcript_llm_autocompact_enabled
        || input.policy.transcript_summarizer_threshold_tokens == 0
        || input.policy.transcript_summarizer_max_payload_tokens <= 1
    {
        skipped_execution(
            ReductionStageId::TranscriptLlmAutocompact,
            state.messages.clone(),
            ReductionSkipReason::DisabledByPolicy,
            event_range,
        )
    } else if let (Some(context), Some(projection_store), Some(summarizer)) = (
        input.production_context.as_ref(),
        input.transcript_llm_projection_store.as_ref(),
        input.transcript_llm_summarizer.as_ref(),
    ) {
        let execution = transcript_llm_autocompact::adapt_transcript_llm_autocompact_stage(
            state.messages.clone(),
            context.session_id.clone(),
            &input.runtime_events,
            &state.covered_source_ranges,
            projection_store.as_ref(),
            summarizer.as_ref(),
            &input.policy,
            &input.transcript_llm_breaker_policy,
            input.transcript_llm_provider_label.clone(),
            input.transcript_llm_model_label.clone(),
            OffsetDateTime::now_utc(),
        )
        .await?;
        final_guard_state_update = transcript_guard_state_update(
            context,
            final_guard_state_update,
            &input.policy,
            guard_decision.utilization_pct,
            &execution.apply_metadata,
            OffsetDateTime::now_utc(),
        );
        execution
    } else {
        skipped_execution(
            ReductionStageId::TranscriptLlmAutocompact,
            state.messages.clone(),
            ReductionSkipReason::NoEligibleInput,
            event_range,
        )
    };
    record_execution(
        &mut state,
        transcript_execution,
        0,
        &mut last_apply_metadata,
        &mut checkpoint_update,
        &input.request_view,
    );

    let applied = !state.applied_stages.is_empty();
    let stage = state
        .applied_stages
        .last()
        .or_else(|| state.skipped_stages.last())
        .or_else(|| state.degraded_stages.last())
        .map(|item| item.stage_id.canonical_name().to_owned())
        .or_else(|| Some("guard".to_owned()));
    let bytes_freed = message_content_bytes(&original_messages)
        .saturating_sub(message_content_bytes(&state.messages)) as u64;

    Ok(ReductionResult {
        outcome: state.last_outcome,
        apply_metadata: last_apply_metadata,
        messages: state.messages,
        stats: ContextReductionStats {
            invocation_count: 1,
            noop_count: u64::from(!applied),
            bytes_freed,
        },
        guard_state_update: final_guard_state_update,
        checkpoint_update,
        stage,
        applied_stages: state.applied_stages,
        skipped_stages: state.skipped_stages,
        degraded_stages: state.degraded_stages,
        final_estimated_input_units: state.current_estimated_input_units,
        remaining_reducible_stage_count: state.remaining_reducible_stage_count,
        stage_remeasure_count: state.stage_remeasure_count,
        request_view_provisional: state.request_view_provisional,
    })
}

fn skipped_execution(
    stage_id: ReductionStageId,
    messages: Vec<ModelMessage>,
    reason: ReductionSkipReason,
    source_range: Option<SourceSequenceRange>,
) -> StageExecution {
    StageExecution {
        stage_id,
        control: StageControl::Skip { reason },
        apply_metadata: no_apply_metadata(&messages),
        messages,
        checkpoint_update: None,
        outcome: ReductionOutcome::NoOp,
        source_range,
        degraded_reason: None,
    }
}

fn record_execution(
    state: &mut ReductionPipelineState,
    execution: StageExecution,
    remaining: u32,
    last_apply_metadata: &mut ReductionApplyMetadata,
    checkpoint_update: &mut Option<zen_agent_domain::CompactionCheckpointRecord>,
    request_view: &ReductionRequestView,
) {
    let changed = matches!(execution.control, StageControl::Continue { changed: true });
    if changed {
        *last_apply_metadata = execution.apply_metadata.clone();
        if execution.checkpoint_update.is_some() {
            *checkpoint_update = execution.checkpoint_update.clone();
        }
    }
    state.record(execution, remaining);
    if changed
        && remeasure_reduction_state(
            state,
            request_view,
            &crate::session::context_planning::estimator::CharFallbackContextUnitEstimator,
        )
        .is_err()
    {
        let units = state.current_estimated_input_units;
        state.degraded_stages.push(ReductionStageEvidence {
            stage_id: state
                .applied_stages
                .last()
                .map(|evidence| evidence.stage_id)
                .unwrap_or(ReductionStageId::ToolProjectionReload),
            reason: zen_agent_domain::ReductionDegradedReason::RemeasureFailed
                .canonical_name()
                .to_owned(),
            before_input_units: units,
            after_input_units: units,
            source_range: None,
        });
        state.remaining_reducible_stage_count = 0;
    }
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

pub(crate) fn event_sequence_range(events: &[RuntimeEventRecord]) -> Option<(i64, i64)> {
    let mut sequence_numbers = events.iter().map(|event| event.sequence_no);
    let first = sequence_numbers.next()?;
    let (min, max) = sequence_numbers.fold((first, first), |(min, max), sequence_no| {
        (min.min(sequence_no), max.max(sequence_no))
    });
    Some((min, max))
}

#[cfg(test)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct GuardLinkedPipelineFixtureResult {
    pub outcome: ReductionOutcome,
    pub stage: String,
    pub bytes_freed: u64,
    pub guard_last_utilization_pct: Option<u8>,
}

#[cfg(test)]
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

#[cfg(test)]
mod t5_fault_isolation_and_pipeline_tests {
    use anyhow::Result;
    use time::{Duration, OffsetDateTime};
    use zen_agent_adapters::SqliteRuntimeStateStore;
    use zen_agent_domain::{
        CompressionLayer, ContextGuardState, ContextReductionPolicy, FrontierStoreBreakerPolicy,
        FrontierStoreBreakerRecord, FrontierStoreBreakerState, FrontierStoreFailureKind,
        LlmCompactionAttemptRecord, LlmCompactionAttemptState, LlmCompactionBreakerPolicy,
        LlmCompactionBreakerReason, LlmCompactionBreakerRecord, LlmCompactionBreakerState,
        LlmCompactionMode, SemanticFoldBreakerReason, SemanticFoldBreakerRecord,
        SemanticFoldBreakerState, SemanticFoldPolicy, SessionRecord,
    };
    use zen_agent_ports::{ContextGuardStorePort, ContextProjectionStorePort, SessionStorePort};

    use crate::session::workflow::{
        frontier_store_breaker::{
            apply_frontier_store_observation, plan_frontier_store_attempt, FrontierStoreObservation,
        },
        llm_compaction_breaker::apply_llm_compaction_attempt,
        semantic_fold::{
            apply_semantic_breaker_observation, plan_semantic_breaker_attempt,
            SemanticBreakerObservation,
        },
    };

    #[tokio::test]
    async fn four_fault_domains_stay_isolated_across_failures_and_independent_recovery(
    ) -> Result<()> {
        let store = SqliteRuntimeStateStore::connect("sqlite::memory:").await?;
        let now = OffsetDateTime::from_unix_timestamp(1_700_000_000)?;
        let session = store
            .create_session(SessionRecord {
                owner_id: zen_agent_domain::UserId::local_single_user(),
                project_id: None,
                repository_binding_id: None,
                repository_binding_version: None,
                base_sha: None,
                head_branch: None,
                session_id: zen_agent_domain::SessionId(uuid::Uuid::new_v4()),
                workspace_id: "ws-alpha".to_owned(),
                authorization_root: std::path::PathBuf::from("."),
                working_directory: std::path::PathBuf::from("."),
                lifecycle_state: zen_agent_domain::SessionLifecycleState::Idle,
                created_at: now,
                updated_at: now,
            })
            .await?;
        let session_id = session.session_id.clone();

        // Seed all 4 independent fault-domain records in the same SQLite store.
        let guard_init = ContextGuardState::new(session_id.clone(), now);
        store.upsert_context_guard_state(guard_init.clone()).await?;

        let llm_init = LlmCompactionBreakerRecord::new(session_id.clone(), true, now);
        store
            .upsert_llm_compaction_breaker(llm_init.clone())
            .await?;

        let frontier_init = FrontierStoreBreakerRecord::new(session_id.clone(), true, now);
        store
            .upsert_frontier_store_breaker(frontier_init.clone())
            .await?;

        let semantic_primary = SemanticFoldBreakerRecord::new(
            "ws-alpha",
            "route-a",
            "provider-a",
            "model-a",
            "policy-v1",
            1,
            true,
            now,
        );
        let semantic_other_route = SemanticFoldBreakerRecord::new(
            "ws-alpha",
            "route-b",
            "provider-a",
            "model-a",
            "policy-v1",
            1,
            true,
            now,
        );
        let semantic_other_workspace = SemanticFoldBreakerRecord::new(
            "ws-beta",
            "route-a",
            "provider-a",
            "model-a",
            "policy-v1",
            1,
            true,
            now,
        );
        store
            .upsert_semantic_fold_breaker(semantic_primary.clone())
            .await?;
        store
            .upsert_semantic_fold_breaker(semantic_other_route.clone())
            .await?;
        store
            .upsert_semantic_fold_breaker(semantic_other_workspace.clone())
            .await?;

        // 1. Capacity/Guard fault: disable compaction via consecutive compaction failures.
        let reduction_policy = ContextReductionPolicy {
            max_consecutive_compaction_failures: 2,
            hard_limit_percent: 90,
            ..ContextReductionPolicy::default()
        };
        let guard_failed = guard_init
            .record_compaction_failure(&reduction_policy, 85, "guard_fault_1", now)
            .record_compaction_failure(
                &reduction_policy,
                94,
                "guard_fault_2",
                now + Duration::seconds(1),
            );
        assert!(guard_failed.compaction_disabled);
        store
            .upsert_context_guard_state(guard_failed.clone())
            .await?;

        assert_eq!(
            store
                .get_llm_compaction_breaker(&session_id)
                .await?
                .unwrap()
                .state,
            LlmCompactionBreakerState::Closed
        );
        assert_eq!(
            store
                .get_frontier_store_breaker(&session_id)
                .await?
                .unwrap()
                .state,
            FrontierStoreBreakerState::Closed
        );
        assert_eq!(
            store
                .get_semantic_fold_breaker("ws-alpha", "route-a", "provider-a", "model-a", "policy-v1", 1)
                .await?
                .unwrap()
                .state,
            SemanticFoldBreakerState::Closed
        );

        // 2. LLM Compaction fault: immediate open on CostOverrun, isolated from other 3 domains.
        let llm_attempt = LlmCompactionAttemptRecord::new(
            session_id.clone(),
            CompressionLayer::PromptReplay,
            LlmCompactionMode::Fallback,
            Some("provider-a".to_owned()),
            Some("model-a".to_owned()),
            500,
            100,
            LlmCompactionAttemptState::FellBack,
            Some("cost_overrun".to_owned()),
            None,
            Some(LlmCompactionBreakerReason::CostOverrun),
            Some(999_999),
            None,
        )?;
        let llm_open = apply_llm_compaction_attempt(
            &LlmCompactionBreakerPolicy::default(),
            &llm_init,
            &llm_attempt,
            now + Duration::seconds(2),
        )?;
        assert_eq!(llm_open.state, LlmCompactionBreakerState::Open);
        store.upsert_llm_compaction_breaker(llm_open).await?;

        assert_eq!(
            store
                .get_frontier_store_breaker(&session_id)
                .await?
                .unwrap()
                .state,
            FrontierStoreBreakerState::Closed
        );
        assert_eq!(
            store
                .get_semantic_fold_breaker("ws-alpha", "route-a", "provider-a", "model-a", "policy-v1", 1)
                .await?
                .unwrap()
                .state,
            SemanticFoldBreakerState::Closed
        );

        // 3. Frontier Store fault: Conflict/Rejected stay neutral; 3 CommitFailed open breaker;
        //    cooldown + HalfOpen probe + Success recovers only Frontier Store breaker.
        let frontier_policy = FrontierStoreBreakerPolicy::default();
        let after_conflict = apply_frontier_store_observation(
            &frontier_policy,
            &frontier_init,
            FrontierStoreObservation::Conflict,
            now + Duration::seconds(3),
        )?;
        assert_eq!(after_conflict.consecutive_failures, 0);
        let mut frontier_curr = after_conflict;
        for step in 0..3 {
            frontier_curr = apply_frontier_store_observation(
                &frontier_policy,
                &frontier_curr,
                FrontierStoreObservation::Failure(FrontierStoreFailureKind::CommitFailed),
                now + Duration::seconds(4 + step),
            )?;
        }
        assert_eq!(frontier_curr.state, FrontierStoreBreakerState::Open);
        store
            .upsert_frontier_store_breaker(frontier_curr.clone())
            .await?;

        // Semantic breaker still untouched.
        assert_eq!(
            store
                .get_semantic_fold_breaker("ws-alpha", "route-a", "provider-a", "model-a", "policy-v1", 1)
                .await?
                .unwrap()
                .state,
            SemanticFoldBreakerState::Closed
        );

        // Recover Frontier Store after cooldown without resetting LLM breaker or ContextGuard.
        let frontier_probe = plan_frontier_store_attempt(
            &frontier_policy,
            Some(frontier_curr),
            session_id.clone(),
            true,
            now + Duration::seconds(70),
        )?;
        assert!(frontier_probe.permitted);
        assert_eq!(
            frontier_probe.breaker.state,
            FrontierStoreBreakerState::HalfOpen
        );
        let frontier_recovered = apply_frontier_store_observation(
            &frontier_policy,
            &frontier_probe.breaker,
            FrontierStoreObservation::Success,
            now + Duration::seconds(71),
        )?;
        assert_eq!(frontier_recovered.state, FrontierStoreBreakerState::Closed);
        store
            .upsert_frontier_store_breaker(frontier_recovered)
            .await?;

        assert_eq!(
            store
                .get_llm_compaction_breaker(&session_id)
                .await?
                .unwrap()
                .state,
            LlmCompactionBreakerState::Open
        );
        assert!(
            store
                .get_context_guard_state(&session_id)
                .await?
                .unwrap()
                .compaction_disabled
        );

        // 4. Semantic Fold fault: StoreFault is neutral; 3 Timeouts open ONLY (ws-alpha, route-a),
        //    leaving route-b and ws-beta Closed and Frontier/LLM/Guard untouched.
        let semantic_policy = SemanticFoldPolicy::v0192_canary();
        let after_store_fault = apply_semantic_breaker_observation(
            &semantic_policy,
            &semantic_primary,
            SemanticBreakerObservation::StoreFault,
            now + Duration::seconds(72),
        )?;
        assert_eq!(after_store_fault.consecutive_failures, 0);

        let mut semantic_curr = after_store_fault;
        for step in 0..3 {
            semantic_curr = apply_semantic_breaker_observation(
                &semantic_policy,
                &semantic_curr,
                SemanticBreakerObservation::Failure(SemanticFoldBreakerReason::Timeout),
                now + Duration::seconds(73 + step),
            )?;
        }
        assert_eq!(semantic_curr.state, SemanticFoldBreakerState::Open);
        store
            .upsert_semantic_fold_breaker(semantic_curr.clone())
            .await?;

        assert_eq!(
            store
                .get_semantic_fold_breaker("ws-alpha", "route-b", "provider-a", "model-a", "policy-v1", 1)
                .await?
                .unwrap()
                .state,
            SemanticFoldBreakerState::Closed
        );
        assert_eq!(
            store
                .get_semantic_fold_breaker("ws-beta", "route-a", "provider-a", "model-a", "policy-v1", 1)
                .await?
                .unwrap()
                .state,
            SemanticFoldBreakerState::Closed
        );
        assert_eq!(
            store
                .get_frontier_store_breaker(&session_id)
                .await?
                .unwrap()
                .state,
            FrontierStoreBreakerState::Closed
        );

        // Cooldown recovery on (ws-alpha, route-a).
        let semantic_probe = plan_semantic_breaker_attempt(
            &semantic_policy,
            Some(semantic_curr),
            semantic_primary,
            now + Duration::seconds(140),
        )?;
        assert!(semantic_probe.permitted);
        let semantic_closed = apply_semantic_breaker_observation(
            &semantic_policy,
            &semantic_probe.breaker,
            SemanticBreakerObservation::Success,
            now + Duration::seconds(141),
        )?;
        assert_eq!(semantic_closed.state, SemanticFoldBreakerState::Closed);

        Ok(())
    }

    #[test]
    fn pipeline_shares_event_sequence_range_and_replay_coverage_helpers_without_duplication() {
        let pipeline_src = include_str!("pipeline.rs").replace("\r\n", "\n");
        let pipeline_prod = pipeline_src
            .split("#[cfg(test)]\nmod t5_fault_isolation_and_pipeline_tests")
            .next()
            .expect("pipeline production source");
        let transcript_src =
            include_str!("stages/transcript_llm_autocompact.rs").replace("\r\n", "\n");

        assert!(
            pipeline_prod.contains("pub(crate) fn event_sequence_range("),
            "pipeline must expose shared event_sequence_range helper"
        );
        assert!(
            !transcript_src.contains("fn event_sequence_range("),
            "transcript_llm_autocompact must reuse pipeline::event_sequence_range instead of duplicating it"
        );
        assert!(
            pipeline_prod.contains("fn is_range_covered_by_replay_baseline("),
            "pipeline must centralize replay baseline range coverage check"
        );
    }
}
