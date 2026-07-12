use std::{collections::BTreeSet, error::Error, fmt};

use time::OffsetDateTime;
use zen_agent_domain::{SkillActionReasonCode, SkillDailyPlanMode};

use super::skill_daily_plan_projection::{
    validate_code_safe_snapshot_value, validate_summary_text, SkillDailyActionItem,
    SkillDailyPlanSnapshotSafetyError,
};

pub const DEFAULT_SKILL_DAILY_PLAN_LIMIT: u32 = 5;
pub const MAX_SKILL_DAILY_PLAN_LIMIT: u32 = 20;
pub const MAX_SKILL_DAILY_PLAN_PROMPT_BYTES: usize = 4096;
pub const MAX_SKILL_DAILY_PLAN_NAME_BYTES: usize = 128;
pub const MAX_SKILL_DAILY_PLAN_ACTIVE_NAMES: usize = 64;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreviewSkillDailyPlanRequest {
    pub workspace_id: String,
    pub focus_skill_name: Option<String>,
    pub prompt_preview: Option<String>,
    pub active_skill_names: Vec<String>,
    pub limit: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ValidatedSkillDailyPlanIntent {
    Focus { skill_name: String },
    Recommendation { prompt_preview: String },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValidatedPreviewSkillDailyPlanRequest {
    workspace_id: String,
    intent: ValidatedSkillDailyPlanIntent,
    active_skill_names: Vec<String>,
    limit: u32,
}

impl ValidatedPreviewSkillDailyPlanRequest {
    pub fn workspace_id(&self) -> &str {
        &self.workspace_id
    }

    pub fn intent(&self) -> &ValidatedSkillDailyPlanIntent {
        &self.intent
    }

    pub fn active_skill_names(&self) -> &[String] {
        &self.active_skill_names
    }

    pub fn limit(&self) -> u32 {
        self.limit
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SkillDailyPlanValidationError {
    AmbiguousMode,
    MissingMode,
    InvalidWorkspace,
    InvalidFocusSkillName,
    EmptyPrompt,
    PromptTooLarge {
        actual_bytes: usize,
        maximum_bytes: usize,
    },
    TooManyActiveSkillNames {
        actual: usize,
        maximum: usize,
    },
    InvalidActiveSkillName,
    InvalidLimit {
        actual: u32,
        minimum: u32,
        maximum: u32,
    },
}

impl fmt::Display for SkillDailyPlanValidationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::AmbiguousMode => f.write_str("daily plan request specifies multiple modes"),
            Self::MissingMode => f.write_str("daily plan request is missing a mode"),
            Self::InvalidWorkspace => f.write_str("daily plan workspace id is invalid"),
            Self::InvalidFocusSkillName => f.write_str("daily plan focus skill name is invalid"),
            Self::EmptyPrompt => f.write_str("daily plan prompt preview is empty"),
            Self::PromptTooLarge { .. } => f.write_str("daily plan prompt preview is too large"),
            Self::TooManyActiveSkillNames { .. } => {
                f.write_str("daily plan has too many active skill names")
            }
            Self::InvalidActiveSkillName => f.write_str("daily plan active skill name is invalid"),
            Self::InvalidLimit { .. } => f.write_str("daily plan limit is invalid"),
        }
    }
}

impl Error for SkillDailyPlanValidationError {}

pub fn validate_preview_skill_daily_plan_request(
    request: PreviewSkillDailyPlanRequest,
) -> Result<ValidatedPreviewSkillDailyPlanRequest, SkillDailyPlanValidationError> {
    let workspace_id = normalize_code_safe_name(&request.workspace_id)
        .ok_or(SkillDailyPlanValidationError::InvalidWorkspace)?;
    let limit = normalize_limit(request.limit)?;
    let active_skill_names = normalize_active_skill_names(request.active_skill_names)?;

    let focus = request
        .focus_skill_name
        .map(|name| {
            normalize_code_safe_name(&name)
                .ok_or(SkillDailyPlanValidationError::InvalidFocusSkillName)
        })
        .transpose()?;
    let prompt = request
        .prompt_preview
        .map(|prompt| validate_prompt_preview(&prompt))
        .transpose()?;

    let intent = match (focus, prompt) {
        (Some(_), Some(_)) => return Err(SkillDailyPlanValidationError::AmbiguousMode),
        (None, None) => return Err(SkillDailyPlanValidationError::MissingMode),
        (Some(skill_name), None) => ValidatedSkillDailyPlanIntent::Focus { skill_name },
        (None, Some(prompt_preview)) => {
            ValidatedSkillDailyPlanIntent::Recommendation { prompt_preview }
        }
    };

    Ok(ValidatedPreviewSkillDailyPlanRequest {
        workspace_id,
        intent,
        active_skill_names,
        limit,
    })
}

fn normalize_limit(limit: u32) -> Result<u32, SkillDailyPlanValidationError> {
    let normalized = if limit == 0 {
        DEFAULT_SKILL_DAILY_PLAN_LIMIT
    } else {
        limit
    };
    if (1..=MAX_SKILL_DAILY_PLAN_LIMIT).contains(&normalized) {
        Ok(normalized)
    } else {
        Err(SkillDailyPlanValidationError::InvalidLimit {
            actual: limit,
            minimum: 1,
            maximum: MAX_SKILL_DAILY_PLAN_LIMIT,
        })
    }
}

fn normalize_active_skill_names(
    active_skill_names: Vec<String>,
) -> Result<Vec<String>, SkillDailyPlanValidationError> {
    let mut names = BTreeSet::new();
    for name in active_skill_names {
        let normalized = normalize_code_safe_name(&name)
            .ok_or(SkillDailyPlanValidationError::InvalidActiveSkillName)?;
        names.insert(normalized);
    }
    if names.len() > MAX_SKILL_DAILY_PLAN_ACTIVE_NAMES {
        return Err(SkillDailyPlanValidationError::TooManyActiveSkillNames {
            actual: names.len(),
            maximum: MAX_SKILL_DAILY_PLAN_ACTIVE_NAMES,
        });
    }
    Ok(names.into_iter().collect())
}

fn validate_prompt_preview(prompt: &str) -> Result<String, SkillDailyPlanValidationError> {
    let trimmed = prompt.trim();
    if trimmed.is_empty() {
        return Err(SkillDailyPlanValidationError::EmptyPrompt);
    }
    let actual_bytes = trimmed.len();
    if actual_bytes > MAX_SKILL_DAILY_PLAN_PROMPT_BYTES {
        return Err(SkillDailyPlanValidationError::PromptTooLarge {
            actual_bytes,
            maximum_bytes: MAX_SKILL_DAILY_PLAN_PROMPT_BYTES,
        });
    }
    Ok(trimmed.to_owned())
}

pub(crate) fn normalize_code_safe_name(value: &str) -> Option<String> {
    let normalized = value.trim().to_ascii_lowercase();
    if normalized.is_empty()
        || normalized.len() > MAX_SKILL_DAILY_PLAN_NAME_BYTES
        || !normalized
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'))
    {
        return None;
    }
    Some(normalized)
}
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct SkillDailyPlanSnapshot {
    mode: SkillDailyPlanMode,
    catalog_generated_at: OffsetDateTime,
    generated_at: OffsetDateTime,
    active_skill_names: Vec<String>,
    items: Vec<SkillDailyActionItem>,
    unknown_active_skill_names: Vec<String>,
    next_action: Option<SkillActionReasonCode>,
    human_summary: String,
}

impl SkillDailyPlanSnapshot {
    pub fn mode(&self) -> &SkillDailyPlanMode {
        &self.mode
    }

    pub fn catalog_generated_at(&self) -> OffsetDateTime {
        self.catalog_generated_at
    }

    pub fn generated_at(&self) -> OffsetDateTime {
        self.generated_at
    }

    pub fn active_skill_names(&self) -> &[String] {
        &self.active_skill_names
    }

    pub fn items(&self) -> &[SkillDailyActionItem] {
        &self.items
    }

    pub fn unknown_active_skill_names(&self) -> &[String] {
        &self.unknown_active_skill_names
    }

    pub fn next_action(&self) -> Option<&SkillActionReasonCode> {
        self.next_action.as_ref()
    }

    pub fn human_summary(&self) -> &str {
        &self.human_summary
    }
}

pub fn build_focused_skill_daily_plan(
    request: &ValidatedPreviewSkillDailyPlanRequest,
    catalog_generated_at: OffsetDateTime,
    generated_at: OffsetDateTime,
    item: SkillDailyActionItem,
    human_summary: String,
) -> Result<SkillDailyPlanSnapshot, SkillDailyPlanSnapshotSafetyError> {
    if !matches!(
        request.intent(),
        ValidatedSkillDailyPlanIntent::Focus { .. }
    ) {
        return Err(SkillDailyPlanSnapshotSafetyError { field: "intent" });
    }
    let next_action = Some(item.next_action().clone());
    Ok(SkillDailyPlanSnapshot {
        mode: SkillDailyPlanMode::Focus,
        catalog_generated_at,
        generated_at,
        active_skill_names: request.active_skill_names().to_vec(),
        items: vec![item],
        unknown_active_skill_names: Vec::new(),
        next_action,
        human_summary: validate_summary_text(&human_summary, "human_summary")?,
    })
}
pub fn build_recommended_skill_daily_plan(
    request: &ValidatedPreviewSkillDailyPlanRequest,
    catalog_generated_at: OffsetDateTime,
    generated_at: OffsetDateTime,
    items: Vec<SkillDailyActionItem>,
    unknown_active_skill_names: Vec<String>,
    next_action: Option<SkillActionReasonCode>,
    human_summary: String,
) -> Result<SkillDailyPlanSnapshot, SkillDailyPlanSnapshotSafetyError> {
    if !matches!(
        request.intent(),
        ValidatedSkillDailyPlanIntent::Recommendation { .. }
    ) {
        return Err(SkillDailyPlanSnapshotSafetyError { field: "intent" });
    }
    if items.len() > MAX_SKILL_DAILY_PLAN_LIMIT as usize {
        return Err(SkillDailyPlanSnapshotSafetyError { field: "items" });
    }
    if unknown_active_skill_names.len() > MAX_SKILL_DAILY_PLAN_ACTIVE_NAMES {
        return Err(SkillDailyPlanSnapshotSafetyError {
            field: "unknown_active_skill_names",
        });
    }
    let mut validated_unknown_active_skill_names =
        Vec::with_capacity(unknown_active_skill_names.len());
    for name in unknown_active_skill_names {
        let normalized = validate_code_safe_snapshot_value(&name, "unknown_active_skill_names")?;
        validated_unknown_active_skill_names.push(normalized);
    }
    let next_action = next_action
        .map(|action| {
            validate_code_safe_snapshot_value(action.as_str(), "next_action")?;
            Ok(action)
        })
        .transpose()?;

    Ok(SkillDailyPlanSnapshot {
        mode: SkillDailyPlanMode::Recommendation,
        catalog_generated_at,
        generated_at,
        active_skill_names: request.active_skill_names().to_vec(),
        items,
        unknown_active_skill_names: validated_unknown_active_skill_names,
        next_action,
        human_summary: validate_summary_text(&human_summary, "human_summary")?,
    })
}
