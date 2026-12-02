use zen_agent_domain::{
    catalog_reason_from_lifecycle, catalog_reason_from_package_readiness,
    evaluate_skill_availability, SkillActionReasonCode, SkillAvailability,
    SkillAvailabilityEvaluationInput, SkillCatalogEntryIdentity, SkillLifecycleReadinessReasonCode,
    SkillPackageReadinessReasonCode, SkillPackageSourceKind, SkillReasonCode,
};

#[test]
fn catalog_codes_round_trip_stable_and_unknown_strings() {
    let reason: SkillReasonCode = serde_json::from_str("\"skill.catalog.future_reason\"").unwrap();
    let action: SkillActionReasonCode =
        serde_json::from_str("\"skill.catalog.future_action\"").unwrap();
    let availability: SkillAvailability =
        serde_json::from_str("\"skill.catalog.future_availability\"").unwrap();
    assert_eq!(reason.as_str(), "skill.catalog.future_reason");
    assert_eq!(action.as_str(), "skill.catalog.future_action");
    assert_eq!(availability.as_str(), "skill.catalog.future_availability");
    assert_eq!(
        serde_json::to_string(&reason).unwrap(),
        "\"skill.catalog.future_reason\""
    );
}

#[test]
fn availability_has_fixed_precedence_and_ordered_secondary_reasons() {
    let result = evaluate_skill_availability(SkillAvailabilityEvaluationInput {
        package_disabled: true,
        scan_blocked: true,
        budget_blocked: true,
        setup_required: true,
        required_tool_missing: true,
        required_runtime_missing: true,
        lifecycle_review_needed: true,
        no_active_version: true,
        scan_warning: true,
        authoring_diagnostics_present: true,
        rollback_available: true,
        effectiveness_insufficient_data: true,
        source_shadowed: true,
    });
    assert_eq!(result.availability, SkillAvailability::Disabled);
    assert_eq!(result.next_action, SkillActionReasonCode::EnablePackage);
    assert_eq!(result.reason_codes[0], SkillReasonCode::PackageDisabled);
    assert_eq!(
        result.reason_codes.last(),
        Some(&SkillReasonCode::SourceShadowed)
    );
}

#[test]
fn availability_precedence_matrix_selects_the_expected_action() {
    let cases = [
        (
            SkillAvailabilityEvaluationInput {
                package_disabled: true,
                ..Default::default()
            },
            SkillAvailability::Disabled,
            SkillActionReasonCode::EnablePackage,
        ),
        (
            SkillAvailabilityEvaluationInput {
                scan_blocked: true,
                ..Default::default()
            },
            SkillAvailability::Blocked,
            SkillActionReasonCode::InspectPackage,
        ),
        (
            SkillAvailabilityEvaluationInput {
                setup_required: true,
                ..Default::default()
            },
            SkillAvailability::SetupNeeded,
            SkillActionReasonCode::CompleteSetup,
        ),
        (
            SkillAvailabilityEvaluationInput {
                required_tool_missing: true,
                ..Default::default()
            },
            SkillAvailability::SetupNeeded,
            SkillActionReasonCode::CompleteSetup,
        ),
        (
            SkillAvailabilityEvaluationInput {
                required_runtime_missing: true,
                ..Default::default()
            },
            SkillAvailability::SetupNeeded,
            SkillActionReasonCode::CompleteSetup,
        ),
        (
            SkillAvailabilityEvaluationInput {
                lifecycle_review_needed: true,
                ..Default::default()
            },
            SkillAvailability::ReviewNeeded,
            SkillActionReasonCode::ReviewLifecycle,
        ),
        (
            SkillAvailabilityEvaluationInput {
                no_active_version: true,
                ..Default::default()
            },
            SkillAvailability::ReviewNeeded,
            SkillActionReasonCode::ReviewLifecycle,
        ),
        (
            SkillAvailabilityEvaluationInput::default(),
            SkillAvailability::Ready,
            SkillActionReasonCode::UseActiveVersion,
        ),
    ];

    for (input, availability, action) in cases {
        let result = evaluate_skill_availability(input);
        assert_eq!(result.availability, availability);
        assert_eq!(result.next_action, action);
    }
}

#[test]
fn secondary_reasons_never_lower_availability() {
    let result = evaluate_skill_availability(SkillAvailabilityEvaluationInput {
        scan_warning: true,
        authoring_diagnostics_present: true,
        rollback_available: true,
        effectiveness_insufficient_data: true,
        source_shadowed: true,
        ..Default::default()
    });

    assert_eq!(result.availability, SkillAvailability::Ready);
    assert_eq!(result.next_action, SkillActionReasonCode::UseActiveVersion);
    assert_eq!(
        result.reason_codes,
        vec![
            SkillReasonCode::ActiveVersionReady,
            SkillReasonCode::ScanWarning,
            SkillReasonCode::AuthoringDiagnosticsPresent,
            SkillReasonCode::RollbackAvailable,
            SkillReasonCode::EffectivenessInsufficientData,
            SkillReasonCode::SourceShadowed,
        ]
    );
}

#[test]
fn catalog_identity_orders_by_name_source_root_then_path() {
    let mut identities = [
        SkillCatalogEntryIdentity {
            source_kind: SkillPackageSourceKind::Static,
            root_label: "b".to_owned(),
            relative_package_path: Some("z".to_owned()),
            stable_name: "alpha".to_owned(),
        },
        SkillCatalogEntryIdentity {
            source_kind: SkillPackageSourceKind::Workspace,
            root_label: "b".to_owned(),
            relative_package_path: Some("z".to_owned()),
            stable_name: "alpha".to_owned(),
        },
        SkillCatalogEntryIdentity {
            source_kind: SkillPackageSourceKind::Workspace,
            root_label: "a".to_owned(),
            relative_package_path: Some("a".to_owned()),
            stable_name: "alpha".to_owned(),
        },
        SkillCatalogEntryIdentity {
            source_kind: SkillPackageSourceKind::Workspace,
            root_label: "a".to_owned(),
            relative_package_path: Some("z".to_owned()),
            stable_name: "alpha".to_owned(),
        },
        SkillCatalogEntryIdentity {
            source_kind: SkillPackageSourceKind::Workspace,
            root_label: "a".to_owned(),
            relative_package_path: Some("a".to_owned()),
            stable_name: "beta".to_owned(),
        },
    ];

    identities.sort();
    assert_eq!(identities[0].stable_name, "alpha");
    assert_eq!(identities[0].root_label, "a");
    assert_eq!(identities[0].relative_package_path.as_deref(), Some("a"));
    assert_eq!(identities[1].relative_package_path.as_deref(), Some("z"));
    assert_eq!(identities[2].source_kind, SkillPackageSourceKind::Workspace);
    assert_eq!(identities[3].source_kind, SkillPackageSourceKind::Static);
    assert_eq!(identities[4].stable_name, "beta");
}

#[test]
fn readiness_codes_map_to_catalog_reason_codes() {
    assert_eq!(
        catalog_reason_from_package_readiness(SkillPackageReadinessReasonCode::Disabled),
        SkillReasonCode::PackageDisabled
    );
    assert_eq!(
        catalog_reason_from_package_readiness(SkillPackageReadinessReasonCode::MissingRequiredTool),
        SkillReasonCode::RequiredToolMissing
    );
    assert_eq!(
        catalog_reason_from_lifecycle(SkillLifecycleReadinessReasonCode::NoActiveVersions),
        SkillReasonCode::NoActiveVersion
    );
    assert_eq!(
        catalog_reason_from_lifecycle(SkillLifecycleReadinessReasonCode::RollbackAvailable),
        SkillReasonCode::RollbackAvailable
    );
}

#[test]
fn skill_name_validates_and_derives_safe_directory_slugs() {
    let parsed = zen_agent_domain::SkillName::parse("  Skill.Git-Commit_V2 ").expect("valid name");
    assert_eq!(parsed.as_str(), "skill.git-commit_v2");
    assert_eq!(parsed.directory_slug(), "git-commit_v2");

    for invalid in [
        "",
        "   ",
        "../escape",
        "skill..bad",
        ".leading-dot",
        "trailing-dot.",
        "with space",
        "slash/name",
        &"a".repeat(zen_agent_domain::MAX_SKILL_NAME_BYTES + 1),
    ] {
        assert!(
            zen_agent_domain::SkillName::parse(invalid).is_err(),
            "expected invalid skill name: {invalid:?}"
        );
        assert!(
            zen_agent_domain::SessionSkillName::new(invalid).is_err(),
            "SessionSkillName must share SkillName rules for: {invalid:?}"
        );
    }
}

#[test]
fn historical_session_skill_names_deserialize_without_renaming() {
    for historical in [".leading", "trailing.", "repeated..dot", ".", ".."] {
        let stored = serde_json::to_string(historical).unwrap();
        let restored = serde_json::from_str::<zen_agent_domain::SessionSkillName>(&stored).unwrap();
        assert_eq!(restored.as_str(), historical);
        assert_eq!(serde_json::to_string(&restored).unwrap(), stored);
        assert!(zen_agent_domain::SessionSkillName::new(historical).is_err());
    }

    for corrupt in ["space name", "../escape", "UPPERCASE.", " trailing. ", ""] {
        let stored = serde_json::to_string(corrupt).unwrap();
        assert!(serde_json::from_str::<zen_agent_domain::SessionSkillName>(&stored).is_err());
    }
}

#[test]
fn skill_safety_detects_secrets_and_host_paths_while_allowing_prose_and_cjk_truncation() {
    use zen_agent_domain::skill_safety::*;

    assert!(!contains_forbidden_skill_metadata_content(
        "Count LLM tokens and inspect OAuth credential docs using /skill"
    ));
    assert!(contains_forbidden_skill_metadata_content(
        "Authorization: Bearer super-secret"
    ));
    assert!(contains_forbidden_skill_metadata_content("token=abc123"));
    assert!(contains_forbidden_skill_metadata_content(
        "Read /etc/passwd"
    ));
    assert!(contains_forbidden_skill_metadata_content(
        "Open C:\\Users\\alice\\secret.txt"
    ));
    assert_eq!(
        sanitize_skill_metadata_text("sk-live-secret-key", 64),
        "[redacted]"
    );
    assert_eq!(truncate_utf8_bytes("你好世界", 7), "你好");
    assert_eq!(truncate_utf8_chars("你好世界", 3), "你好世");
}
