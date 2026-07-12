use std::{error::Error, fmt};

use time::OffsetDateTime;

use super::{
    catalog_snapshot::SkillCatalogProjection,
    skill_daily_plan::{
        build_focused_skill_daily_plan, build_recommended_skill_daily_plan, SkillDailyPlanSnapshot,
        SkillDailyPlanValidationError, ValidatedPreviewSkillDailyPlanRequest,
        ValidatedSkillDailyPlanIntent,
    },
    skill_daily_plan_projection::{
        project_skill_daily_action_item, SkillDailyActionItemInput,
        SkillDailyPlanSnapshotSafetyError,
    },
    skill_recommendation::SkillRecommendationSnapshot,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SkillDailyPlanError {
    Validation(SkillDailyPlanValidationError),
    SkillNotFound { stable_name: String },
    UnsafeSnapshot { field: &'static str },
}

impl fmt::Display for SkillDailyPlanError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Validation(error) => write!(formatter, "{error}"),
            Self::SkillNotFound { stable_name } => {
                write!(
                    formatter,
                    "skill daily plan target not found: {stable_name}"
                )
            }
            Self::UnsafeSnapshot { field } => {
                write!(formatter, "unsafe skill daily plan snapshot field: {field}")
            }
        }
    }
}

impl Error for SkillDailyPlanError {}

impl From<SkillDailyPlanValidationError> for SkillDailyPlanError {
    fn from(error: SkillDailyPlanValidationError) -> Self {
        Self::Validation(error)
    }
}

impl From<SkillDailyPlanSnapshotSafetyError> for SkillDailyPlanError {
    fn from(error: SkillDailyPlanSnapshotSafetyError) -> Self {
        Self::UnsafeSnapshot { field: error.field }
    }
}

pub fn focused_plan_from_catalog(
    request: &ValidatedPreviewSkillDailyPlanRequest,
    catalog: &SkillCatalogProjection,
    generated_at: OffsetDateTime,
) -> Result<SkillDailyPlanSnapshot, SkillDailyPlanError> {
    let stable_name = match request.intent() {
        ValidatedSkillDailyPlanIntent::Focus { skill_name } => skill_name,
        ValidatedSkillDailyPlanIntent::Recommendation { .. } => {
            return Err(SkillDailyPlanError::UnsafeSnapshot { field: "intent" });
        }
    };
    let entry = catalog
        .entries()
        .iter()
        .find(|entry| entry.identity().stable_name() == stable_name)
        .ok_or_else(|| SkillDailyPlanError::SkillNotFound {
            stable_name: stable_name.clone(),
        })?;
    let mut item = project_skill_daily_action_item(SkillDailyActionItemInput {
        stable_name: entry.identity().stable_name().to_owned(),
        display_name: entry.display_name().to_owned(),
        availability: entry.availability().clone(),
        recommendation_posture: None,
        recommendation_score: None,
        reason_codes: entry.reason_codes().to_vec(),
        next_action: entry.next_action().clone(),
        human_summary: entry.human_summary().to_owned(),
    })?;
    item.set_effectiveness(entry.effectiveness().feedback().cloned());

    build_focused_skill_daily_plan(
        request,
        catalog.generated_at(),
        generated_at,
        item,
        entry.human_summary().to_owned(),
    )
    .map_err(Into::into)
}

pub fn recommended_plan_from_snapshot(
    request: &ValidatedPreviewSkillDailyPlanRequest,
    recommendation: &SkillRecommendationSnapshot,
    generated_at: OffsetDateTime,
) -> Result<SkillDailyPlanSnapshot, SkillDailyPlanError> {
    let items = recommendation
        .entries()
        .iter()
        .map(|entry| {
            let mut item = project_skill_daily_action_item(SkillDailyActionItemInput {
                stable_name: entry.identity().stable_name().to_owned(),
                display_name: entry.display_name().to_owned(),
                availability: entry.availability().clone(),
                recommendation_posture: Some(entry.posture().clone()),
                recommendation_score: Some(entry.final_score()),
                reason_codes: entry.reason_codes().to_vec(),
                next_action: entry.next_action().clone(),
                human_summary: entry.human_summary().to_owned(),
            })?;
            item.set_effectiveness(entry.effectiveness().cloned());
            Ok::<_, SkillDailyPlanSnapshotSafetyError>(item)
        })
        .collect::<Result<Vec<_>, _>>()?;

    build_recommended_skill_daily_plan(
        request,
        recommendation.catalog_generated_at(),
        generated_at,
        items,
        recommendation.unknown_active_skill_names().to_vec(),
        recommendation.next_action().cloned(),
        recommendation.human_summary().to_owned(),
    )
    .map_err(Into::into)
}
