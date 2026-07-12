use time::OffsetDateTime;
use zen_agent_app::{
    build_skill_catalog_entry_snapshot, build_skill_catalog_projection,
    evaluate_skill_recommendations, focused_plan_from_catalog, recommended_plan_from_snapshot,
    validate_preview_skill_daily_plan_request, validate_recommend_skills_request,
    PreviewSkillDailyPlanRequest, RecommendSkillsRequest, SkillCatalogDiagnosticsSummaryInput,
    SkillCatalogEffectivenessSummaryInput, SkillCatalogEntryIdentityInput,
    SkillCatalogEntrySnapshot, SkillCatalogEntrySnapshotInput, SkillCatalogLifecycleSummaryInput,
    SkillCatalogProjection, SkillCatalogReadinessSummaryInput, SkillCatalogScopeSnapshot,
    SkillDailyPlanError,
};
use zen_agent_domain::{
    SkillActionReasonCode, SkillAvailability, SkillAvailabilityEvaluationInput, SkillPackageFormat,
    SkillPackageScanVerdict, SkillPackageSourceKind, SkillReasonCode,
};

#[test]
fn adapter_focus_projects_exact_catalog_truth() {
    let request = validated_focus_request("skill.pdf");
    let catalog = catalog_fixture(vec![catalog_entry(
        "skill.pdf",
        "PDF",
        SkillAvailabilityEvaluationInput::default(),
    )]);

    let plan = focused_plan_from_catalog(&request, &catalog, timestamp(20)).unwrap();

    assert_eq!(plan.catalog_generated_at(), catalog.generated_at());
    assert_eq!(plan.generated_at(), timestamp(20));
    assert_eq!(plan.items().len(), 1);
    assert_eq!(plan.items()[0].stable_name(), "skill.pdf");
    assert_eq!(plan.items()[0].availability(), &SkillAvailability::Ready);
    assert_eq!(
        plan.items()[0].next_action(),
        &SkillActionReasonCode::UseActiveVersion
    );
    assert_eq!(
        plan.items()[0].reason_codes(),
        &[SkillReasonCode::ActiveVersionReady]
    );
}

#[test]
fn adapter_focus_returns_typed_not_found() {
    let error = focused_plan_from_catalog(
        &validated_focus_request("skill.missing"),
        &catalog_fixture(vec![]),
        timestamp(20),
    )
    .unwrap_err();

    assert_eq!(
        error,
        SkillDailyPlanError::SkillNotFound {
            stable_name: "skill.missing".into()
        }
    );
}

#[test]
fn adapter_recommendation_preserves_order_scores_and_unknown_names() {
    let request = validated_recommendation_request();
    let recommendation_request = validate_recommend_skills_request(RecommendSkillsRequest {
        prompt_preview: "pdf".into(),
        session_id: None,
        active_skill_names: vec!["skill.unknown".into()],
        limit: 5,
    })
    .unwrap();
    let catalog = catalog_fixture(vec![
        catalog_entry(
            "skill.z",
            "PDF Z",
            SkillAvailabilityEvaluationInput::default(),
        ),
        catalog_entry(
            "skill.a",
            "PDF A",
            SkillAvailabilityEvaluationInput::default(),
        ),
    ]);
    let recommendation = evaluate_skill_recommendations(&recommendation_request, &catalog);

    let plan = recommended_plan_from_snapshot(&request, &recommendation, timestamp(30)).unwrap();

    assert_eq!(
        plan.items()
            .iter()
            .map(|item| item.stable_name())
            .collect::<Vec<_>>(),
        recommendation
            .entries()
            .iter()
            .map(|entry| entry.identity().stable_name())
            .collect::<Vec<_>>()
    );
    assert_eq!(
        plan.items()
            .iter()
            .map(|item| item.recommendation_score())
            .collect::<Vec<_>>(),
        recommendation
            .entries()
            .iter()
            .map(|entry| Some(entry.final_score()))
            .collect::<Vec<_>>()
    );
    assert_eq!(
        plan.unknown_active_skill_names(),
        recommendation.unknown_active_skill_names()
    );
}

fn validated_focus_request(
    stable_name: &str,
) -> zen_agent_app::ValidatedPreviewSkillDailyPlanRequest {
    validate_preview_skill_daily_plan_request(PreviewSkillDailyPlanRequest {
        workspace_id: "workspace".into(),
        focus_skill_name: Some(stable_name.into()),
        prompt_preview: None,
        active_skill_names: vec!["skill.active".into()],
        limit: 5,
    })
    .unwrap()
}

fn validated_recommendation_request() -> zen_agent_app::ValidatedPreviewSkillDailyPlanRequest {
    validate_preview_skill_daily_plan_request(PreviewSkillDailyPlanRequest {
        workspace_id: "workspace".into(),
        focus_skill_name: None,
        prompt_preview: Some("pdf".into()),
        active_skill_names: vec!["skill.active".into()],
        limit: 5,
    })
    .unwrap()
}

fn catalog_fixture(entries: Vec<SkillCatalogEntrySnapshot>) -> SkillCatalogProjection {
    build_skill_catalog_projection(
        SkillCatalogScopeSnapshot::new("workspace", vec![], "ready"),
        entries,
        timestamp(10),
    )
}

fn catalog_entry(
    stable_name: &str,
    display_name: &str,
    availability_input: SkillAvailabilityEvaluationInput,
) -> SkillCatalogEntrySnapshot {
    build_skill_catalog_entry_snapshot(SkillCatalogEntrySnapshotInput {
        identity: SkillCatalogEntryIdentityInput {
            source_kind: SkillPackageSourceKind::Workspace,
            root_label: "workspace-skills".to_owned(),
            relative_package_path: Some(format!("skills/{stable_name}")),
            stable_name: stable_name.to_owned(),
        },
        display_name: display_name.to_owned(),
        description: "PDF helper for daily planning.".to_owned(),
        category: "documents".to_owned(),
        tags: vec!["pdf".to_owned()],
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
            usage_count: 0,
            success_count: 0,
            failure_count: 0,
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
        human_summary: format!("{display_name} is ready."),
    })
    .unwrap()
}

fn timestamp(seconds: i64) -> OffsetDateTime {
    OffsetDateTime::from_unix_timestamp(seconds).unwrap()
}
