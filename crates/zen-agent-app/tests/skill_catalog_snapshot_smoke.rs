use time::OffsetDateTime;
use zen_agent_app::{
    build_skill_catalog_entry_snapshot, build_skill_catalog_projection, sort_skill_catalog_entries,
    SkillCatalogDiagnosticsSummaryInput, SkillCatalogEffectivenessSummaryInput,
    SkillCatalogEntryIdentityInput, SkillCatalogEntrySnapshotInput,
    SkillCatalogLifecycleSummaryInput, SkillCatalogProjection, SkillCatalogReadinessSummaryInput,
    SkillCatalogScopeSnapshot, SkillCatalogSourceIdentityInput, SkillCatalogSourceScopeInput,
};
use zen_agent_domain::{
    SkillActionReasonCode, SkillAvailability, SkillAvailabilityEvaluationInput, SkillPackageFormat,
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
            feedback: None,
            posture: "insufficient_data".to_owned(),
            usage_count: 0,
            success_count: 0,
            failure_count: 0,
            reason_codes: vec![],
        },
        lifecycle: SkillCatalogLifecycleSummaryInput {
            has_registry_entry: false,
            has_active_version: false,
            rollback_available: false,
            readiness_posture: "no_active_version".to_owned(),
        },
        availability_input: SkillAvailabilityEvaluationInput {
            source_shadowed: true,
            ..SkillAvailabilityEvaluationInput::default()
        },
        shadowed_sources: vec![SkillCatalogSourceIdentityInput {
            source_kind: SkillPackageSourceKind::Profile,
            root_label: "profile-skills".to_owned(),
            relative_package_path: Some("skills/legacy-release-notes".to_owned()),
        }],
        package_version: None,
        manifest_sha256: None,
        stages: Vec::new(),
        exclusive_group: None,
        human_summary: "Release notes has a shadowed source.".to_owned(),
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
fn catalog_snapshot_exposes_lifecycle_summary_and_human_summary() {
    let mut input = representative_entry_input();
    input.lifecycle = SkillCatalogLifecycleSummaryInput {
        has_registry_entry: true,
        has_active_version: true,
        rollback_available: false,
        readiness_posture: "ready".to_owned(),
    };
    input.human_summary = "Release notes is ready to use.".to_owned();

    let snapshot = build_skill_catalog_entry_snapshot(input).unwrap();

    assert!(snapshot.lifecycle().has_registry_entry());
    assert!(snapshot.lifecycle().has_active_version());
    assert!(!snapshot.lifecycle().rollback_available());
    assert_eq!(snapshot.lifecycle().readiness_posture(), "ready");
    assert_eq!(snapshot.human_summary(), "Release notes is ready to use.");
    let encoded = serde_json::to_string(&snapshot).unwrap();
    assert!(encoded.contains("Release notes is ready to use."));
}
#[test]
fn catalog_snapshot_rejects_adversarial_entry_path_display_and_summary_text() {
    let cases = [
        ("relative package path", "C:\\absolute\\skill-root", 0),
        (
            "display name",
            "diagnostic at C:\\Users\\alice\\notes.txt",
            1,
        ),
        ("description", "{\"diagnostic\":\"raw evidence\"}", 2),
        ("diagnostics posture", "Bearer token=abc123", 3),
        ("readiness posture", "password: hunter2", 4),
        ("effectiveness posture", "api_key=abc123", 5),
        ("diagnostics source category", "cache_key", 6),
        ("display name", "diagnostic at /var/log/zen.log", 7),
        ("relative package path", "/home/alice/config.toml", 8),
        ("description", "raw evidence: scanner bytes...", 9),
        ("diagnostics posture", "Authorization: Bearer abc123", 10),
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
            7 => input.display_name = value.to_owned(),
            8 => input.identity.relative_package_path = Some(value.to_owned()),
            9 => input.description = value.to_owned(),
            10 => input.diagnostics.posture = value.to_owned(),
            _ => unreachable!(),
        }

        let error = build_skill_catalog_entry_snapshot(input).unwrap_err();
        assert_eq!(error.field(), field);
        assert!(!serde_json::to_string(&error).unwrap().contains(value));
    }
}

#[test]
fn catalog_snapshot_allows_ordinary_domain_prose_and_slash_commands() {
    for (desc, summary) in [
        (
            "Count LLM tokens and design token sets.",
            "Token counter is ready to use.",
        ),
        (
            "OAuth credential guide and password hygiene checklist.",
            "Run /skill use oauth-guide to attach.",
        ),
    ] {
        let mut input = representative_entry_input();
        input.description = desc.to_owned();
        input.human_summary = summary.to_owned();
        let entry = build_skill_catalog_entry_snapshot(input)
            .expect("ordinary prose must not be falsely blocked");
        assert_eq!(entry.description(), desc);
        assert_eq!(entry.human_summary(), summary);
    }
}

#[test]
fn catalog_snapshot_retains_safe_unknown_summary_reason_codes() {
    let cases = [
        ("skill.catalog.diagnostic.future", 0),
        ("skill.catalog.readiness.future", 1),
        ("skill.catalog.effectiveness.future", 2),
    ];

    for (raw_reason, case) in cases {
        let mut input = representative_entry_input();
        let reason = SkillReasonCode::Unknown(raw_reason.to_owned());
        match case {
            0 => input.diagnostics.reason_codes = vec![reason],
            1 => input.readiness.reason_codes = vec![reason],
            2 => input.effectiveness.reason_codes = vec![reason],
            _ => unreachable!(),
        }

        let snapshot = build_skill_catalog_entry_snapshot(input).unwrap();
        let reasons = match case {
            0 => snapshot.diagnostics().reason_codes(),
            1 => snapshot.readiness().reason_codes(),
            2 => snapshot.effectiveness().reason_codes(),
            _ => unreachable!(),
        };
        assert_eq!(reasons, &[SkillReasonCode::Unknown(raw_reason.to_owned())]);
        assert!(serde_json::to_string(&snapshot)
            .unwrap()
            .contains(raw_reason));
    }
}

#[test]
fn catalog_snapshot_rejects_unsafe_unknown_summary_reason_codes() {
    let cases = [
        ("diagnostics reason code", "skill.catalog.token=abc", 0),
        ("readiness reason code", "outside.catalog.namespace", 1),
        (
            "effectiveness reason code",
            "skill.catalog.diagnostic at C:\\Users\\alice\\notes.txt",
            2,
        ),
    ];

    for (field, raw_reason, case) in cases {
        let mut input = representative_entry_input();
        let reason = SkillReasonCode::Unknown(raw_reason.to_owned());
        match case {
            0 => input.diagnostics.reason_codes = vec![reason],
            1 => input.readiness.reason_codes = vec![reason],
            2 => input.effectiveness.reason_codes = vec![reason],
            _ => unreachable!(),
        }

        let error = build_skill_catalog_entry_snapshot(input).unwrap_err();
        assert_eq!(error.field(), field);
        assert!(!serde_json::to_string(&error).unwrap().contains(raw_reason));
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

#[test]
fn projection_sorting_uses_stable_name_then_source_precedence_then_identity() {
    let entries = vec![
        entry_snapshot(
            "beta",
            SkillPackageSourceKind::Static,
            "root-b",
            Some("skills/z"),
        ),
        entry_snapshot(
            "alpha",
            SkillPackageSourceKind::Static,
            "root-a",
            Some("skills/z"),
        ),
        entry_snapshot(
            "alpha",
            SkillPackageSourceKind::Profile,
            "root-z",
            Some("skills/z"),
        ),
        entry_snapshot(
            "alpha",
            SkillPackageSourceKind::Workspace,
            "root-b",
            Some("skills/z"),
        ),
        entry_snapshot(
            "alpha",
            SkillPackageSourceKind::Workspace,
            "root-a",
            Some("skills/z"),
        ),
        entry_snapshot(
            "alpha",
            SkillPackageSourceKind::Workspace,
            "root-a",
            Some("skills/a"),
        ),
    ];
    let scope = SkillCatalogScopeSnapshot::new("workspace-1", vec![], "readiness-1");
    let projection =
        build_skill_catalog_projection(scope, entries.clone(), OffsetDateTime::UNIX_EPOCH);

    let mut directly_sorted_entries = entries;
    sort_skill_catalog_entries(&mut directly_sorted_entries);
    assert_eq!(projection.entries(), directly_sorted_entries);

    let identities: Vec<_> = projection
        .entries()
        .iter()
        .map(|entry| {
            (
                entry.identity().stable_name(),
                entry.identity().source_kind(),
                entry.identity().root_label(),
                entry.identity().relative_package_path(),
            )
        })
        .collect();
    assert_eq!(
        identities,
        vec![
            (
                "alpha",
                &SkillPackageSourceKind::Workspace,
                "root-a",
                Some("skills/a")
            ),
            (
                "alpha",
                &SkillPackageSourceKind::Workspace,
                "root-a",
                Some("skills/z")
            ),
            (
                "alpha",
                &SkillPackageSourceKind::Workspace,
                "root-b",
                Some("skills/z")
            ),
            (
                "alpha",
                &SkillPackageSourceKind::Profile,
                "root-z",
                Some("skills/z")
            ),
            (
                "alpha",
                &SkillPackageSourceKind::Static,
                "root-a",
                Some("skills/z")
            ),
            (
                "beta",
                &SkillPackageSourceKind::Static,
                "root-b",
                Some("skills/z")
            ),
        ]
    );
    assert_eq!(projection.generated_at(), OffsetDateTime::UNIX_EPOCH);
}

#[test]
fn direct_projection_constructor_preserves_deterministic_ordering() {
    let entries = vec![
        entry_snapshot("beta", SkillPackageSourceKind::Static, "root-b", None),
        entry_snapshot("alpha", SkillPackageSourceKind::Workspace, "root-a", None),
    ];
    let scope = SkillCatalogScopeSnapshot::new("workspace-1", vec![], "readiness-1");

    let projection = SkillCatalogProjection::new(scope, entries, OffsetDateTime::UNIX_EPOCH);

    let stable_names: Vec<_> = projection
        .entries()
        .iter()
        .map(|entry| entry.identity().stable_name())
        .collect();
    assert_eq!(stable_names, vec!["alpha", "beta"]);
}
#[test]
fn source_shadowing_stays_ready_and_exposes_only_safe_source_identity() {
    let mut input = representative_entry_input();
    input.availability_input.source_shadowed = true;
    input.shadowed_sources = vec![SkillCatalogSourceIdentityInput {
        source_kind: SkillPackageSourceKind::Profile,
        root_label: "profile-skills".to_owned(),
        relative_package_path: Some("skills/legacy-release-notes".to_owned()),
    }];
    let snapshot = build_skill_catalog_entry_snapshot(input).unwrap();

    assert_eq!(snapshot.availability(), &SkillAvailability::Ready);
    assert_eq!(
        snapshot.next_action(),
        &SkillActionReasonCode::UseActiveVersion
    );
    assert_eq!(
        snapshot.reason_codes(),
        &[
            SkillReasonCode::ActiveVersionReady,
            SkillReasonCode::SourceShadowed,
        ]
    );
    assert_eq!(snapshot.shadowed_sources().len(), 1);
    let source = &snapshot.shadowed_sources()[0];
    assert_eq!(source.source_kind(), &SkillPackageSourceKind::Profile);
    assert_eq!(source.root_label(), "profile-skills");
    assert_eq!(
        source.relative_package_path(),
        Some("skills/legacy-release-notes")
    );
}

#[test]
fn blocked_scan_preserves_typed_availability_action_and_reasons() {
    let mut input = representative_entry_input();
    input.scan_verdict = SkillPackageScanVerdict::Block;
    input.availability_input = SkillAvailabilityEvaluationInput {
        scan_blocked: true,
        scan_warning: true,
        ..SkillAvailabilityEvaluationInput::default()
    };

    let snapshot = build_skill_catalog_entry_snapshot(input).unwrap();

    assert_eq!(snapshot.availability(), &SkillAvailability::Blocked);
    assert_eq!(
        snapshot.next_action(),
        &SkillActionReasonCode::InspectPackage
    );
    assert_eq!(
        snapshot.reason_codes(),
        &[SkillReasonCode::ScanBlocked, SkillReasonCode::ScanWarning]
    );
}

#[test]
fn catalog_snapshot_rejects_contradictory_scan_and_shadowing_inputs() {
    let mut blocked_scan = representative_entry_input();
    blocked_scan.scan_verdict = SkillPackageScanVerdict::Block;
    let error = build_skill_catalog_entry_snapshot(blocked_scan).unwrap_err();
    assert_eq!(error.field(), "scan verdict");

    let mut allowed_scan = representative_entry_input();
    allowed_scan.availability_input.scan_blocked = true;
    let error = build_skill_catalog_entry_snapshot(allowed_scan).unwrap_err();
    assert_eq!(error.field(), "scan verdict");

    let mut unmarked_shadowed_sources = representative_entry_input();
    unmarked_shadowed_sources.shadowed_sources = vec![SkillCatalogSourceIdentityInput {
        source_kind: SkillPackageSourceKind::Profile,
        root_label: "profile-skills".to_owned(),
        relative_package_path: Some("skills/legacy-release-notes".to_owned()),
    }];
    let error = build_skill_catalog_entry_snapshot(unmarked_shadowed_sources).unwrap_err();
    assert_eq!(error.field(), "shadowed sources");

    let mut missing_shadowed_source = representative_entry_input();
    missing_shadowed_source.availability_input.source_shadowed = true;
    let error = build_skill_catalog_entry_snapshot(missing_shadowed_source).unwrap_err();
    assert_eq!(error.field(), "shadowed sources");
}
#[test]
fn catalog_snapshot_source_remains_m1_pure() {
    let source_path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("src")
        .join("extensions")
        .join("catalog_snapshot.rs");
    let source = std::fs::read_to_string(source_path).unwrap();
    let prohibited_terms = [
        "ExtensionCatalogPort",
        "list_skill_packages",
        "SkillRegistryStorePort",
        "list_skill_package_states",
        "tokio::",
        "SkillCatalogProjectionCache",
        "skill_catalog_cache_key",
        "tonic",
        "proto",
        "enable_skill_package",
        "activate_skill",
    ];

    for term in prohibited_terms {
        assert!(
            !source.contains(term),
            "catalog_snapshot.rs must not contain prohibited term: {term}"
        );
    }
}

fn entry_snapshot(
    stable_name: &str,
    source_kind: SkillPackageSourceKind,
    root_label: &str,
    relative_package_path: Option<&str>,
) -> zen_agent_app::SkillCatalogEntrySnapshot {
    let mut input = representative_entry_input();
    input.identity.stable_name = stable_name.to_owned();
    input.identity.source_kind = source_kind;
    input.identity.root_label = root_label.to_owned();
    input.identity.relative_package_path = relative_package_path.map(str::to_owned);
    build_skill_catalog_entry_snapshot(input).unwrap()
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
            feedback: None,
            posture: "insufficient_data".to_owned(),
            usage_count: 0,
            success_count: 0,
            failure_count: 0,
            reason_codes: vec![],
        },
        lifecycle: SkillCatalogLifecycleSummaryInput {
            has_registry_entry: false,
            has_active_version: false,
            rollback_available: false,
            readiness_posture: "no_active_version".to_owned(),
        },
        availability_input: SkillAvailabilityEvaluationInput::default(),
        shadowed_sources: vec![],
        package_version: None,
        manifest_sha256: None,
        stages: Vec::new(),
        exclusive_group: None,
        human_summary: "Release notes needs lifecycle review.".to_owned(),
    }
}

#[test]
fn catalog_snapshot_rejects_forbidden_new_metadata_fields() {
    let mut version = representative_entry_input();
    version.package_version = Some("/etc/passwd".to_owned());
    assert!(build_skill_catalog_entry_snapshot(version).is_err());
    let mut stage = representative_entry_input();
    stage.stages = vec!["/etc/passwd".to_owned()];
    assert!(build_skill_catalog_entry_snapshot(stage).is_err());
}
