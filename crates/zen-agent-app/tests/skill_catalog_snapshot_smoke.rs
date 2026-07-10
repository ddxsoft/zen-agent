use zen_agent_app::{
    build_skill_catalog_entry_snapshot, SkillCatalogDiagnosticsSummaryInput,
    SkillCatalogEffectivenessSummaryInput, SkillCatalogEntryIdentityInput,
    SkillCatalogEntrySnapshotInput, SkillCatalogReadinessSummaryInput, SkillCatalogScopeSnapshot,
    SkillCatalogSourceIdentityInput, SkillCatalogSourceScopeInput,
};
use zen_agent_domain::{
    SkillActionReasonCode, SkillAvailabilityEvaluationInput, SkillPackageFormat,
    SkillPackageScanVerdict, SkillPackageSourceKind, SkillReasonCode,
};

#[test]
fn catalog_snapshot_exposes_only_allowlisted_summaries() {
    let snapshot = build_skill_catalog_entry_snapshot(SkillCatalogEntrySnapshotInput {
        identity: SkillCatalogEntryIdentityInput {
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
        shadowed_sources: vec![SkillCatalogSourceIdentityInput {
            source_kind: SkillPackageSourceKind::Profile,
            root_label: "profile-skills".to_owned(),
            relative_package_path: Some("skills/legacy-release-notes".to_owned()),
        }],
    })
    .unwrap();

    let encoded = serde_json::to_string(&snapshot).unwrap();
    assert_eq!(snapshot.identity().stable_name(), "release-notes");
    assert_eq!(
        snapshot.shadowed_sources()[0].root_label(),
        "profile-skills"
    );
    assert_eq!(snapshot.diagnostics().issue_count(), 1);
    assert_eq!(snapshot.readiness().posture(), "ready");
    assert_eq!(snapshot.effectiveness().usage_count(), 0);
    assert_eq!(
        snapshot.next_action(),
        &SkillActionReasonCode::UseActiveVersion
    );
    assert!(!encoded.contains("linked file body"));
    assert!(!encoded.contains("secret-value"));
    assert!(!encoded.contains("raw prompt"));
    assert!(!encoded.contains("transcript"));
}

#[test]
fn catalog_snapshot_rejects_adversarial_entry_path_display_and_summary_text() {
    let cases = [
        ("relative package path", "C:\\absolute\\skill-root", 0),
        ("display name", "secret-value", 1),
        ("description", "linked file body", 2),
        ("diagnostics posture", "raw prompt", 3),
        ("readiness posture", "transcript", 4),
        ("effectiveness posture", "tool output", 5),
        ("diagnostics source category", "cache-key", 6),
    ];

    for (field, value, case) in cases {
        let mut input = representative_entry_input();
        match case {
            0 => input.identity.relative_package_path = Some(value.to_owned()),
            1 => input.display_name = value.to_owned(),
            2 => input.description = value.to_owned(),
            3 => input.diagnostics.posture = value.to_owned(),
            4 => input.readiness.posture = value.to_owned(),
            5 => input.effectiveness.posture = value.to_owned(),
            6 => input.diagnostics.source_categories = vec![value.to_owned()],
            _ => unreachable!(),
        }

        let error = build_skill_catalog_entry_snapshot(input).unwrap_err();
        assert_eq!(error.field(), field);
        assert!(!serde_json::to_string(&error).unwrap().contains(value));
    }
}

#[test]
fn catalog_snapshot_rejects_unknown_summary_reason_codes() {
    let cases = [
        ("diagnostics reason code", 0),
        ("readiness reason code", 1),
        ("effectiveness reason code", 2),
    ];

    for (field, case) in cases {
        let mut input = representative_entry_input();
        let reason = SkillReasonCode::Unknown("untrusted-unknown-reason-code".to_owned());
        match case {
            0 => input.diagnostics.reason_codes = vec![reason],
            1 => input.readiness.reason_codes = vec![reason],
            2 => input.effectiveness.reason_codes = vec![reason],
            _ => unreachable!(),
        }

        let error = build_skill_catalog_entry_snapshot(input).unwrap_err();
        assert_eq!(error.field(), field);
        assert!(!serde_json::to_string(&error)
            .unwrap()
            .contains("untrusted-unknown-reason-code"));
    }
}
#[test]
fn catalog_scope_metadata_discards_internal_fingerprints() {
    let scope = SkillCatalogScopeSnapshot::new(
        "workspace-1",
        vec![
            SkillCatalogSourceScopeInput {
                source_kind: SkillPackageSourceKind::Workspace,
                root_label: "workspace-skills".to_owned(),
                root_fingerprint: "internal-fingerprint".to_owned(),
            },
            SkillCatalogSourceScopeInput {
                source_kind: SkillPackageSourceKind::Profile,
                root_label: "E:\\absolute\\skill-root cache-key".to_owned(),
                root_fingerprint: "cache-key".to_owned(),
            },
        ],
        "runtime-fingerprint",
    );

    let encoded = serde_json::to_string(&scope.to_metadata()).unwrap();
    assert!(encoded.contains("workspace-1"));
    assert!(encoded.contains("workspace-skills"));
    assert!(!encoded.contains("internal-fingerprint"));
    assert!(!encoded.contains("runtime-fingerprint"));
    assert!(!encoded.contains("E:\\\\absolute\\\\skill-root"));
    assert!(!encoded.contains("cache-key"));
    assert!(!encoded.contains("relative_package_path"));
}

fn representative_entry_input() -> SkillCatalogEntrySnapshotInput {
    SkillCatalogEntrySnapshotInput {
        identity: SkillCatalogEntryIdentityInput {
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
        shadowed_sources: vec![SkillCatalogSourceIdentityInput {
            source_kind: SkillPackageSourceKind::Profile,
            root_label: "profile-skills".to_owned(),
            relative_package_path: Some("skills/legacy-release-notes".to_owned()),
        }],
    }
}
