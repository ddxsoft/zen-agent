use zen_agent_domain::{
    redact_credential_text, ContextBudgetPolicy, ContextOrigin, ContextSectionBudgetSource,
    ContextSectionPriority,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum PromptSectionKind {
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
pub enum PromptSectionEvidenceClass {
    Instruction,
    SourceRecord,
    PromptProjection,
    AuditEvidence,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PromptSection {
    pub kind: PromptSectionKind,
    pub evidence_class: PromptSectionEvidenceClass,
    pub content: String,
    pub origin: ContextOrigin,
}

pub fn normalize_prompt_sections(mut sections: Vec<PromptSection>) -> Vec<PromptSection> {
    sections.sort_by_key(|section| section.kind);
    sections
        .into_iter()
        .filter(|section| !section.content.is_empty())
        .map(|mut section| {
            section.content = redact_credential_text(&section.content);
            if section.kind == PromptSectionKind::Checkpoint {
                section.content = bounded_prompt_block(section.content, 2 * 1024);
            }
            section
        })
        .collect::<Vec<_>>()
}

impl PromptSection {
    pub fn has_frontier_payload(&self) -> bool {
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
    pub fn as_str(self) -> &'static str {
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

    pub fn m1_priority(self) -> ContextSectionPriority {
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

    pub fn m1_budget_source(self) -> ContextSectionBudgetSource {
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

    pub fn m1_budget_rendered_bytes(self, policy: &ContextBudgetPolicy) -> Option<usize> {
        match self {
            Self::ToolRules => Some(policy.tool_rule_prompt_char_cap),
            Self::Memory => Some(policy.memory_recall_char_budget),
            Self::MemoryEvidence => Some(2_048),
            Self::Profile => Some(1_024),
            _ => None,
        }
    }

    pub fn m1_has_flat_policy_budget(self) -> bool {
        matches!(
            self,
            Self::ToolRules | Self::Memory | Self::MemoryEvidence | Self::Profile
        )
    }
}

impl PromptSectionEvidenceClass {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Instruction => "instruction",
            Self::SourceRecord => "source_record",
            Self::PromptProjection => "prompt_projection",
            Self::AuditEvidence => "audit_evidence",
        }
    }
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

#[doc(hidden)]
pub fn prompt_section_kind_for_test(kind: &str) -> PromptSectionKind {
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
