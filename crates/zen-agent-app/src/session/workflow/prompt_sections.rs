#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum PromptSectionKind {
    Workspace,
    Memory,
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
#[allow(dead_code)]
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
}

pub(crate) struct PromptSourceSectionBuildInput<'a> {
    pub workspace_id: &'a str,
    pub memories: &'a [MemoryRecord],
    pub memory_evidence_chunks: &'a [MemoryEvidenceChunk],
    pub profile_facts: &'a [ProfileFact],
    pub skill_blocks: &'a [SkillContextBlock],
    pub skill_index: &'a [SkillIndexEntry],
    pub channel_evidence: Option<&'a ChannelPromptEvidenceSnapshot>,
}

pub(crate) fn compose_prompt_sections(mut sections: Vec<PromptSection>) -> String {
    sections.sort_by_key(|section| section.kind);
    sections
        .into_iter()
        .filter(|section| !section.content.is_empty())
        .map(|section| section.content)
        .collect()
}

pub(crate) fn build_prompt_source_sections(
    input: PromptSourceSectionBuildInput<'_>,
) -> Vec<PromptSection> {
    vec![
        PromptSection {
            kind: PromptSectionKind::Workspace,
            evidence_class: PromptSectionEvidenceClass::Instruction,
            content: format!(
                "You are zen-agent operating in workspace `{}`.",
                input.workspace_id
            ),
        },
        source_record_section(
            PromptSectionKind::Memory,
            render_memory_context(input.memories),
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
    ]
}

fn source_record_section(kind: PromptSectionKind, content: String) -> PromptSection {
    PromptSection {
        kind,
        evidence_class: PromptSectionEvidenceClass::SourceRecord,
        content,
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

pub fn compose_prompt_sections_for_test(sections: Vec<(&str, &str)>) -> String {
    compose_prompt_sections(
        sections
            .into_iter()
            .map(|(kind, content)| PromptSection {
                kind: prompt_section_kind_for_test(kind),
                evidence_class: PromptSectionEvidenceClass::Instruction,
                content: content.to_owned(),
            })
            .collect(),
    )
}

pub fn compose_prompt_source_sections_for_test(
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

fn prompt_section_kind_for_test(kind: &str) -> PromptSectionKind {
    match kind {
        "workspace" => PromptSectionKind::Workspace,
        "memory" => PromptSectionKind::Memory,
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
use zen_agent_domain::{MemoryEvidenceChunk, MemoryRecord, ProfileFact, SkillContextBlock};

use crate::{
    channel::snapshot::ChannelPromptEvidenceSnapshot,
    memory::workflow::retrieval::{render_memory_context, render_memory_evidence_summary},
    session::workflow::skill_context::{
        render_available_skill_index, render_skill_context, SkillIndexEntry,
    },
};
