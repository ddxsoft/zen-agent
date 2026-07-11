use time::OffsetDateTime;
use zen_agent_app::{
    build_skill_catalog_entry_snapshot, build_skill_catalog_projection,
    evaluate_skill_recommendations, validate_recommend_skills_request, RecommendSkillsRequest,
    SkillCatalogDiagnosticsSummaryInput, SkillCatalogEffectivenessSummaryInput,
    SkillCatalogEntryIdentityInput, SkillCatalogEntrySnapshot, SkillCatalogEntrySnapshotInput,
    SkillCatalogLifecycleSummaryInput, SkillCatalogProjection, SkillCatalogReadinessSummaryInput,
    SkillCatalogScopeSnapshot, SkillRecommendationValidationError,
};
use zen_agent_domain::{
    SkillActionReasonCode, SkillAvailabilityEvaluationInput, SkillPackageFormat,
    SkillPackageScanVerdict, SkillPackageSourceKind, SkillReasonCode, SkillRecommendationPosture,
};

#[test]
fn recommendation_request_applies_defaults_and_deduplicates_active_names() {
    let request = validate_recommend_skills_request(RecommendSkillsRequest {
        prompt_preview: "  Review the Rust API design  ".to_owned(),
        session_id: Some("session-1".to_owned()),
        active_skill_names: vec![
            "rust-review".to_owned(),
            "rust-review".to_owned(),
            "docs".to_owned(),
        ],
        limit: 0,
    })
    .unwrap();

    assert_eq!(request.prompt_preview(), "Review the Rust API design");
    assert_eq!(request.limit(), 5);
    assert_eq!(request.active_skill_names(), ["docs", "rust-review"]);
}

#[test]
fn recommendation_request_rejects_empty_oversized_and_invalid_limit() {
    let empty = validate_recommend_skills_request(RecommendSkillsRequest {
        prompt_preview: "   ".to_owned(),
        session_id: None,
        active_skill_names: vec![],
        limit: 5,
    });
    assert_eq!(empty, Err(SkillRecommendationValidationError::EmptyPrompt));

    let oversized = validate_recommend_skills_request(RecommendSkillsRequest {
        prompt_preview: "界".repeat(1366),
        session_id: None,
        active_skill_names: vec![],
        limit: 5,
    });
    assert_eq!(
        oversized,
        Err(SkillRecommendationValidationError::PromptTooLarge {
            actual_bytes: 4098,
            maximum_bytes: 4096,
        })
    );

    let invalid_limit = validate_recommend_skills_request(RecommendSkillsRequest {
        prompt_preview: "review".to_owned(),
        session_id: None,
        active_skill_names: vec![],
        limit: 21,
    });
    assert_eq!(
        invalid_limit,
        Err(SkillRecommendationValidationError::InvalidLimit {
            actual: 21,
            minimum: 1,
            maximum: 20,
        })
    );
}

#[test]
fn recommendation_request_rejects_privacy_sensitive_active_skill_names() {
    let request = validate_recommend_skills_request(RecommendSkillsRequest {
        prompt_preview: "review".to_owned(),
        session_id: None,
        active_skill_names: vec!["C:\\secrets\\key.txt".to_owned()],
        limit: 5,
    });

    assert_eq!(
        request,
        Err(SkillRecommendationValidationError::InvalidActiveSkillName { maximum_bytes: 128 })
    );
}

#[test]
fn recommendation_validation_error_survives_anyhow_boundary() {
    let validation = validate_recommend_skills_request(RecommendSkillsRequest {
        prompt_preview: "   ".to_owned(),
        session_id: None,
        active_skill_names: vec![],
        limit: 0,
    })
    .unwrap_err();
    let error = anyhow::Error::new(validation);

    assert!(matches!(
        error.downcast_ref::<SkillRecommendationValidationError>(),
        Some(SkillRecommendationValidationError::EmptyPrompt)
    ));
}
use zen_agent_app::score_skill_recommendation_text;

#[test]
fn recommendation_text_matching_is_case_and_punctuation_stable() {
    let score = score_skill_recommendation_text(
        "RUST, api-review!",
        "rust-api-review",
        "Rust API Review",
        "engineering",
        &["rust".to_owned(), "api-review".to_owned()],
        "Review public API compatibility and Rust design.",
    );
    assert!(score.name_matched);
    assert_eq!(score.matched_tags, 2);
    assert_eq!(score.relevance_score, 85);
}

#[test]
fn recommendation_text_matching_deduplicates_normalized_tags() {
    let score = score_skill_recommendation_text(
        "rust",
        "docs",
        "Docs",
        "writing",
        &["rust".to_owned(), "RUST".to_owned(), "rust!".to_owned()],
        "",
    );

    assert_eq!(score.matched_tags, 1);
    assert_eq!(score.relevance_score, 15);
}

#[test]
fn recommendation_text_matching_supports_chinese_substrings() {
    let score = score_skill_recommendation_text(
        "请帮我审查接口设计",
        "api-review",
        "审查接口",
        "工程",
        &["接口".to_owned(), "审查".to_owned()],
        "审查接口兼容性和错误处理",
    );
    assert!(score.name_matched);
    assert_eq!(score.matched_tags, 2);
    assert_eq!(score.matched_description_terms, 0);
    assert_eq!(score.relevance_score, 70);
}
#[test]
fn effectiveness_adjustment_uses_exact_sample_and_ratio_boundaries() {
    assert_eq!(zen_agent_app::skill_effectiveness_adjustment(4, 4), 0);
    assert_eq!(zen_agent_app::skill_effectiveness_adjustment(5, 4), 5);
    assert_eq!(zen_agent_app::skill_effectiveness_adjustment(5, 2), -5);
    assert_eq!(zen_agent_app::skill_effectiveness_adjustment(5, 3), 0);
}

#[test]
fn effectiveness_adjustment_does_not_saturate_large_counts() {
    assert_eq!(
        zen_agent_app::skill_effectiveness_adjustment(u32::MAX, 2_000_000_000),
        0
    );
}
#[test]
fn evaluator_orders_by_relevance_posture_final_score_and_identity() {
    let request = validated_request("rust review", vec!["docs".to_owned()], 20);
    let projection = recommendation_projection_fixture();

    let snapshot = evaluate_skill_recommendations(&request, &projection);
    let names = snapshot
        .entries()
        .iter()
        .map(|entry| entry.identity().stable_name())
        .collect::<Vec<_>>();

    assert_eq!(
        names,
        vec!["rust-review", "docs", "setup-helper", "blocked-review"]
    );
    assert!(!names.contains(&"popular-unrelated"));
    assert_eq!(snapshot.matched_count(), 4);
    assert_eq!(snapshot.returned_count(), 4);
    assert_eq!(
        snapshot.entries()[0].posture(),
        &SkillRecommendationPosture::Recommended
    );
    assert_eq!(snapshot.entries()[0].effectiveness_adjustment(), 5);
    assert_eq!(snapshot.entries()[0].final_score(), 75);
}

#[test]
fn evaluator_limit_tracks_posture_specific_omissions() {
    let request = validated_request("rust review", vec!["docs".to_owned()], 2);
    let snapshot = evaluate_skill_recommendations(&request, &recommendation_projection_fixture());

    assert_eq!(snapshot.returned_count(), 2);
    assert_eq!(snapshot.omitted_counts().recommended(), 0);
    assert_eq!(snapshot.omitted_counts().already_active(), 0);
    assert_eq!(snapshot.omitted_counts().setup_needed(), 1);
    assert_eq!(snapshot.omitted_counts().blocked(), 1);
    assert!(snapshot
        .reason_codes()
        .contains(&SkillReasonCode::RecommendationOmittedByLimit));
}

#[test]
fn evaluator_output_is_stable_when_catalog_input_is_reordered() {
    let request = validated_request("rust review", vec!["docs".to_owned()], 20);
    let mut entries = recommendation_entries();
    let forward = SkillCatalogProjection::new(
        recommendation_scope(),
        entries.clone(),
        OffsetDateTime::UNIX_EPOCH,
    );
    entries.reverse();
    let reversed =
        SkillCatalogProjection::new(recommendation_scope(), entries, OffsetDateTime::UNIX_EPOCH);

    assert_eq!(
        evaluate_skill_recommendations(&request, &forward),
        evaluate_skill_recommendations(&request, &reversed)
    );
}

#[test]
fn evaluator_empty_and_no_match_use_service_owned_fallback_semantics() {
    let request = validated_request("quant finance", vec![], 5);
    let empty =
        SkillCatalogProjection::new(recommendation_scope(), vec![], OffsetDateTime::UNIX_EPOCH);
    let empty_snapshot = evaluate_skill_recommendations(&request, &empty);
    assert!(empty_snapshot.entries().is_empty());
    assert_eq!(
        empty_snapshot.reason_codes(),
        &[SkillReasonCode::RecommendationCatalogEmpty]
    );
    assert_eq!(
        empty_snapshot.human_summary(),
        "No skills are available to recommend."
    );
    assert_eq!(empty_snapshot.next_action(), None);

    let no_match = evaluate_skill_recommendations(&request, &recommendation_projection_fixture());
    assert!(no_match.entries().is_empty());
    assert_eq!(
        no_match.reason_codes(),
        &[
            SkillReasonCode::RecommendationNoRelevantSkill,
            SkillReasonCode::RecommendationFallbackSkipped,
        ]
    );
    assert_eq!(
        no_match.human_summary(),
        "No reliable skill recommendation is available."
    );
    assert_eq!(
        no_match.next_action(),
        Some(&SkillActionReasonCode::NoReliableRecommendation)
    );
}

#[test]
fn evaluator_unknown_active_names_are_sorted_bounded_and_reasoned() {
    let mut active_names = vec!["docs".to_owned()];
    active_names.extend((0..25).map(|index| format!("unknown-{index:02}")));
    let request = validated_request("rust review", active_names, 20);

    let snapshot = evaluate_skill_recommendations(&request, &recommendation_projection_fixture());

    assert_eq!(snapshot.unknown_active_skill_names().len(), 20);
    assert_eq!(snapshot.unknown_active_skill_names()[0], "unknown-00");
    assert_eq!(snapshot.unknown_active_skill_names()[19], "unknown-19");
    assert_eq!(snapshot.omitted_unknown_active_skill_count(), 5);
    assert!(snapshot
        .reason_codes()
        .contains(&SkillReasonCode::RecommendationUnknownActiveSkill));
}

#[test]
fn evaluator_snapshot_serialization_excludes_prompt_and_sensitive_markers() {
    let request = validated_request(
        "raw prompt transcript tooloutput apikey C:\\secrets\\key.txt rust review",
        vec![],
        20,
    );
    let snapshot = evaluate_skill_recommendations(&request, &recommendation_projection_fixture());
    let encoded = serde_json::to_string(&snapshot)
        .unwrap()
        .to_ascii_lowercase();

    for forbidden in [
        "raw prompt",
        "transcript",
        "tooloutput",
        "apikey",
        "c:\\\\secrets",
    ] {
        assert!(!encoded.contains(forbidden), "snapshot leaked {forbidden}");
    }
}

fn validated_request(
    prompt_preview: &str,
    active_skill_names: Vec<String>,
    limit: u32,
) -> zen_agent_app::ValidatedRecommendSkillsRequest {
    validate_recommend_skills_request(RecommendSkillsRequest {
        prompt_preview: prompt_preview.to_owned(),
        session_id: Some("session-1".to_owned()),
        active_skill_names,
        limit,
    })
    .unwrap()
}

fn recommendation_projection_fixture() -> SkillCatalogProjection {
    build_skill_catalog_projection(
        recommendation_scope(),
        recommendation_entries(),
        OffsetDateTime::UNIX_EPOCH,
    )
}

fn recommendation_scope() -> SkillCatalogScopeSnapshot {
    SkillCatalogScopeSnapshot::new("workspace-1", vec![], "readiness-1")
}

fn recommendation_entries() -> Vec<SkillCatalogEntrySnapshot> {
    vec![
        recommendation_entry(
            "rust-review",
            true,
            false,
            5,
            4,
            SkillAvailabilityEvaluationInput::default(),
        ),
        recommendation_entry(
            "docs",
            true,
            false,
            5,
            3,
            SkillAvailabilityEvaluationInput::default(),
        ),
        recommendation_entry(
            "setup-helper",
            true,
            false,
            5,
            5,
            SkillAvailabilityEvaluationInput {
                setup_required: true,
                ..SkillAvailabilityEvaluationInput::default()
            },
        ),
        recommendation_entry(
            "blocked-review",
            true,
            false,
            5,
            5,
            SkillAvailabilityEvaluationInput {
                package_disabled: true,
                ..SkillAvailabilityEvaluationInput::default()
            },
        ),
        recommendation_entry(
            "popular-unrelated",
            false,
            true,
            100,
            100,
            SkillAvailabilityEvaluationInput::default(),
        ),
    ]
}

fn recommendation_entry(
    stable_name: &str,
    relevant: bool,
    unrelated: bool,
    usage_count: u32,
    success_count: u32,
    availability_input: SkillAvailabilityEvaluationInput,
) -> SkillCatalogEntrySnapshot {
    let display_name = if relevant {
        "Rust Review"
    } else {
        "Cooking Helper"
    };
    let tags = if unrelated {
        vec!["cooking".to_owned(), "kitchen".to_owned()]
    } else {
        vec!["rust".to_owned(), "review".to_owned()]
    };
    build_skill_catalog_entry_snapshot(SkillCatalogEntrySnapshotInput {
        identity: SkillCatalogEntryIdentityInput {
            source_kind: SkillPackageSourceKind::Workspace,
            root_label: "workspace-skills".to_owned(),
            relative_package_path: Some(format!("skills/{stable_name}")),
            stable_name: stable_name.to_owned(),
        },
        display_name: display_name.to_owned(),
        description: "General purpose helper.".to_owned(),
        category: "engineering".to_owned(),
        tags,
        format: SkillPackageFormat::DirectorySkillPackage,
        runtime_state: "enabled".to_owned(),
        scan_verdict: SkillPackageScanVerdict::Allow,
        is_attachable: true,
        diagnostics: SkillCatalogDiagnosticsSummaryInput {
            posture: "ok".to_owned(),
            highest_severity: None,
            reason_codes: vec![],
            issue_count: 0,
            source_categories: vec![],
        },
        readiness: SkillCatalogReadinessSummaryInput {
            posture: "ready".to_owned(),
            missing_requirement_kinds: vec![],
            missing_requirement_names: vec![],
            reason_codes: vec![],
        },
        effectiveness: SkillCatalogEffectivenessSummaryInput {
            posture: "measured".to_owned(),
            usage_count,
            success_count,
            failure_count: usage_count.saturating_sub(success_count),
            reason_codes: vec![],
        },
        lifecycle: SkillCatalogLifecycleSummaryInput {
            has_registry_entry: true,
            has_active_version: true,
            rollback_available: false,
            readiness_posture: "ready".to_owned(),
        },
        availability_input,
        shadowed_sources: vec![],
        human_summary: format!("{display_name} is available."),
    })
    .unwrap()
}
