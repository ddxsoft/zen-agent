use std::path::Path;

use anyhow::Result;
use zen_agent_adapters::LocalDependencyPreparationInspector;
use zen_agent_domain::{
    DependencyPreparationDeclaration, DependencyPreparationProposal,
    DependencyPreparationReasonCode, DependencyPreparationReviewDecision,
    DependencyPreparationSnapshot, DependencyReadinessState,
};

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
    LocalDependencyPreparationInspector::new().inspect(workspace_root, declaration)
}

pub fn create_dependency_preparation_proposal(
    workspace_root: &Path,
    declaration: DependencyPreparationDeclaration,
) -> Result<DependencyPreparationProposal> {
    let inspector = LocalDependencyPreparationInspector::new();
    let snapshot = inspector.inspect(workspace_root, declaration)?;
    inspector.build_prepare_proposal(&snapshot)
}

pub fn review_dependency_preparation_proposal(
    mut proposal: DependencyPreparationProposal,
    decision: DependencyPreparationReviewDecision,
) -> DependencyPreparationProposal {
    proposal.review_decision = Some(decision);
    proposal.reason_code = match decision {
        DependencyPreparationReviewDecision::Approved => DependencyPreparationReasonCode::Approved,
        DependencyPreparationReviewDecision::Rejected => DependencyPreparationReasonCode::Rejected,
    };
    proposal
}

pub fn run_dependency_preparation_proposal(
    proposal: &DependencyPreparationProposal,
) -> DependencyPreparationRunEvidence {
    DependencyPreparationRunEvidence {
        proposal_id: proposal.proposal_id.clone(),
        state: DependencyReadinessState::PolicyBlocked.as_str().to_owned(),
        reason_code: DependencyPreparationReasonCode::RunDisabled
            .as_str()
            .to_owned(),
        message: "Dependency preparation run is disabled in v0.7.9-M2.".to_owned(),
    }
}
