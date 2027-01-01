use std::path::Path;

use super::tool_history::ToolHistory;

use anyhow::Result;
use zen_agent_domain::MemoryRecallCitationPayload;
use zen_agent_domain::{
    AssistantTurnCompletedPayload, ContextAssemblyPlan, ContextBudgetPolicy, ContextDropReason,
    ContextPolicyResolutionInput, ContextPolicySource, ContextPressureSource,
    ContextSectionBudgetSource, ContextSectionPlan, ContextSectionPlanState,
    ContextSectionPriority, ContextSignalEmittedPayload, MemoryEvidenceChunk, MemoryRecord,
    ModelMessage, ProfileFact, ResolvedContextBudgetPolicy, RuntimeEventKind, RuntimeEventRecord,
    SkillContextBlock, ToolCallCompletedPayload, UserPromptSubmittedPayload,
};

pub use super::prompt_sections::{CompressionPromptContext, RecoveryPromptInputs};

use crate::{
    channel::snapshot::ChannelPromptEvidenceSnapshot,
    knowledge::KnowledgeContextProjection,
    session::context_planning::{
        candidate::{
            refresh_seed_for_messages, seed_from_prompt_sections_and_messages, ContextPlanningSeed,
        },
        estimator::CharFallbackContextUnitEstimator,
    },
    session::workflow::{
        context_pressure::{
            resolve_pressure_calibration, PressureCalibrationInput, ResolvedPressureCalibration,
        },
        prompt_sections::{
            build_prompt_projection_sections, build_prompt_source_sections,
            compose_prompt_sections_with_policy, PromptSectionSnapshot,
            PromptSourceSectionBuildInput,
        },
        replay::SessionPromptContext,
        skill_context::SkillIndexEntry,
    },
};

pub fn ensure_submit_current_user_once(
    mut messages: Vec<ModelMessage>,
    prompt_text: &str,
    invocation_local_already_attached: bool,
) -> Result<Vec<ModelMessage>> {
    if invocation_local_already_attached {
        let current = messages
            .last()
            .ok_or_else(|| anyhow::anyhow!("attached current submit input is missing"))?;
        if current.role != zen_agent_domain::ModelMessageRole::User
            || current.content != prompt_text
        {
            anyhow::bail!("attached current submit input does not match the invocation boundary");
        }
    } else {
        messages.push(ModelMessage::user(prompt_text));
    }
    Ok(messages)
}

#[allow(dead_code, clippy::too_many_arguments)]
pub async fn run_bounded_frontier(
    store: &dyn zen_agent_ports::ContextProjectionStorePort,
    load_context: &mut zen_agent_domain::ReplayInvocationLoadContext,
    recompute_step: &mut dyn crate::session::workflow::frontier_commit::FrontierConflictRecomputeStep,
    breaker_policy: &zen_agent_domain::FrontierStoreBreakerPolicy,
    breaker_enabled: bool,
    initial_attempt: crate::session::workflow::frontier_commit::FrontierCommitAttempt,
    candidates: &crate::session::workflow::bounded_frontier::FrontierCandidateRegistry,
    pre_frontier: &[ModelMessage],
    ephemeral: Option<&crate::session::workflow::bounded_frontier::EphemeralFrontierValidation>,
    prompt_text: &str,
) -> Result<crate::session::workflow::bounded_frontier::SelectedFrontierMessages> {
    let decision = crate::session::workflow::bounded_frontier::run_bounded_frontier(
        store,
        load_context,
        recompute_step,
        breaker_policy,
        breaker_enabled,
        initial_attempt,
    )
    .await?;
    let mut selected = crate::session::workflow::bounded_frontier::select_frontier_messages(
        &decision,
        candidates,
        pre_frontier,
        ephemeral,
    )?;
    selected.messages = ensure_submit_current_user_once(selected.messages, prompt_text, true)?;
    Ok(selected)
}

const M3_DEFAULT_MAX_CONTEXT_UNITS: u32 = 8_000;
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PromptAssemblyTrace {
    pub(crate) attempt_baseline: Option<crate::session::context_attempt::AttemptBaseline>,
    pub(crate) pending_frontier:
        Option<std::sync::Arc<crate::app::frontier_rollout::PendingFrontier>>,
    pub recall_evidence: Option<zen_agent_domain::RecallEvidence>,
    pub(crate) context_evidence_source:
        Option<crate::session::context_evidence::ContextEvidenceSource>,
    pub used_context_units: u32,
    pub current_estimated_input_units: u32,
    pub estimator_revision: u16,
    pub budget_envelope: Option<zen_agent_domain::ContextBudgetEnvelope>,
    pub max_context_units: u32,
    pub pressure_state: String,
    pub pressure_source: String,
    pub pressure_source_legacy_alias: Option<String>,
    pub calibration_source: String,
    pub calibration_note: Option<String>,
    pub degraded_reason: Option<String>,
    pub context_policy_source: String,
    pub frontier_configured_mode: String,
    pub frontier_effective_mode: String,
    pub frontier_policy_source: String,
    pub frontier_resolution_reason: String,
    pub frontier_selection: String,
    pub frontier_cas_count: u8,
    pub frontier_final_guard_required: bool,
    pub semantic_fold_attempt_state: String,
    pub semantic_fold_fallback_reason: Option<String>,
    pub semantic_fold_provider_call_count: u8,
    pub(crate) semantic_fold_evaluation: zen_agent_domain::SemanticFoldEvaluation,
    pub provider_window_clamped: bool,
    pub unsafe_provider_window_override: bool,
    pub memory_count: usize,
    pub working_memory_state: String,
    pub working_memory_selected_count: Option<u32>,
    pub working_memory_rendered_chars: Option<u32>,
    pub working_memory_note: Option<String>,
    pub profile_fact_count: usize,
    pub skill_block_count: usize,
    pub replay_event_count: usize,
    pub used_compressed_projection: bool,
    pub projection_through_sequence_no: Option<i64>,
    pub checkpoint_source_range: Option<(i64, i64)>,
    pub profile_context_state: String,
    pub recovery_note: String,
    pub tool_rule_projection_state: String,
    pub tool_rule_projection_count: u32,
    pub tool_rule_projection_rendered_chars: u32,
    pub tool_rule_projection_truncated: bool,
    pub tool_rule_projection_note: String,
    pub pressure_controller_decision: String,
    pub deterministic_compaction_attempted: bool,
    pub dropped_sections: Vec<ContextDropReason>,
    pub memory_recall_summary: Option<String>,
    pub memory_recall_citations: Vec<MemoryRecallCitationPayload>,
    pub memory_recall_adapter_path: Option<String>,
    pub memory_recall_candidate_count: Option<u32>,
    pub memory_recall_scored_count: Option<u32>,
    pub memory_recall_post_min_score_count: Option<u32>,
    pub memory_recall_selected_count: Option<u32>,
    pub memory_recall_zero_match_bucket: Option<String>,
    pub memory_recall_degraded_reason: Option<String>,
    pub memory_recall_top_result_breakdown: Option<String>,
    pub memory_recall_vector_readiness_state: Option<String>,
    pub memory_recall_vector_policy_state: Option<String>,
    pub memory_recall_vector_degraded_reason: Option<String>,
    pub memory_recall_vector_candidate_count: Option<u32>,
    pub memory_recall_hybrid_selected_count: Option<u32>,
    pub memory_recall_index_state: Option<String>,
    pub reduction_outcome: String,
    pub reduction_stage: String,
    pub reduction_bytes_freed: u64,
    pub reduction_invocation: String,
    pub effective_units_before: Option<u32>,
    pub effective_units_after: Option<u32>,
    pub reduction_apply_mode: String,
    pub reduction_apply_degraded_reason: Option<String>,
    pub reduction_applied_stages: Vec<String>,
    pub reduction_skipped_stages: Vec<String>,
    pub reduction_degraded_reasons: Vec<String>,
    pub reduction_stage_remeasure_count: u32,
    pub(crate) applied_reduction: crate::session::reduction::AppliedSubmitPromptReduction,
    pub reduction_final_estimated_input_units: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PromptPressureInput {
    pub workspace_id: Option<String>,
    pub session_id: Option<String>,
    pub provider: Option<String>,
    pub model: Option<String>,
    pub policy_digest: Option<String>,
    pub section_schema_revision: u32,
    pub provider_calibration_mode: zen_agent_domain::ProviderCalibrationMode,
    pub provider_max_context_units: Option<u32>,
    pub latest_usage_provider: Option<String>,
    pub latest_usage_model: Option<String>,
    pub latest_usage_policy_digest: Option<String>,
    pub latest_usage_section_schema_revision: Option<u32>,
    pub latest_usage_total_tokens: Option<u32>,
    pub latest_usage_recorded_at_unix_secs: Option<u64>,
    pub latest_usage_recorded_sequence_no: Option<u64>,
    pub projection_through_sequence_no: Option<u64>,
    pub workspace_override: Option<zen_agent_domain::ContextBudgetPolicyOverride>,
    pub unsafe_allow_exceed_provider_window: bool,
}

#[allow(dead_code)]
pub fn assemble_turn_messages(
    workspace_id: &str,
    memories: &[MemoryRecord],
    memory_evidence_chunks: &[MemoryEvidenceChunk],
    profile_facts: &[ProfileFact],
    skill_blocks: &[SkillContextBlock],
    skill_index: &[SkillIndexEntry],
    channel_evidence: Option<&ChannelPromptEvidenceSnapshot>,
    compressed_context: Option<&str>,
    replay_events: &[RuntimeEventRecord],
    new_prompt: &str,
) -> Result<Vec<ModelMessage>> {
    let compression_context = CompressionPromptContext::compressed_only(compressed_context);
    let (mut messages, _) = assemble_replay_messages_with_trace(
        workspace_id,
        memories,
        memory_evidence_chunks,
        profile_facts,
        skill_blocks,
        skill_index,
        channel_evidence,
        compression_context,
        replay_events,
        false,
        None,
        None,
        None,
        None,
        &ContextBudgetPolicy::legacy_default(),
        memories.len(),
        skill_blocks.len(),
        replay_events.len(),
        "projection=none".to_owned(),
    )?;
    messages.push(ModelMessage::user(new_prompt));
    Ok(messages)
}

pub fn assemble_turn_messages_with_trace(
    workspace_id: &str,
    memories: &[MemoryRecord],
    memory_evidence_chunks: &[MemoryEvidenceChunk],
    profile_facts: &[ProfileFact],
    skill_blocks: &[SkillContextBlock],
    skill_index: &[SkillIndexEntry],
    channel_evidence: Option<&ChannelPromptEvidenceSnapshot>,
    compression_context: CompressionPromptContext<'_>,
    replay_events: &[RuntimeEventRecord],
    new_prompt: &str,
    used_compressed_projection: bool,
    projection_through_sequence_no: Option<i64>,
    source_first_sequence_no: Option<i64>,
    source_last_sequence_no: Option<i64>,
    compression_reason: Option<&str>,
    recovery_note: String,
) -> Result<(Vec<ModelMessage>, PromptAssemblyTrace)> {
    let (messages, trace, _, _) = assemble_turn_messages_with_trace_and_sections(
        workspace_id,
        Path::new(workspace_id),
        &[],
        &[],
        memories,
        &KnowledgeContextProjection::default(),
        memory_evidence_chunks,
        profile_facts,
        &[skill_blocks.to_vec()],
        skill_index,
        channel_evidence,
        compression_context,
        replay_events,
        ToolHistory::default(),
        new_prompt,
        used_compressed_projection,
        projection_through_sequence_no,
        source_first_sequence_no,
        source_last_sequence_no,
        compression_reason,
        &ContextBudgetPolicy::legacy_default(),
        PromptPressureInput::default(),
        recovery_note,
    )?;
    Ok((messages, trace))
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn assemble_turn_messages_with_trace_and_sections(
    workspace_id: &str,
    working_directory: &Path,
    tool_rule_memories: &[MemoryRecord],
    working_memories: &[MemoryRecord],
    memories: &[MemoryRecord],
    knowledge_context: &KnowledgeContextProjection,
    memory_evidence_chunks: &[MemoryEvidenceChunk],
    profile_facts: &[ProfileFact],
    skill_blocks: &[Vec<SkillContextBlock>],
    skill_index: &[SkillIndexEntry],
    channel_evidence: Option<&ChannelPromptEvidenceSnapshot>,
    compression_context: CompressionPromptContext<'_>,
    replay_events: &[RuntimeEventRecord],
    tool_history: ToolHistory,
    new_prompt: &str,
    used_compressed_projection: bool,
    projection_through_sequence_no: Option<i64>,
    source_first_sequence_no: Option<i64>,
    source_last_sequence_no: Option<i64>,
    compression_reason: Option<&str>,
    context_budget_policy: &ContextBudgetPolicy,
    pressure_input: PromptPressureInput,
    recovery_note: String,
) -> Result<(
    Vec<ModelMessage>,
    PromptAssemblyTrace,
    Vec<PromptSectionSnapshot>,
    ContextPlanningSeed,
)> {
    let (mut messages, mut trace, sections, context_planning_seed) =
        assemble_replay_messages_with_trace_and_sections(
            workspace_id,
            working_directory,
            tool_rule_memories,
            working_memories,
            memories,
            knowledge_context,
            memory_evidence_chunks,
            profile_facts,
            skill_blocks,
            skill_index,
            channel_evidence,
            compression_context,
            replay_events,
            tool_history,
            used_compressed_projection,
            projection_through_sequence_no,
            source_first_sequence_no,
            source_last_sequence_no,
            compression_reason,
            context_budget_policy,
            pressure_input,
            memories.len(),
            skill_blocks.iter().map(Vec::len).sum(),
            replay_events.len(),
            recovery_note,
        )?;
    messages.push(ModelMessage::user(new_prompt));
    let context_planning_seed = refresh_seed_for_messages(
        &context_planning_seed,
        &messages,
        &CharFallbackContextUnitEstimator,
    );
    refresh_turn_message_pressure(&mut trace, &messages, &context_planning_seed);
    apply_submit_prompt_reduction_shadow(&mut trace);
    Ok((messages, trace, sections, context_planning_seed))
}

pub(crate) fn refresh_turn_message_pressure(
    trace: &mut PromptAssemblyTrace,
    messages: &[ModelMessage],
    seed: &ContextPlanningSeed,
) {
    trace.used_context_units = estimate_context_units(messages);
    trace.current_estimated_input_units = trace.used_context_units;
    trace.pressure_state = classify_pressure_state(
        trace.used_context_units,
        trace.max_context_units,
        seed.envelope_input.compaction_trigger_percent,
        seed.envelope_input.hard_limit_percent,
    );
    trace.pressure_controller_decision = strongest_pressure_controller_decision(
        &trace.pressure_controller_decision,
        &trace.pressure_state,
        trace.used_context_units,
        trace.max_context_units,
    );
}

pub fn apply_prompt_pressure_input(
    trace: &mut PromptAssemblyTrace,
    pressure_input: PromptPressureInput,
) {
    let resolved = resolve_prompt_context_policy(&pressure_input);
    trace.max_context_units = resolved
        .policy
        .max_context_units
        .unwrap_or(M3_DEFAULT_MAX_CONTEXT_UNITS);
    apply_resolved_pressure_projection(trace, &pressure_input, &resolved);
}

fn apply_resolved_pressure_projection(
    trace: &mut PromptAssemblyTrace,
    pressure_input: &PromptPressureInput,
    resolved: &ResolvedContextBudgetPolicy,
) {
    let calibration = resolve_prompt_pressure_calibration(pressure_input);
    apply_pressure_projection(trace, resolved, &resolved.policy, calibration);
    trace.budget_envelope = resolve_trace_budget_envelope(trace, pressure_input, &resolved.policy);
    if trace.budget_envelope.is_none() {
        trace.degraded_reason = Some("context_budget_envelope_invalid".to_owned());
    }
}

fn apply_pressure_projection(
    trace: &mut PromptAssemblyTrace,
    resolved: &ResolvedContextBudgetPolicy,
    pressure_policy: &ContextBudgetPolicy,
    calibration: ResolvedPressureCalibration,
) {
    trace.pressure_source = calibration.pressure_source.canonical_name().to_owned();
    trace.pressure_source_legacy_alias = calibration.pressure_source_legacy_alias;
    trace.calibration_source = calibration.calibration_source;
    trace.calibration_note = calibration.calibration_note;
    trace.degraded_reason = resolved.degraded_reason.clone();
    trace.context_policy_source = resolved.policy_source.canonical_name().to_owned();
    trace.provider_window_clamped = resolved.provider_window_clamped;
    trace.unsafe_provider_window_override = resolved.unsafe_provider_window_override;
    trace.pressure_state = classify_pressure_state_with_policy(
        trace.used_context_units,
        trace.max_context_units,
        pressure_policy,
    );
    trace.pressure_controller_decision = strongest_pressure_controller_decision(
        &trace.pressure_controller_decision,
        &trace.pressure_state,
        trace.used_context_units,
        trace.max_context_units,
    );
}

fn resolve_trace_budget_envelope(
    trace: &PromptAssemblyTrace,
    pressure_input: &PromptPressureInput,
    policy: &ContextBudgetPolicy,
) -> Option<zen_agent_domain::ContextBudgetEnvelope> {
    zen_agent_domain::resolve_context_budget_envelope(
        zen_agent_domain::ContextBudgetEnvelopeInput {
            provider_window_units: pressure_input.provider_max_context_units,
            policy_max_context_units: policy.max_context_units,
            requested_output_units: 0,
            min_output_reserve_units: 0,
            tool_schema_reserve_units: 0,
            protocol_overhead_units: 0,
            safety_margin_units: 0,
            missing_provider_safety_margin_units: 800,
            compaction_trigger_percent: policy.warn_context_percent,
            hard_limit_percent: policy.critical_context_percent,
            estimator_revision: trace.estimator_revision,
        },
    )
    .ok()
}

fn resolve_prompt_pressure_calibration(
    pressure_input: &PromptPressureInput,
) -> ResolvedPressureCalibration {
    resolve_pressure_calibration(PressureCalibrationInput {
        workspace_id: pressure_input.workspace_id.clone(),
        session_id: pressure_input.session_id.clone(),
        provider: pressure_input.provider.clone(),
        model: pressure_input.model.clone(),
        policy_digest: pressure_input.policy_digest.clone(),
        section_schema_revision: pressure_input.section_schema_revision,
        provider_calibration_mode: pressure_input.provider_calibration_mode,
        provider_max_context_units: pressure_input.provider_max_context_units,
        latest_usage_provider: pressure_input.latest_usage_provider.clone(),
        latest_usage_model: pressure_input.latest_usage_model.clone(),
        latest_usage_policy_digest: pressure_input.latest_usage_policy_digest.clone(),
        latest_usage_section_schema_revision: pressure_input.latest_usage_section_schema_revision,
        latest_usage_total_tokens: pressure_input.latest_usage_total_tokens,
        latest_usage_recorded_at_unix_secs: pressure_input.latest_usage_recorded_at_unix_secs,
        latest_usage_recorded_sequence_no: pressure_input.latest_usage_recorded_sequence_no,
        projection_through_sequence_no: pressure_input.projection_through_sequence_no,
    })
}

/// Assembly may already be clamped to the primary route. Only the workspace
/// ceiling carries over when a later attempt resolves its own provider window.
pub(crate) fn bind_workspace_budget(
    seed: &mut ContextPlanningSeed,
    workspace: Option<&zen_agent_domain::ContextBudgetPolicyOverride>,
) {
    let input = &mut seed.envelope_input;
    input.policy_max_context_units = workspace.and_then(|policy| policy.max_context_units);
    if let Some(policy) = workspace {
        if let Some(warn) = policy.warn_context_percent {
            input.compaction_trigger_percent = warn;
        }
        if let Some(critical) = policy.critical_context_percent {
            input.hard_limit_percent = critical;
        }
    }
}

fn resolve_prompt_context_policy(
    pressure_input: &PromptPressureInput,
) -> ResolvedContextBudgetPolicy {
    zen_agent_domain::ContextBudgetPolicy::resolve(ContextPolicyResolutionInput {
        workspace_override: pressure_input.workspace_override.clone(),
        provider_max_context_units: pressure_input.provider_max_context_units,
        unsafe_allow_exceed_provider_window: pressure_input.unsafe_allow_exceed_provider_window,
    })
}

pub fn build_prompt_pressure_trace_for_messages(
    messages: &[ModelMessage],
    pressure_input: PromptPressureInput,
) -> PromptAssemblyTrace {
    let used_context_units = estimate_context_units(messages);
    let mut trace = PromptAssemblyTrace {
        pending_frontier: None,
        attempt_baseline: None,
        context_evidence_source: None,
        recall_evidence: None,
        used_context_units,
        current_estimated_input_units: used_context_units,
        estimator_revision: 1,
        budget_envelope: None,
        max_context_units: M3_DEFAULT_MAX_CONTEXT_UNITS,
        pressure_state: classify_pressure_state_with_policy(
            used_context_units,
            M3_DEFAULT_MAX_CONTEXT_UNITS,
            &ContextBudgetPolicy::legacy_default(),
        ),
        pressure_source: "heuristic_estimate".to_owned(),
        pressure_source_legacy_alias: Some("heuristic".to_owned()),
        calibration_source: "none".to_owned(),
        calibration_note: None,
        degraded_reason: None,
        context_policy_source: "release_default".to_owned(),
        frontier_configured_mode: "legacy".to_owned(),
        frontier_effective_mode: "legacy".to_owned(),
        frontier_policy_source: "release_default".to_owned(),
        frontier_resolution_reason: "release_default_selected".to_owned(),
        frontier_selection: "legacy".to_owned(),
        frontier_cas_count: 0,
        frontier_final_guard_required: true,
        semantic_fold_attempt_state: "not_evaluated".to_owned(),
        semantic_fold_fallback_reason: None,
        semantic_fold_provider_call_count: 0,
        semantic_fold_evaluation: zen_agent_domain::SemanticFoldEvaluation::NotEvaluated,
        provider_window_clamped: false,
        unsafe_provider_window_override: false,
        memory_count: 0,
        working_memory_state: String::new(),
        working_memory_selected_count: None,
        working_memory_rendered_chars: None,
        working_memory_note: None,
        profile_fact_count: 0,
        skill_block_count: 0,
        replay_event_count: 0,
        used_compressed_projection: false,
        projection_through_sequence_no: None,
        checkpoint_source_range: None,
        profile_context_state: String::new(),
        recovery_note: "tool_loop_recheck".to_owned(),
        tool_rule_projection_state: String::new(),
        tool_rule_projection_count: 0,
        tool_rule_projection_rendered_chars: 0,
        tool_rule_projection_truncated: false,
        tool_rule_projection_note: String::new(),
        pressure_controller_decision: "normal".to_owned(),
        deterministic_compaction_attempted: false,
        dropped_sections: Vec::new(),
        memory_recall_summary: None,
        memory_recall_citations: Vec::new(),
        memory_recall_adapter_path: None,
        memory_recall_candidate_count: None,
        memory_recall_scored_count: None,
        memory_recall_post_min_score_count: None,
        memory_recall_selected_count: None,
        memory_recall_zero_match_bucket: None,
        memory_recall_degraded_reason: None,
        memory_recall_top_result_breakdown: None,
        memory_recall_vector_readiness_state: None,
        memory_recall_vector_policy_state: None,
        memory_recall_vector_degraded_reason: None,
        memory_recall_vector_candidate_count: None,
        memory_recall_hybrid_selected_count: None,
        memory_recall_index_state: None,
        reduction_outcome: "noop".to_owned(),
        reduction_stage: "shadow".to_owned(),
        reduction_bytes_freed: 0,
        reduction_invocation: zen_agent_domain::ReductionInvocation::SubmitPrompt
            .canonical_name()
            .to_owned(),
        effective_units_before: None,
        effective_units_after: None,
        reduction_apply_mode: zen_agent_domain::ReductionApplyMode::NoApply
            .canonical_name()
            .to_owned(),
        reduction_apply_degraded_reason: None,
        reduction_applied_stages: Vec::new(),
        reduction_skipped_stages: Vec::new(),
        reduction_degraded_reasons: Vec::new(),
        reduction_stage_remeasure_count: 0,
        applied_reduction: Default::default(),
        reduction_final_estimated_input_units: None,
    };
    apply_prompt_pressure_input(&mut trace, pressure_input);
    apply_submit_prompt_reduction_shadow(&mut trace);
    trace
}

pub fn assemble_turn_messages_with_compression_context_for_test(
    workspace_id: &str,
    compression_context: CompressionPromptContext<'_>,
    new_prompt: &str,
    used_compressed_projection: bool,
    projection_through_sequence_no: Option<i64>,
    source_first_sequence_no: Option<i64>,
    source_last_sequence_no: Option<i64>,
    compression_reason: Option<&str>,
    recovery_note: String,
) -> Result<(Vec<ModelMessage>, PromptAssemblyTrace)> {
    assemble_turn_messages_with_trace(
        workspace_id,
        &[],
        &[],
        &[],
        &[],
        &[],
        None,
        compression_context,
        &[],
        new_prompt,
        used_compressed_projection,
        projection_through_sequence_no,
        source_first_sequence_no,
        source_last_sequence_no,
        compression_reason,
        recovery_note,
    )
}

#[allow(dead_code)]
pub fn assemble_replay_messages(
    workspace_id: &str,
    memories: &[MemoryRecord],
    memory_evidence_chunks: &[MemoryEvidenceChunk],
    profile_facts: &[ProfileFact],
    skill_blocks: &[SkillContextBlock],
    skill_index: &[SkillIndexEntry],
    channel_evidence: Option<&ChannelPromptEvidenceSnapshot>,
    compressed_context: Option<&str>,
    replay_events: &[RuntimeEventRecord],
) -> Result<Vec<ModelMessage>> {
    let compression_context = CompressionPromptContext::compressed_only(compressed_context);
    let (messages, _) = assemble_replay_messages_with_trace(
        workspace_id,
        memories,
        memory_evidence_chunks,
        profile_facts,
        skill_blocks,
        skill_index,
        channel_evidence,
        compression_context,
        replay_events,
        false,
        None,
        None,
        None,
        None,
        &ContextBudgetPolicy::legacy_default(),
        memories.len(),
        skill_blocks.len(),
        replay_events.len(),
        "projection=none".to_owned(),
    )?;
    Ok(messages)
}

#[allow(clippy::too_many_arguments)]
pub fn assemble_replay_messages_with_trace(
    workspace_id: &str,
    memories: &[MemoryRecord],
    memory_evidence_chunks: &[MemoryEvidenceChunk],
    profile_facts: &[ProfileFact],
    skill_blocks: &[SkillContextBlock],
    skill_index: &[SkillIndexEntry],
    channel_evidence: Option<&ChannelPromptEvidenceSnapshot>,
    compression_context: CompressionPromptContext<'_>,
    replay_events: &[RuntimeEventRecord],
    used_compressed_projection: bool,
    projection_through_sequence_no: Option<i64>,
    source_first_sequence_no: Option<i64>,
    source_last_sequence_no: Option<i64>,
    compression_reason: Option<&str>,
    context_budget_policy: &ContextBudgetPolicy,
    memory_count: usize,
    skill_block_count: usize,
    replay_event_count: usize,
    recovery_note: String,
) -> Result<(Vec<ModelMessage>, PromptAssemblyTrace)> {
    let (messages, trace, _, _) = assemble_replay_messages_with_trace_and_sections(
        workspace_id,
        Path::new(workspace_id),
        &[],
        &[],
        memories,
        &KnowledgeContextProjection::default(),
        memory_evidence_chunks,
        profile_facts,
        &[skill_blocks.to_vec()],
        skill_index,
        channel_evidence,
        compression_context,
        replay_events,
        ToolHistory::default(),
        used_compressed_projection,
        projection_through_sequence_no,
        source_first_sequence_no,
        source_last_sequence_no,
        compression_reason,
        context_budget_policy,
        PromptPressureInput::default(),
        memory_count,
        skill_block_count,
        replay_event_count,
        recovery_note,
    )?;
    Ok((messages, trace))
}

#[cfg(test)]
#[allow(clippy::too_many_arguments)]
pub(crate) fn assemble_replay_messages_with_trace_and_pressure(
    workspace_id: &str,
    working_directory: &Path,
    tool_rule_memories: &[MemoryRecord],
    working_memories: &[MemoryRecord],
    memories: &[MemoryRecord],
    memory_evidence_chunks: &[MemoryEvidenceChunk],
    profile_facts: &[ProfileFact],
    skill_blocks: &[SkillContextBlock],
    skill_index: &[SkillIndexEntry],
    channel_evidence: Option<&ChannelPromptEvidenceSnapshot>,
    compression_context: CompressionPromptContext<'_>,
    replay_events: &[RuntimeEventRecord],
    tool_history: ToolHistory,
    used_compressed_projection: bool,
    projection_through_sequence_no: Option<i64>,
    source_first_sequence_no: Option<i64>,
    source_last_sequence_no: Option<i64>,
    compression_reason: Option<&str>,
    context_budget_policy: &ContextBudgetPolicy,
    pressure_input: PromptPressureInput,
    memory_count: usize,
    skill_block_count: usize,
    replay_event_count: usize,
    recovery_note: String,
) -> Result<(Vec<ModelMessage>, PromptAssemblyTrace)> {
    let (messages, trace, _, _) = assemble_replay_messages_with_trace_and_sections(
        workspace_id,
        working_directory,
        tool_rule_memories,
        working_memories,
        memories,
        &KnowledgeContextProjection::default(),
        memory_evidence_chunks,
        profile_facts,
        &[skill_blocks.to_vec()],
        skill_index,
        channel_evidence,
        compression_context,
        replay_events,
        tool_history,
        used_compressed_projection,
        projection_through_sequence_no,
        source_first_sequence_no,
        source_last_sequence_no,
        compression_reason,
        context_budget_policy,
        pressure_input,
        memory_count,
        skill_block_count,
        replay_event_count,
        recovery_note,
    )?;
    Ok((messages, trace))
}

#[allow(clippy::too_many_arguments)]
fn assemble_replay_messages_with_trace_and_sections(
    workspace_id: &str,
    working_directory: &Path,
    tool_rule_memories: &[MemoryRecord],
    working_memories: &[MemoryRecord],
    memories: &[MemoryRecord],
    knowledge_context: &KnowledgeContextProjection,
    memory_evidence_chunks: &[MemoryEvidenceChunk],
    profile_facts: &[ProfileFact],
    skill_blocks: &[Vec<SkillContextBlock>],
    skill_index: &[SkillIndexEntry],
    channel_evidence: Option<&ChannelPromptEvidenceSnapshot>,
    compression_context: CompressionPromptContext<'_>,
    replay_events: &[RuntimeEventRecord],
    tool_history: ToolHistory,
    used_compressed_projection: bool,
    projection_through_sequence_no: Option<i64>,
    source_first_sequence_no: Option<i64>,
    source_last_sequence_no: Option<i64>,
    compression_reason: Option<&str>,
    context_budget_policy: &ContextBudgetPolicy,
    pressure_input: PromptPressureInput,
    memory_count: usize,
    skill_block_count: usize,
    replay_event_count: usize,
    recovery_note: String,
) -> Result<(
    Vec<ModelMessage>,
    PromptAssemblyTrace,
    Vec<PromptSectionSnapshot>,
    ContextPlanningSeed,
)> {
    let mut sections = build_prompt_source_sections(PromptSourceSectionBuildInput {
        workspace_id,
        working_directory,
        tool_rule_memories,
        working_memories,
        memories,
        knowledge_context,
        memory_evidence_chunks,
        profile_facts,
        skill_blocks,
        skill_index,
        channel_evidence,
    });
    sections.extend(build_prompt_projection_sections(
        compression_context,
        &RecoveryPromptInputs {
            projection_source: if used_compressed_projection {
                "persisted"
            } else if compression_context.compressed_context.is_some() {
                "rebuilt"
            } else {
                "none"
            },
            projection_through_sequence_no,
            source_first_sequence_no,
            source_last_sequence_no,
            compression_reason,
            memory_count,
            skill_block_count,
            replay_event_count,
        },
    ));
    let resolved_policy = resolve_prompt_context_policy(&pressure_input);
    let calibration = resolve_prompt_pressure_calibration(&pressure_input);
    let effective_policy = merge_context_policy(context_budget_policy, &resolved_policy.policy);
    let effective_max_context_units = effective_policy
        .max_context_units
        .unwrap_or(M3_DEFAULT_MAX_CONTEXT_UNITS);
    let estimated_section_units = estimated_prompt_sections_units(&sections);
    let pressure_used_context_units = estimated_section_units;
    let pressure_state = classify_pressure_state_with_policy(
        pressure_used_context_units,
        effective_max_context_units,
        &effective_policy,
    );
    let composed = compose_prompt_sections_with_policy(
        sections,
        &effective_policy,
        effective_max_context_units,
        pressure_used_context_units,
        &pressure_state,
    );
    anyhow::ensure!(
        !composed.dropped_sections.iter().any(|drop| {
            drop.reason_code == "skill.required_context_exceeds_budget"
        }),
        crate::session::context_planning::preparation::ProviderAttemptPreparationError::RequiredSkillOverBudget
    );
    let system = composed.system_message.clone();

    let mut messages = vec![ModelMessage::system(system)];
    let mut tool_history = tool_history;

    for event in replay_events {
        match event.event_kind {
            RuntimeEventKind::SessionStarted => {}
            RuntimeEventKind::SessionInterrupted | RuntimeEventKind::SessionResumed => {}
            RuntimeEventKind::GatewayIngressReceived
            | RuntimeEventKind::ChannelPromptEvidenceRecorded
            | RuntimeEventKind::DraftFollowUpResumeCreated
            | RuntimeEventKind::DraftFollowUpResumeBlocked
            | RuntimeEventKind::DraftFollowUpResumeApprovalEscalated
            | RuntimeEventKind::PromptGuardVerdictRecorded
            | RuntimeEventKind::SkillContextAttached
            | RuntimeEventKind::SkillContextSkipped
            | RuntimeEventKind::SkillRecommendationViewed
            | RuntimeEventKind::SkillPreviewed
            | RuntimeEventKind::SkillAttachmentProposed
            | RuntimeEventKind::SkillAttachmentConfirmed
            | RuntimeEventKind::SkillAttachmentRejected
            | RuntimeEventKind::SkillAttachmentProposalExpired
            | RuntimeEventKind::SkillAttachmentProposalStale
            | RuntimeEventKind::SessionSkillAttached
            | RuntimeEventKind::SessionSkillDetached
            | RuntimeEventKind::SkillPromptIndexMeasured
            | RuntimeEventKind::SessionSkillStateRestored => {}
            RuntimeEventKind::ToolCallCompleted | RuntimeEventKind::ToolCallFailed => {
                tool_history.append_batch(event.sequence_no, &mut messages);
            }
            RuntimeEventKind::PolicyDecisionRecorded
            | RuntimeEventKind::SandboxProfileSelected
            | RuntimeEventKind::ToolCallRequested
            | RuntimeEventKind::ToolCallStarted
            | RuntimeEventKind::BudgetCharged
            | RuntimeEventKind::ApprovalRequired
            | RuntimeEventKind::ApprovalResolved
            | RuntimeEventKind::ApprovalRememberedDecisionApplied
            | RuntimeEventKind::ApprovalRememberedDecisionRejected
            | RuntimeEventKind::BackgroundJobScheduled
            | RuntimeEventKind::BackgroundJobStarted
            | RuntimeEventKind::BackgroundJobCompleted
            | RuntimeEventKind::ModelCallStarted
            | RuntimeEventKind::ModelCallCompleted
            | RuntimeEventKind::AssistantDelta
            | RuntimeEventKind::AssistantThinkingDelta
            | RuntimeEventKind::ProviderUsageRecorded
            | RuntimeEventKind::CalibrationObservationDegraded
            | RuntimeEventKind::ProviderCostEstimated
            | RuntimeEventKind::TaskStateChanged
            | RuntimeEventKind::ExecutionTodoChanged
            | RuntimeEventKind::ContextSignalEmitted
            | RuntimeEventKind::MemoryRecallShadowCompared
            | RuntimeEventKind::ContextFinalGuardEvaluated
            | RuntimeEventKind::TurnCancelled
            | RuntimeEventKind::ProviderErrorClassified
            | RuntimeEventKind::ModelRetryScheduled
            | RuntimeEventKind::ProviderClientRebuilt
            | RuntimeEventKind::ModelFallbackSelected
            | RuntimeEventKind::AssistantTurnInterrupted
            | RuntimeEventKind::AssistantTurnFailed
            | RuntimeEventKind::ReactiveRetryAttemptRecorded
            | RuntimeEventKind::KnowledgeRetrievalCompleted
            | RuntimeEventKind::WebResearchGrantChanged
            | RuntimeEventKind::SubagentSpawnRequested
            | RuntimeEventKind::SubagentStateChanged
            | RuntimeEventKind::SubagentSpawnDecided
            | RuntimeEventKind::ProgramRunStarted
            | RuntimeEventKind::ProgramRunFinished
            | RuntimeEventKind::ProgramRunProgress
            | RuntimeEventKind::ProgramRunUnknown
            | RuntimeEventKind::ProgramReconcileRequired
            | RuntimeEventKind::ProgramRunRecovered
            | RuntimeEventKind::ApprovalTrustAutoApproved
            | RuntimeEventKind::SkillReferenceRead
            | RuntimeEventKind::ProgramWakeupSuppressed
            | RuntimeEventKind::ShellRunStarted
            | RuntimeEventKind::ShellRunProgress
            | RuntimeEventKind::ShellRunFinished => {}
            RuntimeEventKind::UserPromptSubmitted => {
                let payload: UserPromptSubmittedPayload =
                    serde_json::from_str(&event.payload_json)?;
                messages.push(ModelMessage::user(payload.prompt_text));
            }
            RuntimeEventKind::AssistantTurnCompleted => {
                let payload: AssistantTurnCompletedPayload =
                    serde_json::from_str(&event.payload_json)?;
                messages.push(ModelMessage::assistant(payload.assistant_text));
            }
        }
    }

    let used_context_units = estimate_context_units(&messages);
    let assembly_plan = build_context_assembly_plan_from_sections(
        used_context_units,
        effective_max_context_units,
        pressure_input.provider_max_context_units,
        calibration.pressure_source,
        resolved_policy.policy_source,
        resolved_policy.provider_window_clamped,
        resolved_policy.unsafe_provider_window_override,
        resolved_policy.degraded_reason.clone(),
        composed.snapshots.clone(),
        composed.dropped_sections.clone(),
        composed.pressure_controller_decision.clone(),
    );
    let mut trace = prompt_trace_from_assembly_plan(
        &assembly_plan,
        memory_count,
        profile_facts.len(),
        skill_block_count,
        replay_event_count,
        used_compressed_projection,
        projection_through_sequence_no,
        compression_context.checkpoint_source_range,
        recovery_note,
        &composed,
        &effective_policy,
    );
    apply_pressure_projection(&mut trace, &resolved_policy, &effective_policy, calibration);
    trace.budget_envelope =
        resolve_trace_budget_envelope(&trace, &pressure_input, &effective_policy);
    if trace.budget_envelope.is_none() {
        trace.degraded_reason = Some("context_budget_envelope_invalid".to_owned());
    }
    apply_submit_prompt_reduction_shadow(&mut trace);
    let mut context_planning_seed = seed_from_prompt_sections_and_messages(
        &composed.rendered_sections,
        &messages,
        &effective_policy,
        &CharFallbackContextUnitEstimator,
    );
    bind_workspace_budget(
        &mut context_planning_seed,
        pressure_input.workspace_override.as_ref(),
    );
    Ok((messages, trace, composed.snapshots, context_planning_seed))
}

fn apply_submit_prompt_reduction_shadow(trace: &mut PromptAssemblyTrace) {
    crate::session::reduction::apply_reduction_trace_shadow(
        trace,
        zen_agent_domain::ReductionInvocation::SubmitPrompt,
    );
}

fn estimated_prompt_sections_units(
    sections: &[crate::session::workflow::prompt_sections::PromptSection],
) -> u32 {
    sections
        .iter()
        .map(|section| section.content.chars().count().div_ceil(4) as u32)
        .sum()
}

fn build_context_assembly_plan_from_sections(
    estimated_used_units: u32,
    effective_max_context_units: u32,
    provider_max_context_units: Option<u32>,
    pressure_source: ContextPressureSource,
    policy_source: ContextPolicySource,
    provider_window_clamped: bool,
    unsafe_provider_window_override: bool,
    degraded_reason: Option<String>,
    snapshots: Vec<PromptSectionSnapshot>,
    dropped_sections: Vec<ContextDropReason>,
    _pressure_controller_decision: String,
) -> ContextAssemblyPlan {
    ContextAssemblyPlan {
        provider_max_context_units,
        effective_max_context_units,
        pressure_source,
        estimated_used_units,
        sections: snapshots
            .into_iter()
            .map(context_section_plan_from_snapshot)
            .collect(),
        dropped_sections,
        degraded_reason,
        policy_source,
        provider_window_clamped,
        unsafe_provider_window_override,
    }
}

#[allow(clippy::too_many_arguments)]
fn prompt_trace_from_assembly_plan(
    assembly_plan: &ContextAssemblyPlan,
    memory_count: usize,
    profile_fact_count: usize,
    skill_block_count: usize,
    replay_event_count: usize,
    used_compressed_projection: bool,
    projection_through_sequence_no: Option<i64>,
    checkpoint_source_range: Option<(i64, i64)>,
    recovery_note: String,
    composed: &crate::session::workflow::prompt_sections::ComposedPromptSections,
    pressure_policy: &ContextBudgetPolicy,
) -> PromptAssemblyTrace {
    PromptAssemblyTrace {
        pending_frontier: None,
        attempt_baseline: None,
        context_evidence_source: None,
        recall_evidence: None,
        used_context_units: assembly_plan.estimated_used_units,
        current_estimated_input_units: assembly_plan.estimated_used_units,
        estimator_revision: 1,
        budget_envelope: None,
        max_context_units: assembly_plan.effective_max_context_units,
        pressure_state: classify_pressure_state_with_policy(
            assembly_plan.estimated_used_units,
            assembly_plan.effective_max_context_units,
            pressure_policy,
        ),
        pressure_source: assembly_plan.pressure_source.canonical_name().to_owned(),
        pressure_source_legacy_alias: assembly_plan
            .pressure_source
            .legacy_alias()
            .map(str::to_owned),
        calibration_source: "none".to_owned(),
        calibration_note: None,
        degraded_reason: assembly_plan.degraded_reason.clone(),
        context_policy_source: assembly_plan.policy_source.canonical_name().to_owned(),
        frontier_configured_mode: "legacy".to_owned(),
        frontier_effective_mode: "legacy".to_owned(),
        frontier_policy_source: "release_default".to_owned(),
        frontier_resolution_reason: "release_default_selected".to_owned(),
        frontier_selection: "legacy".to_owned(),
        frontier_cas_count: 0,
        frontier_final_guard_required: true,
        semantic_fold_attempt_state: "not_evaluated".to_owned(),
        semantic_fold_fallback_reason: None,
        semantic_fold_provider_call_count: 0,
        semantic_fold_evaluation: zen_agent_domain::SemanticFoldEvaluation::NotEvaluated,
        provider_window_clamped: assembly_plan.provider_window_clamped,
        unsafe_provider_window_override: assembly_plan.unsafe_provider_window_override,
        memory_count,
        working_memory_state: String::new(),
        working_memory_selected_count: None,
        working_memory_rendered_chars: None,
        working_memory_note: None,
        profile_fact_count,
        skill_block_count,
        replay_event_count,
        used_compressed_projection,
        projection_through_sequence_no,
        checkpoint_source_range,
        profile_context_state: String::new(),
        recovery_note,
        tool_rule_projection_state: String::new(),
        tool_rule_projection_count: 0,
        tool_rule_projection_rendered_chars: 0,
        tool_rule_projection_truncated: false,
        tool_rule_projection_note: String::new(),
        pressure_controller_decision: strongest_pressure_controller_decision(
            &composed.pressure_controller_decision,
            &classify_pressure_state_with_policy(
                assembly_plan.estimated_used_units,
                assembly_plan.effective_max_context_units,
                pressure_policy,
            ),
            assembly_plan.estimated_used_units,
            assembly_plan.effective_max_context_units,
        ),
        deterministic_compaction_attempted: composed.deterministic_compaction_attempted,
        dropped_sections: assembly_plan.dropped_sections.clone(),
        memory_recall_summary: None,
        memory_recall_citations: Vec::new(),
        memory_recall_adapter_path: None,
        memory_recall_candidate_count: None,
        memory_recall_scored_count: None,
        memory_recall_post_min_score_count: None,
        memory_recall_selected_count: None,
        memory_recall_zero_match_bucket: None,
        memory_recall_degraded_reason: None,
        memory_recall_top_result_breakdown: None,
        memory_recall_vector_readiness_state: None,
        memory_recall_vector_policy_state: None,
        memory_recall_vector_degraded_reason: None,
        memory_recall_vector_candidate_count: None,
        memory_recall_hybrid_selected_count: None,
        memory_recall_index_state: None,
        reduction_outcome: zen_agent_domain::ReductionOutcome::NoOp
            .canonical_name()
            .to_owned(),
        reduction_stage: "shadow".to_owned(),
        reduction_bytes_freed: 0,
        reduction_invocation: zen_agent_domain::ReductionInvocation::SubmitPrompt
            .canonical_name()
            .to_owned(),
        effective_units_before: None,
        effective_units_after: None,
        reduction_apply_mode: zen_agent_domain::ReductionApplyMode::NoApply
            .canonical_name()
            .to_owned(),
        reduction_apply_degraded_reason: None,
        reduction_applied_stages: Vec::new(),
        reduction_skipped_stages: Vec::new(),
        reduction_degraded_reasons: Vec::new(),
        reduction_stage_remeasure_count: 0,
        applied_reduction: Default::default(),
        reduction_final_estimated_input_units: None,
    }
}

fn merge_context_policy(
    configured_policy: &ContextBudgetPolicy,
    resolved_policy: &ContextBudgetPolicy,
) -> ContextBudgetPolicy {
    let mut policy = configured_policy.clone();
    policy.max_context_units = resolved_policy.max_context_units;
    policy
}

fn context_section_plan_from_snapshot(snapshot: PromptSectionSnapshot) -> ContextSectionPlan {
    ContextSectionPlan {
        kind: snapshot.kind,
        evidence_class: snapshot.evidence_class,
        priority: context_section_priority_from_str(&snapshot.priority),
        budget_source: context_section_budget_source_from_str(&snapshot.budget_source),
        budget_rendered_bytes: snapshot.budget_rendered_bytes,
        rendered_bytes: snapshot.rendered_bytes,
        state: context_section_plan_state_from_str(&snapshot.state),
        reason_code: snapshot.reason_code,
    }
}

fn context_section_priority_from_str(value: &str) -> ContextSectionPriority {
    match value {
        "critical" => ContextSectionPriority::Critical,
        "high" => ContextSectionPriority::High,
        "medium" => ContextSectionPriority::Medium,
        "low" => ContextSectionPriority::Low,
        _ => ContextSectionPriority::Low,
    }
}

fn context_section_budget_source_from_str(value: &str) -> ContextSectionBudgetSource {
    match value {
        "critical_uncapped" => ContextSectionBudgetSource::CriticalUncapped,
        "flat_policy" => ContextSectionBudgetSource::FlatPolicy,
        "section_budget" => ContextSectionBudgetSource::SectionBudget,
        "release_default" => ContextSectionBudgetSource::ReleaseDefault,
        _ => ContextSectionBudgetSource::ReleaseDefault,
    }
}

fn context_section_plan_state_from_str(value: &str) -> ContextSectionPlanState {
    match value {
        "selected" => ContextSectionPlanState::Selected,
        "truncated" => ContextSectionPlanState::Truncated,
        "dropped" => ContextSectionPlanState::Dropped,
        _ => ContextSectionPlanState::Selected,
    }
}

fn estimate_context_units(messages: &[ModelMessage]) -> u32 {
    messages
        .iter()
        .map(|message| message.content.chars().count().div_ceil(4) as u32)
        .sum()
}

pub fn resolve_llm_compaction_pressure_state(
    prompt_context: &SessionPromptContext,
    runtime_events: &[RuntimeEventRecord],
    policy: &ContextBudgetPolicy,
) -> String {
    let max_context_units = policy
        .max_context_units
        .unwrap_or(M3_DEFAULT_MAX_CONTEXT_UNITS);
    let estimated_state = classify_pressure_state_with_policy(
        estimate_session_prompt_context_units(prompt_context),
        max_context_units,
        policy,
    );
    let Some(signal_state) =
        latest_context_signal_payload(runtime_events).map(|payload| payload.pressure_state)
    else {
        return estimated_state;
    };
    if pressure_state_rank(&signal_state) >= pressure_state_rank(&estimated_state) {
        signal_state
    } else {
        estimated_state
    }
}

pub fn llm_compaction_pressure_gate_allows(current_state: &str, min_state: &str) -> bool {
    pressure_state_rank(current_state) >= pressure_state_rank(min_state)
}

fn latest_context_signal_payload(
    events: &[RuntimeEventRecord],
) -> Option<ContextSignalEmittedPayload> {
    events
        .iter()
        .rev()
        .find(|event| event.event_kind == RuntimeEventKind::ContextSignalEmitted)
        .and_then(|event| {
            serde_json::from_str::<ContextSignalEmittedPayload>(&event.payload_json).ok()
        })
}

fn estimate_session_prompt_context_units(prompt_context: &SessionPromptContext) -> u32 {
    let mut char_count = 0usize;
    if let Some(block) = &prompt_context.compressed_block {
        char_count += block.chars().count();
    }
    if let Some(block) = &prompt_context.checkpoint_block {
        char_count += block.chars().count();
    }
    for event in &prompt_context.replay_events {
        match event.event_kind {
            RuntimeEventKind::UserPromptSubmitted => {
                if let Ok(payload) =
                    serde_json::from_str::<UserPromptSubmittedPayload>(&event.payload_json)
                {
                    char_count += payload.prompt_text.chars().count();
                }
            }
            RuntimeEventKind::AssistantTurnCompleted => {
                if let Ok(payload) =
                    serde_json::from_str::<AssistantTurnCompletedPayload>(&event.payload_json)
                {
                    char_count += payload.assistant_text.chars().count();
                }
            }
            RuntimeEventKind::ToolCallCompleted => {
                if let Ok(payload) =
                    serde_json::from_str::<ToolCallCompletedPayload>(&event.payload_json)
                {
                    char_count += payload.output_json.chars().count();
                }
            }
            _ => {}
        }
    }
    char_count.div_ceil(4) as u32
}

fn pressure_state_rank(value: &str) -> u8 {
    match value.to_ascii_lowercase().as_str() {
        "retry_over_budget" => 3,
        "critical" => 2,
        "warn" => 1,
        _ => 0,
    }
}

fn classify_pressure_state_with_policy(
    used_context_units: u32,
    max_context_units: u32,
    policy: &ContextBudgetPolicy,
) -> String {
    classify_pressure_state(
        used_context_units,
        max_context_units,
        policy.warn_context_percent,
        policy.critical_context_percent,
    )
}

fn classify_pressure_state(
    used_context_units: u32,
    max_context_units: u32,
    warn: u8,
    critical: u8,
) -> String {
    let percent = if max_context_units == 0 {
        0
    } else {
        used_context_units.saturating_mul(100) / max_context_units
    };
    if percent >= u32::from(critical) {
        "CRITICAL".to_owned()
    } else if percent >= u32::from(warn) {
        "WARN".to_owned()
    } else {
        "OK".to_owned()
    }
}

fn strongest_pressure_controller_decision(
    current_decision: &str,
    final_pressure_state: &str,
    used_context_units: u32,
    max_context_units: u32,
) -> String {
    let final_decision = if used_context_units > max_context_units {
        "critical"
    } else {
        match final_pressure_state.to_ascii_lowercase().as_str() {
            "retry_over_budget" => "retry_over_budget",
            "critical" => "critical",
            "warn" => "warn",
            _ => "normal",
        }
    };
    if pressure_decision_rank(final_decision) > pressure_decision_rank(current_decision) {
        final_decision.to_owned()
    } else {
        current_decision.to_owned()
    }
}

fn pressure_decision_rank(decision: &str) -> u8 {
    match decision.to_ascii_lowercase().as_str() {
        "retry_over_budget" => 3,
        "critical" => 2,
        "warn" => 1,
        _ => 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn llm_compaction_pressure_gate_uses_actual_pressure_state() {
        assert!(!llm_compaction_pressure_gate_allows("OK", "WARN"));
        assert!(llm_compaction_pressure_gate_allows("WARN", "WARN"));
        assert!(!llm_compaction_pressure_gate_allows("WARN", "CRITICAL"));
        assert!(llm_compaction_pressure_gate_allows("CRITICAL", "CRITICAL"));
    }
}
