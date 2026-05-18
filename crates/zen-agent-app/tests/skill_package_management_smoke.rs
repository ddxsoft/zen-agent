use anyhow::Result;
use std::path::PathBuf;
use uuid::Uuid;
use zen_agent_adapters::{FilesystemSkillCatalog, StubChatModel};

#[tokio::test]
async fn extensions_service_lists_inspects_views_and_toggles_skill_packages() -> Result<()> {
    let fixture = SkillPackageFixture::new("management")?;
    fixture.write_skill(
        "workspace-research",
        r#"---
name: skill.workspace-research
description: Workspace research guidance.
version: 1.0.0
category: research
tags: [workspace]
requires_toolsets:
  - native
required_environment_variables:
  - ZEN_AGENT_TEST_READY
---
Use workspace evidence before guessing.
"#,
    )?;
    fixture.write_file("workspace-research/references/guide.md", "reference guide")?;
    let service = fixture.build_service().await?;

    let listed = service.extensions().list_skill_packages().await?;
    let summary = listed
        .iter()
        .find(|package| package.name == "skill.workspace-research")
        .expect("listed package");
    assert_eq!(summary.runtime_state, "enabled");
    assert_eq!(summary.source, "Workspace");
    assert_eq!(summary.scan_verdict, "Allow");
    assert_eq!(summary.linked_file_count, 1);

    let inspected = service
        .extensions()
        .inspect_skill_package("skill.workspace-research".to_owned())
        .await?;
    assert_eq!(inspected.version, "1.0.0");
    assert_eq!(inspected.requires_toolsets, vec!["native".to_owned()]);
    assert_eq!(
        inspected.required_environment_variables,
        vec!["ZEN_AGENT_TEST_READY".to_owned()]
    );
    assert_eq!(inspected.linked_files[0].relative_path, "references/guide.md");

    let skill_md = service
        .extensions()
        .view_skill_package_file("skill.workspace-research".to_owned(), "SKILL.md".to_owned())
        .await?;
    assert!(skill_md.content.contains("Use workspace evidence"));
    assert!(service
        .extensions()
        .view_skill_package_file(
            "skill.workspace-research".to_owned(),
            "../secret.txt".to_owned(),
        )
        .await
        .is_err());

    let disabled = service
        .extensions()
        .disable_skill_package(
            "skill.workspace-research".to_owned(),
            Some("operator test".to_owned()),
        )
        .await?;
    assert_eq!(disabled.runtime_state, "disabled");
    assert_eq!(disabled.disabled_reason.as_deref(), Some("operator test"));
    let disabled_inspect = service
        .extensions()
        .inspect_skill_package("skill.workspace-research".to_owned())
        .await?;
    assert_eq!(disabled_inspect.runtime_state, "disabled");

    let explanation = service
        .extensions()
        .explain_skill_package("skill.workspace-research".to_owned())
        .await?;
    assert_eq!(explanation.attach_decision, "skipped");
    assert_eq!(explanation.reason_code, "disabled");

    let enabled = service
        .extensions()
        .enable_skill_package("skill.workspace-research".to_owned())
        .await?;
    assert_eq!(enabled.runtime_state, "enabled");
    assert!(enabled.disabled_reason.is_none());
    Ok(())
}

#[tokio::test]
async fn disabled_skill_package_state_prevents_runtime_attachment() -> Result<()> {
    let fixture = SkillPackageFixture::new("runtime-disabled")?;
    fixture.write_skill(
        "disabled",
        r#"---
name: skill.disabled
description: Disabled skill.
version: 1.0.0
category: disabled
---
DISABLED_BODY_SHOULD_NOT_LOAD
"#,
    )?;
    let service = fixture.build_service().await?;

    service
        .extensions()
        .disable_skill_package("skill.disabled".to_owned(), Some("operator test".to_owned()))
        .await?;
    let submitted = service
        .submit_gateway_prompt(
            "gateway.loopback".to_owned(),
            "thread-disabled".to_owned(),
            "summarize this".to_owned(),
            vec!["skill.disabled".to_owned()],
        )
        .await?;

    assert!(!submitted
        .applied_skills
        .iter()
        .any(|skill| skill == "skill.disabled"));
    let events = service
        .list_runtime_events_after(submitted.session_id, 0)
        .await?;
    let skipped = events
        .iter()
        .find(|event| event.event_kind == "SkillContextSkipped")
        .expect("skill skipped event");
    assert!(skipped.payload_json.contains("\"reason_code\":\"disabled\""));
    Ok(())
}

struct SkillPackageFixture {
    root: PathBuf,
    profile_skills_dir: PathBuf,
    workspace_skills_dir: PathBuf,
}

impl SkillPackageFixture {
    fn new(label: &str) -> Result<Self> {
        let root = std::env::temp_dir().join(format!("zen-agent-m3-{label}-{}", Uuid::new_v4()));
        let profile_skills_dir = root.join(".zen-agent").join("skills");
        let workspace_skills_dir = root.join("skills");
        std::fs::create_dir_all(&profile_skills_dir)?;
        std::fs::create_dir_all(&workspace_skills_dir)?;
        Ok(Self {
            root,
            profile_skills_dir,
            workspace_skills_dir,
        })
    }

    fn write_skill(&self, dir_name: &str, skill_md: &str) -> Result<()> {
        self.write_file(&format!("{dir_name}/SKILL.md"), skill_md)
    }

    fn write_file(&self, relative_path: &str, content: &str) -> Result<()> {
        let path = self.workspace_skills_dir.join(relative_path);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(path, content)?;
        Ok(())
    }

    async fn build_service(
        &self,
    ) -> Result<
        zen_agent_app::ConfiguredSqliteSessionRuntimeAppServiceWithCatalog<
            StubChatModel,
            FilesystemSkillCatalog,
        >,
    > {
        let database_path = self.root.join("app.sqlite3");
        let database_url = format!(
            "sqlite://{}",
            database_path.to_string_lossy().replace('\\', "/")
        );
        let catalog = FilesystemSkillCatalog::new(
            self.profile_skills_dir.clone(),
            self.workspace_skills_dir.clone(),
        );
        zen_agent_app::build_sqlite_backed_app_service_with_database_url_workspace_root_chat_model_and_extension_catalog(
            &database_url,
            self.root.clone(),
            StubChatModel,
            catalog,
        )
        .await
    }
}
