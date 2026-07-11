use anyhow::Result;
use async_trait::async_trait;
use zen_agent_adapters::{WorkspaceSkillTargetPolicy, WorkspaceSkillTargetPolicyError};
use zen_agent_ports::{
    SkillPackageWriteError, SkillPackageWriteReceipt, SkillPackageWriteRequest,
    SkillPackageWriterPort,
};

struct CreateOnlyWriter;

#[async_trait]
impl SkillPackageWriterPort for CreateOnlyWriter {
    async fn create_new(
        &self,
        request: SkillPackageWriteRequest,
    ) -> Result<SkillPackageWriteReceipt, SkillPackageWriteError> {
        Ok(SkillPackageWriteReceipt {
            relative_package_path: format!("skills/{}", request.name),
        })
    }
}

#[test]
fn target_policy_plans_only_workspace_skills_child() -> Result<()> {
    let workspace = tempfile::TempDir::new()?;
    std::fs::create_dir(workspace.path().join("skills"))?;
    let plan =
        WorkspaceSkillTargetPolicy::new(workspace.path().to_path_buf()).plan("rust-review")?;
    assert_eq!(
        plan.skills_root(),
        workspace.path().join("skills").canonicalize()?
    );
    assert_eq!(plan.target_path(), plan.skills_root().join("rust-review"));
    assert!(!plan.target_exists());
    Ok(())
}
#[test]
fn target_policy_rejects_names_with_path_semantics() -> Result<()> {
    let workspace = tempfile::TempDir::new()?;
    std::fs::create_dir(workspace.path().join("skills"))?;
    let policy = WorkspaceSkillTargetPolicy::new(workspace.path().to_path_buf());
    for name in [
        "../escape",
        "a/b",
        "a\\b",
        ".",
        "..",
        "C:",
        "con",
        "com2",
        "lpt9",
        "Upper",
    ] {
        assert_eq!(
            policy.plan(name).unwrap_err(),
            WorkspaceSkillTargetPolicyError::InvalidName
        );
    }
    Ok(())
}
#[test]
fn target_policy_classifies_missing_and_non_directory_roots() -> Result<()> {
    let workspace = tempfile::TempDir::new()?;
    let missing = workspace.path().join("missing");
    assert_eq!(
        WorkspaceSkillTargetPolicy::new(missing)
            .plan("rust-review")
            .unwrap_err(),
        WorkspaceSkillTargetPolicyError::WorkspaceMissing
    );
    let file = workspace.path().join("file");
    std::fs::write(&file, b"x")?;
    assert_eq!(
        WorkspaceSkillTargetPolicy::new(file)
            .plan("rust-review")
            .unwrap_err(),
        WorkspaceSkillTargetPolicyError::WorkspaceNotDirectory
    );
    std::fs::write(workspace.path().join("skills"), b"x")?;
    assert_eq!(
        WorkspaceSkillTargetPolicy::new(workspace.path().to_path_buf())
            .plan("rust-review")
            .unwrap_err(),
        WorkspaceSkillTargetPolicyError::SkillsRootNotDirectory
    );
    Ok(())
}
#[test]
fn missing_skills_root_is_a_safe_create_plan() -> Result<()> {
    let _writer = CreateOnlyWriter;
    let workspace = tempfile::TempDir::new()?;
    let policy = WorkspaceSkillTargetPolicy::new(workspace.path().to_path_buf());
    let plan = policy.plan("docs-helper")?;
    assert!(!plan.skills_root_exists());
    assert!(!plan.skills_root().exists());
    assert!(!plan.target_exists());
    assert_eq!(plan.target_path(), plan.skills_root().join("docs-helper"));
    Ok(())
}
#[test]
fn target_policy_reports_existing_targets_without_mutating_them() -> Result<()> {
    let workspace = tempfile::TempDir::new()?;
    let skills = workspace.path().join("skills");
    std::fs::create_dir(&skills)?;
    std::fs::create_dir(skills.join("rust-review"))?;
    let plan =
        WorkspaceSkillTargetPolicy::new(workspace.path().to_path_buf()).plan("rust-review")?;
    assert!(plan.target_exists());
    assert!(plan.target_path().is_dir());

    std::fs::write(skills.join("docs-helper"), b"existing")?;
    let plan =
        WorkspaceSkillTargetPolicy::new(workspace.path().to_path_buf()).plan("docs-helper")?;
    assert!(plan.target_exists());
    assert!(plan.target_path().is_file());
    Ok(())
}
#[cfg(windows)]
#[test]
fn target_policy_rejects_symlink_escape() -> Result<()> {
    use std::io::ErrorKind;
    let workspace = tempfile::TempDir::new()?;
    let outside = tempfile::TempDir::new()?;
    let skills = workspace.path().join("skills");
    std::fs::create_dir(&skills)?;
    if let Err(error) =
        std::os::windows::fs::symlink_dir(outside.path(), skills.join("rust-review"))
    {
        if error.kind() == ErrorKind::PermissionDenied || error.raw_os_error() == Some(1314) {
            return Ok(());
        }
        return Err(error.into());
    }
    assert_eq!(
        WorkspaceSkillTargetPolicy::new(workspace.path().to_path_buf())
            .plan("rust-review")
            .unwrap_err(),
        WorkspaceSkillTargetPolicyError::ExistingAncestorEscapesRoot
    );
    Ok(())
}
#[cfg(unix)]
#[test]
fn target_policy_rejects_symlink_escape() -> Result<()> {
    let workspace = tempfile::TempDir::new()?;
    let outside = tempfile::TempDir::new()?;
    let skills = workspace.path().join("skills");
    std::fs::create_dir(&skills)?;
    std::os::unix::fs::symlink(outside.path(), skills.join("rust-review"))?;
    assert_eq!(
        WorkspaceSkillTargetPolicy::new(workspace.path().to_path_buf())
            .plan("rust-review")
            .unwrap_err(),
        WorkspaceSkillTargetPolicyError::ExistingAncestorEscapesRoot
    );
    Ok(())
}
