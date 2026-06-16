use std::path::Path;

use anyhow::Result;
use zen_agent_domain::{
    DependencyPreparationDeclaration, DependencyPreparationProposal,
    DependencyPreparationReviewDecision, DependencyPreparationSnapshot,
};

use crate::app::services::extensions::ExtensionService;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DependencyPreparationRunEvidence {
    pub proposal_id: String,
    pub state: String,
    pub reason_code: String,
    pub message: String,
}

pub fn inspect_dependency_preparation(
    workspace_root: &Path,
    declaration: DependencyPreparationDeclaration,
) -> Result<DependencyPreparationSnapshot> {
    ExtensionService::inspect_dependency_preparation(workspace_root, declaration)
}

pub fn create_dependency_preparation_proposal(
    workspace_root: &Path,
    declaration: DependencyPreparationDeclaration,
) -> Result<DependencyPreparationProposal> {
    ExtensionService::create_dependency_preparation_proposal(workspace_root, declaration)
}

pub fn review_dependency_preparation_proposal(
    proposal: DependencyPreparationProposal,
    decision: DependencyPreparationReviewDecision,
) -> DependencyPreparationProposal {
    ExtensionService::review_dependency_preparation_proposal(proposal, decision)
}

pub fn run_dependency_preparation_proposal(
    proposal: &DependencyPreparationProposal,
) -> DependencyPreparationRunEvidence {
    ExtensionService::run_dependency_preparation_proposal(proposal)
}
