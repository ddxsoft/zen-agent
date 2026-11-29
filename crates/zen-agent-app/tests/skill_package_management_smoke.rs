use anyhow::Result;
use std::path::PathBuf;
use uuid::Uuid;
use zen_agent_adapters::StubChatModel;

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
    assert_eq!(
        inspected.linked_files[0].relative_path,
        "references/guide.md"
    );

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
        .disable_skill_package(
            "skill.disabled".to_owned(),
            Some("operator test".to_owned()),
        )
        .await?;
    let submitted = service
        .channel()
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
        .session()
        .list_runtime_events_after(submitted.session_id, 0)
        .await?;
    let skipped = events
        .iter()
        .find(|event| event.event_kind == "SkillContextSkipped")
        .expect("skill skipped event");
    assert!(skipped
        .payload_json
        .contains("\"reason_code\":\"disabled\""));
    Ok(())
}

#[tokio::test]
async fn filesystem_skill_package_imports_inactive_lifecycle_version_and_dedupes() -> Result<()> {
    let fixture = SkillPackageFixture::new("lifecycle-import")?;
    fixture.write_skill(
        "planner",
        r#"---
name: skill.planner
description: Planning package.
version: 1.0.0
category: planning
---
Prefer concise implementation plans.
"#,
    )?;
    let service = fixture.build_service().await?;

    let imported = service
        .learning()
        .import_filesystem_skill_package(
            "skill.planner".to_owned(),
            "import package for lifecycle review".to_owned(),
        )
        .await?
        .expect("imported entry");

    assert_eq!(imported.state, "ACTIVE");
    assert_eq!(imported.stable_name, "skill.package.skill.planner");
    assert!(imported.active_version_id.is_none());
    assert_eq!(imported.versions.len(), 1);
    assert_eq!(imported.versions[0].rollout_state, "INACTIVE");
    assert!(imported.versions[0].source_candidate_id.is_none());
    assert_eq!(
        imported.versions[0].filesystem_provenance_kind.as_deref(),
        Some("IMPORTED_PACKAGE")
    );
    assert_eq!(
        imported.versions[0].filesystem_package_name.as_deref(),
        Some("skill.planner")
    );
    assert_eq!(
        imported.versions[0].filesystem_package_path.as_deref(),
        Some("skills/planner")
    );

    let duplicate = service
        .learning()
        .import_filesystem_skill_package(
            "skill.planner".to_owned(),
            "import duplicate package".to_owned(),
        )
        .await?
        .expect("duplicate import returns entry");
    assert_eq!(duplicate.versions.len(), 1);
    assert_eq!(
        duplicate.versions[0].skill_version_id,
        imported.versions[0].skill_version_id
    );
    Ok(())
}

#[tokio::test]
async fn blocked_filesystem_skill_package_import_is_rejected() -> Result<()> {
    let fixture = SkillPackageFixture::new("lifecycle-import-blocked")?;
    fixture.write_skill(
        "blocked",
        r#"---
description: Missing required name.
version: 1.0.0
category: planning
---
Blocked body.
"#,
    )?;
    let service = fixture.build_service().await?;

    let err = service
        .learning()
        .import_filesystem_skill_package(
            "invalid:skills/blocked".to_owned(),
            "blocked import".to_owned(),
        )
        .await
        .expect_err("blocked package import should fail");
    assert!(err.to_string().contains("blocked"));
    Ok(())
}

#[tokio::test]
async fn active_lifecycle_skill_exports_generated_package_and_preserves_files() -> Result<()> {
    let fixture = SkillPackageFixture::new("lifecycle-export")?;
    fixture.write_skill(
        "planner",
        r#"---
name: skill.planner
description: Planning package.
version: 1.0.0
category: planning
---
Prefer concise implementation plans.
"#,
    )?;
    let service = fixture.build_service().await?;
    let imported = service
        .learning()
        .import_filesystem_skill_package(
            "skill.planner".to_owned(),
            "import package for export".to_owned(),
        )
        .await?
        .expect("imported entry");
    let activated = service
        .learning()
        .activate_skill_version(
            imported.skill_registry_entry_id.clone(),
            imported.versions[0].skill_version_id.clone(),
        )
        .await?
        .expect("activated entry");

    let exported = service
        .learning()
        .export_active_skill_version(
            activated.skill_registry_entry_id.clone(),
            Some("exported/planner".to_owned()),
            false,
            "export active package".to_owned(),
        )
        .await?
        .expect("export snapshot");
    let skill_md_path = fixture
        .workspace_skills_dir
        .join("exported")
        .join("planner")
        .join("SKILL.md");
    let skill_md = std::fs::read_to_string(&skill_md_path)?;

    assert_eq!(exported.package_dir, "exported/planner");
    assert_eq!(exported.skill_md_relative_path, "exported/planner/SKILL.md");
    assert!(!exported.overwritten);
    assert!(skill_md.contains(&format!(
        "source_registry_entry_id: {}",
        activated.skill_registry_entry_id
    )));
    assert!(skill_md.contains(&format!(
        "source_skill_version_id: {}",
        activated.versions[0].skill_version_id
    )));
    assert!(skill_md.contains(&format!(
        "source_content_hash: {}",
        activated.versions[0].content_hash
    )));
    assert!(skill_md.contains("operator_note: export active package"));
    assert!(skill_md.contains("generated_at:"));
    assert!(skill_md.contains("Prefer concise implementation plans."));

    assert!(service
        .learning()
        .export_active_skill_version(
            activated.skill_registry_entry_id.clone(),
            Some("exported/planner".to_owned()),
            false,
            "conflict".to_owned(),
        )
        .await
        .is_err());
    let overwritten = service
        .learning()
        .export_active_skill_version(
            activated.skill_registry_entry_id.clone(),
            Some("exported/planner".to_owned()),
            true,
            "overwrite active package".to_owned(),
        )
        .await?
        .expect("overwrite snapshot");
    assert!(overwritten.overwritten);

    service
        .learning()
        .disable_skill_registry_entry(activated.skill_registry_entry_id.clone())
        .await?;
    service
        .learning()
        .retire_skill_registry_entry(activated.skill_registry_entry_id.clone())
        .await?;
    assert!(skill_md_path.is_file());
    Ok(())
}

#[tokio::test]
async fn extensions_service_reports_skill_package_readiness_closure() -> Result<()> {
    let fixture = SkillPackageFixture::new("package-readiness")?;
    fixture.write_skill(
        "ready",
        r#"---
name: skill.ready
description: Ready package.
version: 1.0.0
category: test
---
Ready body.
"#,
    )?;
    fixture.write_skill(
        "scripted",
        r#"---
name: skill.scripted
description: Script warning package.
version: 1.0.0
category: test
---
Script body.
"#,
    )?;
    fixture.write_file("scripted/scripts/setup.ps1", "Write-Host setup")?;
    fixture.write_skill(
        "needs-env",
        r#"---
name: skill.needs-env
description: Setup-needed package.
version: 1.0.0
category: test
required_environment_variables: [ZEN_AGENT_TEST_SECRET]
---
Needs env.
"#,
    )?;
    fixture.write_skill(
        "blocked",
        r#"---
description: Missing name.
version: 1.0.0
category: test
---
Blocked.
"#,
    )?;
    let service = fixture.build_service().await?;
    service
        .extensions()
        .disable_skill_package(
            "skill.ready".to_owned(),
            Some("operator disabled".to_owned()),
        )
        .await?;

    let readiness = service
        .extensions()
        .inspect_skill_package_readiness()
        .await?;

    assert_eq!(readiness.total_count as usize, readiness.packages.len());
    assert_eq!(readiness.workspace_source_count, 4);
    assert_eq!(readiness.disabled_count, 1);
    assert_eq!(readiness.setup_needed_count, 1);
    assert_eq!(readiness.script_warning_count, 1);
    let workspace_blocked: Vec<_> = readiness
        .packages
        .iter()
        .filter(|package| package.source == "Workspace" && package.scan_verdict == "Block")
        .collect();
    assert_eq!(workspace_blocked.len(), 1);
    assert_eq!(
        workspace_blocked[0].reason_code,
        "skill.package.blocked_scan"
    );
    assert_eq!(workspace_blocked[0].attach_decision, "skipped");
    let blocked_count = readiness
        .packages
        .iter()
        .filter(|package| {
            matches!(
                package.reason_code.as_str(),
                "skill.package.blocked_scan"
                    | "skill.package.not_attachable"
                    | "skill.package.unsafe_linked_file"
                    | "skill.package.oversized_linked_file"
            )
        })
        .count();
    assert_eq!(readiness.blocked_count as usize, blocked_count);
    assert!(readiness
        .reason_codes
        .contains(&"skill.package.disabled".to_owned()));
    assert!(readiness
        .reason_codes
        .contains(&"skill.package.script_warning".to_owned()));
    assert!(!readiness.evidence_json.contains("SECRET_VALUE"));
    assert!(readiness
        .packages
        .iter()
        .any(|package| package.name == "skill.needs-env"
            && package.reason_code == "skill.package.setup_needed"));
    Ok(())
}

#[tokio::test]
async fn warn_script_package_summary_and_inspect_mark_attachable() -> Result<()> {
    let fixture = SkillPackageFixture::new("warn-attachable")?;
    fixture.write_skill(
        "scripted",
        r#"---
name: skill.warn-attachable
description: Script warning package should still attach.
version: 1.0.0
category: test
---
Script body.
"#,
    )?;
    fixture.write_file("scripted/scripts/setup.ps1", "Write-Host setup")?;
    let service = fixture.build_service().await?;

    let listed = service.extensions().list_skill_packages().await?;
    let summary = listed
        .iter()
        .find(|package| package.name == "skill.warn-attachable")
        .expect("listed warn package");
    assert_eq!(summary.scan_verdict, "Warn");
    assert!(summary.is_attachable);
    assert_eq!(summary.reason_code, "skill.package.script_warning");
    assert_eq!(summary.attach_decision, "attachable");

    let inspected = service
        .extensions()
        .inspect_skill_package("skill.warn-attachable".to_owned())
        .await?;
    assert_eq!(inspected.scan_verdict, "Warn");
    assert!(inspected.is_attachable);
    assert_eq!(inspected.reason_code, "skill.package.script_warning");
    assert_eq!(inspected.attach_decision, "attachable");
    Ok(())
}

#[tokio::test]
async fn extensions_service_projects_skill_authoring_summary_counts() -> Result<()> {
    let fixture = SkillPackageFixture::new("authoring-summary")?;
    fixture.write_skill(
        "scripted",
        r#"---
name: skill.authoring-summary
description: Authoring summary package.
version: 1.0.0
category: test
---
Authoring body.
"#,
    )?;
    fixture.write_file("scripted/scripts/setup.ps1", "Write-Host setup")?;
    let service = fixture.build_service().await?;

    let listed = service.extensions().list_skill_packages().await?;
    let summary = listed
        .iter()
        .find(|package| package.name == "skill.authoring-summary")
        .expect("authoring summary package");

    assert_eq!(summary.authoring_status, "warnings");
    assert_eq!(summary.authoring_warning_count, 1);
    assert_eq!(summary.authoring_error_count, 0);
    assert_eq!(summary.authoring_issue_count, 1);
    Ok(())
}

#[tokio::test]
async fn extensions_service_projects_skill_authoring_inspect_next_actions() -> Result<()> {
    let fixture = SkillPackageFixture::new("authoring-inspect")?;
    fixture.write_skill(
        "invalid-executable",
        r#"---
name: skill.authoring-inspect
description: Authoring inspect package.
version: 1.0.0
category: test
---
Authoring body.
"#,
    )?;
    fixture.write_file("invalid-executable/bin/echo.ps1", "Write-Output ok")?;
    fixture.write_file(
        "invalid-executable/EXECUTABLES.json",
        &serde_json::json!({
            "tools": [{
                "stable_id": "echo",
                "display_name": "Echo",
                "normalized_tool_name": "skill.authoring.echo",
                "command": "bin/echo.ps1",
                "permission_level": "execute",
                "required_env_names": ["MODE=value"]
            }]
        })
        .to_string(),
    )?;
    let service = fixture.build_service().await?;

    let inspected = service
        .extensions()
        .inspect_skill_package("skill.authoring-inspect".to_owned())
        .await?;
    let diagnostics = inspected
        .authoring_diagnostics
        .expect("authoring diagnostics");

    assert_eq!(diagnostics.status, "blocked");
    assert!(diagnostics.issues.iter().any(|issue| {
        issue.reason_code == "skill.authoring.executable.env_value_present"
            && issue.next_action.contains("key name")
    }));
    Ok(())
}

#[tokio::test]
async fn extensions_service_redacts_secret_like_authoring_values() -> Result<()> {
    let fixture = SkillPackageFixture::new("authoring-secret")?;
    fixture.write_skill(
        "secret",
        r#"---
name: skill.authoring-secret
description: Authoring secret package.
version: 1.0.0
category: test
---
Authoring body.
"#,
    )?;
    fixture.write_file("secret/bin/echo.ps1", "Write-Output ok")?;
    fixture.write_file(
        "secret/EXECUTABLES.json",
        &serde_json::json!({
            "tools": [{
                "stable_id": "echo",
                "display_name": "Echo",
                "normalized_tool_name": "skill.secret.echo",
                "command": "bin/echo.ps1",
                "permission_level": "execute",
                "required_env_names": ["TOKEN=sk-secret-app-fixture"]
            }]
        })
        .to_string(),
    )?;
    let service = fixture.build_service().await?;

    let inspected = service
        .extensions()
        .inspect_skill_package("skill.authoring-secret".to_owned())
        .await?;
    let rendered = format!("{inspected:?}");

    assert!(rendered.contains("skill.authoring.executable.secret_value_present"));
    assert!(!rendered.contains("sk-secret-app-fixture"));
    assert!(!rendered.contains("TOKEN="));
    Ok(())
}

#[tokio::test]
async fn disabled_skill_package_marks_executable_source_disabled_in_readiness() -> Result<()> {
    let fixture = SkillPackageFixture::new("executable-disabled")?;
    fixture.write_skill(
        "executable",
        r#"---
name: skill.executable
description: Executable package.
version: 1.0.0
category: test
---
Executable body.
"#,
    )?;
    let command_name = if cfg!(windows) { "echo.cmd" } else { "echo.sh" };
    fixture.write_file(
        &format!("executable/scripts/{command_name}"),
        if cfg!(windows) {
            "@echo off\r\necho ok\r\n"
        } else {
            "#!/bin/sh\necho ok\n"
        },
    )?;
    fixture.write_file(
        "executable/EXECUTABLES.json",
        &serde_json::json!({
            "tools": [{
                "stable_id": "echo",
                "display_name": "Skill Echo",
                "normalized_tool_name": "skill.executable.echo",
                "command": format!("scripts/{command_name}"),
                "permission_level": "execute",
                "toolset": "skill.local",
                "required_sandbox_capabilities": ["local_process"],
                "requires_approval_hint": true
            }]
        })
        .to_string(),
    )?;
    let service = fixture.build_service().await?;
    service
        .extensions()
        .disable_skill_package(
            "skill.executable".to_owned(),
            Some("operator disabled".to_owned()),
        )
        .await?;

    let checks = service
        .extensions()
        .inspect_local_executable_source_readiness_checks()
        .await?;
    let local = checks
        .iter()
        .find(|check| check.check_id == "executable_sources.local")
        .expect("local executable check");
    let evidence: serde_json::Value = serde_json::from_str(&local.evidence_json)?;
    assert_eq!(evidence["disabled_count"], 1);
    let source = evidence["sources"]
        .as_array()
        .and_then(|sources| {
            sources
                .iter()
                .find(|source| source["source_id"] == "skill.executable")
        })
        .expect("skill executable source");
    assert_eq!(source["state"], "disabled");
    assert_eq!(source["reason_code"], "executable_source.config.disabled");
    Ok(())
}

#[tokio::test]
async fn executable_skill_package_is_disabled_until_explicit_enable() -> Result<()> {
    let fixture = SkillPackageFixture::new("executable-explicit-enable")?;
    fixture.write_skill(
        "executable",
        r#"---
name: skill.executable-explicit
description: Executable package.
version: 1.0.0
category: test
---
Executable body.
"#,
    )?;
    fixture.write_file("executable/bin/echo.ps1", "Write-Output ok")?;
    fixture.write_file(
        "executable/EXECUTABLES.json",
        &serde_json::json!({
            "tools": [{
                "stable_id": "echo",
                "display_name": "Skill Echo",
                "normalized_tool_name": "skill.executable.explicit.echo",
                "command": "bin/echo.ps1",
                "permission_level": "execute",
                "toolset": "skill.local",
                "required_sandbox_capabilities": ["local_process"],
                "requires_approval_hint": true,
                "max_result_bytes": 8192,
                "default_compaction_rule": "local_executable_summary",
                "trust_policy_ref": "trust.skill.executable-explicit"
            }]
        })
        .to_string(),
    )?;
    let service = fixture.build_service().await?;

    let checks = service
        .extensions()
        .inspect_local_executable_source_readiness_checks()
        .await?;
    let local = checks
        .iter()
        .find(|check| check.check_id == "executable_sources.local")
        .expect("local executable check");
    let evidence: serde_json::Value = serde_json::from_str(&local.evidence_json)?;
    let source = evidence["sources"]
        .as_array()
        .and_then(|sources| {
            sources
                .iter()
                .find(|source| source["source_id"] == "skill.executable-explicit")
        })
        .expect("skill executable source");
    assert_eq!(source["state"], "disabled");

    service
        .extensions()
        .enable_skill_package("skill.executable-explicit".to_owned())
        .await?;
    let checks = service
        .extensions()
        .inspect_local_executable_source_readiness_checks()
        .await?;
    let local = checks
        .iter()
        .find(|check| check.check_id == "executable_sources.local")
        .expect("local executable check");
    let evidence: serde_json::Value = serde_json::from_str(&local.evidence_json)?;
    let source = evidence["sources"]
        .as_array()
        .and_then(|sources| {
            sources
                .iter()
                .find(|source| source["source_id"] == "skill.executable-explicit")
        })
        .expect("skill executable source");
    assert_eq!(source["state"], "catalog_visible");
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
    ) -> Result<zen_agent_app::SkillPackageCatalogService<StubChatModel>> {
        let database_path = self.root.join("app.sqlite3");
        let database_url = format!(
            "sqlite://{}",
            database_path.to_string_lossy().replace('\\', "/")
        );
        zen_agent_app::build_skill_package_catalog_service_for_test(
            &database_url,
            self.root.clone(),
            self.profile_skills_dir.clone(),
            self.workspace_skills_dir.clone(),
            StubChatModel,
        )
        .await
    }
}

#[tokio::test]
async fn disabling_and_enabling_skill_package_updates_visible_executable_tools_dynamically(
) -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_enabled_skill_catalog()
        .await?;
    let before = service.list_visible_tools_for_model().await?;
    assert!(
        before
            .iter()
            .any(|tool| tool.name == "skill.safe-execution.echo"),
        "enabled skill executable tool should be visible initially"
    );

    service
        .extensions()
        .disable_skill_package(
            "skill.safe-execution".to_owned(),
            Some("operator pause".to_owned()),
        )
        .await?;
    let after_disable = service.list_visible_tools_for_model().await?;
    assert!(
        after_disable
            .iter()
            .all(|tool| tool.name != "skill.safe-execution.echo"),
        "disabled skill executable tool must be hidden dynamically without restart"
    );

    service
        .extensions()
        .enable_skill_package("skill.safe-execution".to_owned())
        .await?;
    let after_enable = service.list_visible_tools_for_model().await?;
    assert!(
        after_enable
            .iter()
            .any(|tool| tool.name == "skill.safe-execution.echo"),
        "re-enabled skill executable tool must become visible dynamically"
    );

    service
        .extensions()
        .degrade_executable_source(
            "skill_package.local".to_owned(),
            "skill.safe-execution".to_owned(),
            "simulated failure".to_owned(),
        )
        .await?;
    let after_degrade = service.list_visible_tools_for_model().await?;
    assert!(
        after_degrade
            .iter()
            .all(|tool| tool.name != "skill.safe-execution.echo"),
        "degraded skill executable tool must be hidden dynamically"
    );

    service
        .extensions()
        .recover_executable_source(
            "skill_package.local".to_owned(),
            "skill.safe-execution".to_owned(),
        )
        .await?;
    let after_recover = service.list_visible_tools_for_model().await?;
    assert!(
        after_recover
            .iter()
            .any(|tool| tool.name == "skill.safe-execution.echo"),
        "recovered skill executable tool must become visible dynamically using latest lifecycle evidence"
    );
    Ok(())
}
