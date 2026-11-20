use zen_agent_domain::{
    ContextBudgetPolicy, ContextOrigin, ContextSectionBudgetSource, ContextSectionPlanState,
    ContextSectionPriority, MemoryEvidenceChunk, MemoryRecord, ProfileFact, SkillContextBlock,
};

use crate::{
    channel::snapshot::ChannelPromptEvidenceSnapshot,
    memory::workflow::retrieval::{render_memory_context, render_memory_evidence_summary},
    session::workflow::context_pressure::{
        ContextPressureController, ContextPressureControllerInput, ContextPressureDecisionKind,
    },
    session::workflow::{
        prompt_sanitization::sanitize_prompt_text,
        skill_context::{render_available_skill_index, render_skill_context, SkillIndexEntry},
    },
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum PromptSectionKind {
    Workspace,
    ToolRules,
    Memory,
    Knowledge,
    Profile,
    Skill,
    SkillIndex,
    ChannelEvidence,
    MemoryEvidence,
    Compression,
    Checkpoint,
    SelfImprovementPolicy,
    Recovery,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PromptSectionEvidenceClass {
    Instruction,
    SourceRecord,
    PromptProjection,
    AuditEvidence,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PromptSection {
    pub kind: PromptSectionKind,
    pub evidence_class: PromptSectionEvidenceClass,
    pub content: String,
    pub origin: ContextOrigin,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PromptSectionSnapshot {
    pub kind: String,
    pub evidence_class: String,
    pub rendered_bytes: usize,
    pub priority: String,
    pub budget_source: String,
    pub budget_rendered_bytes: Option<usize>,
    pub state: String,
    pub reason_code: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ComposedPromptSections {
    pub system_message: String,
    pub snapshots: Vec<PromptSectionSnapshot>,
    pub dropped_sections: Vec<zen_agent_domain::ContextDropReason>,
    pub pressure_controller_decision: String,
    pub deterministic_compaction_attempted: bool,
    pub rendered_sections: Vec<PromptSection>,
}

pub(crate) struct PromptSourceSectionBuildInput<'a> {
    pub workspace_id: &'a str,
    pub working_directory: &'a std::path::Path,
    pub tool_rule_memories: &'a [MemoryRecord],
    pub working_memories: &'a [MemoryRecord],
    pub memories: &'a [MemoryRecord],
    pub knowledge_context: &'a str,
    pub memory_evidence_chunks: &'a [MemoryEvidenceChunk],
    pub profile_facts: &'a [ProfileFact],
    pub skill_blocks: &'a [SkillContextBlock],
    pub skill_index: &'a [SkillIndexEntry],
    pub channel_evidence: Option<&'a ChannelPromptEvidenceSnapshot>,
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

pub(crate) fn compose_prompt_sections(sections: Vec<PromptSection>) -> String {
    compose_prompt_sections_with_metadata(sections).system_message
}

pub(crate) fn compose_prompt_sections_with_policy(
    sections: Vec<PromptSection>,
    policy: &ContextBudgetPolicy,
    max_context_units: u32,
    used_context_units: u32,
    pressure_state: &str,
) -> ComposedPromptSections {
    let sections = normalize_prompt_sections(sections);
    let output = ContextPressureController.apply(ContextPressureControllerInput {
        max_context_units,
        used_context_units,
        pressure_state: pressure_state.to_owned(),
        context_budget_policy: policy.clone(),
        sections,
    });
    compose_from_pressure_output(output)
}

pub(crate) fn compose_prompt_sections_with_metadata(
    sections: Vec<PromptSection>,
) -> ComposedPromptSections {
    let sections = normalize_prompt_sections(sections);
    let policy = ContextBudgetPolicy::legacy_default();
    let snapshots = sections
        .iter()
        .map(|section| PromptSectionSnapshot {
            kind: section.kind.as_str().to_owned(),
            evidence_class: section.evidence_class.as_str().to_owned(),
            rendered_bytes: section.content.len(),
            priority: context_section_priority_as_str(section.kind.m1_priority()).to_owned(),
            budget_source: context_section_budget_source_as_str(section.kind.m1_budget_source())
                .to_owned(),
            budget_rendered_bytes: section.kind.m1_budget_rendered_bytes(&policy),
            state: context_section_plan_state_as_str(ContextSectionPlanState::Selected).to_owned(),
            reason_code: None,
        })
        .collect();
    let system_message = sections
        .iter()
        .map(|section| section.content.as_str())
        .collect();
    ComposedPromptSections {
        system_message,
        snapshots,
        dropped_sections: Vec::new(),
        pressure_controller_decision: "normal".to_owned(),
        deterministic_compaction_attempted: false,
        rendered_sections: sections,
    }
}

fn compose_from_pressure_output(
    output: crate::session::workflow::context_pressure::ContextPressureControllerOutput,
) -> ComposedPromptSections {
    let system_message = output
        .sections
        .iter()
        .map(|section| section.content.as_str())
        .collect();
    ComposedPromptSections {
        system_message,
        snapshots: output.snapshots,
        dropped_sections: output.dropped_sections,
        pressure_controller_decision: match output.decision {
            ContextPressureDecisionKind::Normal => "normal",
            ContextPressureDecisionKind::Warn => "warn",
            ContextPressureDecisionKind::Critical => "critical",
            ContextPressureDecisionKind::RetryOverBudget => "retry_over_budget",
        }
        .to_owned(),
        deterministic_compaction_attempted: output.deterministic_compaction_attempted,
        rendered_sections: output.sections,
    }
}

pub(crate) fn normalize_prompt_sections(mut sections: Vec<PromptSection>) -> Vec<PromptSection> {
    sections.sort_by_key(|section| section.kind);
    sections
        .into_iter()
        .filter(|section| !section.content.is_empty())
        .map(|mut section| {
            section.content = sanitize_prompt_text(&section.content);
            if section.kind == PromptSectionKind::Checkpoint {
                section.content = bounded_prompt_block(section.content, 2 * 1024);
            }
            section
        })
        .collect::<Vec<_>>()
}

impl PromptSection {
    pub(crate) fn has_frontier_payload(&self) -> bool {
        self.kind == PromptSectionKind::Compression
            && self
                .content
                .trim()
                .strip_prefix("ZEN_AGENT_DETERMINISTIC_FRONTIER_V1\n")
                .and_then(|body| {
                    serde_json::from_str::<zen_agent_domain::FrontierProjectionPayloadV1>(body).ok()
                })
                .is_some_and(|payload| payload.validate().is_ok())
    }
}

impl PromptSectionKind {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Workspace => "workspace",
            Self::ToolRules => "tool_rules",
            Self::Memory => "memory",
            Self::Knowledge => "knowledge",
            Self::Profile => "profile",
            Self::Skill => "skill",
            Self::SkillIndex => "skill_index",
            Self::ChannelEvidence => "channel_evidence",
            Self::MemoryEvidence => "memory_evidence",
            Self::Compression => "compression",
            Self::Checkpoint => "checkpoint",
            Self::SelfImprovementPolicy => "self_improvement_policy",
            Self::Recovery => "recovery",
        }
    }

    pub(crate) fn m1_priority(self) -> ContextSectionPriority {
        match self {
            Self::Workspace | Self::SelfImprovementPolicy => ContextSectionPriority::Critical,
            Self::Compression | Self::Checkpoint | Self::Recovery | Self::ToolRules => {
                ContextSectionPriority::High
            }
            Self::Memory | Self::Knowledge | Self::Profile | Self::Skill | Self::SkillIndex => {
                ContextSectionPriority::Medium
            }
            Self::MemoryEvidence | Self::ChannelEvidence => ContextSectionPriority::Low,
        }
    }

    pub(crate) fn m1_budget_source(self) -> ContextSectionBudgetSource {
        match self {
            Self::Workspace | Self::SelfImprovementPolicy => {
                ContextSectionBudgetSource::CriticalUncapped
            }
            Self::ToolRules | Self::Memory | Self::Profile | Self::Skill | Self::MemoryEvidence => {
                ContextSectionBudgetSource::FlatPolicy
            }
            Self::Compression
            | Self::Checkpoint
            | Self::Recovery
            | Self::Knowledge
            | Self::SkillIndex
            | Self::ChannelEvidence => ContextSectionBudgetSource::ReleaseDefault,
        }
    }

    pub(crate) fn m1_budget_rendered_bytes(self, policy: &ContextBudgetPolicy) -> Option<usize> {
        match self {
            Self::ToolRules => Some(policy.tool_rule_prompt_char_cap),
            Self::Memory => Some(policy.memory_recall_char_budget),
            Self::MemoryEvidence => Some(2_048),
            Self::Profile => Some(1_024),
            _ => None,
        }
    }

    pub(crate) fn m1_has_flat_policy_budget(self) -> bool {
        matches!(
            self,
            Self::ToolRules | Self::Memory | Self::MemoryEvidence | Self::Profile
        )
    }
}

fn context_section_priority_as_str(priority: ContextSectionPriority) -> &'static str {
    match priority {
        ContextSectionPriority::Critical => "critical",
        ContextSectionPriority::High => "high",
        ContextSectionPriority::Medium => "medium",
        ContextSectionPriority::Low => "low",
    }
}

fn context_section_budget_source_as_str(source: ContextSectionBudgetSource) -> &'static str {
    match source {
        ContextSectionBudgetSource::CriticalUncapped => "critical_uncapped",
        ContextSectionBudgetSource::FlatPolicy => "flat_policy",
        ContextSectionBudgetSource::SectionBudget => "section_budget",
        ContextSectionBudgetSource::ReleaseDefault => "release_default",
    }
}

fn context_section_plan_state_as_str(state: ContextSectionPlanState) -> &'static str {
    match state {
        ContextSectionPlanState::Selected => "selected",
        ContextSectionPlanState::Truncated => "truncated",
        ContextSectionPlanState::Dropped => "dropped",
    }
}

impl PromptSectionEvidenceClass {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Instruction => "instruction",
            Self::SourceRecord => "source_record",
            Self::PromptProjection => "prompt_projection",
            Self::AuditEvidence => "audit_evidence",
        }
    }
}

pub(crate) fn build_prompt_source_sections(
    input: PromptSourceSectionBuildInput<'_>,
) -> Vec<PromptSection> {
    let mut sections = vec![
        PromptSection {
            kind: PromptSectionKind::Workspace,
            evidence_class: PromptSectionEvidenceClass::Instruction,
            content: format!(
                "You are zen-agent operating in workspace `{}`.\nWorking directory: `{}`.\nAfter tools finish, answer the user directly with the observed result. Do not expose internal planning or end with a promise to answer later. Match the language of the latest natural-language user request; if the current request is only a command, use the language of the preceding user conversation. Do not rerun an identical successful shell command unless the user needs a fresh result.",
                input.workspace_id,
                input.working_directory.display()
            ),
            origin: section_origin(PromptSectionKind::Workspace),
        },
        source_record_section(
            PromptSectionKind::ToolRules,
            render_tool_rule_context(input.tool_rule_memories),
        ),
    ];
    let working_memory = render_working_memory_context(input.working_memories);
    let committed_memory = render_memory_context(input.memories);
    if input.knowledge_context.is_empty() {
        sections.push(source_record_section(
            PromptSectionKind::Memory,
            working_memory,
        ));
        sections.push(source_record_section(
            PromptSectionKind::Memory,
            committed_memory,
        ));
    } else if !working_memory.is_empty() || !committed_memory.is_empty() {
        sections.push(source_record_section(
            PromptSectionKind::Memory,
            format!("\n\n[Relevant Memory]{working_memory}{committed_memory}"),
        ));
    }
    sections.extend([
        source_record_section(
            PromptSectionKind::Knowledge,
            input.knowledge_context.to_owned(),
        ),
        source_record_section(
            PromptSectionKind::Profile,
            render_profile_context(input.profile_facts),
        ),
        source_record_section(
            PromptSectionKind::Skill,
            render_skill_context(input.skill_blocks),
        ),
        source_record_section(
            PromptSectionKind::SkillIndex,
            render_available_skill_index(input.skill_index),
        ),
        source_record_section(
            PromptSectionKind::ChannelEvidence,
            render_channel_prompt_evidence(input.channel_evidence),
        ),
        source_record_section(
            PromptSectionKind::MemoryEvidence,
            render_memory_evidence_summary(input.memory_evidence_chunks),
        ),
    ]);
    sections
}

pub(crate) fn build_prompt_projection_sections(
    compression: CompressionPromptContext<'_>,
    recovery: &RecoveryPromptInputs<'_>,
) -> Vec<PromptSection> {
    vec![
        PromptSection {
            kind: PromptSectionKind::Compression,
            evidence_class: PromptSectionEvidenceClass::PromptProjection,
            content: compression
                .compressed_context
                .map(|block| format!("\n\n{block}"))
                .unwrap_or_default(),
            origin: projection_origin(
                "projection:compression",
                compression.checkpoint_source_range,
            ),
        },
        PromptSection {
            kind: PromptSectionKind::Checkpoint,
            evidence_class: PromptSectionEvidenceClass::AuditEvidence,
            content: render_checkpoint_context(compression),
            origin: projection_origin("projection:checkpoint", compression.checkpoint_source_range),
        },
        PromptSection {
            kind: PromptSectionKind::SelfImprovementPolicy,
            evidence_class: PromptSectionEvidenceClass::Instruction,
            content: render_self_improvement_policy(),
            origin: section_origin(PromptSectionKind::SelfImprovementPolicy),
        },
        PromptSection {
            kind: PromptSectionKind::Recovery,
            evidence_class: PromptSectionEvidenceClass::AuditEvidence,
            content: render_recovery_inputs(recovery),
            origin: ContextOrigin {
                source_item_id: Some(format!(
                    "projection:recovery:{}",
                    recovery.projection_source
                )),
                source_sequence_start: recovery.source_first_sequence_no,
                source_sequence_end: recovery.source_last_sequence_no,
            },
        },
    ]
}

fn source_record_section(kind: PromptSectionKind, content: String) -> PromptSection {
    PromptSection {
        kind,
        evidence_class: PromptSectionEvidenceClass::SourceRecord,
        content,
        origin: section_origin(kind),
    }
}

fn section_origin(kind: PromptSectionKind) -> ContextOrigin {
    ContextOrigin {
        source_item_id: Some(format!("section:{}", kind.as_str())),
        source_sequence_start: None,
        source_sequence_end: None,
    }
}

fn projection_origin(source_item_id: &str, range: Option<(i64, i64)>) -> ContextOrigin {
    ContextOrigin {
        source_item_id: Some(source_item_id.to_owned()),
        source_sequence_start: range.map(|value| value.0),
        source_sequence_end: range.map(|value| value.1),
    }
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
    if let Some(delivery_target) = evidence.delivery_target.as_deref() {
        lines.push(format!("- delivery_target={delivery_target}"));
    }
    if let Some(reason) = evidence.attachment_skipped_reason.as_deref() {
        lines.push(format!("- attachment_skipped={reason}"));
    }
    format!("\n\n{}", lines.join("\n"))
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

fn render_tool_rule_context(memories: &[MemoryRecord]) -> String {
    if memories.is_empty() {
        return String::new();
    }

    let mut rendered = String::from("\n\nWORKSPACE TOOL RULES\n");
    for memory in memories {
        rendered.push_str(&format!(
            "- {} MEMORY | {}: {}\n",
            memory.scope.as_str(),
            memory.title,
            memory.content
        ));
    }
    rendered
}

fn render_working_memory_context(memories: &[MemoryRecord]) -> String {
    if memories.is_empty() {
        return String::new();
    }

    let mut rendered = String::from("\n\nWORKING MEMORY\n");
    for memory in memories {
        rendered.push_str(&format!(
            "- [{}] {}: {}\n",
            memory.memory_id.0, memory.title, memory.content
        ));
    }
    rendered
}

pub(crate) fn render_self_improvement_policy() -> String {
    "\n\nSELF-IMPROVEMENT POLICY\n\
     - You may propose learning intents when durable user preferences, project constraints, reusable workflows, approval patterns, or stable task conclusions appear.\n\
     - Allowed intent kinds: MEMORY_NOTE, PROFILE_FACT_UPDATE, SKILL_CANDIDATE, GOAL_LEARNING_SUMMARY, SCHEDULE_LEARNING_FEEDBACK, MEMORY_EVIDENCE_CHUNK.\n\
     - A learning intent must include proposed content, confidence 0-100, risk label LOW/MEDIUM/HIGH, and source rationale.\n\
     - Do not write profile facts, skills, schedules, files, or databases directly.\n\
     - Do not activate skills, create recurring schedules, execute tools, send channel messages, or bypass operator review.\n\
     - High-risk, low-confidence, prompt-guard-review, or weak-evidence intents require review.\n"
        .to_owned()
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
    format!("\n\n{rendered}")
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

pub fn compose_prompt_sections_for_test(sections: Vec<(&str, &str)>) -> String {
    compose_prompt_sections(
        sections
            .into_iter()
            .map(|(kind, content)| PromptSection {
                kind: prompt_section_kind_for_test(kind),
                evidence_class: PromptSectionEvidenceClass::Instruction,
                content: content.to_owned(),
                origin: section_origin(prompt_section_kind_for_test(kind)),
            })
            .collect(),
    )
}

pub fn compose_prompt_sections_contract_for_test(
    sections: Vec<(&str, &str)>,
) -> (
    String,
    Vec<PromptSectionSnapshot>,
    Vec<zen_agent_domain::ContextDropReason>,
) {
    let composed = compose_prompt_sections_with_metadata(
        sections
            .into_iter()
            .map(|(kind, content)| {
                let kind = prompt_section_kind_for_test(kind);
                PromptSection {
                    kind,
                    evidence_class: PromptSectionEvidenceClass::Instruction,
                    content: content.to_owned(),
                    origin: section_origin(kind),
                }
            })
            .collect(),
    );
    (
        composed.system_message,
        composed.snapshots,
        composed.dropped_sections,
    )
}

pub(crate) fn prompt_section_kind_for_test(kind: &str) -> PromptSectionKind {
    match kind {
        "workspace" => PromptSectionKind::Workspace,
        "tool_rules" => PromptSectionKind::ToolRules,
        "memory" => PromptSectionKind::Memory,
        "knowledge" => PromptSectionKind::Knowledge,
        "profile" => PromptSectionKind::Profile,
        "skill" => PromptSectionKind::Skill,
        "skill_index" => PromptSectionKind::SkillIndex,
        "channel_evidence" => PromptSectionKind::ChannelEvidence,
        "memory_evidence" => PromptSectionKind::MemoryEvidence,
        "compression" => PromptSectionKind::Compression,
        "checkpoint" => PromptSectionKind::Checkpoint,
        "self_improvement_policy" => PromptSectionKind::SelfImprovementPolicy,
        "recovery" => PromptSectionKind::Recovery,
        other => panic!("unknown prompt section kind `{other}`"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::Result;

    fn compose_prompt_source_sections_for_test(
        workspace: &str,
        memory: &str,
        profile: &str,
        skill: &str,
        skill_index: &str,
        channel_evidence: &str,
        memory_evidence: &str,
    ) -> String {
        compose_prompt_sections(vec![
            PromptSection {
                kind: PromptSectionKind::Workspace,
                evidence_class: PromptSectionEvidenceClass::Instruction,
                content: workspace.to_owned(),
                origin: section_origin(PromptSectionKind::Workspace),
            },
            source_record_section(PromptSectionKind::Memory, memory.to_owned()),
            source_record_section(PromptSectionKind::Profile, profile.to_owned()),
            source_record_section(PromptSectionKind::Skill, skill.to_owned()),
            source_record_section(PromptSectionKind::SkillIndex, skill_index.to_owned()),
            source_record_section(
                PromptSectionKind::ChannelEvidence,
                channel_evidence.to_owned(),
            ),
            source_record_section(
                PromptSectionKind::MemoryEvidence,
                memory_evidence.to_owned(),
            ),
        ])
    }

    fn compose_projection_sections_for_test(
        compressed_context: &str,
        checkpoint_block: &str,
    ) -> String {
        compose_prompt_sections(build_prompt_projection_sections(
            CompressionPromptContext {
                compressed_context: Some(compressed_context),
                checkpoint_block: Some(checkpoint_block),
                checkpoint_layer: Some("session_memory"),
                checkpoint_source_range: Some((1, 4)),
            },
            &RecoveryPromptInputs {
                projection_source: "persisted",
                projection_through_sequence_no: Some(4),
                source_first_sequence_no: Some(1),
                source_last_sequence_no: Some(4),
                compression_reason: Some("test"),
                memory_count: 0,
                skill_block_count: 0,
                replay_event_count: 0,
            },
        ))
    }

    fn compose_prompt_section_metadata_for_test() -> Vec<PromptSectionSnapshot> {
        let mut sections = vec![
            PromptSection {
                kind: PromptSectionKind::Workspace,
                evidence_class: PromptSectionEvidenceClass::Instruction,
                content: "workspace".to_owned(),
                origin: section_origin(PromptSectionKind::Workspace),
            },
            PromptSection {
                kind: PromptSectionKind::Memory,
                evidence_class: PromptSectionEvidenceClass::SourceRecord,
                content: "memory".to_owned(),
                origin: section_origin(PromptSectionKind::Memory),
            },
        ];
        sections.extend(build_prompt_projection_sections(
            CompressionPromptContext {
                compressed_context: Some("compression"),
                checkpoint_block: Some("checkpoint"),
                checkpoint_layer: None,
                checkpoint_source_range: None,
            },
            &RecoveryPromptInputs {
                projection_source: "persisted",
                projection_through_sequence_no: None,
                source_first_sequence_no: None,
                source_last_sequence_no: None,
                compression_reason: None,
                memory_count: 0,
                skill_block_count: 0,
                replay_event_count: 0,
            },
        ));
        compose_prompt_sections_with_metadata(sections).snapshots
    }

    #[test]
    fn prompt_sections_render_in_stable_contract_order() {
        let rendered = compose_prompt_sections_for_test(vec![
            ("recovery", "RECOVERY INPUTS"),
            ("memory", "Known memory blocks:"),
            (
                "workspace",
                "You are zen-agent operating in workspace `workspace-1`.",
            ),
            ("profile", "ACTIVE PROFILE FACTS"),
        ]);

        let workspace = rendered.find("workspace `workspace-1`").expect("workspace");
        let memory = rendered.find("Known memory blocks:").expect("memory");
        let profile = rendered.find("ACTIVE PROFILE FACTS").expect("profile");
        let recovery = rendered.find("RECOVERY INPUTS").expect("recovery");
        assert!(workspace < memory && memory < profile && profile < recovery);
    }

    #[test]
    fn prompt_source_sections_render_in_stable_contract_order() {
        let rendered = compose_prompt_source_sections_for_test(
            "You are zen-agent operating in workspace `workspace-1`.",
            "\n\nKnown memory blocks:\n- USER MEMORY | preference: concise",
            "\n\nACTIVE PROFILE FACTS\n- preference",
            "\n\nLoaded skill blocks:\n- skill.safe-execution",
            "\n\nAVAILABLE SKILL INDEX\n- skill.safe-execution",
            "\n\nCHANNEL SOURCE EVIDENCE\n- adapter=email.default",
            "\n\nMEMORY EVIDENCE SUMMARY\n- source=SESSION",
        );

        let expected = [
            "workspace `workspace-1`",
            "Known memory blocks:",
            "ACTIVE PROFILE FACTS",
            "Loaded skill blocks:",
            "AVAILABLE SKILL INDEX",
            "CHANNEL SOURCE EVIDENCE",
            "MEMORY EVIDENCE SUMMARY",
        ];
        let positions = expected
            .iter()
            .map(|needle| {
                rendered
                    .find(needle)
                    .unwrap_or_else(|| panic!("missing {needle}"))
            })
            .collect::<Vec<_>>();
        assert!(positions.windows(2).all(|pair| pair[0] < pair[1]));
    }

    #[test]
    fn prompt_sections_project_budget_usage_from_assembly_plan() -> Result<()> {
        let sections = compose_prompt_section_metadata_for_test();

        assert!(!sections.is_empty());
        for section in sections {
            assert!(!section.kind.is_empty());
            assert!(!section.evidence_class.is_empty());
            assert!(section.rendered_bytes > 0);
            assert!(!section.priority.is_empty());
            assert!(!section.budget_source.is_empty());
            assert_eq!(section.state, "selected");
        }
        Ok(())
    }

    #[test]
    fn prompt_sections_keep_projection_and_recovery_evidence_order() {
        let rendered = compose_projection_sections_for_test(
            "COMPRESSED CONTEXT\nsummary",
            "checkpoint summary",
        );

        let compression = rendered
            .find("COMPRESSED CONTEXT")
            .expect("compression section");
        let checkpoint = rendered
            .find("COMPRESSION CHECKPOINT CONTEXT")
            .expect("checkpoint section");
        let policy = rendered
            .find("SELF-IMPROVEMENT POLICY")
            .expect("policy section");
        let recovery = rendered.find("RECOVERY INPUTS").expect("recovery section");
        assert!(compression < checkpoint && checkpoint < policy && policy < recovery);
    }

    #[test]
    fn prompt_section_metadata_classifies_truth_projection_and_evidence() {
        let metadata = compose_prompt_section_metadata_for_test();
        let class_of = |kind: &str| {
            metadata
                .iter()
                .find(|item| item.kind == kind)
                .map(|item| item.evidence_class.as_str())
                .unwrap_or_else(|| panic!("missing section {kind}"))
        };

        assert_eq!(class_of("workspace"), "instruction");
        assert_eq!(class_of("memory"), "source_record");
        assert_eq!(class_of("compression"), "prompt_projection");
        assert_eq!(class_of("checkpoint"), "audit_evidence");
        assert_eq!(class_of("recovery"), "audit_evidence");
    }

    #[test]
    fn projection_and_recovery_sections_redact_raw_secret_like_values() {
        let rendered = compose_projection_sections_for_test(
            "COMPRESSED CONTEXT sk-live-m3-secret token=m3-secret-value",
            "checkpoint api_key=m3-secret-value secret=m3-secret-value",
        );

        for value in [
            "sk-live-m3-secret",
            "api_key=m3-secret-value",
            "token=m3-secret-value",
            "secret=m3-secret-value",
        ] {
            assert!(!rendered.contains(value));
        }
        assert!(rendered.contains("[REDACTED]"));
    }
}
