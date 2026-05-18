use anyhow::Result;
use zen_agent_domain::SkillPackageScanVerdict;
use zen_agent_ports::ExtensionCatalogPort;

#[tokio::test]
async fn filesystem_skill_catalog_merges_profile_and_workspace_skills() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let profile_dir = temp.path().join(".zen-agent").join("skills");
    let workspace_dir = temp.path().join("skills");
    std::fs::create_dir_all(&profile_dir)?;
    std::fs::create_dir_all(&workspace_dir)?;

    std::fs::write(
        profile_dir.join("safe.json"),
        r#"{
  "name":"skill.safe-execution",
  "description":"profile copy",
  "access_mode":"PromptContext",
  "context_blocks":[{"title":"safe","content":"profile"}],
  "may_be_runtime_owner":false
}"#,
    )?;
    std::fs::write(
        workspace_dir.join("safe.json"),
        r#"{
  "name":"skill.safe-execution",
  "description":"workspace override",
  "access_mode":"PromptContext",
  "context_blocks":[{"title":"safe","content":"workspace"}],
  "may_be_runtime_owner":false
}"#,
    )?;

    let catalog = zen_agent_adapters::FilesystemSkillCatalog::new(profile_dir, workspace_dir);
    let skill = catalog
        .get_skill("skill.safe-execution")
        .await?
        .expect("skill");

    assert_eq!(skill.description, "workspace override");
    assert_eq!(skill.context_blocks[0].content, "workspace");
    Ok(())
}

#[tokio::test]
async fn filesystem_skill_catalog_projects_legacy_json_as_package() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let profile_dir = temp.path().join(".zen-agent").join("skills");
    let workspace_dir = temp.path().join("skills");
    std::fs::create_dir_all(&profile_dir)?;
    std::fs::create_dir_all(&workspace_dir)?;
    std::fs::write(
        profile_dir.join("safe.json"),
        r#"{
  "name":"skill.safe-execution",
  "description":"profile copy",
  "access_mode":"PromptContext",
  "context_blocks":[{"title":"safe","content":"profile"}],
  "may_be_runtime_owner":false
}"#,
    )?;

    let catalog = zen_agent_adapters::FilesystemSkillCatalog::new(profile_dir, workspace_dir);
    let package = catalog
        .get_skill_package("skill.safe-execution")
        .await?
        .expect("legacy package");

    assert_eq!(package.format, zen_agent_domain::SkillPackageFormat::LegacyJsonDescriptor);
    assert!(package.is_attachable);
    assert!(!package.may_be_runtime_owner);
    assert_eq!(package.context_blocks[0].content, "profile");
    Ok(())
}

#[tokio::test]
async fn filesystem_skill_catalog_workspace_directory_overrides_profile_package_by_name(
) -> Result<()> {
    let temp = tempfile::tempdir()?;
    let profile_dir = temp.path().join(".zen-agent").join("skills");
    let workspace_dir = temp.path().join("skills");
    let profile_package_dir = profile_dir.join("research");
    let workspace_package_dir = workspace_dir.join("research");
    std::fs::create_dir_all(&profile_package_dir)?;
    std::fs::create_dir_all(&workspace_package_dir)?;
    std::fs::write(
        profile_package_dir.join("SKILL.md"),
        r#"---
name: skill.workspace-research
description: Profile package
version: 1.0.0
category: software-development
---

Profile body.
"#,
    )?;
    std::fs::write(
        workspace_package_dir.join("SKILL.md"),
        r#"---
name: skill.workspace-research
description: Workspace package
version: 2.0.0
category: software-development
---

Workspace body.
"#,
    )?;

    let catalog = zen_agent_adapters::FilesystemSkillCatalog::new(profile_dir, workspace_dir);
    let package = catalog
        .get_skill_package("skill.workspace-research")
        .await?
        .expect("workspace package");

    assert_eq!(package.metadata.description, "Workspace package");
    assert_eq!(package.metadata.version, "2.0.0");
    assert_eq!(package.context_blocks[0].content.trim(), "Workspace body.");
    Ok(())
}

#[tokio::test]
async fn filesystem_skill_catalog_workspace_directory_overrides_profile_json_by_name(
) -> Result<()> {
    let temp = tempfile::tempdir()?;
    let profile_dir = temp.path().join(".zen-agent").join("skills");
    let workspace_dir = temp.path().join("skills");
    let workspace_package_dir = workspace_dir.join("safe-execution");
    std::fs::create_dir_all(&profile_dir)?;
    std::fs::create_dir_all(&workspace_package_dir)?;
    std::fs::write(
        profile_dir.join("safe.json"),
        r#"{
  "name":"skill.safe-execution",
  "description":"profile json",
  "access_mode":"PromptContext",
  "context_blocks":[{"title":"safe","content":"profile json"}],
  "may_be_runtime_owner":false
}"#,
    )?;
    std::fs::write(
        workspace_package_dir.join("SKILL.md"),
        r#"---
name: skill.safe-execution
description: workspace package
version: 2.0.0
category: safety
---

workspace package
"#,
    )?;

    let catalog = zen_agent_adapters::FilesystemSkillCatalog::new(profile_dir, workspace_dir);
    let package = catalog
        .get_skill_package("skill.safe-execution")
        .await?
        .expect("workspace package");
    let skill = catalog
        .get_skill("skill.safe-execution")
        .await?
        .expect("legacy projection");

    assert_eq!(package.metadata.description, "workspace package");
    assert_eq!(package.format, zen_agent_domain::SkillPackageFormat::DirectorySkillPackage);
    assert_eq!(skill.description, "workspace package");
    assert_eq!(skill.context_blocks[0].content.trim(), "workspace package");
    Ok(())
}

#[tokio::test]
async fn filesystem_skill_catalog_lists_valid_directory_package() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let profile_dir = temp.path().join(".zen-agent").join("skills");
    let workspace_dir = temp.path().join("skills");
    let package_dir = workspace_dir.join("workspace-research");
    std::fs::create_dir_all(&profile_dir)?;
    std::fs::create_dir_all(&package_dir)?;
    std::fs::write(
        package_dir.join("SKILL.md"),
        r#"---
name: skill.workspace-research
description: Bias the assistant toward workspace-grounded reasoning.
version: 1.0.0
category: software-development
tags: [workspace, research]
platforms: [windows]
requires_toolsets: [file]
fallback_for_toolsets: []
requires_tools: []
fallback_for_tools: []
required_environment_variables: [OPENAI_API_KEY]
required_config: [model.default]
---

# Workspace Research

Use workspace evidence before guessing.
"#,
    )?;

    let catalog = zen_agent_adapters::FilesystemSkillCatalog::new(profile_dir, workspace_dir);
    let package = catalog
        .get_skill_package("skill.workspace-research")
        .await?
        .expect("package");

    assert_eq!(package.metadata.name, "skill.workspace-research");
    assert_eq!(package.metadata.version, "1.0.0");
    assert_eq!(package.scan.verdict, SkillPackageScanVerdict::Allow);
    assert!(package.is_attachable);
    assert_eq!(
        package.readiness.required_environment_variables,
        vec!["OPENAI_API_KEY"]
    );
    assert_eq!(package.readiness.required_config_keys, vec!["model.default"]);
    assert_eq!(package.context_blocks[0].title, "skill.workspace-research");
    assert!(package.context_blocks[0]
        .content
        .contains("Use workspace evidence before guessing."));
    Ok(())
}

#[tokio::test]
async fn filesystem_skill_catalog_keeps_malformed_directory_package_explainable() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let profile_dir = temp.path().join(".zen-agent").join("skills");
    let workspace_dir = temp.path().join("skills");
    let package_dir = workspace_dir.join("malformed");
    std::fs::create_dir_all(&profile_dir)?;
    std::fs::create_dir_all(&package_dir)?;
    std::fs::write(
        package_dir.join("SKILL.md"),
        r#"---
description: Missing required name.
version: 1.0.0
category: software-development
---

Body.
"#,
    )?;

    let catalog = zen_agent_adapters::FilesystemSkillCatalog::new(profile_dir, workspace_dir);
    let packages = catalog.list_skill_packages().await?;
    let package = packages
        .iter()
        .find(|package| package.metadata.name == "invalid:skills/malformed")
        .expect("invalid package");

    assert_eq!(package.scan.verdict, SkillPackageScanVerdict::Block);
    assert!(!package.is_attachable);
    assert!(package
        .scan
        .reasons
        .contains(&"missing required field: name".to_owned()));
    assert!(catalog.get_skill("invalid:skills/malformed").await?.is_none());
    Ok(())
}

#[tokio::test]
async fn filesystem_skill_catalog_blocks_malformed_yaml_frontmatter() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let profile_dir = temp.path().join(".zen-agent").join("skills");
    let workspace_dir = temp.path().join("skills");
    let package_dir = workspace_dir.join("bad-yaml");
    std::fs::create_dir_all(&profile_dir)?;
    std::fs::create_dir_all(&package_dir)?;
    std::fs::write(
        package_dir.join("SKILL.md"),
        "---
name: [unterminated
---

Body.
",
    )?;

    let catalog = zen_agent_adapters::FilesystemSkillCatalog::new(profile_dir, workspace_dir);
    let packages = catalog.list_skill_packages().await?;
    let package = packages
        .iter()
        .find(|package| package.metadata.name == "invalid:skills/bad-yaml")
        .expect("invalid package");

    assert_eq!(package.scan.verdict, SkillPackageScanVerdict::Block);
    assert!(!package.is_attachable);
    assert!(package
        .scan
        .reasons
        .iter()
        .any(|reason| reason.contains("malformed frontmatter")));
    Ok(())
}
