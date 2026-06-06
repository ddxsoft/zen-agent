use anyhow::Result;
use zen_agent_domain::{
    DependencyManagerKind, DependencyPreparationDeclaration, DependencyPreparationReasonCode,
    DependencyPreparationReviewDecision, DependencyReadinessState,
};

#[test]
fn dependency_preparation_workflow_creates_npm_proposal_without_installing() -> Result<()> {
    let workspace = temp_workspace("npm");
    std::fs::create_dir_all(&workspace)?;
    std::fs::write(workspace.join("package.json"), "{}")?;

    let declaration = npm_declaration();
    let snapshot = zen_agent_app::inspect_dependency_preparation(&workspace, declaration.clone())?;
    let proposal = zen_agent_app::create_dependency_preparation_proposal(&workspace, declaration)?;

    assert_eq!(snapshot.state, DependencyReadinessState::Missing);
    assert_eq!(
        proposal.reason_code,
        DependencyPreparationReasonCode::ProposalReady
    );
    assert_eq!(proposal.command_preview.executable, "npm");
    assert_eq!(proposal.command_preview.args, vec!["install"]);
    assert!(proposal.workspace_impact_summary.contains("package.json"));
    assert!(!workspace.join("node_modules").exists());
    assert!(!format!("{proposal:?}").contains("npm install"));
    assert!(!format!("{proposal:?}").contains("SECRET_VALUE"));
    Ok(())
}

#[test]
fn dependency_preparation_workflow_reviews_and_run_is_disabled() -> Result<()> {
    let workspace = temp_workspace("review");
    std::fs::create_dir_all(&workspace)?;
    std::fs::write(workspace.join("package.json"), "{}")?;
    let proposal =
        zen_agent_app::create_dependency_preparation_proposal(&workspace, npm_declaration())?;

    let approved = zen_agent_app::review_dependency_preparation_proposal(
        proposal,
        DependencyPreparationReviewDecision::Approved,
    );
    let run = zen_agent_app::run_dependency_preparation_proposal(&approved);

    assert_eq!(
        approved.review_decision,
        Some(DependencyPreparationReviewDecision::Approved)
    );
    assert_eq!(
        approved.reason_code,
        DependencyPreparationReasonCode::Approved
    );
    assert_eq!(run.reason_code, "dependency.prepare.run_disabled");
    assert_eq!(run.state, "policy_blocked");
    assert!(!workspace.join("node_modules").exists());
    Ok(())
}

#[test]
fn dependency_preparation_workflow_rejects_proposal() -> Result<()> {
    let workspace = temp_workspace("reject");
    std::fs::create_dir_all(&workspace)?;
    std::fs::write(workspace.join("package.json"), "{}")?;
    let proposal =
        zen_agent_app::create_dependency_preparation_proposal(&workspace, npm_declaration())?;

    let rejected = zen_agent_app::review_dependency_preparation_proposal(
        proposal,
        DependencyPreparationReviewDecision::Rejected,
    );

    assert_eq!(
        rejected.review_decision,
        Some(DependencyPreparationReviewDecision::Rejected)
    );
    assert_eq!(
        rejected.reason_code,
        DependencyPreparationReasonCode::Rejected
    );
    Ok(())
}

#[test]
fn dependency_preparation_workflow_reports_setup_needed_without_absolute_path_leak() -> Result<()> {
    let workspace = temp_workspace("missing");
    std::fs::create_dir_all(&workspace)?;

    let snapshot = zen_agent_app::inspect_dependency_preparation(&workspace, npm_declaration())?;

    assert_eq!(snapshot.state, DependencyReadinessState::SetupNeeded);
    assert_eq!(
        snapshot.reason_code,
        DependencyPreparationReasonCode::SetupNeeded
    );
    assert!(!format!("{snapshot:?}").contains(&workspace.to_string_lossy().to_string()));
    Ok(())
}

fn npm_declaration() -> DependencyPreparationDeclaration {
    DependencyPreparationDeclaration {
        manager: DependencyManagerKind::Npm,
        manifest_path_label: "package.json".to_owned(),
        lockfile_path_label: Some("package-lock.json".to_owned()),
        dependency_root_label: Some("node_modules".to_owned()),
    }
}

fn temp_workspace(name: &str) -> std::path::PathBuf {
    std::env::temp_dir().join(format!(
        "zen-agent-dependency-preparation-{name}-{}",
        uuid::Uuid::new_v4()
    ))
}
