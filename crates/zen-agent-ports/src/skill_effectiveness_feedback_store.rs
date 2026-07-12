use anyhow::Result;
use async_trait::async_trait;
use std::fmt::Debug;
use time::OffsetDateTime;
use zen_agent_domain::{SkillEffectivenessFeedbackSnapshot, ValidatedSkillFeedbackSignal};

pub const SKILL_FEEDBACK_IDEMPOTENCY_WINDOW: usize = 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SkillFeedbackApplyStatus {
    Applied,
    Duplicate,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApplySkillFeedbackSignalResult {
    pub status: SkillFeedbackApplyStatus,
    pub stable_snapshot: SkillEffectivenessFeedbackSnapshot,
    pub version_snapshot: Option<SkillEffectivenessFeedbackSnapshot>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillEffectivenessFeedbackQuery {
    pub workspace_id: String,
    pub stable_skill_name: String,
    pub lifecycle_version_id: Option<String>,
    pub generated_at: OffsetDateTime,
}

#[async_trait]
pub trait SkillEffectivenessFeedbackStorePort: Debug + Send + Sync {
    async fn apply_skill_feedback_signal(
        &self,
        signal: ValidatedSkillFeedbackSignal,
    ) -> Result<ApplySkillFeedbackSignalResult>;

    async fn get_skill_effectiveness_feedback(
        &self,
        query: SkillEffectivenessFeedbackQuery,
    ) -> Result<Option<SkillEffectivenessFeedbackSnapshot>>;
}
