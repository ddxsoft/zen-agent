use std::{error::Error, fmt};

use zen_agent_domain::{
    SkillActionReasonCode, SkillAvailability, SkillReasonCode, SkillRecommendationPosture,
};

use super::skill_daily_plan::{normalize_code_safe_name, MAX_SKILL_DAILY_PLAN_NAME_BYTES};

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
    let stable_name =
        normalize_code_safe_name(&input.stable_name).ok_or(SkillDailyPlanSnapshotSafetyError {
            field: "stable_name",
        })?;
    if input.display_name.trim().is_empty()
        || input.display_name.trim().len() > MAX_SKILL_DAILY_PLAN_NAME_BYTES
    {
        return Err(SkillDailyPlanSnapshotSafetyError {
            field: "display_name",
        });
    }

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
            Some(format!("zen skills explain {stable_name}")),
            false,
            false,
        ),
        SkillActionReasonCode::InspectDiagnostics
        | SkillActionReasonCode::CheckSkillPackage
        | SkillActionReasonCode::FixAuthoringIssues => (
            Some(format!("zen skills check {stable_name}")),
            false,
            false,
        ),
        SkillActionReasonCode::DryRunSkillPackage => (
            Some(format!(
                "zen skills dry-run {stable_name} --prompt <fixture>"
            )),
            false,
            false,
        ),
        SkillActionReasonCode::CreateSkillPackage
        | SkillActionReasonCode::NoReliableRecommendation
        | SkillActionReasonCode::Unknown(_) => (None, false, false),
    };

    Ok(SkillDailyActionItem {
        stable_name,
        display_name: input.display_name.trim().to_owned(),
        availability: input.availability,
        recommendation_posture: input.recommendation_posture,
        recommendation_score: input.recommendation_score,
        reason_codes: input.reason_codes,
        next_action: input.next_action,
        human_summary: input.human_summary,
        command_hint,
        requires_confirmation,
        is_directly_usable,
    })
}
