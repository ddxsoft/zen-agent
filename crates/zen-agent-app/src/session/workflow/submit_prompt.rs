use anyhow::Result;
use zen_agent_domain::{
    AssistantTurnCompletedPayload, MemoryEvidenceChunk, MemoryRecord, ModelMessage, ProfileFact,
    RuntimeEventKind, RuntimeEventRecord, SkillContextBlock, ToolCallCompletedPayload,
    UserPromptSubmittedPayload,
};

use crate::{
    channel::snapshot::ChannelPromptEvidenceSnapshot,
    memory::workflow::retrieval::{render_memory_context, render_memory_evidence_summary},
    session::workflow::skill_context::{
        render_available_skill_index, render_skill_context, SkillIndexEntry,
    },
};

const M3_DEFAULT_MAX_CONTEXT_UNITS: u32 = 8_000;
const M3_WARN_CONTEXT_PERCENT: u32 = 70;
const M3_CRITICAL_CONTEXT_PERCENT: u32 = 90;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PromptAssemblyTrace {
    pub used_context_units: u32,
    pub max_context_units: u32,
    pub pressure_state: String,
    pub pressure_source: String,
    pub calibration_source: String,
    pub calibration_note: Option<String>,
    pub degraded_reason: Option<String>,
    pub memory_count: usize,
    pub profile_fact_count: usize,
    pub skill_block_count: usize,
    pub replay_event_count: usize,
    pub used_compressed_projection: bool,
    pub projection_through_sequence_no: Option<i64>,
    pub profile_context_state: String,
    pub recovery_note: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PromptPressureInput {
    pub provider_max_context_units: Option<u32>,
    pub latest_usage_total_tokens: Option<u32>,
    pub latest_usage_summary: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CompressionPromptContext<'a> {
    pub compressed_context: Option<&'a str>,
    pub checkpoint_block: Option<&'a str>,
    pub checkpoint_layer: Option<&'a str>,
    pub checkpoint_source_range: Option<(i64, i64)>,
}

impl<'a> CompressionPromptContext<'a> {
    pub fn compressed_only(compressed_context: Option<&'a str>) -> Self {
        Self {
            compressed_context,
            checkpoint_block: None,
            checkpoint_layer: None,
            checkpoint_source_range: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecoveryPromptInputs<'a> {
    pub projection_source: &'a str,
    pub projection_through_sequence_no: Option<i64>,
    pub source_first_sequence_no: Option<i64>,
    pub source_last_sequence_no: Option<i64>,
    pub compression_reason: Option<&'a str>,
    pub memory_count: usize,
    pub skill_block_count: usize,
    pub replay_event_count: usize,
}

pub fn render_channel_prompt_evidence(evidence: Option<&ChannelPromptEvidenceSnapshot>) -> String {
    let Some(evidence) = evidence else {
        return String::new();
    };

    let mut lines = vec![
        "CHANNEL SOURCE EVIDENCE".to_owned(),
        format!(
            "- adapter={} kind={} risk={}",
            evidence.adapter_id, evidence.channel_kind, evidence.risk_class
        ),
        format!(
            "- message={} thread={} user={}",
            evidence.external_message_id, evidence.external_thread_id, evidence.external_user_id
        ),
        format!(
            "- binding_state={} identity_binding={} thread_binding={}",
            evidence.binding_state,
            evidence.identity_binding_id.as_deref().unwrap_or(""),
            evidence.thread_binding_id.as_deref().unwrap_or("")
        ),
        format!(
            "- ingress_diagnostic={} source_ingress_event={}",
            evidence.ingress_diagnostic_id.as_deref().unwrap_or(""),
            evidence.source_ingress_event_id.as_deref().unwrap_or("")
        ),
    ];
    if let Some(reason) = evidence.attachment_skipped_reason.as_deref() {
        lines.push(format!("- attachment_skipped={reason}"));
    }
    format!("\n\n{}", lines.join("\n"))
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
    let (mut messages, mut trace) = assemble_replay_messages_with_trace(
        workspace_id,
        memories,
        memory_evidence_chunks,
        profile_facts,
        skill_blocks,
        skill_index,
        channel_evidence,
        compression_context,
        replay_events,
        used_compressed_projection,
        projection_through_sequence_no,
        source_first_sequence_no,
        source_last_sequence_no,
        compression_reason,
        memories.len(),
        skill_blocks.len(),
        replay_events.len(),
        recovery_note,
    )?;
    messages.push(ModelMessage::user(new_prompt));
    trace.used_context_units = estimate_context_units(&messages);
    trace.pressure_state =
        classify_pressure_state(trace.used_context_units, trace.max_context_units);
    Ok((messages, trace))
}

pub fn apply_prompt_pressure_input(
    trace: &mut PromptAssemblyTrace,
    pressure_input: PromptPressureInput,
) {
    trace.max_context_units = pressure_input
        .provider_max_context_units
        .unwrap_or(M3_DEFAULT_MAX_CONTEXT_UNITS);
    trace.pressure_source = if pressure_input.provider_max_context_units.is_some() {
        "estimate_provider_metadata".to_owned()
    } else {
        "heuristic".to_owned()
    };
    trace.calibration_source = if pressure_input.latest_usage_total_tokens.is_some() {
        "latest_provider_usage".to_owned()
    } else {
        "none".to_owned()
    };
    trace.calibration_note = pressure_input
        .latest_usage_summary
        .map(|summary| format!("latest_provider_usage {summary}"));
    trace.degraded_reason = pressure_input
        .provider_max_context_units
        .is_none()
        .then(|| "missing_provider_max_context_units".to_owned());
    trace.pressure_state =
        classify_pressure_state(trace.used_context_units, trace.max_context_units);
}

pub fn build_prompt_pressure_trace_for_messages(
    messages: &[ModelMessage],
    pressure_input: PromptPressureInput,
) -> PromptAssemblyTrace {
    let used_context_units = estimate_context_units(messages);
    let mut trace = PromptAssemblyTrace {
        used_context_units,
        max_context_units: M3_DEFAULT_MAX_CONTEXT_UNITS,
        pressure_state: classify_pressure_state(used_context_units, M3_DEFAULT_MAX_CONTEXT_UNITS),
        pressure_source: "heuristic".to_owned(),
        calibration_source: "none".to_owned(),
        calibration_note: None,
        degraded_reason: None,
        memory_count: 0,
        profile_fact_count: 0,
        skill_block_count: 0,
        replay_event_count: 0,
        used_compressed_projection: false,
        projection_through_sequence_no: None,
        profile_context_state: String::new(),
        recovery_note: "tool_loop_recheck".to_owned(),
    };
    apply_prompt_pressure_input(&mut trace, pressure_input);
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
    memory_count: usize,
    skill_block_count: usize,
    replay_event_count: usize,
    recovery_note: String,
) -> Result<(Vec<ModelMessage>, PromptAssemblyTrace)> {
    let mut system = format!("You are zen-agent operating in workspace `{workspace_id}`.");
    system.push_str(&render_memory_context(memories));
    system.push_str(&render_profile_context(profile_facts));
    system.push_str(&render_skill_context(skill_blocks));
    system.push_str(&render_available_skill_index(skill_index));
    system.push_str(&render_channel_prompt_evidence(channel_evidence));
    system.push_str(&render_memory_evidence_summary(memory_evidence_chunks));
    if let Some(block) = compression_context.compressed_context {
        system.push_str("\n\n");
        system.push_str(block);
    }
    system.push_str(&render_checkpoint_context(compression_context));
    system.push_str(&render_self_improvement_policy());
    system.push_str(&render_recovery_inputs(&RecoveryPromptInputs {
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
    }));

    let mut messages = vec![ModelMessage::system(system)];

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
            | RuntimeEventKind::SkillContextSkipped => {}
            RuntimeEventKind::ToolCallCompleted => {
                let payload: ToolCallCompletedPayload = serde_json::from_str(&event.payload_json)?;
                messages.push(ModelMessage::tool(
                    payload.tool_call_id,
                    None,
                    payload.output_json,
                ));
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
            | RuntimeEventKind::ProviderCostEstimated
            | RuntimeEventKind::TaskStateChanged
            | RuntimeEventKind::ContextSignalEmitted
            | RuntimeEventKind::ProviderErrorClassified
            | RuntimeEventKind::ReactiveRetryAttemptRecorded => {}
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
    Ok((
        messages,
        PromptAssemblyTrace {
            used_context_units,
            max_context_units: M3_DEFAULT_MAX_CONTEXT_UNITS,
            pressure_state: classify_pressure_state(
                used_context_units,
                M3_DEFAULT_MAX_CONTEXT_UNITS,
            ),
            pressure_source: "heuristic".to_owned(),
            calibration_source: "none".to_owned(),
            calibration_note: None,
            degraded_reason: None,
            memory_count,
            profile_fact_count: profile_facts.len(),
            skill_block_count,
            replay_event_count,
            used_compressed_projection,
            projection_through_sequence_no,
            profile_context_state: String::new(),
            recovery_note,
        },
    ))
}

fn render_checkpoint_context(context: CompressionPromptContext<'_>) -> String {
    let Some(block) = context.checkpoint_block else {
        return String::new();
    };

    let mut rendered = "COMPRESSION CHECKPOINT CONTEXT\n".to_owned();
    if let Some(layer) = context.checkpoint_layer {
        rendered.push_str(&format!("- layer={layer}\n"));
    }
    if let Some((first, last)) = context.checkpoint_source_range {
        rendered.push_str(&format!("- source_range={first}..{last}\n"));
    }
    rendered.push_str(block);
    format!("\n\n{}", bounded_prompt_block(rendered, 2 * 1024))
}

fn render_profile_context(profile_facts: &[ProfileFact]) -> String {
    if profile_facts.is_empty() {
        return String::new();
    }

    let lines = profile_facts
        .iter()
        .map(|fact| {
            format!(
                "- [{}:{} confidence={}] {}",
                fact.kind.as_str(),
                fact.profile_key,
                fact.confidence,
                fact.value
            )
        })
        .collect::<Vec<_>>()
        .join("\n");
    format!("\n\nACTIVE PROFILE FACTS\n{lines}")
}

fn bounded_prompt_block(block: String, max_bytes: usize) -> String {
    if block.len() <= max_bytes {
        return block;
    }

    let mut end = max_bytes;
    while !block.is_char_boundary(end) {
        end -= 1;
    }
    block[..end].to_owned()
}

fn render_self_improvement_policy() -> String {
    "\n\nSELF-IMPROVEMENT POLICY\n\
     - You may propose learning intents when durable user preferences, project constraints, reusable workflows, approval patterns, or stable task conclusions appear.\n\
     - Allowed intent kinds: MEMORY_NOTE, PROFILE_FACT_UPDATE, SKILL_CANDIDATE, GOAL_LEARNING_SUMMARY, SCHEDULE_LEARNING_FEEDBACK, MEMORY_EVIDENCE_CHUNK.\n\
     - A learning intent must include proposed content, confidence 0-100, risk label LOW/MEDIUM/HIGH, and source rationale.\n\
     - Do not write profile facts, skills, schedules, files, or databases directly.\n\
     - Do not activate skills, create recurring schedules, execute tools, send channel messages, or bypass operator review.\n\
     - High-risk, low-confidence, prompt-guard-review, or weak-evidence intents require review.\n"
        .to_owned()
}

fn render_recovery_inputs(inputs: &RecoveryPromptInputs<'_>) -> String {
    match (
        inputs.projection_through_sequence_no,
        inputs.source_first_sequence_no,
        inputs.source_last_sequence_no,
        inputs.compression_reason,
    ) {
        (Some(through), Some(first), Some(last), Some(reason)) => format!(
            "\n\nRECOVERY INPUTS\n- projection={} through={} source_range={}..{} reason={}\n- memory_blocks={}\n- skill_blocks={}\n- replay_events={}\n",
            inputs.projection_source,
            through,
            first,
            last,
            reason,
            inputs.memory_count,
            inputs.skill_block_count,
            inputs.replay_event_count
        ),
        (Some(through), _, _, _) => format!(
            "\n\nRECOVERY INPUTS\n- projection={} through={}\n- memory_blocks={}\n- skill_blocks={}\n- replay_events={}\n",
            inputs.projection_source,
            through,
            inputs.memory_count,
            inputs.skill_block_count,
            inputs.replay_event_count
        ),
        _ => format!(
            "\n\nRECOVERY INPUTS\n- projection={}\n- memory_blocks={}\n- skill_blocks={}\n- replay_events={}\n",
            inputs.projection_source,
            inputs.memory_count,
            inputs.skill_block_count,
            inputs.replay_event_count
        ),
    }
}

fn estimate_context_units(messages: &[ModelMessage]) -> u32 {
    messages
        .iter()
        .map(|message| ((message.content.chars().count() + 3) / 4) as u32)
        .sum()
}

fn classify_pressure_state(used_context_units: u32, max_context_units: u32) -> String {
    let percent = if max_context_units == 0 {
        0
    } else {
        used_context_units.saturating_mul(100) / max_context_units
    };
    if percent >= M3_CRITICAL_CONTEXT_PERCENT {
        "CRITICAL".to_owned()
    } else if percent >= M3_WARN_CONTEXT_PERCENT {
        "WARN".to_owned()
    } else {
        "OK".to_owned()
    }
}
