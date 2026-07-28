use std::{fs, path::Path};

use anyhow::Result;
use tempfile::TempDir;
use zen_agent_adapters::load_knowledge_backend_configs;
use zen_agent_domain::{
    KnowledgeBackendId, KnowledgeBackendLocation, KnowledgeBackendSourceScope,
    KnowledgePromptRetrievalPolicy, KnowledgeReasonCode, KnowledgeRequestOrigin,
    KnowledgeRequestScope, WorkspaceId,
};
use zen_agent_ports::KnowledgeCheckState;

#[test]
fn loader_keeps_valid_backends_when_another_file_is_invalid() -> Result<()> {
    let fixture = ConfigFixture::new()?;
    fixture.write_workspace(
        "docs.toml",
        &filesystem_config("docs", "Docs", "docs", "automatic"),
    )?;
    fixture.write_workspace("broken.toml", "backend_id = [")?;

    let report = load_knowledge_backend_configs(fixture.profile.path(), fixture.workspace.path())?;

    assert_eq!(report.registrations.len(), 1);
    let descriptor = &report.registrations[0].descriptor;
    assert_eq!(descriptor.backend_id.as_str(), "docs");
    assert_eq!(
        descriptor.policy.prompt_retrieval,
        KnowledgePromptRetrievalPolicy::Automatic
    );
    assert_eq!(
        descriptor.source_scope,
        KnowledgeBackendSourceScope::Workspace
    );
    let expected_root = fs::canonicalize(fixture.workspace.path().join("docs"))?;
    assert!(matches!(
        &descriptor.location,
        KnowledgeBackendLocation::FilesystemRoot(root)
            if root.as_path() == expected_root.as_path()
    ));
    assert_eq!(
        report.allowed_backend_ids,
        vec![descriptor.backend_id.clone()]
    );
    assert_eq!(report.validation_errors.len(), 1);
    assert_eq!(
        report.validation_errors[0].reason_code,
        KnowledgeReasonCode::BackendInvalidConfig
    );
    assert_eq!(report.source_evidence.len(), 2);
    assert!(report
        .source_evidence
        .iter()
        .any(|item| item.source_label == ".zen-agent/knowledge/docs.toml"
            && item.state == "valid"
            && item.final_source));
    assert!(report.source_evidence.iter().any(|item| item.source_label
        == ".zen-agent/knowledge/broken.toml"
        && item.state == "invalid"
        && !item.final_source));
    Ok(())
}

#[test]
fn workspace_entry_overrides_profile_and_preserves_shadow_evidence() -> Result<()> {
    let fixture = ConfigFixture::new()?;
    fixture.write_profile(
        "docs.toml",
        &filesystem_config("docs", "Profile Docs", "profile-docs", "disabled"),
    )?;
    fixture.write_workspace(
        "docs.toml",
        &filesystem_config("docs", "Workspace Docs", "docs", "automatic"),
    )?;

    let report = load_knowledge_backend_configs(fixture.profile.path(), fixture.workspace.path())?;

    assert_eq!(report.registrations.len(), 1);
    let descriptor = &report.registrations[0].descriptor;
    assert_eq!(descriptor.display_name.as_str(), "Workspace Docs");
    assert_eq!(
        descriptor.source_scope,
        KnowledgeBackendSourceScope::Workspace
    );
    let final_source = report
        .source_evidence
        .iter()
        .find(|item| item.final_source)
        .expect("final source");
    assert_eq!(
        final_source.shadowed_sources,
        vec!["profile/knowledge/docs.toml"]
    );
    assert!(report.validation_errors.is_empty());
    Ok(())
}

#[test]
fn invalid_workspace_override_shadows_profile_fail_closed() -> Result<()> {
    let fixture = ConfigFixture::new()?;
    fixture.write_profile(
        "docs.toml",
        &filesystem_config("docs", "Profile Docs", "profile-docs", "disabled"),
    )?;
    fixture.write_workspace(
        "docs.toml",
        r#"
backend_id = "docs"
display_name = "Broken Workspace Docs"
adapter_kind = "unknown"
root = "docs"
required = true
prompt_retrieval = "automatic"
"#,
    )?;

    let report = load_knowledge_backend_configs(fixture.profile.path(), fixture.workspace.path())?;

    assert!(report.registrations.is_empty());
    assert!(report.allowed_backend_ids.is_empty());
    assert_eq!(report.validation_errors.len(), 1);
    let profile = report
        .source_evidence
        .iter()
        .find(|item| item.source_scope == KnowledgeBackendSourceScope::Profile)
        .expect("profile evidence");
    assert_eq!(profile.state, "shadowed");
    assert!(!profile.final_source);
    let workspace = report
        .source_evidence
        .iter()
        .find(|item| item.source_scope == KnowledgeBackendSourceScope::Workspace)
        .expect("workspace evidence");
    assert_eq!(workspace.state, "invalid");
    assert_eq!(workspace.required, Some(true));
    assert_eq!(
        workspace.prompt_retrieval,
        Some(KnowledgePromptRetrievalPolicy::Automatic)
    );
    Ok(())
}

#[test]
fn same_scope_duplicates_and_unsupported_or_escaping_entries_are_independent() -> Result<()> {
    let fixture = ConfigFixture::new()?;
    fixture.write_workspace(
        "duplicate-a.toml",
        &filesystem_config("duplicate", "Duplicate A", "docs", "disabled"),
    )?;
    fixture.write_workspace(
        "duplicate-b.toml",
        &filesystem_config("duplicate", "Duplicate B", "docs", "disabled"),
    )?;
    fixture.write_workspace(
        "unknown.toml",
        r#"
backend_id = "remote"
display_name = "Remote"
adapter_kind = "saas"
root = "docs"
"#,
    )?;
    fixture.write_workspace(
        "escape.toml",
        &filesystem_config("escape", "Escape", "../outside", "disabled"),
    )?;
    fixture.write_workspace(
        "valid.toml",
        &filesystem_config("valid", "Valid", "docs", "disabled"),
    )?;

    let report = load_knowledge_backend_configs(fixture.profile.path(), fixture.workspace.path())?;

    assert_eq!(
        report
            .registrations
            .iter()
            .map(|item| item.descriptor.backend_id.as_str())
            .collect::<Vec<_>>(),
        vec!["valid"]
    );
    assert_eq!(report.validation_errors.len(), 4);
    assert_eq!(
        report
            .source_evidence
            .iter()
            .filter(|item| item.state == "invalid")
            .count(),
        4
    );
    Ok(())
}

#[tokio::test]
async fn configured_checker_performs_a_bounded_explicit_probe() -> Result<()> {
    let fixture = ConfigFixture::new()?;
    fixture.write_workspace(
        "docs.toml",
        &filesystem_config("docs", "Docs", "docs", "disabled"),
    )?;
    let report = load_knowledge_backend_configs(fixture.profile.path(), fixture.workspace.path())?;
    let backend_id = KnowledgeBackendId::new("docs")?;
    let scope = KnowledgeRequestScope::from_trusted_context(
        WorkspaceId("workspace".to_owned()),
        fixture.workspace.path().to_path_buf(),
        None,
        KnowledgeRequestOrigin::Operator,
        [backend_id.clone()],
    )?;

    let probe = report.checker.check_backend(&scope, &backend_id).await?;

    assert_eq!(probe.state, KnowledgeCheckState::Ready);
    assert_eq!(probe.inspected_count, 1);
    assert_eq!(probe.readable_count, 1);
    assert_eq!(probe.failure_count, 0);
    Ok(())
}

struct ConfigFixture {
    profile: TempDir,
    workspace: TempDir,
}

impl ConfigFixture {
    fn new() -> Result<Self> {
        let profile = TempDir::new()?;
        let workspace = TempDir::new()?;
        fs::create_dir_all(profile.path().join("knowledge"))?;
        fs::create_dir_all(workspace.path().join(".zen-agent").join("knowledge"))?;
        fs::create_dir_all(workspace.path().join("docs"))?;
        fs::create_dir_all(workspace.path().join("profile-docs"))?;
        fs::write(workspace.path().join("docs").join("README.md"), "# Docs")?;
        fs::write(
            workspace.path().join("profile-docs").join("README.md"),
            "# Profile Docs",
        )?;
        Ok(Self { profile, workspace })
    }

    fn write_profile(&self, name: &str, contents: &str) -> Result<()> {
        write(self.profile.path().join("knowledge"), name, contents)
    }

    fn write_workspace(&self, name: &str, contents: &str) -> Result<()> {
        write(
            self.workspace.path().join(".zen-agent").join("knowledge"),
            name,
            contents,
        )
    }
}

fn write(directory: impl AsRef<Path>, name: &str, contents: &str) -> Result<()> {
    fs::write(directory.as_ref().join(name), contents)?;
    Ok(())
}

fn filesystem_config(
    backend_id: &str,
    display_name: &str,
    root: &str,
    prompt_retrieval: &str,
) -> String {
    format!(
        r#"
backend_id = "{backend_id}"
display_name = "{display_name}"
adapter_kind = "filesystem"
root = "{root}"
enabled = true
required = false
prompt_retrieval = "{prompt_retrieval}"
credential_refs = []
allow_network = false
allow_local_process = false
max_query_bytes = 4096
max_top_k = 8
max_result_count = 8
max_result_bytes = 65536
"#
    )
}
