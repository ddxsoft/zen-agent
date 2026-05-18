use anyhow::{anyhow, Result};
use zen_agent_domain::{
    LearningIntentReviewState, ProfileFactState, SkillCandidateState, SkillRegistryEntryState,
    WatchTriggerKind,
};

pub fn parse_profile_fact_state_value(value: &str) -> Result<ProfileFactState> {
    match value {
        "CANDIDATE" => Ok(ProfileFactState::Candidate),
        "ACTIVE" => Ok(ProfileFactState::Active),
        "DISABLED" => Ok(ProfileFactState::Disabled),
        "RESET" => Ok(ProfileFactState::Reset),
        _ => Err(anyhow!("unknown profile fact state: {value}")),
    }
}

pub fn parse_learning_intent_review_state_value(
    value: &str,
) -> Result<LearningIntentReviewState> {
    match value {
        "PENDING_REVIEW" => Ok(LearningIntentReviewState::PendingReview),
        "APPROVED" => Ok(LearningIntentReviewState::Approved),
        "REJECTED" => Ok(LearningIntentReviewState::Rejected),
        "ROUTED" => Ok(LearningIntentReviewState::Routed),
        "DUPLICATE" => Ok(LearningIntentReviewState::Duplicate),
        "DEGRADED" => Ok(LearningIntentReviewState::Degraded),
        _ => Err(anyhow!("unknown learning intent review state: {value}")),
    }
}

pub fn parse_watch_trigger_kind_value(value: &str) -> Result<WatchTriggerKind> {
    match value {
        "TIME" => Ok(WatchTriggerKind::Time),
        "CHANNEL_MESSAGE" => Ok(WatchTriggerKind::ChannelMessage),
        "TASK_OUTCOME" => Ok(WatchTriggerKind::TaskOutcome),
        "MANUAL" => Ok(WatchTriggerKind::Manual),
        _ => Err(anyhow!("unknown watch trigger kind: {value}")),
    }
}

pub fn parse_skill_candidate_state_value(value: &str) -> Result<SkillCandidateState> {
    match value {
        "PROPOSED" => Ok(SkillCandidateState::Proposed),
        "NEEDS_REVIEW" => Ok(SkillCandidateState::NeedsReview),
        "ACCEPTED" => Ok(SkillCandidateState::Accepted),
        "REJECTED" => Ok(SkillCandidateState::Rejected),
        "ARCHIVED" => Ok(SkillCandidateState::Archived),
        _ => Err(anyhow!("unknown skill candidate state: {value}")),
    }
}

pub fn parse_skill_registry_entry_state_value(
    value: &str,
) -> Result<SkillRegistryEntryState> {
    match value {
        "ACTIVE" => Ok(SkillRegistryEntryState::Active),
        "DISABLED" => Ok(SkillRegistryEntryState::Disabled),
        "RETIRED" => Ok(SkillRegistryEntryState::Retired),
        _ => Err(anyhow!("unknown skill registry entry state: {value}")),
    }
}
