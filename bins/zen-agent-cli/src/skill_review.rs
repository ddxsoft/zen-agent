//! A local cursor for the one review actually shown in this chat.
use zen_agent_client::SkillUseReviewSnapshot;
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingSkillReview {
    pub session_id: String,
    pub skill_name: String,
    pub proposal_id: String,
    pub expected_revision: u64,
}
impl PendingSkillReview {
    pub fn from_review(review: &SkillUseReviewSnapshot) -> Option<Self> {
        if !review.confirmation_available() {
            return None;
        }
        Some(Self {
            session_id: review.session_id.clone(),
            skill_name: review.skill_name.clone(),
            proposal_id: review.proposal_id.clone()?,
            expected_revision: review.expected_revision,
        })
    }
}
pub(crate) fn clear_skill_review(review: &mut Option<PendingSkillReview>) {
    *review = None;
}
