use anyhow::{anyhow, Result};
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use uuid::Uuid;

use crate::{ExperienceRecordId, ProfileFactId};

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct SkillCandidateId(pub Uuid);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SkillCandidateState {
    Proposed,
    NeedsReview,
    Accepted,
    Rejected,
    Archived,
}

impl SkillCandidateState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Proposed => "PROPOSED",
            Self::NeedsReview => "NEEDS_REVIEW",
            Self::Accepted => "ACCEPTED",
            Self::Rejected => "REJECTED",
            Self::Archived => "ARCHIVED",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SkillCandidateRiskLabel {
    Low,
    Medium,
    High,
}

impl SkillCandidateRiskLabel {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Low => "LOW",
            Self::Medium => "MEDIUM",
            Self::High => "HIGH",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SkillCandidateSourceKind {
    ExperienceRecord,
    ProfileFact,
    ApprovalPattern,
    OperatorCorrection,
}

impl SkillCandidateSourceKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::ExperienceRecord => "EXPERIENCE_RECORD",
            Self::ProfileFact => "PROFILE_FACT",
            Self::ApprovalPattern => "APPROVAL_PATTERN",
            Self::OperatorCorrection => "OPERATOR_CORRECTION",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillCandidateSourceLink {
    pub source_kind: SkillCandidateSourceKind,
    pub source_id: String,
}

impl SkillCandidateSourceLink {
    pub fn experience(id: ExperienceRecordId) -> Self {
        Self {
            source_kind: SkillCandidateSourceKind::ExperienceRecord,
            source_id: id.0.to_string(),
        }
    }

    pub fn profile_fact(id: ProfileFactId) -> Self {
        Self {
            source_kind: SkillCandidateSourceKind::ProfileFact,
            source_id: id.0.to_string(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillCandidateContentBlock {
    pub title: String,
    pub content: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillCandidateReviewDecision {
    pub decision: String,
    pub operator_note: String,
    pub decided_at: OffsetDateTime,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillCandidate {
    pub skill_candidate_id: SkillCandidateId,
    pub dedupe_key: String,
    pub title: String,
    pub rationale: String,
    pub proposed_blocks: Vec<SkillCandidateContentBlock>,
    pub source_links: Vec<SkillCandidateSourceLink>,
    pub risk_label: SkillCandidateRiskLabel,
    pub state: SkillCandidateState,
    pub confidence: u8,
    pub review_decision: Option<SkillCandidateReviewDecision>,
    pub created_at: OffsetDateTime,
    pub updated_at: OffsetDateTime,
}

impl SkillCandidate {
    pub fn validate(&self) -> Result<()> {
        if self.dedupe_key.trim().is_empty() {
            return Err(anyhow!("skill candidate dedupe_key must not be empty"));
        }
        if self.title.trim().is_empty() {
            return Err(anyhow!("skill candidate title must not be empty"));
        }
        if self.rationale.trim().is_empty() {
            return Err(anyhow!("skill candidate rationale must not be empty"));
        }
        if self.proposed_blocks.is_empty() {
            return Err(anyhow!("skill candidate proposed_blocks must not be empty"));
        }
        if self
            .proposed_blocks
            .iter()
            .any(|block| block.title.trim().is_empty() || block.content.trim().is_empty())
        {
            return Err(anyhow!(
                "skill candidate proposed block title/content must not be empty"
            ));
        }
        if self.source_links.is_empty() {
            return Err(anyhow!("skill candidate source_links must not be empty"));
        }
        if self
            .source_links
            .iter()
            .any(|source| source.source_id.trim().is_empty())
        {
            return Err(anyhow!("skill candidate source_id must not be empty"));
        }
        if self.confidence > 100 {
            return Err(anyhow!("skill candidate confidence must be <= 100"));
        }
        match self.state {
            SkillCandidateState::Accepted | SkillCandidateState::Rejected => {
                if self.review_decision.is_none() {
                    return Err(anyhow!(
                        "accepted/rejected skill candidate requires review decision"
                    ));
                }
            }
            SkillCandidateState::Proposed
            | SkillCandidateState::NeedsReview
            | SkillCandidateState::Archived => {}
        }
        Ok(())
    }
}
