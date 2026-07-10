use zen_agent_app::{
    build_skill_catalog_entry_snapshot, SkillCatalogDiagnosticsSummaryInput,
    SkillCatalogEffectivenessSummaryInput, SkillCatalogEntryIdentitySnapshot,
    SkillCatalogEntrySnapshotInput, SkillCatalogReadinessSummaryInput, SkillCatalogScopeSnapshot,
    SkillCatalogSourceScopeInput,
};
use zen_agent_domain::{
    SkillActionReasonCode, SkillAvailabilityEvaluationInput, SkillPackageFormat,
    SkillPackageScanVerdict, SkillPackageSourceKind,
};

#[test]
fn catalog_snapshot_exposes_only_allowlisted_summaries() {
    let snapshot = build_skill_catalog_entry_snapshot(SkillCatalogEntrySnapshotInput {
        identity: SkillCatalogEntryIdentitySnapshot {
            source_kind: SkillPackageSourceKind::Workspace,
            root_label: "workspace-skills".to_owned(),
            relative_package_path: Some("skills/release-notes".to_owned()),
            stable_name: "release-notes".to_owned(),
        },
        display_name: "Release notes".to_owned(),
        description: "Create concise release notes.".to_owned(),
        category: "engineering".to_owned(),
        tags: vec!["release".to_owned()],
        format: SkillPackageFormat::DirectorySkillPackage,
        runtime_state: "enabled".to_owned(),
        scan_verdict: SkillPackageScanVerdict::Allow,
        is_attachable: true,
        diagnostics: SkillCatalogDiagnosticsSummaryInput {
            posture: "warning".to_owned(),
            highest_severity: Some("warning".to_owned()),
            reason_codes: vec![],
            issue_count: 1,
            source_categories: vec!["authoring".to_owned()],
        },
        readiness: SkillCatalogReadinessSummaryInput {
            posture: "ready".to_owned(),
            missing_requirement_kinds: vec![],
            missing_requirement_names: vec![],
            reason_codes: vec![],
        },
        effectiveness: SkillCatalogEffectivenessSummaryInput {
            posture: "insufficient_data".to_owned(),
            usage_count: 0,
            success_count: 0,
            failure_count: 0,
            reason_codes: vec![],
        },
        availability_input: SkillAvailabilityEvaluationInput::default(),
        shadowed_sources: vec![],
    });

    let encoded = serde_json::to_string(&snapshot).unwrap();
    assert_eq!(snapshot.diagnostics.issue_count, 1);
    assert_eq!(snapshot.readiness.posture, "ready");
    assert_eq!(snapshot.effectiveness.usage_count, 0);
    assert_eq!(
        snapshot.next_action,
        SkillActionReasonCode::UseActiveVersion
    );
    assert!(!encoded.contains("linked file body"));
    assert!(!encoded.contains("secret-value"));
    assert!(!encoded.contains("raw prompt"));
    assert!(!encoded.contains("transcript"));
}

#[test]
fn catalog_scope_metadata_discards_internal_fingerprints() {
    let scope = SkillCatalogScopeSnapshot::new(
        "workspace-1",
        vec![SkillCatalogSourceScopeInput {
            source_kind: SkillPackageSourceKind::Workspace,
            root_label: "workspace-skills".to_owned(),
            root_fingerprint: "internal-fingerprint".to_owned(),
        }],
        "runtime-fingerprint",
    );

    let encoded = serde_json::to_string(&scope.to_metadata()).unwrap();
    assert!(encoded.contains("workspace-1"));
    assert!(encoded.contains("workspace-skills"));
    assert!(!encoded.contains("internal-fingerprint"));
    assert!(!encoded.contains("runtime-fingerprint"));
    assert!(!encoded.contains("E:\\\\absolute\\\\skill-root"));
    assert!(!encoded.contains("cache-key"));
}
