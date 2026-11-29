use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use time::OffsetDateTime;
use zen_agent_domain::{
    attribute_skill_terminal_outcome, validate_skill_feedback_signal,
    RecordSkillFeedbackSignalRequest, SkillEffectivenessContractError,
    SkillEffectivenessFeedbackSnapshot, SkillFeedbackSignalKind, SkillOutcomeAttribution,
    SkillReasonCode, SkillTerminalOutcome, MAX_SKILL_FEEDBACK_IDENTIFIER_BYTES,
};
use zen_agent_ports::{
    ApplySkillFeedbackSignalResult, ExtensionCatalogPort, SkillEffectivenessFeedbackQuery,
    SkillEffectivenessFeedbackStorePort, SkillFeedbackApplyStatus, SkillRegistryStorePort,
};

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
        let mut entries = self
            .entries
            .lock()
            .unwrap_or_else(|error| error.into_inner());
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

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExplicitSkillFeedbackRequest {
    pub workspace_id: String,
    pub request_id: String,
    pub stable_skill_name: String,
    pub lifecycle_version_id: Option<String>,
    pub session_id: Option<String>,
    pub task_id: Option<String>,
    pub choice: ExplicitSkillFeedbackChoice,
    pub occurred_at: OffsetDateTime,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GetSkillEffectivenessFeedbackRequest {
    pub workspace_id: String,
    pub stable_skill_name: String,
    pub lifecycle_version_id: Option<String>,
    pub generated_at: OffsetDateTime,
}

#[derive(Debug)]
pub enum SkillEffectivenessFeedbackReadError {
    Validation(SkillEffectivenessContractError),
    NotFound { stable_skill_name: String },
    Storage(anyhow::Error),
}

#[derive(Debug)]
pub enum ExplicitSkillFeedbackError {
    Validation(SkillEffectivenessContractError),
    NotFound { stable_skill_name: String },
    Storage(anyhow::Error),
}

pub struct SkillEffectivenessLearningService {
    feedback_store: Arc<dyn SkillEffectivenessFeedbackStorePort>,
    extension_catalog: Option<Arc<dyn ExtensionCatalogPort>>,
    skill_registry: Option<Arc<dyn SkillRegistryStorePort>>,
    diagnostics: SkillFeedbackDiagnostics,
    diagnostic_sequence: AtomicU64,
}

impl std::fmt::Debug for SkillEffectivenessLearningService {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("SkillEffectivenessLearningService")
            .field("diagnostics", &self.diagnostics.snapshot().len())
            .finish_non_exhaustive()
    }
}

impl SkillEffectivenessLearningService {
    pub fn new(feedback_store: Arc<dyn SkillEffectivenessFeedbackStorePort>) -> Self {
        Self {
            feedback_store,
            extension_catalog: None,
            skill_registry: None,
            diagnostics: SkillFeedbackDiagnostics::new(),
            diagnostic_sequence: AtomicU64::new(0),
        }
    }

    pub fn with_skill_sources(
        feedback_store: Arc<dyn SkillEffectivenessFeedbackStorePort>,
        extension_catalog: Arc<dyn ExtensionCatalogPort>,
        skill_registry: Arc<dyn SkillRegistryStorePort>,
    ) -> Self {
        Self {
            feedback_store,
            extension_catalog: Some(extension_catalog),
            skill_registry: Some(skill_registry),
            diagnostics: SkillFeedbackDiagnostics::new(),
            diagnostic_sequence: AtomicU64::new(0),
        }
    }

    pub fn diagnostics(&self) -> Vec<SkillFeedbackDiagnostic> {
        self.diagnostics.snapshot()
    }

    pub async fn get_feedback_summary(
        &self,
        request: GetSkillEffectivenessFeedbackRequest,
    ) -> Result<SkillEffectivenessFeedbackSnapshot, SkillEffectivenessFeedbackReadError> {
        let workspace_id = normalize_feedback_identifier(
            request.workspace_id,
            SkillEffectivenessContractError::InvalidWorkspaceId,
        )
        .map_err(SkillEffectivenessFeedbackReadError::Validation)?;
        let stable_skill_name = normalize_feedback_identifier(
            request.stable_skill_name,
            SkillEffectivenessContractError::InvalidStableSkillName,
        )
        .map_err(SkillEffectivenessFeedbackReadError::Validation)?;
        let lifecycle_version_id = request
            .lifecycle_version_id
            .map(|value| {
                normalize_feedback_identifier(
                    value,
                    SkillEffectivenessContractError::InvalidLifecycleVersionId,
                )
            })
            .transpose()
            .map_err(SkillEffectivenessFeedbackReadError::Validation)?;

        self.feedback_store
            .get_skill_effectiveness_feedback(SkillEffectivenessFeedbackQuery {
                workspace_id,
                stable_skill_name: stable_skill_name.clone(),
                lifecycle_version_id,
                generated_at: request.generated_at,
            })
            .await
            .map_err(SkillEffectivenessFeedbackReadError::Storage)?
            .ok_or(SkillEffectivenessFeedbackReadError::NotFound { stable_skill_name })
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
        // When global lifecycle skills are auto-attached alongside a single explicit session
        // skill, attribute the terminal outcome to that unique session skill instead of starving
        // the effectiveness store as AmbiguousMultipleSkills.
        let session_skills: Vec<&AttributedSkill> = fact
            .attached_skills
            .iter()
            .filter(|skill| skill.lifecycle_version_id.is_none())
            .collect();
        let effective_attached: Vec<&AttributedSkill> =
            if fact.attached_skills.len() > 1 && session_skills.len() == 1 {
                session_skills
            } else {
                fact.attached_skills.iter().collect()
            };
        let stable_names = effective_attached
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
                let key = format!("feedback:outcome:{}:{}", fact.task_id, signal_kind.as_str());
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

    pub async fn record_explicit_feedback(
        &self,
        request: ExplicitSkillFeedbackRequest,
    ) -> Result<ApplySkillFeedbackSignalResult, ExplicitSkillFeedbackError> {
        let signal_kind = match request.choice {
            ExplicitSkillFeedbackChoice::Helpful => SkillFeedbackSignalKind::OperatorHelpful,
            ExplicitSkillFeedbackChoice::Unhelpful => SkillFeedbackSignalKind::OperatorUnhelpful,
            ExplicitSkillFeedbackChoice::NeedsReview => {
                SkillFeedbackSignalKind::OperatorNeedsReview
            }
        };
        let stable_skill_name = request.stable_skill_name.clone();
        let signal = validate_skill_feedback_signal(RecordSkillFeedbackSignalRequest {
            workspace_id: request.workspace_id,
            stable_skill_name: stable_skill_name.clone(),
            lifecycle_version_id: request.lifecycle_version_id,
            session_id: request.session_id,
            task_id: request.task_id,
            signal_kind,
            reason_code: None,
            occurred_at: request
                .occurred_at
                .format(&time::format_description::well_known::Rfc3339)
                .unwrap_or_default(),
            idempotency_key: format!("feedback:explicit:{}", request.request_id),
        })
        .map_err(ExplicitSkillFeedbackError::Validation)?;

        let extension_catalog = self.extension_catalog.as_ref().ok_or_else(|| {
            ExplicitSkillFeedbackError::Storage(anyhow::anyhow!(
                "explicit feedback skill catalog is not configured"
            ))
        })?;
        let skill_registry = self.skill_registry.as_ref().ok_or_else(|| {
            ExplicitSkillFeedbackError::Storage(anyhow::anyhow!(
                "explicit feedback skill registry is not configured"
            ))
        })?;
        let catalog_match = extension_catalog
            .get_skill_package(signal.stable_skill_name())
            .await
            .map_err(ExplicitSkillFeedbackError::Storage)?
            .is_some();
        let registry_match = if catalog_match {
            false
        } else {
            skill_registry
                .get_skill_registry_entry_by_stable_name(signal.stable_skill_name())
                .await
                .map_err(ExplicitSkillFeedbackError::Storage)?
                .is_some()
        };
        if !catalog_match && !registry_match {
            return Err(ExplicitSkillFeedbackError::NotFound { stable_skill_name });
        }

        self.feedback_store
            .apply_skill_feedback_signal(signal)
            .await
            .map_err(ExplicitSkillFeedbackError::Storage)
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
        match self
            .feedback_store
            .apply_skill_feedback_signal(signal)
            .await
        {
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
        self.diagnostics
            .record(SkillFeedbackDiagnostic::recording_failed(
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

fn normalize_feedback_identifier(
    value: String,
    error: SkillEffectivenessContractError,
) -> Result<String, SkillEffectivenessContractError> {
    let normalized = value.trim().to_ascii_lowercase();
    let valid = !normalized.is_empty()
        && normalized.len() <= MAX_SKILL_FEEDBACK_IDENTIFIER_BYTES
        && normalized
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'));
    valid.then_some(normalized).ok_or(error)
}
