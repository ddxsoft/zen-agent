use crate::effect::{EffectId, EffectScope};
use zen_agent_client::SkillUseReviewSnapshot;
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillReviewState {
    pub scope: EffectScope,
    pub skill_name: String,
    pub snapshot: Option<SkillUseReviewSnapshot>,
    pub in_flight: Option<EffectId>,
    pub submitting: bool,
    pub scroll: u16,
}
pub(crate) fn review_can_confirm(
    same_scope: bool,
    in_flight: bool,
    has_proposal: bool,
    confirmation_required: bool,
    other_approval: bool,
) -> bool {
    same_scope && !in_flight && has_proposal && confirmation_required && !other_approval
}
