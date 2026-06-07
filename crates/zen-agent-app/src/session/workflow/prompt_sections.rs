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

pub(crate) fn compose_prompt_sections(mut sections: Vec<PromptSection>) -> String {
    sections.sort_by_key(|section| section.kind);
    sections
        .into_iter()
        .filter(|section| !section.content.is_empty())
        .map(|section| section.content)
        .collect()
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
