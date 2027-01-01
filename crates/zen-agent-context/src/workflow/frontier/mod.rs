mod fold;
mod materialize;
mod planner;
mod selection;
mod semantic_facts;
mod validation;

#[doc(hidden)]
pub use fold::contains_secret_like;
pub use fold::{fold_frontier_summary, FrontierFoldInput};
pub use materialize::{materialize_frontier_candidate, MaterializedFrontierCandidate};
#[doc(hidden)]
pub use planner::plan_frontier_from_replay;
pub use planner::{deterministic_draft_digest, replace_selected_prefix};
pub use planner::{
    plan_frontier, plan_frontier_with_rebuild_context, FrontierPlanInput,
    FrontierSemanticRebuildContext,
};
pub use selection::{select_frontier_prefix, FrontierSelectionDecision, FrontierSelectionInput};
pub(crate) use semantic_facts::is_protected_instruction;
pub use semantic_facts::project_semantic_fact_seeds;
#[doc(hidden)]
pub use semantic_facts::{
    can_correct_constraint, correction_target, is_constraint_quote, is_verified_guard_fact,
    transcript_has_constraint, SemanticFactProjectionError,
};
#[doc(hidden)]
pub use validation::{
    validate_frontier_candidate, FrontierCandidateValidationDecision,
    FrontierCandidateValidationInput,
};

pub fn request_rendered_bytes(
    request: &zen_agent_domain::ChatCompletionRequest,
) -> anyhow::Result<usize> {
    let message_bytes = serde_json::to_vec(&request.messages)?.len();
    let tool_bytes = serde_json::to_vec(&request.tools)?.len();
    message_bytes
        .checked_add(tool_bytes)
        .ok_or_else(|| anyhow::anyhow!("frontier request byte count overflow"))
}
