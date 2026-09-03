mod fold;
mod materialize;
mod planner;
mod selection;
mod semantic_facts;
mod validation;

pub use fold::{fold_frontier_summary, FrontierFoldError, FrontierFoldInput, FrontierFoldOutput};
pub use materialize::{materialize_frontier_candidate, MaterializedFrontierCandidate};
pub use planner::{plan_frontier, FrontierPlanInput};
pub use selection::{
    select_frontier_prefix, FrontierPrefixSelection, FrontierSelectionDecision,
    FrontierSelectionInput,
};
pub use semantic_facts::{project_semantic_fact_seeds, SemanticFactProjectionError};
#[doc(hidden)]
pub use validation::{
    validate_frontier_candidate, FrontierCandidateValidationDecision,
    FrontierCandidateValidationInput,
};

pub(super) fn request_rendered_bytes(
    request: &zen_agent_domain::ChatCompletionRequest,
) -> anyhow::Result<usize> {
    let message_bytes = serde_json::to_vec(&request.messages)?.len();
    let tool_bytes = serde_json::to_vec(&request.tools)?.len();
    message_bytes
        .checked_add(tool_bytes)
        .ok_or_else(|| anyhow::anyhow!("frontier request byte count overflow"))
}
