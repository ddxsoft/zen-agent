use anyhow::Result;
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
