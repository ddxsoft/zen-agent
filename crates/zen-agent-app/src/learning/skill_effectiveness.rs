use std::collections::VecDeque;
use std::sync::Mutex;
use time::OffsetDateTime;

pub const SKILL_FEEDBACK_DIAGNOSTIC_CAPACITY: usize = 128;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExplicitSkillFeedbackChoice {
    Helpful,
    Unhelpful,
    NeedsReview,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SkillFeedbackOperation {
    Recommendation,
    Selection,
    Attachment,
    Skip,
    TerminalOutcome,
    ExplicitFeedback,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SkillFeedbackFailureCategory {
    ValidationRejected,
    StoreUnavailable,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OutcomeAttributionSkipReason {
    NoAttachedSkill,
    AmbiguousMultipleSkills,
    InvalidAttachedSkillName,
    UnsupportedOutcome,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SkillFeedbackDiagnosticKind {
    RecordingFailed(SkillFeedbackFailureCategory),
    OutcomeAttributionSkipped(OutcomeAttributionSkipReason),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillFeedbackDiagnostic {
    pub occurred_at: OffsetDateTime,
    pub operation: SkillFeedbackOperation,
    pub workspace_id: String,
    pub stable_skill_name: Option<String>,
    pub kind: SkillFeedbackDiagnosticKind,
    pub sequence: u64,
}

impl SkillFeedbackDiagnostic {
    pub fn recording_failed(
        occurred_at: OffsetDateTime,
        operation: SkillFeedbackOperation,
        workspace_id: impl Into<String>,
        stable_skill_name: Option<impl Into<String>>,
        category: SkillFeedbackFailureCategory,
        sequence: u64,
    ) -> Self {
        Self {
            occurred_at,
            operation,
            workspace_id: workspace_id.into(),
            stable_skill_name: stable_skill_name.map(Into::into),
            kind: SkillFeedbackDiagnosticKind::RecordingFailed(category),
            sequence,
        }
    }

    pub fn outcome_attribution_skipped(
        occurred_at: OffsetDateTime,
        workspace_id: impl Into<String>,
        stable_skill_name: Option<impl Into<String>>,
        reason: OutcomeAttributionSkipReason,
        sequence: u64,
    ) -> Self {
        Self {
            occurred_at,
            operation: SkillFeedbackOperation::TerminalOutcome,
            workspace_id: workspace_id.into(),
            stable_skill_name: stable_skill_name.map(Into::into),
            kind: SkillFeedbackDiagnosticKind::OutcomeAttributionSkipped(reason),
            sequence,
        }
    }
}

#[derive(Debug, Default)]
pub struct SkillFeedbackDiagnostics {
    entries: Mutex<VecDeque<SkillFeedbackDiagnostic>>,
}

impl SkillFeedbackDiagnostics {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn record(&self, diagnostic: SkillFeedbackDiagnostic) {
        let mut entries = self.entries.lock().unwrap_or_else(|error| error.into_inner());
        while entries.len() >= SKILL_FEEDBACK_DIAGNOSTIC_CAPACITY {
            entries.pop_front();
        }
        entries.push_back(diagnostic);
    }

    pub fn snapshot(&self) -> Vec<SkillFeedbackDiagnostic> {
        self.entries
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .iter()
            .cloned()
            .collect()
    }
}
