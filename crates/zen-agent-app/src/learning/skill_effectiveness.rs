use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use time::OffsetDateTime;
use zen_agent_domain::{
    attribute_skill_terminal_outcome, validate_skill_feedback_signal,
    RecordSkillFeedbackSignalRequest, SkillFeedbackSignalKind, SkillOutcomeAttribution,
    SkillReasonCode, SkillTerminalOutcome,
};
use zen_agent_ports::{SkillEffectivenessFeedbackStorePort, SkillFeedbackApplyStatus};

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

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecommendationEmittedFact {
    pub workspace_id: String,
    pub recommendation_id: String,
    pub stable_skill_name: String,
    pub occurred_at: OffsetDateTime,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SelectionSucceededFact {
    pub workspace_id: String,
    pub mutation_id: String,
    pub stable_skill_name: String,
    pub lifecycle_version_id: Option<String>,
    pub occurred_at: OffsetDateTime,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AttachmentDecisionFact {
    Attached {
        workspace_id: String,
        decision_id: String,
        stable_skill_name: String,
        lifecycle_version_id: Option<String>,
        session_id: String,
        task_id: Option<String>,
        occurred_at: OffsetDateTime,
    },
    Skipped {
        workspace_id: String,
        decision_id: String,
        stable_skill_name: String,
        lifecycle_version_id: Option<String>,
        session_id: String,
        task_id: Option<String>,
        reason_code: SkillReasonCode,
        occurred_at: OffsetDateTime,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AutomaticRecordingDisposition {
    Applied,
    Duplicate,
    Skipped,
    FailedDiagnostically,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AttributedSkill {
    pub stable_skill_name: String,
    pub lifecycle_version_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TerminalOutcomeFact {
    pub workspace_id: String,
    pub task_id: String,
    pub session_id: Option<String>,
    pub attached_skills: Vec<AttributedSkill>,
    pub outcome: SkillTerminalOutcome,
    pub occurred_at: OffsetDateTime,
}

#[derive(Debug)]
pub struct SkillEffectivenessLearningService {
    feedback_store: Arc<dyn SkillEffectivenessFeedbackStorePort>,
    diagnostics: SkillFeedbackDiagnostics,
    diagnostic_sequence: AtomicU64,
}

impl SkillEffectivenessLearningService {
    pub fn new(feedback_store: Arc<dyn SkillEffectivenessFeedbackStorePort>) -> Self {
        Self {
            feedback_store,
            diagnostics: SkillFeedbackDiagnostics::new(),
            diagnostic_sequence: AtomicU64::new(0),
        }
    }

    pub fn diagnostics(&self) -> Vec<SkillFeedbackDiagnostic> {
        self.diagnostics.snapshot()
    }

    pub async fn record_recommendation(
        &self,
        fact: RecommendationEmittedFact,
    ) -> AutomaticRecordingDisposition {
        let key = format!(
            "feedback:recommendation:{}:{}",
            fact.recommendation_id, fact.stable_skill_name
        );
        self.apply_automatic(
            SkillFeedbackOperation::Recommendation,
            fact.workspace_id,
            fact.stable_skill_name,
            None,
            None,
            None,
            SkillFeedbackSignalKind::Recommended,
            None,
            fact.occurred_at,
            key,
        )
        .await
    }

    pub async fn record_selection(
        &self,
        fact: SelectionSucceededFact,
    ) -> AutomaticRecordingDisposition {
        let key = format!(
            "feedback:selection:{}:{}",
            fact.mutation_id, fact.stable_skill_name
        );
        self.apply_automatic(
            SkillFeedbackOperation::Selection,
            fact.workspace_id,
            fact.stable_skill_name,
            fact.lifecycle_version_id,
            None,
            None,
            SkillFeedbackSignalKind::Selected,
            None,
            fact.occurred_at,
            key,
        )
        .await
    }

    pub async fn record_attachment_decision(
        &self,
        fact: AttachmentDecisionFact,
    ) -> AutomaticRecordingDisposition {
        let (
            operation,
            workspace_id,
            decision_id,
            stable_skill_name,
            lifecycle_version_id,
            session_id,
            task_id,
            signal_kind,
            reason_code,
            occurred_at,
        ) = match fact {
            AttachmentDecisionFact::Attached {
                workspace_id,
                decision_id,
                stable_skill_name,
                lifecycle_version_id,
                session_id,
                task_id,
                occurred_at,
            } => (
                SkillFeedbackOperation::Attachment,
                workspace_id,
                decision_id,
                stable_skill_name,
                lifecycle_version_id,
                session_id,
                task_id,
                SkillFeedbackSignalKind::Attached,
                None,
                occurred_at,
            ),
            AttachmentDecisionFact::Skipped {
                workspace_id,
                decision_id,
                stable_skill_name,
                lifecycle_version_id,
                session_id,
                task_id,
                reason_code,
                occurred_at,
            } => (
                SkillFeedbackOperation::Skip,
                workspace_id,
                decision_id,
                stable_skill_name,
                lifecycle_version_id,
                session_id,
                task_id,
                SkillFeedbackSignalKind::Skipped,
                Some(reason_code),
                occurred_at,
            ),
        };
        let key = format!("feedback:attachment:{decision_id}:{stable_skill_name}");
        self.apply_automatic(
            operation,
            workspace_id,
            stable_skill_name,
            lifecycle_version_id,
            Some(session_id),
            task_id,
            signal_kind,
            reason_code,
            occurred_at,
            key,
        )
        .await
    }

    pub async fn record_terminal_outcome(
        &self,
        fact: TerminalOutcomeFact,
    ) -> AutomaticRecordingDisposition {
        let stable_names = fact
            .attached_skills
            .iter()
            .map(|skill| skill.stable_skill_name.clone())
            .collect::<Vec<_>>();
        match attribute_skill_terminal_outcome(&stable_names, fact.outcome.clone()) {
            SkillOutcomeAttribution::Attributed {
                stable_skill_name,
                signal_kind,
            } => {
                let lifecycle_version_id = fact
                    .attached_skills
                    .iter()
                    .find(|skill| {
                        skill.stable_skill_name.trim().to_ascii_lowercase() == stable_skill_name
                    })
                    .and_then(|skill| skill.lifecycle_version_id.clone());
                let key = format!(
                    "feedback:outcome:{}:{}",
                    fact.task_id,
                    signal_kind.as_str()
                );
                self.apply_automatic(
                    SkillFeedbackOperation::TerminalOutcome,
                    fact.workspace_id,
                    stable_skill_name,
                    lifecycle_version_id,
                    fact.session_id,
                    Some(fact.task_id),
                    signal_kind,
                    None,
                    fact.occurred_at,
                    key,
                )
                .await
            }
            SkillOutcomeAttribution::NoAttachedSkill => {
                self.record_attribution_skip(
                    &fact,
                    None,
                    OutcomeAttributionSkipReason::NoAttachedSkill,
                );
                AutomaticRecordingDisposition::Skipped
            }
            SkillOutcomeAttribution::AmbiguousMultipleSkills { .. } => {
                self.record_attribution_skip(
                    &fact,
                    None,
                    OutcomeAttributionSkipReason::AmbiguousMultipleSkills,
                );
                AutomaticRecordingDisposition::Skipped
            }
            SkillOutcomeAttribution::InvalidAttachedSkillName => {
                self.record_attribution_skip(
                    &fact,
                    None,
                    OutcomeAttributionSkipReason::InvalidAttachedSkillName,
                );
                AutomaticRecordingDisposition::Skipped
            }
            SkillOutcomeAttribution::UnsupportedOutcome { .. } => {
                let stable_skill_name = fact
                    .attached_skills
                    .first()
                    .map(|skill| skill.stable_skill_name.clone());
                self.record_attribution_skip(
                    &fact,
                    stable_skill_name,
                    OutcomeAttributionSkipReason::UnsupportedOutcome,
                );
                AutomaticRecordingDisposition::Skipped
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    async fn apply_automatic(
        &self,
        operation: SkillFeedbackOperation,
        workspace_id: String,
        stable_skill_name: String,
        lifecycle_version_id: Option<String>,
        session_id: Option<String>,
        task_id: Option<String>,
        signal_kind: SkillFeedbackSignalKind,
        reason_code: Option<SkillReasonCode>,
        occurred_at: OffsetDateTime,
        idempotency_key: String,
    ) -> AutomaticRecordingDisposition {
        let request = RecordSkillFeedbackSignalRequest {
            workspace_id: workspace_id.clone(),
            stable_skill_name: stable_skill_name.clone(),
            lifecycle_version_id,
            session_id,
            task_id,
            signal_kind,
            reason_code,
            occurred_at: occurred_at
                .format(&time::format_description::well_known::Rfc3339)
                .unwrap_or_default(),
            idempotency_key,
        };
        let signal = match validate_skill_feedback_signal(request) {
            Ok(signal) => signal,
            Err(_) => {
                self.record_failure(
                    occurred_at,
                    operation,
                    workspace_id,
                    Some(stable_skill_name),
                    SkillFeedbackFailureCategory::ValidationRejected,
                );
                return AutomaticRecordingDisposition::FailedDiagnostically;
            }
        };
        match self.feedback_store.apply_skill_feedback_signal(signal).await {
            Ok(result) => match result.status {
                SkillFeedbackApplyStatus::Applied => AutomaticRecordingDisposition::Applied,
                SkillFeedbackApplyStatus::Duplicate => AutomaticRecordingDisposition::Duplicate,
            },
            Err(_) => {
                self.record_failure(
                    occurred_at,
                    operation,
                    workspace_id,
                    Some(stable_skill_name),
                    SkillFeedbackFailureCategory::StoreUnavailable,
                );
                AutomaticRecordingDisposition::FailedDiagnostically
            }
        }
    }

    fn record_failure(
        &self,
        occurred_at: OffsetDateTime,
        operation: SkillFeedbackOperation,
        workspace_id: String,
        stable_skill_name: Option<String>,
        category: SkillFeedbackFailureCategory,
    ) {
        let sequence = self.diagnostic_sequence.fetch_add(1, Ordering::Relaxed);
        self.diagnostics.record(SkillFeedbackDiagnostic::recording_failed(
            occurred_at,
            operation,
            workspace_id,
            stable_skill_name,
            category,
            sequence,
        ));
    }

    fn record_attribution_skip(
        &self,
        fact: &TerminalOutcomeFact,
        stable_skill_name: Option<String>,
        reason: OutcomeAttributionSkipReason,
    ) {
        let sequence = self.diagnostic_sequence.fetch_add(1, Ordering::Relaxed);
        self.diagnostics
            .record(SkillFeedbackDiagnostic::outcome_attribution_skipped(
                fact.occurred_at,
                fact.workspace_id.clone(),
                stable_skill_name,
                reason,
                sequence,
            ));
    }
}
