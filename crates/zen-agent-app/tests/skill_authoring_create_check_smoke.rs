use anyhow::Result;
use zen_agent_app::{
    render_skill_package_template, validate_create_skill_package_request, CreateSkillPackageRequest,
};

#[test]
fn create_template_is_deterministic_minimal_and_safe() -> Result<()> {
    let request = validate_create_skill_package_request(CreateSkillPackageRequest {
        workspace_id: "workspace-1".into(),
        name: "docs-helper".into(),
        description: "  Help with docs.  ".into(),
        category: Some("Writing".into()),
        tags: vec!["Docs".into(), "docs".into(), "Review".into()],
    })?;
    let first = render_skill_package_template(&request);
    let second = render_skill_package_template(&request);
    assert_eq!(first, second);
    let text = String::from_utf8(first)?;
    assert!(text.contains("name: docs-helper"));
    assert!(text.contains("version: 0.1.0"));
    for heading in ["# Purpose", "# When to use", "# Instructions", "# Examples"] {
        assert!(text.contains(heading));
    }

    let no_category = validate_create_skill_package_request(CreateSkillPackageRequest {
        workspace_id: "workspace-1".into(),
        name: "ops-helper".into(),
        description: "Help with ops.".into(),
        category: None,
        tags: vec![],
    })?;
    let no_category_text = String::from_utf8(render_skill_package_template(&no_category))?;
    assert!(no_category_text.contains("category: general"));

    for forbidden in [
        "EXECUTABLES.json",
        "mcp",
        "credential",
        "bootstrap",
        "script:",
    ] {
        assert!(!text
            .to_ascii_lowercase()
            .contains(&forbidden.to_ascii_lowercase()));
    }
    Ok(())
}
#[tokio::test]
async fn create_template_is_catalog_recognizable_after_writer_publication() -> Result<()> {
    use zen_agent_ports::{ExtensionCatalogPort, SkillPackageWriteRequest, SkillPackageWriterPort};

    let temp = tempfile::tempdir()?;
    let profile_dir = temp.path().join(".zen-agent/skills");
    let writer = zen_agent_adapters::FilesystemSkillPackageWriter::default();

    let request = validate_create_skill_package_request(CreateSkillPackageRequest {
        workspace_id: "workspace-1".into(),
        name: "docs-helper".into(),
        description: "Help with docs.".into(),
        category: Some("Writing".into()),
        tags: vec!["Docs".into(), "docs".into(), "Review".into()],
    })?;
    writer
        .create_new(SkillPackageWriteRequest {
            workspace_root: temp.path().to_path_buf(),
            name: request.name().to_owned(),
            skill_md: render_skill_package_template(&request),
        })
        .await?;

    let no_category = validate_create_skill_package_request(CreateSkillPackageRequest {
        workspace_id: "workspace-1".into(),
        name: "ops-helper".into(),
        description: "Help with ops.".into(),
        category: None,
        tags: vec![],
    })?;
    writer
        .create_new(SkillPackageWriteRequest {
            workspace_root: temp.path().to_path_buf(),
            name: no_category.name().to_owned(),
            skill_md: render_skill_package_template(&no_category),
        })
        .await?;

    let catalog =
        zen_agent_adapters::FilesystemSkillCatalog::new(profile_dir, temp.path().join("skills"));
    let package = catalog
        .get_skill_package("docs-helper")
        .await?
        .expect("docs-helper package");
    assert_eq!(package.metadata.name, "docs-helper");
    assert_eq!(package.metadata.version, "0.1.0");
    assert_eq!(package.metadata.category, "writing");
    assert_eq!(package.metadata.tags, vec!["docs", "review"]);
    assert_eq!(package.context_blocks.len(), 1);
    let section_count = ["# Purpose", "# When to use", "# Instructions", "# Examples"]
        .into_iter()
        .filter(|heading| package.context_blocks[0].content.contains(heading))
        .count();
    assert_eq!(section_count, 4);

    let ops = catalog
        .get_skill_package("ops-helper")
        .await?
        .expect("ops-helper package");
    assert_eq!(ops.metadata.category, "general");
    Ok(())
}
