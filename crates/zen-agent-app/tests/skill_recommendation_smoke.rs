use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc, RwLock,
};

use anyhow::{anyhow, Result};
use async_trait::async_trait;
use time::OffsetDateTime;
use zen_agent_app::{
    build_skill_catalog_entry_snapshot, build_skill_catalog_projection,
    evaluate_skill_recommendations, validate_recommend_skills_request, ListSkillCatalogRequest,
    RecommendSkillsRequest, RuntimeTestBuilder, SkillCatalogDiagnosticsSummaryInput,
    SkillCatalogEffectivenessSummaryInput, SkillCatalogEntryIdentityInput,
    SkillCatalogEntrySnapshot, SkillCatalogEntrySnapshotInput, SkillCatalogLifecycleSummaryInput,
    SkillCatalogProjection, SkillCatalogReadinessSummaryInput, SkillCatalogScopeSnapshot,
    SkillRecommendationValidationError,
};
use zen_agent_domain::{
    GatewayDescriptor, PluginDescriptor, SkillActionReasonCode, SkillAuthoringDiagnostics,
    SkillAvailabilityEvaluationInput, SkillContextBlock, SkillDescriptor,
    SkillEffectivenessFeedbackSnapshot, SkillEffectivenessPosture, SkillEffectivenessSnapshotInput,
    SkillPackageConditionSummary, SkillPackageDescriptor, SkillPackageFileViewDescriptor,
    SkillPackageFormat, SkillPackageMetadata, SkillPackageReadiness, SkillPackageScanReport,
    SkillPackageScanVerdict, SkillPackageSourceKind, SkillReasonCode, SkillRecommendationPosture,
};
use zen_agent_ports::{
    ExtensionCatalogPort, SkillPackageCatalogSourceRevision, SkillPackageExportDescriptor,
    SkillPackageExportRequest,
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
    assert!(score.matched_description_terms >= 2);
    assert!(score.relevance_score >= 80);
}

#[test]
fn recommendation_text_matching_supports_ascii_phrase_name_and_blocks_short_tag_false_positives() {
    let name_hit = score_skill_recommendation_text(
        "please help me run git-commit cleanly",
        "git-commit",
        "Git Commit Helper",
        "vcs",
        &[],
        "Create structured git commits.",
    );
    assert!(name_hit.name_matched);
    assert!(name_hit.relevance_score >= 40);

    let false_positive = score_skill_recommendation_text(
        "explain good quick decision for the user",
        "unrelated-skill",
        "Unrelated Skill",
        "ops",
        &[
            "ai".to_owned(),
            "go".to_owned(),
            "ui".to_owned(),
            "ci".to_owned(),
        ],
        "A guide for the tool with an example.",
    );
    assert_eq!(false_positive.matched_tags, 0);
    assert_eq!(false_positive.matched_description_terms, 0);
    assert_eq!(false_positive.relevance_score, 0);
}

#[test]
fn evaluator_ranks_by_final_score_so_effectiveness_feedback_reorders_close_matches() {
    let make_entry = |name: &str, desc: &str, posture: SkillEffectivenessPosture| {
        build_skill_catalog_entry_snapshot(SkillCatalogEntrySnapshotInput {
            identity: SkillCatalogEntryIdentityInput {
                source_kind: SkillPackageSourceKind::Workspace,
                root_label: "workspace-skills".to_owned(),
                relative_package_path: Some(format!("skills/{name}")),
                stable_name: name.to_owned(),
            },
            display_name: "Helper".to_owned(),
            description: desc.to_owned(),
            category: "engineering".to_owned(),
            tags: vec!["rust".to_owned(), "review".to_owned()],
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
                feedback: Some(effectiveness_snapshot(posture)),
                posture: "healthy".to_owned(),
                usage_count: 10,
                success_count: 8,
                failure_count: 2,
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
            human_summary: "Review helper.".to_owned(),
        })
        .unwrap()
    };
    let healthy = make_entry(
        "skill.healthy-review",
        "General helper.",
        SkillEffectivenessPosture::Healthy,
    );
    let unhealthy = make_entry(
        "skill.unhealthy-review",
        "Review carefully.",
        SkillEffectivenessPosture::ConsiderDisable,
    );

    let projection = build_skill_catalog_projection(
        recommendation_scope(),
        vec![unhealthy, healthy],
        OffsetDateTime::UNIX_EPOCH,
    );
    let request = validated_request("rust review carefully", Vec::new(), 5);
    let snapshot = evaluate_skill_recommendations(&request, &projection);
    assert_eq!(
        snapshot.entries()[0].identity().stable_name(),
        "skill.healthy-review",
        "Healthy (+5) should outrank ConsiderDisable (-10) when relevance is close: {:?}",
        snapshot
            .entries()
            .iter()
            .map(|e| (
                e.identity().stable_name(),
                e.relevance_score(),
                e.final_score()
            ))
            .collect::<Vec<_>>()
    );
}
#[test]
fn effectiveness_adjustment_uses_exact_sample_and_ratio_boundaries() {
    assert_eq!(
        zen_agent_app::skill_effectiveness_adjustment(&effectiveness_snapshot(
            SkillEffectivenessPosture::InsufficientData
        )),
        0
    );
    assert_eq!(
        zen_agent_app::skill_effectiveness_adjustment(&effectiveness_snapshot(
            SkillEffectivenessPosture::Healthy
        )),
        5
    );
    assert_eq!(
        zen_agent_app::skill_effectiveness_adjustment(&effectiveness_snapshot(
            SkillEffectivenessPosture::NeedsReview
        )),
        -5
    );
    assert_eq!(
        zen_agent_app::skill_effectiveness_adjustment(&effectiveness_snapshot(
            SkillEffectivenessPosture::ConsiderDisable
        )),
        -10
    );
}

#[test]
fn effectiveness_adjustment_keeps_unknown_posture_neutral() {
    assert_eq!(
        zen_agent_app::skill_effectiveness_adjustment(&effectiveness_snapshot(
            SkillEffectivenessPosture::Unknown("skill.effectiveness.future".into())
        )),
        0
    );
}

#[test]
fn evaluator_keeps_missing_service_feedback_neutral() {
    let request = validated_request("rust review", Vec::new(), 5);
    let projection = build_skill_catalog_projection(
        recommendation_scope(),
        vec![recommendation_entry_without_service_feedback(
            "rust-review",
            10,
            10,
        )],
        OffsetDateTime::UNIX_EPOCH,
    );

    let snapshot = evaluate_skill_recommendations(&request, &projection);

    assert_eq!(snapshot.entries()[0].effectiveness_adjustment(), 0);
    assert_eq!(snapshot.entries()[0].final_score(), 70);
    assert!(snapshot.entries()[0].effectiveness().is_none());
}
fn effectiveness_snapshot(
    posture: SkillEffectivenessPosture,
) -> SkillEffectivenessFeedbackSnapshot {
    SkillEffectivenessFeedbackSnapshot::new(SkillEffectivenessSnapshotInput {
        stable_skill_name: "rust-review".into(),
        lifecycle_version_id: None,
        generated_at: OffsetDateTime::UNIX_EPOCH,
        recommended_count: 0,
        selected_count: 0,
        attached_count: 0,
        skipped_reason_histogram: Vec::new(),
        succeeded_outcome_count: 5,
        failed_outcome_count: 0,
        helpful_count: 0,
        unhelpful_count: 0,
        needs_review_count: 0,
        posture,
        reason_codes: Vec::new(),
        next_action: SkillActionReasonCode::GatherEffectivenessEvidence,
        latest_positive_evidence: Vec::new(),
        latest_negative_evidence: Vec::new(),
    })
    .unwrap()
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
            feedback: Some(effectiveness_snapshot(if usage_count < 5 {
                SkillEffectivenessPosture::InsufficientData
            } else if success_count.saturating_mul(100) >= usage_count.saturating_mul(80) {
                SkillEffectivenessPosture::Healthy
            } else {
                SkillEffectivenessPosture::NeedsReview
            })),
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
        package_version: None,
        manifest_sha256: None,
        stages: Vec::new(),
        exclusive_group: None,
        human_summary: format!("{display_name} is available."),
    })
    .unwrap()
}

fn recommendation_entry_without_service_feedback(
    stable_name: &str,
    usage_count: u32,
    success_count: u32,
) -> SkillCatalogEntrySnapshot {
    build_skill_catalog_entry_snapshot(SkillCatalogEntrySnapshotInput {
        identity: SkillCatalogEntryIdentityInput {
            source_kind: SkillPackageSourceKind::Workspace,
            root_label: "workspace-skills".to_owned(),
            relative_package_path: Some(format!("skills/{stable_name}")),
            stable_name: stable_name.to_owned(),
        },
        display_name: "Rust Review".to_owned(),
        description: "General purpose helper.".to_owned(),
        category: "engineering".to_owned(),
        tags: vec!["rust".to_owned(), "review".to_owned()],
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
            feedback: None,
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
        availability_input: SkillAvailabilityEvaluationInput::default(),
        shadowed_sources: vec![],
        package_version: None,
        manifest_sha256: None,
        stages: Vec::new(),
        exclusive_group: None,
        human_summary: "Rust Review is available.".to_owned(),
    })
    .unwrap()
}
#[tokio::test]
async fn application_recommendation_reads_catalog_and_preserves_generation() -> Result<()> {
    let catalog = RecommendationCountingSkillCatalog::with_packages(
        "rev-1",
        vec![recommendation_package(
            "skill.pdf-reader",
            "Read and summarize PDF documents.",
            "documents",
            vec!["pdf", "summarize"],
        )],
    );
    let app = RuntimeTestBuilder::sqlite()
        .build_app_with_chat_model_and_extension_catalog(
            zen_agent_adapters::StubChatModel,
            catalog.clone(),
        )
        .await?;

    let projection = app
        .extensions()
        .list_skill_catalog(ListSkillCatalogRequest { refresh: false })
        .await?;
    let snapshot = app
        .extensions()
        .recommend_skills(RecommendSkillsRequest {
            prompt_preview: "summarize this pdf".to_owned(),
            session_id: Some("opaque-session".to_owned()),
            active_skill_names: vec![],
            limit: 5,
        })
        .await?;

    assert_eq!(snapshot.catalog_generated_at(), projection.generated_at());
    assert_eq!(snapshot.catalog_scope(), &projection.scope().to_metadata());
    assert_eq!(
        snapshot.entries()[0].identity().stable_name(),
        "skill.pdf-reader"
    );
    assert_eq!(catalog.list_skill_packages_count(), 1);
    Ok(())
}

#[tokio::test]
async fn application_recommendation_preserves_m1_empty_no_match_and_unknown_active_semantics(
) -> Result<()> {
    let empty_catalog = RecommendationCountingSkillCatalog::with_packages("rev-empty", vec![]);
    let empty_app = RuntimeTestBuilder::sqlite()
        .build_app_with_chat_model_and_extension_catalog(
            zen_agent_adapters::StubChatModel,
            empty_catalog,
        )
        .await?;
    let empty = empty_app
        .extensions()
        .recommend_skills(recommendation_request("pdf"))
        .await?;
    assert!(empty.entries().is_empty());
    assert_eq!(
        empty.reason_codes(),
        &[SkillReasonCode::RecommendationCatalogEmpty]
    );

    let catalog = RecommendationCountingSkillCatalog::with_packages(
        "rev-1",
        vec![recommendation_package(
            "skill.pdf-reader",
            "Read and summarize PDF documents.",
            "documents",
            vec!["pdf", "summarize"],
        )],
    );
    let app = RuntimeTestBuilder::sqlite()
        .build_app_with_chat_model_and_extension_catalog(zen_agent_adapters::StubChatModel, catalog)
        .await?;

    let no_match = app
        .extensions()
        .recommend_skills(recommendation_request("unrelated-token"))
        .await?;
    assert!(no_match.entries().is_empty());
    assert!(no_match
        .reason_codes()
        .contains(&SkillReasonCode::RecommendationNoRelevantSkill));

    let unknown = app
        .extensions()
        .recommend_skills(RecommendSkillsRequest {
            prompt_preview: "pdf".to_owned(),
            session_id: None,
            active_skill_names: vec!["unknown-skill".to_owned()],
            limit: 5,
        })
        .await?;
    assert_eq!(unknown.unknown_active_skill_names(), &["unknown-skill"]);
    assert!(unknown
        .reason_codes()
        .contains(&SkillReasonCode::RecommendationUnknownActiveSkill));
    Ok(())
}

#[tokio::test]
async fn application_recommendation_validation_fails_before_catalog_scan() -> Result<()> {
    let catalog = RecommendationCountingSkillCatalog::with_packages(
        "rev-1",
        vec![recommendation_package(
            "skill.pdf-reader",
            "Read and summarize PDF documents.",
            "documents",
            vec!["pdf"],
        )],
    );
    let app = RuntimeTestBuilder::sqlite()
        .build_app_with_chat_model_and_extension_catalog(
            zen_agent_adapters::StubChatModel,
            catalog.clone(),
        )
        .await?;

    let error = app
        .extensions()
        .recommend_skills(recommendation_request("   "))
        .await
        .expect_err("blank prompt must fail validation");

    assert_eq!(
        error.downcast_ref::<SkillRecommendationValidationError>(),
        Some(&SkillRecommendationValidationError::EmptyPrompt)
    );
    assert_eq!(catalog.source_revision_count(), 0);
    assert_eq!(catalog.list_skill_packages_count(), 0);
    Ok(())
}

#[tokio::test]
async fn application_recommendation_reuses_cached_catalog_without_second_full_scan() -> Result<()> {
    let catalog = RecommendationCountingSkillCatalog::with_packages(
        "rev-1",
        vec![recommendation_package(
            "skill.pdf-reader",
            "Read and summarize PDF documents.",
            "documents",
            vec!["pdf"],
        )],
    );
    let app = RuntimeTestBuilder::sqlite()
        .build_app_with_chat_model_and_extension_catalog(
            zen_agent_adapters::StubChatModel,
            catalog.clone(),
        )
        .await?;

    app.extensions()
        .list_skill_catalog(ListSkillCatalogRequest { refresh: false })
        .await?;
    assert_eq!(catalog.list_skill_packages_count(), 1);

    app.extensions()
        .recommend_skills(recommendation_request("pdf"))
        .await?;

    assert_eq!(catalog.list_skill_packages_count(), 1);
    assert!(catalog.source_revision_count() >= 2);
    Ok(())
}

#[tokio::test]
async fn application_recommendation_propagates_catalog_failure() -> Result<()> {
    let catalog = RecommendationCountingSkillCatalog::with_packages("rev-1", vec![]);
    catalog.set_list_error("catalog fixture failure");
    let app = RuntimeTestBuilder::sqlite()
        .build_app_with_chat_model_and_extension_catalog(zen_agent_adapters::StubChatModel, catalog)
        .await?;

    let error = app
        .extensions()
        .recommend_skills(recommendation_request("pdf"))
        .await
        .expect_err("catalog failures must propagate");

    assert!(error.to_string().contains("catalog fixture failure"));
    Ok(())
}
fn recommendation_request(prompt_preview: &str) -> RecommendSkillsRequest {
    RecommendSkillsRequest {
        prompt_preview: prompt_preview.to_owned(),
        session_id: Some("opaque-session".to_owned()),
        active_skill_names: vec![],
        limit: 5,
    }
}

fn recommendation_package(
    name: &str,
    description: &str,
    category: &str,
    tags: Vec<&str>,
) -> SkillPackageDescriptor {
    SkillPackageDescriptor {
        metadata: SkillPackageMetadata {
            name: name.to_owned(),
            description: description.to_owned(),
            version: "1.0.0".to_owned(),
            category: category.to_owned(),
            tags: tags.into_iter().map(str::to_owned).collect(),
        },
        source: zen_agent_domain::SkillPackageSource {
            kind: SkillPackageSourceKind::Workspace,
            root_label: "workspace".to_owned(),
            relative_package_path: Some(format!("skills/{name}")),
            manifest_sha256: None,
        },
        format: SkillPackageFormat::DirectorySkillPackage,
        conditions: SkillPackageConditionSummary::default(),
        readiness: SkillPackageReadiness::default(),
        context_blocks: vec![SkillContextBlock::new(name, description)],
        linked_files: vec![],
        scan: SkillPackageScanReport {
            verdict: SkillPackageScanVerdict::Allow,
            reasons: vec![],
        },
        is_attachable: true,
        may_be_runtime_owner: false,
    }
}

#[derive(Debug, Clone)]
struct RecommendationCountingSkillCatalog {
    inner: Arc<RecommendationCountingSkillCatalogInner>,
}

#[derive(Debug)]
struct RecommendationCountingSkillCatalogInner {
    revision: RwLock<String>,
    list_error: RwLock<Option<String>>,
    packages: RwLock<Vec<SkillPackageDescriptor>>,
    list_skill_packages_count: AtomicUsize,
    source_revision_count: AtomicUsize,
}

impl RecommendationCountingSkillCatalog {
    fn with_packages(revision: &str, packages: Vec<SkillPackageDescriptor>) -> Self {
        Self {
            inner: Arc::new(RecommendationCountingSkillCatalogInner {
                revision: RwLock::new(revision.to_owned()),
                list_error: RwLock::new(None),
                packages: RwLock::new(packages),
                list_skill_packages_count: AtomicUsize::new(0),
                source_revision_count: AtomicUsize::new(0),
            }),
        }
    }

    fn set_list_error(&self, message: &str) {
        *self.inner.list_error.write().expect("list error lock") = Some(message.to_owned());
    }

    fn list_skill_packages_count(&self) -> usize {
        self.inner.list_skill_packages_count.load(Ordering::SeqCst)
    }

    fn source_revision_count(&self) -> usize {
        self.inner.source_revision_count.load(Ordering::SeqCst)
    }

    fn revision(&self) -> String {
        self.inner.revision.read().expect("revision lock").clone()
    }
}

#[async_trait]
impl ExtensionCatalogPort for RecommendationCountingSkillCatalog {
    async fn list_gateways(&self) -> Result<Vec<GatewayDescriptor>> {
        Ok(Vec::new())
    }

    async fn get_gateway(&self, _: &str) -> Result<Option<GatewayDescriptor>> {
        Ok(None)
    }

    async fn list_plugins(&self) -> Result<Vec<PluginDescriptor>> {
        Ok(Vec::new())
    }

    async fn list_skills(&self) -> Result<Vec<SkillDescriptor>> {
        Ok(Vec::new())
    }

    async fn get_skill(&self, _: &str) -> Result<Option<SkillDescriptor>> {
        Ok(None)
    }

    async fn list_skill_packages(&self) -> Result<Vec<SkillPackageDescriptor>> {
        self.inner
            .list_skill_packages_count
            .fetch_add(1, Ordering::SeqCst);
        if let Some(message) = self
            .inner
            .list_error
            .read()
            .expect("list error lock")
            .clone()
        {
            return Err(anyhow!(message));
        }
        Ok(self.inner.packages.read().expect("packages lock").clone())
    }

    async fn skill_package_catalog_source_revisions(
        &self,
    ) -> Result<Vec<SkillPackageCatalogSourceRevision>> {
        self.inner
            .source_revision_count
            .fetch_add(1, Ordering::SeqCst);
        Ok(vec![SkillPackageCatalogSourceRevision {
            source_kind: SkillPackageSourceKind::Workspace,
            root_label: "workspace".to_owned(),
            source_fingerprint: self.revision(),
        }])
    }

    async fn get_skill_package(&self, skill_name: &str) -> Result<Option<SkillPackageDescriptor>> {
        Ok(self
            .inner
            .packages
            .read()
            .expect("packages lock")
            .iter()
            .find(|package| package.metadata.name == skill_name)
            .cloned())
    }

    async fn list_skill_authoring_diagnostics(&self) -> Result<Vec<SkillAuthoringDiagnostics>> {
        Ok(Vec::new())
    }

    async fn view_skill_package_file(
        &self,
        _: &str,
        _: &str,
        _: u64,
    ) -> Result<Option<SkillPackageFileViewDescriptor>> {
        Ok(None)
    }

    async fn export_skill_package(
        &self,
        _: SkillPackageExportRequest,
    ) -> Result<SkillPackageExportDescriptor> {
        Err(anyhow!(
            "export is not supported by recommendation counting catalog"
        ))
    }
}

struct SemanticSkillFixture {
    fail: bool,
}

#[async_trait]
impl zen_agent_ports::SkillSemanticRetrieverPort for SemanticSkillFixture {
    async fn rank_skills(
        &self,
        workspace_id: &zen_agent_domain::WorkspaceId,
        query: &str,
        candidates: &[zen_agent_domain::SkillName],
    ) -> Result<Vec<(zen_agent_domain::SkillName, f32)>> {
        assert_eq!(workspace_id.0, "semantic-fixture");
        assert_eq!(query, "archive");
        assert_eq!(candidates.len(), 3);
        if self.fail {
            return Err(anyhow!("fixture unavailable"));
        }
        Ok([
            ("skill.bundle", 1.0),
            ("skill.unsafe", 9.0),
            ("skill.packaging", f32::NAN),
            ("skill.outside-workspace", 1.0),
        ]
        .into_iter()
        .map(|(name, score)| (zen_agent_domain::SkillName::parse(name).unwrap(), score))
        .collect())
    }
}

async fn recommend_with_semantic_fixture(
    retriever: Option<SemanticSkillFixture>,
) -> Result<zen_agent_app::SkillRecommendationSnapshot> {
    let root = tempfile::tempdir()?;
    let mut blocked = recommendation_package("skill.unsafe", "Compress files", "files", vec![]);
    blocked.scan.verdict = SkillPackageScanVerdict::Block;
    blocked.is_attachable = false;
    let catalog = RecommendationCountingSkillCatalog::with_packages(
        "semantic-revision",
        vec![
            recommendation_package("skill.packaging", "Keep an archive", "files", vec![]),
            recommendation_package("skill.bundle", "Compress files", "files", vec![]),
            blocked,
        ],
    );
    let mut builder = zen_agent_app::RuntimeBuilder::sqlite_defaults()
        .with_database_url(format!(
            "sqlite://{}",
            root.path().join("state.sqlite3").display()
        ))
        .with_workspace_root(root.path().to_owned());
    if let Some(retriever) = retriever {
        builder = builder.with_skill_semantic_retriever(Arc::new(retriever));
    }
    let app = builder
        .build_with_chat_model_and_extension_catalog(zen_agent_adapters::StubChatModel, catalog)
        .await?;
    app.extensions()
        .recommend_skills_for_workspace(
            &zen_agent_domain::WorkspaceId("semantic-fixture".into()),
            RecommendSkillsRequest {
                prompt_preview: "archive".into(),
                session_id: None,
                active_skill_names: vec![],
                limit: 5,
            },
        )
        .await
}

#[tokio::test]
async fn semantic_skill_retrieval_ranks_synonyms_without_bypassing_posture() -> Result<()> {
    let snapshot =
        recommend_with_semantic_fixture(Some(SemanticSkillFixture { fail: false })).await?;
    let entries = snapshot.entries();
    assert_eq!(entries.len(), 3);
    assert_eq!(entries[0].identity().stable_name(), "skill.bundle");
    assert_eq!(entries[0].relevance_score(), 35);
    assert!(entries[0]
        .reason_codes()
        .iter()
        .any(|reason| { reason.as_str() == "skill.recommendation.semantic_matched" }));
    assert_eq!(entries[2].identity().stable_name(), "skill.unsafe");
    assert_eq!(entries[2].posture(), &SkillRecommendationPosture::Blocked);
    Ok(())
}

#[tokio::test]
async fn unavailable_semantic_skill_retrieval_preserves_lexical_ranking() -> Result<()> {
    let baseline = recommend_with_semantic_fixture(None).await?;
    let fallback =
        recommend_with_semantic_fixture(Some(SemanticSkillFixture { fail: true })).await?;
    assert_eq!(fallback.entries(), baseline.entries());
    assert_eq!(
        fallback.entries()[0].identity().stable_name(),
        "skill.packaging"
    );
    Ok(())
}
