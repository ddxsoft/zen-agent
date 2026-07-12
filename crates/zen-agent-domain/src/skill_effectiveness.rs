use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::fmt;

macro_rules! string_code {
    ($name:ident { $($variant:ident => $value:literal),+ $(,)? }) => {
        #[derive(Debug, Clone, PartialEq, Eq)]
        pub enum $name {
            $($variant,)+
            Unknown(String),
        }

        impl $name {
            pub fn as_str(&self) -> &str {
                match self {
                    $(Self::$variant => $value,)+
                    Self::Unknown(value) => value,
                }
            }

            fn from_string(value: String) -> Self {
                match value.as_str() {
                    $($value => Self::$variant,)+
                    _ => Self::Unknown(value),
                }
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(self.as_str())
            }
        }

        impl Serialize for $name {
            fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
            where
                S: Serializer,
            {
                serializer.serialize_str(self.as_str())
            }
        }

        impl<'de> Deserialize<'de> for $name {
            fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
            where
                D: Deserializer<'de>,
            {
                String::deserialize(deserializer).map(Self::from_string)
            }
        }
    };
}

string_code!(SkillFeedbackSignalKind {
    Recommended => "skill.feedback.recommended",
    Selected => "skill.feedback.selected",
    Attached => "skill.feedback.attached",
    Skipped => "skill.feedback.skipped",
    TaskSucceeded => "skill.feedback.task_succeeded",
    TaskFailed => "skill.feedback.task_failed",
    OperatorHelpful => "skill.feedback.operator_helpful",
    OperatorUnhelpful => "skill.feedback.operator_unhelpful",
    OperatorNeedsReview => "skill.feedback.operator_needs_review",
});

string_code!(SkillEffectivenessPosture {
    InsufficientData => "skill.effectiveness.insufficient_data",
    Healthy => "skill.effectiveness.healthy",
    NeedsReview => "skill.effectiveness.needs_review",
    ConsiderDisable => "skill.effectiveness.consider_disable",
});

pub const MAX_SKILL_FEEDBACK_IDENTIFIER_BYTES: usize = 128;
pub const MAX_SKILL_FEEDBACK_IDEMPOTENCY_KEY_BYTES: usize = 256;
pub const MAX_SKILL_FEEDBACK_REASON_HISTOGRAM: usize = 32;
pub const MAX_SKILL_FEEDBACK_POSITIVE_EVIDENCE: usize = 20;
pub const MAX_SKILL_FEEDBACK_NEGATIVE_EVIDENCE: usize = 20;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecordSkillFeedbackSignalRequest {
    pub workspace_id: String,
    pub stable_skill_name: String,
    pub lifecycle_version_id: Option<String>,
    pub session_id: Option<String>,
    pub task_id: Option<String>,
    pub signal_kind: SkillFeedbackSignalKind,
    pub reason_code: Option<crate::SkillReasonCode>,
    pub occurred_at: String,
    pub idempotency_key: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValidatedSkillFeedbackSignal {
    workspace_id: String,
    stable_skill_name: String,
    lifecycle_version_id: Option<String>,
    session_id: Option<String>,
    task_id: Option<String>,
    signal_kind: SkillFeedbackSignalKind,
    reason_code: Option<crate::SkillReasonCode>,
    occurred_at: time::OffsetDateTime,
    idempotency_key: String,
}

impl ValidatedSkillFeedbackSignal {
    pub fn workspace_id(&self) -> &str {
        &self.workspace_id
    }

    pub fn stable_skill_name(&self) -> &str {
        &self.stable_skill_name
    }

    pub fn lifecycle_version_id(&self) -> Option<&str> {
        self.lifecycle_version_id.as_deref()
    }

    pub fn session_id(&self) -> Option<&str> {
        self.session_id.as_deref()
    }

    pub fn task_id(&self) -> Option<&str> {
        self.task_id.as_deref()
    }

    pub fn signal_kind(&self) -> &SkillFeedbackSignalKind {
        &self.signal_kind
    }

    pub fn reason_code(&self) -> Option<&crate::SkillReasonCode> {
        self.reason_code.as_ref()
    }

    pub fn occurred_at(&self) -> time::OffsetDateTime {
        self.occurred_at
    }

    pub fn idempotency_key(&self) -> &str {
        &self.idempotency_key
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SkillEffectivenessContractError {
    InvalidWorkspaceId,
    InvalidStableSkillName,
    InvalidLifecycleVersionId,
    InvalidSessionId,
    InvalidTaskId,
    InvalidOccurredAt,
    InvalidIdempotencyKey,
    UnknownSignalKind,
    MissingSkipReason,
    TooManyReasonHistogramEntries { actual: usize, maximum: usize },
    TooManyPositiveEvidence { actual: usize, maximum: usize },
    TooManyNegativeEvidence { actual: usize, maximum: usize },
    CounterOverflow,
}

fn is_identifier(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= MAX_SKILL_FEEDBACK_IDENTIFIER_BYTES
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'))
}

fn is_idempotency_key(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= MAX_SKILL_FEEDBACK_IDEMPOTENCY_KEY_BYTES
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-' | b':'))
}

fn validate_optional_identifier(
    value: Option<String>,
    error: SkillEffectivenessContractError,
) -> Result<Option<String>, SkillEffectivenessContractError> {
    value
        .map(|value| {
            let value = value.trim().to_owned();
            if is_identifier(&value) {
                Ok(value)
            } else {
                Err(error)
            }
        })
        .transpose()
}

pub fn validate_skill_feedback_signal(
    request: RecordSkillFeedbackSignalRequest,
) -> Result<ValidatedSkillFeedbackSignal, SkillEffectivenessContractError> {
    let workspace_id = request.workspace_id.trim().to_ascii_lowercase();
    if !is_identifier(&workspace_id) {
        return Err(SkillEffectivenessContractError::InvalidWorkspaceId);
    }

    let stable_skill_name = request.stable_skill_name.trim().to_ascii_lowercase();
    if !is_identifier(&stable_skill_name) {
        return Err(SkillEffectivenessContractError::InvalidStableSkillName);
    }

    let lifecycle_version_id = validate_optional_identifier(
        request.lifecycle_version_id,
        SkillEffectivenessContractError::InvalidLifecycleVersionId,
    )?;
    let session_id = validate_optional_identifier(
        request.session_id,
        SkillEffectivenessContractError::InvalidSessionId,
    )?;
    let task_id = validate_optional_identifier(
        request.task_id,
        SkillEffectivenessContractError::InvalidTaskId,
    )?;

    if matches!(request.signal_kind, SkillFeedbackSignalKind::Unknown(_)) {
        return Err(SkillEffectivenessContractError::UnknownSignalKind);
    }
    if request.signal_kind == SkillFeedbackSignalKind::Skipped && request.reason_code.is_none() {
        return Err(SkillEffectivenessContractError::MissingSkipReason);
    }

    let occurred_at = time::OffsetDateTime::parse(
        request.occurred_at.trim(),
        &time::format_description::well_known::Rfc3339,
    )
    .map_err(|_| SkillEffectivenessContractError::InvalidOccurredAt)?;

    let idempotency_key = request.idempotency_key.trim().to_owned();
    if !is_idempotency_key(&idempotency_key) {
        return Err(SkillEffectivenessContractError::InvalidIdempotencyKey);
    }

    Ok(ValidatedSkillFeedbackSignal {
        workspace_id,
        stable_skill_name,
        lifecycle_version_id,
        session_id,
        task_id,
        signal_kind: request.signal_kind,
        reason_code: request.reason_code,
        occurred_at,
        idempotency_key,
    })
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SkillFeedbackReasonCount {
    pub reason_code: crate::SkillReasonCode,
    pub count: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SkillFeedbackEvidence {
    pub occurred_at: time::OffsetDateTime,
    pub signal_kind: SkillFeedbackSignalKind,
    pub reason_code: Option<crate::SkillReasonCode>,
    pub session_id: Option<String>,
    pub task_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SkillEffectivenessFeedbackSnapshot {
    pub stable_skill_name: String,
    pub lifecycle_version_id: Option<String>,
    pub generated_at: time::OffsetDateTime,
    pub sample_count: u64,
    pub recommended_count: u64,
    pub selected_count: u64,
    pub attached_count: u64,
    pub skipped_reason_histogram: Vec<SkillFeedbackReasonCount>,
    pub succeeded_outcome_count: u64,
    pub failed_outcome_count: u64,
    pub helpful_count: u64,
    pub unhelpful_count: u64,
    pub needs_review_count: u64,
    pub posture: SkillEffectivenessPosture,
    pub reason_codes: Vec<crate::SkillReasonCode>,
    pub next_action: crate::SkillActionReasonCode,
    pub latest_positive_evidence: Vec<SkillFeedbackEvidence>,
    pub latest_negative_evidence: Vec<SkillFeedbackEvidence>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillEffectivenessSnapshotInput {
    pub stable_skill_name: String,
    pub lifecycle_version_id: Option<String>,
    pub generated_at: time::OffsetDateTime,
    pub recommended_count: u64,
    pub selected_count: u64,
    pub attached_count: u64,
    pub skipped_reason_histogram: Vec<SkillFeedbackReasonCount>,
    pub succeeded_outcome_count: u64,
    pub failed_outcome_count: u64,
    pub helpful_count: u64,
    pub unhelpful_count: u64,
    pub needs_review_count: u64,
    pub posture: SkillEffectivenessPosture,
    pub reason_codes: Vec<crate::SkillReasonCode>,
    pub next_action: crate::SkillActionReasonCode,
    pub latest_positive_evidence: Vec<SkillFeedbackEvidence>,
    pub latest_negative_evidence: Vec<SkillFeedbackEvidence>,
}

impl SkillEffectivenessFeedbackSnapshot {
    pub fn new(
        input: SkillEffectivenessSnapshotInput,
    ) -> Result<Self, SkillEffectivenessContractError> {
        if !is_identifier(&input.stable_skill_name) {
            return Err(SkillEffectivenessContractError::InvalidStableSkillName);
        }
        let lifecycle_version_id = validate_optional_identifier(
            input.lifecycle_version_id,
            SkillEffectivenessContractError::InvalidLifecycleVersionId,
        )?;
        if input.skipped_reason_histogram.len() > MAX_SKILL_FEEDBACK_REASON_HISTOGRAM {
            return Err(
                SkillEffectivenessContractError::TooManyReasonHistogramEntries {
                    actual: input.skipped_reason_histogram.len(),
                    maximum: MAX_SKILL_FEEDBACK_REASON_HISTOGRAM,
                },
            );
        }
        if input.latest_positive_evidence.len() > MAX_SKILL_FEEDBACK_POSITIVE_EVIDENCE {
            return Err(SkillEffectivenessContractError::TooManyPositiveEvidence {
                actual: input.latest_positive_evidence.len(),
                maximum: MAX_SKILL_FEEDBACK_POSITIVE_EVIDENCE,
            });
        }
        if input.latest_negative_evidence.len() > MAX_SKILL_FEEDBACK_NEGATIVE_EVIDENCE {
            return Err(SkillEffectivenessContractError::TooManyNegativeEvidence {
                actual: input.latest_negative_evidence.len(),
                maximum: MAX_SKILL_FEEDBACK_NEGATIVE_EVIDENCE,
            });
        }
        for evidence in input
            .latest_positive_evidence
            .iter()
            .chain(&input.latest_negative_evidence)
        {
            if evidence
                .session_id
                .as_deref()
                .is_some_and(|value| !is_identifier(value))
            {
                return Err(SkillEffectivenessContractError::InvalidSessionId);
            }
            if evidence
                .task_id
                .as_deref()
                .is_some_and(|value| !is_identifier(value))
            {
                return Err(SkillEffectivenessContractError::InvalidTaskId);
            }
        }

        let sample_count = input
            .succeeded_outcome_count
            .checked_add(input.failed_outcome_count)
            .and_then(|value| value.checked_add(input.helpful_count))
            .and_then(|value| value.checked_add(input.unhelpful_count))
            .and_then(|value| value.checked_add(input.needs_review_count))
            .ok_or(SkillEffectivenessContractError::CounterOverflow)?;

        Ok(Self {
            stable_skill_name: input.stable_skill_name,
            lifecycle_version_id,
            generated_at: input.generated_at,
            sample_count,
            recommended_count: input.recommended_count,
            selected_count: input.selected_count,
            attached_count: input.attached_count,
            skipped_reason_histogram: input.skipped_reason_histogram,
            succeeded_outcome_count: input.succeeded_outcome_count,
            failed_outcome_count: input.failed_outcome_count,
            helpful_count: input.helpful_count,
            unhelpful_count: input.unhelpful_count,
            needs_review_count: input.needs_review_count,
            posture: input.posture,
            reason_codes: input.reason_codes,
            next_action: input.next_action,
            latest_positive_evidence: input.latest_positive_evidence,
            latest_negative_evidence: input.latest_negative_evidence,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SkillTerminalOutcome {
    Succeeded,
    Failed,
    Other(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SkillOutcomeAttribution {
    Attributed {
        stable_skill_name: String,
        signal_kind: SkillFeedbackSignalKind,
    },
    NoAttachedSkill,
    AmbiguousMultipleSkills {
        attached_count: usize,
    },
    InvalidAttachedSkillName,
    UnsupportedOutcome {
        raw: String,
    },
}

pub fn attribute_skill_terminal_outcome(
    attached_skill_names: &[String],
    outcome: SkillTerminalOutcome,
) -> SkillOutcomeAttribution {
    match attached_skill_names {
        [] => SkillOutcomeAttribution::NoAttachedSkill,
        [stable_skill_name] => {
            let stable_skill_name = stable_skill_name.trim().to_ascii_lowercase();
            if !is_identifier(&stable_skill_name) {
                return SkillOutcomeAttribution::InvalidAttachedSkillName;
            }

            match outcome {
                SkillTerminalOutcome::Succeeded => SkillOutcomeAttribution::Attributed {
                    stable_skill_name,
                    signal_kind: SkillFeedbackSignalKind::TaskSucceeded,
                },
                SkillTerminalOutcome::Failed => SkillOutcomeAttribution::Attributed {
                    stable_skill_name,
                    signal_kind: SkillFeedbackSignalKind::TaskFailed,
                },
                SkillTerminalOutcome::Other(raw) => {
                    SkillOutcomeAttribution::UnsupportedOutcome { raw }
                }
            }
        }
        names => SkillOutcomeAttribution::AmbiguousMultipleSkills {
            attached_count: names.len(),
        },
    }
}

pub const MIN_SKILL_EFFECTIVENESS_SAMPLES: u64 = 5;
pub const MIN_SKILL_EFFECTIVENESS_DISABLE_SAMPLES: u64 = 10;
pub const SKILL_EFFECTIVENESS_REVIEW_NEGATIVE_BPS: u64 = 3_000;
pub const SKILL_EFFECTIVENESS_DISABLE_NEGATIVE_BPS: u64 = 6_000;
pub const SKILL_EFFECTIVENESS_NEEDS_REVIEW_COUNT: u64 = 2;
pub const SKILL_EFFECTIVENESS_UNHELPFUL_DISABLE_COUNT: u64 = 5;
pub const SKILL_EFFECTIVENESS_NEGATIVE_OUTCOME_COUNT: u64 = 2;
pub const SKILL_EFFECTIVENESS_REPEATED_SKIP_COUNT: u64 = 3;

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct SkillEffectivenessEvaluationInput {
    pub succeeded_outcome_count: u64,
    pub failed_outcome_count: u64,
    pub helpful_count: u64,
    pub unhelpful_count: u64,
    pub needs_review_count: u64,
    pub repeated_setup_or_blocked_skip_count: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillEffectivenessEvaluation {
    pub sample_count: u64,
    pub negative_ratio_basis_points: u32,
    pub posture: SkillEffectivenessPosture,
    pub reason_codes: Vec<crate::SkillReasonCode>,
    pub next_action: crate::SkillActionReasonCode,
}

pub fn evaluate_skill_effectiveness(
    input: SkillEffectivenessEvaluationInput,
) -> Result<SkillEffectivenessEvaluation, SkillEffectivenessContractError> {
    let sample_count = input
        .succeeded_outcome_count
        .checked_add(input.failed_outcome_count)
        .and_then(|value| value.checked_add(input.helpful_count))
        .and_then(|value| value.checked_add(input.unhelpful_count))
        .and_then(|value| value.checked_add(input.needs_review_count))
        .ok_or(SkillEffectivenessContractError::CounterOverflow)?;
    let negative_count = input
        .failed_outcome_count
        .checked_add(input.unhelpful_count)
        .and_then(|value| value.checked_add(input.needs_review_count))
        .ok_or(SkillEffectivenessContractError::CounterOverflow)?;
    let negative_outcome_count = input
        .failed_outcome_count
        .checked_add(input.unhelpful_count)
        .ok_or(SkillEffectivenessContractError::CounterOverflow)?;

    let negative_ratio_basis_points = if sample_count == 0 {
        0
    } else {
        ((u128::from(negative_count) * 10_000) / u128::from(sample_count)) as u32
    };

    let (posture, next_action, primary_reason) = if sample_count < MIN_SKILL_EFFECTIVENESS_SAMPLES {
        (
            SkillEffectivenessPosture::InsufficientData,
            crate::SkillActionReasonCode::GatherEffectivenessEvidence,
            crate::SkillReasonCode::EffectivenessInsufficientData,
        )
    } else if sample_count >= MIN_SKILL_EFFECTIVENESS_DISABLE_SAMPLES
        && u64::from(negative_ratio_basis_points) >= SKILL_EFFECTIVENESS_DISABLE_NEGATIVE_BPS
    {
        (
            SkillEffectivenessPosture::ConsiderDisable,
            crate::SkillActionReasonCode::ConsiderDisableSkill,
            crate::SkillReasonCode::EffectivenessConsiderDisable,
        )
    } else if input.unhelpful_count >= SKILL_EFFECTIVENESS_UNHELPFUL_DISABLE_COUNT {
        (
            SkillEffectivenessPosture::ConsiderDisable,
            crate::SkillActionReasonCode::ConsiderDisableSkill,
            crate::SkillReasonCode::EffectivenessConsiderDisable,
        )
    } else if input.needs_review_count >= SKILL_EFFECTIVENESS_NEEDS_REVIEW_COUNT
        && negative_outcome_count >= SKILL_EFFECTIVENESS_NEGATIVE_OUTCOME_COUNT
    {
        (
            SkillEffectivenessPosture::ConsiderDisable,
            crate::SkillActionReasonCode::ConsiderDisableSkill,
            crate::SkillReasonCode::EffectivenessConsiderDisable,
        )
    } else if u64::from(negative_ratio_basis_points) >= SKILL_EFFECTIVENESS_REVIEW_NEGATIVE_BPS
        || input.needs_review_count >= SKILL_EFFECTIVENESS_NEEDS_REVIEW_COUNT
    {
        (
            SkillEffectivenessPosture::NeedsReview,
            crate::SkillActionReasonCode::ReviewSkillEffectiveness,
            crate::SkillReasonCode::EffectivenessNeedsReview,
        )
    } else {
        (
            SkillEffectivenessPosture::Healthy,
            crate::SkillActionReasonCode::ContinueUsingSkill,
            crate::SkillReasonCode::EffectivenessHealthy,
        )
    };

    let mut reason_codes = vec![primary_reason];
    let mut append_reason = |reason| {
        if !reason_codes.contains(&reason) {
            reason_codes.push(reason);
        }
    };
    if u64::from(negative_ratio_basis_points) >= SKILL_EFFECTIVENESS_REVIEW_NEGATIVE_BPS {
        append_reason(crate::SkillReasonCode::EffectivenessNegativeRatioHigh);
    }
    if input.unhelpful_count >= SKILL_EFFECTIVENESS_UNHELPFUL_DISABLE_COUNT {
        append_reason(crate::SkillReasonCode::EffectivenessOperatorUnhelpful);
    }
    if input.needs_review_count >= SKILL_EFFECTIVENESS_NEEDS_REVIEW_COUNT {
        append_reason(crate::SkillReasonCode::EffectivenessOperatorNeedsReview);
    }
    if input.repeated_setup_or_blocked_skip_count >= SKILL_EFFECTIVENESS_REPEATED_SKIP_COUNT {
        append_reason(crate::SkillReasonCode::EffectivenessRepeatedSkip);
    }

    Ok(SkillEffectivenessEvaluation {
        sample_count,
        negative_ratio_basis_points,
        posture,
        reason_codes,
        next_action,
    })
}
