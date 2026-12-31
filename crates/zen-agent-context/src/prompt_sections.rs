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
    // Assigned by the trusted retrieval policy, independent of source text.
    const REQUIRED_KNOWLEDGE_ORIGIN: &'static str = "knowledge:required";

    pub fn required_knowledge(content: String) -> Self {
        Self {
            kind: PromptSectionKind::Knowledge,
            evidence_class: PromptSectionEvidenceClass::SourceRecord,
            content,
            origin: ContextOrigin {
                source_item_id: Some(Self::REQUIRED_KNOWLEDGE_ORIGIN.to_owned()),
                source_sequence_start: None,
                source_sequence_end: None,
            },
        }
    }

    pub fn is_required_knowledge(&self) -> bool {
        self.kind == PromptSectionKind::Knowledge
            && self.origin.source_item_id.as_deref() == Some(Self::REQUIRED_KNOWLEDGE_ORIGIN)
    }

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

    /// A Legacy projection can be the only remaining copy of an earlier
    /// instruction in a request, including after reopening a session.
    #[doc(hidden)]
    pub fn must_preserve_content(&self) -> bool {
        self.is_required_knowledge()
            || self.has_frontier_payload()
            || (self.kind == PromptSectionKind::Compression
                && self
                    .content
                    .trim_start()
                    .strip_prefix("COMPRESSED CONTEXT\nEarlier transcript context:")
                    .is_some_and(|body| {
                        body.split("\n- assistant: ")
                            .flat_map(|part| part.split("\n- tool: "))
                            .filter_map(|part| part.split_once("\n- user: "))
                            .any(|(_, text)| crate::workflow::frontier::is_constraint_quote(text))
                    }))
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
            Self::Skill => Some(32 * 1024),
            Self::SkillIndex => Some(4 * 1024),
            _ => None,
        }
    }

    pub fn m1_has_flat_policy_budget(self) -> bool {
        matches!(
            self,
            Self::ToolRules | Self::Memory | Self::MemoryEvidence | Self::Profile | Self::Skill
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

pub const LOADED_SKILL_BLOCKS_HEADER: &str = "\n\nLoaded skill blocks:\n";

/// Split rendered skill section text into `(header, Vec<whole_skill_block>)` so trimming
/// always drops whole trailing skills instead of slicing mid-instruction on raw newlines.
pub fn split_skill_section_blocks(content: &str) -> Option<(&str, Vec<&str>)> {
    let body = content.strip_prefix(LOADED_SKILL_BLOCKS_HEADER)?;
    if body.is_empty() {
        return None;
    }
    let mut starts = Vec::new();
    let mut offset = 0;
    for line in body.split_inclusive('\n') {
        if line.starts_with("- ") {
            starts.push(offset);
        }
        offset += line.len();
    }
    if starts.is_empty() {
        return None;
    }
    let mut blocks = Vec::with_capacity(starts.len());
    for (idx, start) in starts.iter().copied().enumerate() {
        let end = starts.get(idx + 1).copied().unwrap_or(body.len());
        blocks.push(&body[start..end]);
    }
    Some((LOADED_SKILL_BLOCKS_HEADER, blocks))
}

/// Truncate a rendered skill section on whole skill-block boundaries within `limit` bytes.
pub fn truncate_skill_section_to_bytes(content: &str, limit: usize) -> String {
    if content.len() <= limit {
        return content.to_owned();
    }
    let Some((header, blocks)) = split_skill_section_blocks(content) else {
        return bounded_prompt_block(content.to_owned(), limit);
    };
    let mut out = String::new();
    for block in blocks {
        let next_len = if out.is_empty() {
            header.len() + block.len()
        } else {
            out.len() + block.len()
        };
        if next_len > limit {
            break;
        }
        if out.is_empty() {
            out.push_str(header);
        }
        out.push_str(block);
    }
    out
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

#[cfg(test)]
mod skill_budget_tests {
    use super::*;

    #[test]
    fn skill_section_budget_metadata_is_consistent_and_trims_whole_blocks() {
        let policy = ContextBudgetPolicy::legacy_default();
        assert!(PromptSectionKind::Skill.m1_has_flat_policy_budget());
        assert_eq!(
            PromptSectionKind::Skill.m1_budget_rendered_bytes(&policy),
            Some(32 * 1024)
        );
        assert_eq!(
            PromptSectionKind::SkillIndex.m1_budget_rendered_bytes(&policy),
            Some(4 * 1024)
        );

        let rendered =
            "\n\nLoaded skill blocks:\n- SkillOne: line1\nline2\n- SkillTwo: second body\n";
        let trimmed = truncate_skill_section_to_bytes(rendered, 52);
        assert_eq!(
            trimmed,
            "\n\nLoaded skill blocks:\n- SkillOne: line1\nline2\n"
        );
        assert!(!trimmed.contains("SkillTwo"));
        assert_eq!(truncate_skill_section_to_bytes(rendered, 10), "");
    }
}
