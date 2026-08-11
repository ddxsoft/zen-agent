use std::{error::Error, fmt};

use zen_agent_domain::{
    SkillActionReasonCode, SkillAvailability, SkillEffectivenessFeedbackSnapshot, SkillReasonCode,
    SkillRecommendationPosture,
};

use super::skill_daily_plan::{normalize_code_safe_name, MAX_SKILL_DAILY_PLAN_NAME_BYTES};

pub const MAX_SKILL_DAILY_PLAN_SUMMARY_BYTES: usize = 512;
pub const MAX_SKILL_DAILY_PLAN_COMMAND_HINT_BYTES: usize = 256;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillDailyPlanSnapshotSafetyError {
    pub field: &'static str,
}

impl fmt::Display for SkillDailyPlanSnapshotSafetyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "unsafe skill daily plan snapshot field: {}", self.field)
    }
}

impl Error for SkillDailyPlanSnapshotSafetyError {}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillDailyActionItemInput {
    pub stable_name: String,
    pub display_name: String,
    pub availability: SkillAvailability,
    pub recommendation_posture: Option<SkillRecommendationPosture>,
    pub recommendation_score: Option<u32>,
    pub reason_codes: Vec<SkillReasonCode>,
    pub next_action: SkillActionReasonCode,
    pub human_summary: String,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct SkillDailyActionItem {
    stable_name: String,
    display_name: String,
    availability: SkillAvailability,
    recommendation_posture: Option<SkillRecommendationPosture>,
    recommendation_score: Option<u32>,
    effectiveness: Option<SkillEffectivenessFeedbackSnapshot>,
    reason_codes: Vec<SkillReasonCode>,
    next_action: SkillActionReasonCode,
    human_summary: String,
    command_hint: Option<String>,
    requires_confirmation: bool,
    is_directly_usable: bool,
}

impl SkillDailyActionItem {
    pub fn stable_name(&self) -> &str {
        &self.stable_name
    }

    pub fn display_name(&self) -> &str {
        &self.display_name
    }

    pub fn availability(&self) -> &SkillAvailability {
        &self.availability
    }

    pub fn recommendation_posture(&self) -> Option<&SkillRecommendationPosture> {
        self.recommendation_posture.as_ref()
    }

    pub fn recommendation_score(&self) -> Option<u32> {
        self.recommendation_score
    }
    pub fn effectiveness(&self) -> Option<&SkillEffectivenessFeedbackSnapshot> {
        self.effectiveness.as_ref()
    }
    pub(crate) fn set_effectiveness(
        &mut self,
        effectiveness: Option<SkillEffectivenessFeedbackSnapshot>,
    ) {
        self.effectiveness = effectiveness;
    }

    pub fn reason_codes(&self) -> &[SkillReasonCode] {
        &self.reason_codes
    }

    pub fn next_action(&self) -> &SkillActionReasonCode {
        &self.next_action
    }

    pub fn human_summary(&self) -> &str {
        &self.human_summary
    }

    pub fn command_hint(&self) -> Option<&str> {
        self.command_hint.as_deref()
    }

    pub fn requires_confirmation(&self) -> bool {
        self.requires_confirmation
    }

    pub fn is_directly_usable(&self) -> bool {
        self.is_directly_usable
    }
}

pub fn project_skill_daily_action_item(
    input: SkillDailyActionItemInput,
) -> Result<SkillDailyActionItem, SkillDailyPlanSnapshotSafetyError> {
    let stable_name = validate_code_safe_snapshot_value(&input.stable_name, "stable_name")?;
    let display_name = validate_bounded_safe_text(
        input.display_name.trim(),
        MAX_SKILL_DAILY_PLAN_NAME_BYTES,
        "display_name",
    )?;
    for reason in &input.reason_codes {
        validate_code_safe_snapshot_value(reason.as_str(), "reason_codes")?;
    }
    validate_code_safe_snapshot_value(input.next_action.as_str(), "next_action")?;
    let human_summary = validate_summary_text(&input.human_summary, "human_summary")?;

    let (command_hint, requires_confirmation, is_directly_usable) = match &input.next_action {
        SkillActionReasonCode::UseRecommendedSkill | SkillActionReasonCode::UseActiveVersion => {
            (Some(format!("/skill {stable_name}")), true, true)
        }
        SkillActionReasonCode::KeepActiveSkill => (None, false, true),
        SkillActionReasonCode::EnablePackage => (
            Some(format!("zen skill-packages enable {stable_name}")),
            true,
            false,
        ),
        SkillActionReasonCode::InspectPackage
        | SkillActionReasonCode::CompleteSetup
        | SkillActionReasonCode::ReviewLifecycle => (
            Some(format!("zen skill catalog explain {stable_name}")),
            false,
            false,
        ),
        SkillActionReasonCode::InspectDiagnostics
        | SkillActionReasonCode::CheckSkillPackage
        | SkillActionReasonCode::FixAuthoringIssues => (
            Some(format!("zen skill catalog check {stable_name}")),
            false,
            false,
        ),
        SkillActionReasonCode::DryRunSkillPackage => (
            Some(format!(
                "zen skill catalog dry-run {stable_name} --prompt <fixture>"
            )),
            false,
            false,
        ),
        SkillActionReasonCode::CreateSkillPackage
        | SkillActionReasonCode::NoReliableRecommendation
        | SkillActionReasonCode::GatherEffectivenessEvidence
        | SkillActionReasonCode::ReviewSkillEffectiveness
        | SkillActionReasonCode::ConsiderDisableSkill
        | SkillActionReasonCode::ContinueUsingSkill
        | SkillActionReasonCode::Unknown(_) => (None, false, false),
    };
    if command_hint
        .as_ref()
        .is_some_and(|hint| hint.len() > MAX_SKILL_DAILY_PLAN_COMMAND_HINT_BYTES)
    {
        return Err(SkillDailyPlanSnapshotSafetyError {
            field: "command_hint",
        });
    }

    Ok(SkillDailyActionItem {
        stable_name,
        display_name,
        availability: input.availability,
        recommendation_posture: input.recommendation_posture,
        recommendation_score: input.recommendation_score,
        effectiveness: None,
        reason_codes: input.reason_codes,
        next_action: input.next_action,
        human_summary,
        command_hint,
        requires_confirmation,
        is_directly_usable,
    })
}

pub(crate) fn validate_code_safe_snapshot_value(
    value: &str,
    field: &'static str,
) -> Result<String, SkillDailyPlanSnapshotSafetyError> {
    normalize_code_safe_name(value).ok_or(SkillDailyPlanSnapshotSafetyError { field })
}

pub(crate) fn validate_summary_text(
    value: &str,
    field: &'static str,
) -> Result<String, SkillDailyPlanSnapshotSafetyError> {
    validate_safe_text(value, field)?;
    Ok(truncate_utf8_with_ellipsis(
        value.trim(),
        MAX_SKILL_DAILY_PLAN_SUMMARY_BYTES,
    ))
}

fn validate_bounded_safe_text(
    value: &str,
    maximum_bytes: usize,
    field: &'static str,
) -> Result<String, SkillDailyPlanSnapshotSafetyError> {
    validate_safe_text(value, field)?;
    let trimmed = value.trim();
    if trimmed.is_empty() || trimmed.len() > maximum_bytes {
        return Err(SkillDailyPlanSnapshotSafetyError { field });
    }
    Ok(trimmed.to_owned())
}

fn validate_safe_text(
    value: &str,
    field: &'static str,
) -> Result<(), SkillDailyPlanSnapshotSafetyError> {
    let lower = value.to_ascii_lowercase();
    for marker in [
        "api_key=",
        "access_token=",
        "refresh_token=",
        "secret=",
        "bearer ",
        "sk-",
    ] {
        if lower.contains(marker) {
            return Err(SkillDailyPlanSnapshotSafetyError { field });
        }
    }
    if looks_like_absolute_path(value) {
        return Err(SkillDailyPlanSnapshotSafetyError { field });
    }
    Ok(())
}

fn looks_like_absolute_path(value: &str) -> bool {
    let lower = value.to_ascii_lowercase();
    let bytes = value.as_bytes();
    lower.contains("file:///")
        || value.contains("\\\\")
        || bytes.windows(3).any(|window| {
            matches!(window, [drive, b':', separator] if drive.is_ascii_alphabetic() && matches!(separator, b'\\' | b'/'))
        })
        || bytes.windows(2).enumerate().any(|(index, window)| {
            matches!(window, [b'/', next] if next.is_ascii_alphanumeric())
                && (index == 0 || is_absolute_path_boundary(bytes[index - 1]))
        })
}

fn is_absolute_path_boundary(byte: u8) -> bool {
    matches!(
        byte,
        b' ' | b'\t' | b'\n' | b'\r' | b':' | b'=' | b'(' | b'[' | b'{' | b'\'' | b'"'
    )
}

fn truncate_utf8_with_ellipsis(value: &str, maximum_bytes: usize) -> String {
    if value.len() <= maximum_bytes {
        return value.to_owned();
    }
    let ellipsis = "…";
    let mut end = maximum_bytes.saturating_sub(ellipsis.len());
    while !value.is_char_boundary(end) {
        end = end.saturating_sub(1);
    }
    let mut truncated = value[..end].to_owned();
    truncated.push_str(ellipsis);
    truncated
}
