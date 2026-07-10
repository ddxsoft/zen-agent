use anyhow::Result;
use time::OffsetDateTime;
use zen_agent_app::{
    assemble_skill_catalog_projection, ExplainSkillCatalogRequest, ListSkillCatalogRequest,
    SkillCatalogProjectionAssemblyInput,
};
use zen_agent_domain::{
    SkillAvailability, SkillPackageConditionSummary, SkillPackageDescriptor, SkillPackageFormat,
    SkillPackageMetadata, SkillPackageReadiness, SkillPackageScanReport, SkillPackageScanVerdict,
    SkillPackageSource, SkillPackageSourceKind, SkillReasonCode, WorkspaceId,
};

#[test]
fn list_and_explain_requests_keep_refresh_as_read_intent() {
    assert!(!ListSkillCatalogRequest { refresh: false }.refresh);
    let explain = ExplainSkillCatalogRequest {
        skill_name: "skill.alpha".to_owned(),
        refresh: true,
    };
    assert_eq!(explain.skill_name, "skill.alpha");
    assert!(explain.refresh);
}

#[test]
fn projection_assembly_preserves_package_when_lifecycle_is_missing() -> Result<()> {
    let projection =
        assemble_skill_catalog_projection(fixture_input(workspace_package("skill.alpha")))?;
    let entry = projection
        .entries()
        .iter()
        .find(|entry| entry.identity().stable_name() == "skill.alpha")
        .expect("entry");
    assert_eq!(entry.availability(), &SkillAvailability::ReviewNeeded);
    assert!(entry
        .reason_codes()
        .contains(&SkillReasonCode::NoActiveVersion));
    assert!(entry
        .effectiveness()
        .reason_codes()
        .contains(&SkillReasonCode::EffectivenessInsufficientData));
    Ok(())
}

#[test]
fn projection_assembly_prefers_workspace_and_exposes_shadowed_sources() -> Result<()> {
    let mut input = fixture_input(workspace_package("skill.shadowed"));
    input.packages.push(profile_package("skill.shadowed"));
    let projection = assemble_skill_catalog_projection(input)?;
    let entries: Vec<_> = projection
        .entries()
        .iter()
        .filter(|entry| entry.identity().stable_name() == "skill.shadowed")
        .collect();
    assert_eq!(entries.len(), 1);
    assert_eq!(
        entries[0].identity().source_kind(),
        &SkillPackageSourceKind::Workspace
    );
    assert!(entries[0]
        .reason_codes()
        .contains(&SkillReasonCode::SourceShadowed));
    assert_eq!(
        entries[0].shadowed_sources()[0].source_kind(),
        &SkillPackageSourceKind::Profile
    );
    Ok(())
}

fn fixture_input(package: SkillPackageDescriptor) -> SkillCatalogProjectionAssemblyInput {
    SkillCatalogProjectionAssemblyInput {
        workspace_id: WorkspaceId("workspace-test".to_owned()),
        source_revisions: vec![],
        runtime_readiness_fingerprint: "ready".to_owned(),
        package_state_revision: "state-1".to_owned(),
        lifecycle_revision: "lifecycle-1".to_owned(),
        packages: vec![package],
        package_states: vec![],
        authoring_diagnostics: vec![],
        registry_entries: vec![],
        versions: vec![],
        generated_at: OffsetDateTime::now_utc(),
    }
}

fn workspace_package(name: &str) -> SkillPackageDescriptor {
    package(name, SkillPackageSourceKind::Workspace, "workspace")
}

fn profile_package(name: &str) -> SkillPackageDescriptor {
    package(name, SkillPackageSourceKind::Profile, "profile")
}

fn package(
    name: &str,
    source_kind: SkillPackageSourceKind,
    root_label: &str,
) -> SkillPackageDescriptor {
    SkillPackageDescriptor {
        metadata: SkillPackageMetadata {
            name: name.to_owned(),
            description: "Test package.".to_owned(),
            version: "1.0.0".to_owned(),
            category: "test".to_owned(),
            tags: vec![],
        },
        source: SkillPackageSource {
            kind: source_kind,
            root_label: root_label.to_owned(),
            relative_package_path: Some(format!("skills/{name}")),
        },
        format: SkillPackageFormat::DirectorySkillPackage,
        conditions: SkillPackageConditionSummary::default(),
        readiness: SkillPackageReadiness::default(),
        context_blocks: vec![],
        linked_files: vec![],
        scan: SkillPackageScanReport {
            verdict: SkillPackageScanVerdict::Allow,
            reasons: vec![],
        },
        is_attachable: true,
        may_be_runtime_owner: false,
    }
}
