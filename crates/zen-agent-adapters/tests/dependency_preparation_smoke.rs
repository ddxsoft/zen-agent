use anyhow::Result;
use tempfile::TempDir;
use zen_agent_adapters::LocalDependencyPreparationInspector;
use zen_agent_domain::{
    DependencyManagerKind, DependencyPreparationDeclaration, DependencyPreparationReasonCode,
    DependencyReadinessState,
};

#[test]
fn npm_dependency_missing_produces_prepare_proposal_without_execution() -> Result<()> {
    let workspace = TempDir::new()?;
    std::fs::write(workspace.path().join("package.json"), "{}")?;
    let inspector = LocalDependencyPreparationInspector::new();

    let snapshot = inspector.inspect(
        workspace.path(),
        DependencyPreparationDeclaration {
            manager: DependencyManagerKind::Npm,
            manifest_path_label: "package.json".to_owned(),
            lockfile_path_label: Some("package-lock.json".to_owned()),
            dependency_root_label: Some("node_modules".to_owned()),
        },
    )?;
    let proposal = inspector.build_prepare_proposal(&snapshot)?;

    assert_eq!(snapshot.state, DependencyReadinessState::Missing);
    assert_eq!(
        snapshot.reason_code,
        DependencyPreparationReasonCode::Missing
    );
    assert_eq!(proposal.command_preview.executable, "npm");
    assert_eq!(proposal.command_preview.args, vec!["install"]);
    assert!(proposal.requires_approval);
    assert_eq!(proposal.run_policy.as_str(), "disabled");
    assert!(!workspace.path().join("node_modules").exists());
    assert!(!format!("{proposal:?}").contains("npm install"));
    Ok(())
}

#[test]
fn pip_dependency_missing_uses_requirements_command_preview() -> Result<()> {
    let workspace = TempDir::new()?;
    std::fs::write(workspace.path().join("requirements.txt"), "pytest\n")?;
    let inspector = LocalDependencyPreparationInspector::new();

    let snapshot = inspector.inspect(
        workspace.path(),
        DependencyPreparationDeclaration {
            manager: DependencyManagerKind::Pip,
            manifest_path_label: "requirements.txt".to_owned(),
            lockfile_path_label: None,
            dependency_root_label: Some(".venv".to_owned()),
        },
    )?;
    let proposal = inspector.build_prepare_proposal(&snapshot)?;

    assert_eq!(snapshot.state, DependencyReadinessState::Missing);
    assert_eq!(proposal.command_preview.executable, "pip");
    assert_eq!(
        proposal.command_preview.args,
        vec!["install", "-r", "requirements.txt"]
    );
    assert!(!workspace.path().join(".venv").exists());
    Ok(())
}

#[test]
fn missing_manifest_reports_setup_needed() -> Result<()> {
    let workspace = TempDir::new()?;
    let inspector = LocalDependencyPreparationInspector::new();

    let snapshot = inspector.inspect(
        workspace.path(),
        DependencyPreparationDeclaration {
            manager: DependencyManagerKind::Npm,
            manifest_path_label: "package.json".to_owned(),
            lockfile_path_label: None,
            dependency_root_label: Some("node_modules".to_owned()),
        },
    )?;

    assert_eq!(snapshot.state, DependencyReadinessState::SetupNeeded);
    assert_eq!(
        snapshot.reason_code,
        DependencyPreparationReasonCode::SetupNeeded
    );
    Ok(())
}

#[test]
fn unsafe_dependency_path_labels_are_rejected() -> Result<()> {
    let workspace = TempDir::new()?;
    let inspector = LocalDependencyPreparationInspector::new();

    for label in [
        "../package.json",
        "/tmp/package.json",
        "C:/tmp/package.json",
        "nested\\package.json",
        "secret-package.json",
        "token-package.json",
    ] {
        let err = inspector
            .inspect(
                workspace.path(),
                DependencyPreparationDeclaration {
                    manager: DependencyManagerKind::Npm,
                    manifest_path_label: label.to_owned(),
                    lockfile_path_label: None,
                    dependency_root_label: Some("node_modules".to_owned()),
                },
            )
            .expect_err("unsafe label should be rejected");
        assert!(err.to_string().contains("dependency path label"));
    }
    Ok(())
}
