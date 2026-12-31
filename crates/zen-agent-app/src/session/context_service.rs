use anyhow::Result;
use zen_agent_domain::{
    ContextBudgetPolicy, MemoryEvidenceChunk, MemoryFailureCategory, MemoryRecord, ModelMessage,
    ProfileFact, RuntimeEventRecord, SkillContextBlock,
};

use crate::{
    app::services::knowledge::KnowledgePromptOutcome,
    channel::snapshot::ChannelPromptEvidenceSnapshot,
    session::context_planning::candidate::ContextPlanningSeed,
    session::workflow::{
        prompt_sections::PromptSectionSnapshot,
        replay::SessionPromptContext,
        skill_context::SkillIndexEntry,
        submit_prompt::{
            assemble_turn_messages_with_trace_and_sections, CompressionPromptContext,
            PromptAssemblyTrace, PromptPressureInput,
        },
    },
};

#[allow(dead_code)]
#[derive(Debug, Clone)]
pub struct PromptContextSnapshot {
    pub workspace_id: String,
    pub session_prompt_context: SessionPromptContext,
    pub(crate) memories: Vec<MemoryRecord>,
    pub(crate) knowledge: KnowledgePromptOutcome,
    pub(crate) working_memories: Vec<MemoryRecord>,
    pub working_memory_state: String,
    pub working_memory_selected_count: Option<u32>,
    pub working_memory_rendered_chars: Option<u32>,
    pub working_memory_note: Option<String>,
    pub(crate) tool_rule_memories: Vec<MemoryRecord>,
    pub tool_rule_projection_state: String,
    pub tool_rule_projection_count: u32,
    pub tool_rule_projection_rendered_chars: u32,
    pub tool_rule_projection_truncated: bool,
    pub tool_rule_projection_note: String,
    pub memory_recall_state: String,
    pub memory_recall_error: Option<MemoryFailureCategory>,
    pub memory_recall_note: String,
    pub memory_recall_summary: Option<String>,
    pub memory_recall_citations: Vec<zen_agent_domain::MemoryRecallCitationPayload>,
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
    pub(crate) profile_facts: Vec<ProfileFact>,
    pub profile_context_state: String,
    pub profile_context_note: String,
    pub(crate) memory_evidence_chunks: Vec<MemoryEvidenceChunk>,
    pub(crate) skill_blocks: Vec<SkillContextBlock>,
    pub(crate) skill_index: Vec<SkillIndexEntry>,
    pub(crate) replay_events: Vec<RuntimeEventRecord>,
    pub(crate) channel_evidence: Option<ChannelPromptEvidenceSnapshot>,
    pub messages: Vec<ModelMessage>,
    pub prompt_trace: PromptAssemblyTrace,
    pub prompt_sections: Vec<PromptSectionSnapshot>,
    pub context_policy_source: String,
    pub provider_window_clamped: bool,
    pub unsafe_provider_window_override: bool,
    pub recovery_note: String,
    pub(crate) context_planning_seed: ContextPlanningSeed,
}

impl PromptContextSnapshot {
    pub(crate) fn skill_section_was_selected(&self) -> bool {
        self.prompt_sections
            .iter()
            .find(|section| section.kind == "skill")
            .is_none_or(|section| {
                section.state == "selected"
                    || (section.state == "truncated" && section.rendered_bytes > 0)
            })
    }

    #[doc(hidden)]
    pub fn context_planning_candidates_for_test(&self) -> &[zen_agent_domain::ContextCandidate] {
        &self.context_planning_seed.candidates
    }

    #[doc(hidden)]
    pub fn context_planning_rollout_for_test(
        &self,
    ) -> (&'static str, bool, bool, Option<&'static str>) {
        (
            self.context_planning_seed.mode.canonical_name(),
            self.context_planning_seed.shadow_enabled,
            self.context_planning_seed.pipeline_enabled,
            self.context_planning_seed
                .normalization_reason
                .map(|reason| reason.canonical_name()),
        )
    }
}

pub(crate) struct PromptContextBuildInput<'a> {
    pub recall_evidence: Option<zen_agent_domain::RecallEvidence>,
    pub workspace_id: &'a str,
    pub working_directory: &'a std::path::Path,
    pub prompt_context: SessionPromptContext,
    pub memories: Vec<MemoryRecord>,
    pub knowledge: KnowledgePromptOutcome,
    pub working_memories: Vec<MemoryRecord>,
    pub working_memory_state: String,
    pub working_memory_selected_count: Option<u32>,
    pub working_memory_rendered_chars: Option<u32>,
    pub working_memory_note: Option<String>,
    pub tool_rule_memories: Vec<MemoryRecord>,
    pub tool_rule_projection_state: String,
    pub tool_rule_projection_count: u32,
    pub tool_rule_projection_rendered_chars: u32,
    pub tool_rule_projection_truncated: bool,
    pub tool_rule_projection_note: String,
    pub memory_recall_state: String,
    pub memory_recall_error: Option<MemoryFailureCategory>,
    pub memory_recall_note: String,
    pub memory_recall_summary: Option<String>,
    pub memory_recall_citations: Vec<zen_agent_domain::MemoryRecallCitationPayload>,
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
    pub profile_facts: Vec<ProfileFact>,
    pub profile_context_state: String,
    pub profile_context_note: String,
    pub context_budget_policy: ContextBudgetPolicy,
    pub memory_evidence_chunks: Vec<MemoryEvidenceChunk>,
    pub skill_blocks: Vec<SkillContextBlock>,
    pub skill_index: Vec<SkillIndexEntry>,
    pub channel_evidence: Option<ChannelPromptEvidenceSnapshot>,
    pub replay_events: Vec<RuntimeEventRecord>,
    pub tool_history: crate::session::workflow::tool_history::ToolHistory,
    pub prompt_text: &'a str,
    pub recovery_note: String,
    pub pressure_input: PromptPressureInput,
}

pub(crate) fn build_prompt_context_snapshot(
    input: PromptContextBuildInput<'_>,
) -> Result<PromptContextSnapshot> {
    let channel_evidence = input.channel_evidence;
    let replay_events = input.replay_events;
    let prompt_context = input.prompt_context;
    let frontier_policy = prompt_context.frontier_policy;
    let recovery_note = input.recovery_note;
    let (messages, mut prompt_trace, prompt_sections, context_planning_seed) =
        assemble_turn_messages_with_trace_and_sections(
            input.workspace_id,
            input.working_directory,
            &input.tool_rule_memories,
            &input.working_memories,
            &input.memories,
            &input.knowledge.projection.rendered,
            &input.memory_evidence_chunks,
            &input.profile_facts,
            &input.skill_blocks,
            &input.skill_index,
            channel_evidence.as_ref(),
            CompressionPromptContext {
                compressed_context: prompt_context.compressed_block.as_deref(),
                checkpoint_block: prompt_context.checkpoint_block.as_deref(),
                checkpoint_layer: prompt_context.checkpoint_layer.as_deref(),
                checkpoint_source_range: prompt_context.checkpoint_source_range,
            },
            &replay_events,
            input.tool_history,
            input.prompt_text,
            prompt_context.compressed_block.is_some(),
            prompt_context.through_sequence_no,
            prompt_context.source_first_sequence_no,
            prompt_context.source_last_sequence_no,
            prompt_context.compression_reason.as_deref(),
            &input.context_budget_policy,
            input.pressure_input,
            recovery_note.clone(),
        )?;
    if let Some(policy) = frontier_policy {
        prompt_trace.frontier_configured_mode = policy.configured_mode.as_str().to_owned();
        prompt_trace.frontier_effective_mode = policy.effective_mode.as_str().to_owned();
        prompt_trace.frontier_policy_source = policy.source.as_str().to_owned();
        prompt_trace.frontier_resolution_reason = policy.reason.as_str().to_owned();
        prompt_trace.frontier_selection = match policy.effective_mode {
            zen_agent_domain::FrontierRuntimeMode::Legacy => "legacy",
            zen_agent_domain::FrontierRuntimeMode::Shadow => "shadow",
            zen_agent_domain::FrontierRuntimeMode::Bounded => "pre_frontier",
        }
        .to_owned();
        prompt_trace.frontier_final_guard_required = policy.mandatory_final_guard_enabled;
    }
    prompt_trace.profile_context_state = input.profile_context_state.to_ascii_uppercase();
    prompt_trace.working_memory_state = input.working_memory_state.clone();
    prompt_trace.working_memory_selected_count = input.working_memory_selected_count;
    prompt_trace.working_memory_rendered_chars = input.working_memory_rendered_chars;
    prompt_trace.working_memory_note = input.working_memory_note.clone();
    prompt_trace.tool_rule_projection_state = input.tool_rule_projection_state.clone();
    prompt_trace.tool_rule_projection_count = input.tool_rule_projection_count;
    prompt_trace.tool_rule_projection_rendered_chars = input.tool_rule_projection_rendered_chars;
    prompt_trace.tool_rule_projection_truncated = input.tool_rule_projection_truncated;
    prompt_trace.tool_rule_projection_note = input.tool_rule_projection_note.clone();
    prompt_trace.recall_evidence = input.recall_evidence.clone();
    prompt_trace.memory_recall_summary = input.memory_recall_summary.clone();
    prompt_trace.memory_recall_citations = input.memory_recall_citations.clone();
    prompt_trace.memory_recall_adapter_path = input.memory_recall_adapter_path.clone();
    prompt_trace.memory_recall_candidate_count = input.memory_recall_candidate_count;
    prompt_trace.memory_recall_scored_count = input.memory_recall_scored_count;
    prompt_trace.memory_recall_post_min_score_count = input.memory_recall_post_min_score_count;
    prompt_trace.memory_recall_selected_count = input.memory_recall_selected_count;
    prompt_trace.memory_recall_zero_match_bucket = input.memory_recall_zero_match_bucket.clone();
    prompt_trace.memory_recall_degraded_reason = input.memory_recall_degraded_reason.clone();
    prompt_trace.memory_recall_top_result_breakdown =
        input.memory_recall_top_result_breakdown.clone();
    prompt_trace.memory_recall_vector_readiness_state =
        input.memory_recall_vector_readiness_state.clone();
    prompt_trace.memory_recall_vector_policy_state =
        input.memory_recall_vector_policy_state.clone();
    prompt_trace.memory_recall_vector_degraded_reason =
        input.memory_recall_vector_degraded_reason.clone();
    prompt_trace.memory_recall_vector_candidate_count = input.memory_recall_vector_candidate_count;
    prompt_trace.memory_recall_hybrid_selected_count = input.memory_recall_hybrid_selected_count;
    prompt_trace.memory_recall_index_state = input.memory_recall_index_state.clone();

    Ok(PromptContextSnapshot {
        workspace_id: input.workspace_id.to_owned(),
        session_prompt_context: prompt_context,
        memories: input.memories,
        knowledge: input.knowledge,
        working_memories: input.working_memories,
        working_memory_state: input.working_memory_state,
        working_memory_selected_count: input.working_memory_selected_count,
        working_memory_rendered_chars: input.working_memory_rendered_chars,
        working_memory_note: input.working_memory_note,
        tool_rule_memories: input.tool_rule_memories,
        tool_rule_projection_state: input.tool_rule_projection_state,
        tool_rule_projection_count: input.tool_rule_projection_count,
        tool_rule_projection_rendered_chars: input.tool_rule_projection_rendered_chars,
        tool_rule_projection_truncated: input.tool_rule_projection_truncated,
        tool_rule_projection_note: input.tool_rule_projection_note,
        memory_recall_state: input.memory_recall_state,
        memory_recall_error: input.memory_recall_error,
        memory_recall_note: input.memory_recall_note,
        memory_recall_summary: input.memory_recall_summary,
        memory_recall_citations: input.memory_recall_citations,
        memory_recall_adapter_path: input.memory_recall_adapter_path,
        memory_recall_candidate_count: input.memory_recall_candidate_count,
        memory_recall_scored_count: input.memory_recall_scored_count,
        memory_recall_post_min_score_count: input.memory_recall_post_min_score_count,
        memory_recall_selected_count: input.memory_recall_selected_count,
        memory_recall_zero_match_bucket: input.memory_recall_zero_match_bucket,
        memory_recall_degraded_reason: input.memory_recall_degraded_reason,
        memory_recall_top_result_breakdown: input.memory_recall_top_result_breakdown,
        memory_recall_vector_readiness_state: input.memory_recall_vector_readiness_state,
        memory_recall_vector_policy_state: input.memory_recall_vector_policy_state,
        memory_recall_vector_degraded_reason: input.memory_recall_vector_degraded_reason,
        memory_recall_vector_candidate_count: input.memory_recall_vector_candidate_count,
        memory_recall_hybrid_selected_count: input.memory_recall_hybrid_selected_count,
        memory_recall_index_state: input.memory_recall_index_state,
        profile_facts: input.profile_facts,
        profile_context_state: input.profile_context_state,
        profile_context_note: input.profile_context_note,
        memory_evidence_chunks: input.memory_evidence_chunks,
        skill_blocks: input.skill_blocks,
        skill_index: input.skill_index,
        replay_events,
        channel_evidence,
        messages,
        context_policy_source: prompt_trace.context_policy_source.clone(),
        provider_window_clamped: prompt_trace.provider_window_clamped,
        unsafe_provider_window_override: prompt_trace.unsafe_provider_window_override,
        prompt_trace,
        prompt_sections,
        recovery_note,
        context_planning_seed,
    })
}
