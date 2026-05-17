use anyhow::{anyhow, Result};
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use uuid::Uuid;

use crate::{SessionId, TaskId};

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ExperienceRecordId(pub Uuid);

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct LearningIntentId(pub Uuid);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ExperienceOutcome {
    Succeeded,
    Failed,
    Blocked,
    Abandoned,
}

impl ExperienceOutcome {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Succeeded => "SUCCEEDED",
            Self::Failed => "FAILED",
            Self::Blocked => "BLOCKED",
            Self::Abandoned => "ABANDONED",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ExperienceExtractionStatus {
    Extracted,
    Degraded,
    Skipped,
}

impl ExperienceExtractionStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Extracted => "EXTRACTED",
            Self::Degraded => "DEGRADED",
            Self::Skipped => "SKIPPED",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum LearningSignalKind {
    TaskSucceeded,
    TaskFailed,
    ApprovalPending,
    ApprovalDenied,
    ApprovalRemembered,
    ToolFailed,
    ProviderFailed,
    SessionResumed,
    RecoveryDegraded,
    OperatorCorrection,
}

impl LearningSignalKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::TaskSucceeded => "task_succeeded",
            Self::TaskFailed => "task_failed",
            Self::ApprovalPending => "approval_pending",
            Self::ApprovalDenied => "approval_denied",
            Self::ApprovalRemembered => "approval_remembered",
            Self::ToolFailed => "tool_failed",
            Self::ProviderFailed => "provider_failed",
            Self::SessionResumed => "session_resumed",
            Self::RecoveryDegraded => "recovery_degraded",
            Self::OperatorCorrection => "operator_correction",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LearningSignal {
    pub kind: LearningSignalKind,
    pub detail: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExperienceRecord {
    pub experience_id: ExperienceRecordId,
    pub session_id: SessionId,
    pub task_id: TaskId,
    pub outcome: ExperienceOutcome,
    pub extraction_status: ExperienceExtractionStatus,
    pub source_first_sequence_no: i64,
    pub source_last_sequence_no: i64,
    pub summary: String,
    pub signals: Vec<LearningSignal>,
    pub confidence: u8,
    pub created_at: OffsetDateTime,
    pub updated_at: OffsetDateTime,
}

impl ExperienceRecord {
    pub fn validate(&self) -> Result<()> {
        if self.source_first_sequence_no < 1 {
            return Err(anyhow!("experience source_first_sequence_no must be >= 1"));
        }
        if self.source_last_sequence_no < self.source_first_sequence_no {
            return Err(anyhow!(
                "experience source_last_sequence_no must be >= source_first_sequence_no"
            ));
        }
        if self.summary.trim().is_empty() {
            return Err(anyhow!("experience summary must not be empty"));
        }
        if self.confidence > 100 {
            return Err(anyhow!("experience confidence must be <= 100"));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum LearningIntentKind {
    MemoryNote,
    ProfileFactUpdate,
    SkillCandidate,
    GoalLearningSummary,
    ScheduleLearningFeedback,
    MemoryEvidenceChunk,
}

impl LearningIntentKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::MemoryNote => "MEMORY_NOTE",
            Self::ProfileFactUpdate => "PROFILE_FACT_UPDATE",
            Self::SkillCandidate => "SKILL_CANDIDATE",
            Self::GoalLearningSummary => "GOAL_LEARNING_SUMMARY",
            Self::ScheduleLearningFeedback => "SCHEDULE_LEARNING_FEEDBACK",
            Self::MemoryEvidenceChunk => "MEMORY_EVIDENCE_CHUNK",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum LearningIntentReviewState {
    PendingReview,
    Approved,
    Rejected,
    Routed,
    Duplicate,
    Degraded,
}

impl LearningIntentReviewState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::PendingReview => "PENDING_REVIEW",
            Self::Approved => "APPROVED",
            Self::Rejected => "REJECTED",
            Self::Routed => "ROUTED",
            Self::Duplicate => "DUPLICATE",
            Self::Degraded => "DEGRADED",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum LearningIntentRiskLabel {
    Low,
    Medium,
    High,
}

impl LearningIntentRiskLabel {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Low => "LOW",
            Self::Medium => "MEDIUM",
            Self::High => "HIGH",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum LearningIntentSourceKind {
    ExperienceRecord,
    RuntimeEvent,
    GoalMemoryLink,
    PromptGuardVerdict,
    ChannelEvidence,
    ToolCompactionEvidence,
}

impl LearningIntentSourceKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::ExperienceRecord => "EXPERIENCE_RECORD",
            Self::RuntimeEvent => "RUNTIME_EVENT",
            Self::GoalMemoryLink => "GOAL_MEMORY_LINK",
            Self::PromptGuardVerdict => "PROMPT_GUARD_VERDICT",
            Self::ChannelEvidence => "CHANNEL_EVIDENCE",
            Self::ToolCompactionEvidence => "TOOL_COMPACTION_EVIDENCE",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LearningIntentSourceLink {
    pub source_kind: LearningIntentSourceKind,
    pub source_id: String,
}

impl LearningIntentSourceLink {
    pub fn experience(experience_id: ExperienceRecordId) -> Self {
        Self {
            source_kind: LearningIntentSourceKind::ExperienceRecord,
            source_id: experience_id.0.to_string(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum LearningIntentRouteTarget {
    ProfileFact,
    SkillCandidate,
    MemoryEvidence,
    GoalMemoryLink,
    DeferredReview,
}

impl LearningIntentRouteTarget {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::ProfileFact => "PROFILE_FACT",
            Self::SkillCandidate => "SKILL_CANDIDATE",
            Self::MemoryEvidence => "MEMORY_EVIDENCE",
            Self::GoalMemoryLink => "GOAL_MEMORY_LINK",
            Self::DeferredReview => "DEFERRED_REVIEW",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LearningIntentRouteResult {
    pub target: LearningIntentRouteTarget,
    pub target_id: Option<String>,
    pub status: String,
    pub degraded_reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LearningIntent {
    pub learning_intent_id: LearningIntentId,
    pub workspace_id: String,
    pub kind: LearningIntentKind,
    pub proposed_content: String,
    pub confidence: u8,
    pub risk_label: LearningIntentRiskLabel,
    pub dedupe_key: String,
    pub review_state: LearningIntentReviewState,
    pub source_session_id: Option<SessionId>,
    pub source_task_id: Option<TaskId>,
    pub source_goal_id: Option<String>,
    pub source_links: Vec<LearningIntentSourceLink>,
    pub route_result: Option<LearningIntentRouteResult>,
    pub created_at: OffsetDateTime,
    pub updated_at: OffsetDateTime,
}

impl LearningIntent {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        learning_intent_id: LearningIntentId,
        workspace_id: impl Into<String>,
        kind: LearningIntentKind,
        proposed_content: impl Into<String>,
        confidence: u8,
        risk_label: LearningIntentRiskLabel,
        dedupe_key: impl Into<String>,
        source_links: Vec<LearningIntentSourceLink>,
        source_session_id: Option<SessionId>,
        source_task_id: Option<TaskId>,
        source_goal_id: Option<String>,
        now: OffsetDateTime,
    ) -> Result<Self> {
        let mut intent = Self {
            learning_intent_id,
            workspace_id: workspace_id.into(),
            kind,
            proposed_content: proposed_content.into(),
            confidence,
            risk_label,
            dedupe_key: dedupe_key.into(),
            review_state: LearningIntentReviewState::PendingReview,
            source_session_id,
            source_task_id,
            source_goal_id,
            source_links: normalize_source_links(source_links),
            route_result: None,
            created_at: now,
            updated_at: now,
        };
        intent.validate()?;
        Ok(intent)
    }

    pub fn validate(&mut self) -> Result<()> {
        if self.workspace_id.trim().is_empty() {
            return Err(anyhow!("learning intent workspace_id must not be empty"));
        }
        if self.proposed_content.trim().is_empty() {
            return Err(anyhow!(
                "learning intent proposed_content must not be empty"
            ));
        }
        if self.confidence > 100 {
            return Err(anyhow!("learning intent confidence must be <= 100"));
        }
        if self.dedupe_key.trim().is_empty() {
            return Err(anyhow!("learning intent dedupe_key must not be empty"));
        }
        self.source_links = normalize_source_links(std::mem::take(&mut self.source_links));
        if self
            .source_links
            .iter()
            .any(|link| link.source_id.trim().is_empty())
        {
            return Err(anyhow!("learning intent source_id must not be empty"));
        }
        Ok(())
    }

    pub fn approve(&mut self, now: OffsetDateTime) -> Result<()> {
        if self.review_state != LearningIntentReviewState::PendingReview {
            return Err(anyhow!("only pending learning intents can be approved"));
        }
        self.review_state = LearningIntentReviewState::Approved;
        self.updated_at = now;
        Ok(())
    }

    pub fn reject(&mut self, now: OffsetDateTime) -> Result<()> {
        if self.review_state == LearningIntentReviewState::Routed {
            return Err(anyhow!("routed learning intents cannot be rejected"));
        }
        self.review_state = LearningIntentReviewState::Rejected;
        self.updated_at = now;
        Ok(())
    }

    pub fn mark_duplicate(&mut self, now: OffsetDateTime) -> Result<()> {
        if matches!(
            self.review_state,
            LearningIntentReviewState::Approved
                | LearningIntentReviewState::Rejected
                | LearningIntentReviewState::Routed
        ) {
            return Err(anyhow!(
                "reviewed or routed learning intents cannot be marked duplicate"
            ));
        }
        self.review_state = LearningIntentReviewState::Duplicate;
        self.updated_at = now;
        Ok(())
    }

    pub fn mark_routed(
        &mut self,
        route_result: LearningIntentRouteResult,
        now: OffsetDateTime,
    ) -> Result<()> {
        if self.review_state != LearningIntentReviewState::Approved {
            return Err(anyhow!("only approved learning intents can be routed"));
        }
        self.route_result = Some(route_result);
        self.review_state = LearningIntentReviewState::Routed;
        self.updated_at = now;
        Ok(())
    }

    pub fn mark_degraded(
        &mut self,
        route_result: LearningIntentRouteResult,
        now: OffsetDateTime,
    ) -> Result<()> {
        self.route_result = Some(route_result);
        self.review_state = LearningIntentReviewState::Degraded;
        self.updated_at = now;
        Ok(())
    }
}

fn normalize_source_links(
    mut source_links: Vec<LearningIntentSourceLink>,
) -> Vec<LearningIntentSourceLink> {
    source_links.sort_by(|left, right| {
        left.source_kind
            .cmp(&right.source_kind)
            .then_with(|| left.source_id.cmp(&right.source_id))
    });
    source_links.dedup_by(|left, right| {
        left.source_kind == right.source_kind && left.source_id == right.source_id
    });
    source_links
}
