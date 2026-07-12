use zen_agent_app::{
    build_focused_skill_daily_plan, build_recommended_skill_daily_plan,
    project_skill_daily_action_item, validate_preview_skill_daily_plan_request,
    PreviewSkillDailyPlanRequest, SkillDailyActionItemInput, SkillDailyPlanValidationError,
    ValidatedSkillDailyPlanIntent,
};
use zen_agent_domain::{
    SkillActionReasonCode, SkillAvailability, SkillDailyPlanMode, SkillReasonCode,
    SkillRecommendationPosture,
};
#[test]
fn daily_plan_mode_codes_are_stable_and_unknown_compatible() {
    assert_eq!(SkillDailyPlanMode::Focus.as_str(), "skill.daily_plan.focus");
    assert_eq!(
        SkillDailyPlanMode::Recommendation.as_str(),
        "skill.daily_plan.recommendation"
    );
    let unknown: SkillDailyPlanMode = serde_json::from_str("\"skill.daily_plan.future\"").unwrap();
    assert_eq!(unknown.as_str(), "skill.daily_plan.future");
}

#[test]
fn daily_plan_validation_accepts_exactly_one_mode_and_normalizes_inputs() {
    let focus = validate_preview_skill_daily_plan_request(PreviewSkillDailyPlanRequest {
        workspace_id: " Workspace.Main ".into(),
        focus_skill_name: Some(" Skill.Demo ".into()),
        prompt_preview: None,
        active_skill_names: vec!["Skill.B".into(), "skill.a".into(), "skill.b".into()],
        limit: 0,
    })
    .unwrap();
    assert_eq!(focus.workspace_id(), "workspace.main");
    assert_eq!(focus.active_skill_names(), ["skill.a", "skill.b"]);
    assert_eq!(focus.limit(), 5);
    assert!(
        matches!(focus.intent(), ValidatedSkillDailyPlanIntent::Focus { skill_name }
        if skill_name == "skill.demo")
    );

    let recommend = validate_preview_skill_daily_plan_request(PreviewSkillDailyPlanRequest {
        workspace_id: "workspace".into(),
        focus_skill_name: None,
        prompt_preview: Some("  review this PDF  ".into()),
        active_skill_names: vec![],
        limit: 3,
    })
    .unwrap();
    assert!(
        matches!(recommend.intent(), ValidatedSkillDailyPlanIntent::Recommendation { prompt_preview }
        if prompt_preview == "review this PDF")
    );
}

#[test]
fn daily_plan_validation_rejects_ambiguous_unbounded_and_invalid_inputs() {
    let valid = || PreviewSkillDailyPlanRequest {
        workspace_id: "workspace".into(),
        focus_skill_name: Some("skill.demo".into()),
        prompt_preview: None,
        active_skill_names: vec![],
        limit: 5,
    };

    let mut both = valid();
    both.prompt_preview = Some("review".into());
    assert_eq!(
        validate_preview_skill_daily_plan_request(both),
        Err(SkillDailyPlanValidationError::AmbiguousMode)
    );

    let mut neither = valid();
    neither.focus_skill_name = None;
    assert_eq!(
        validate_preview_skill_daily_plan_request(neither),
        Err(SkillDailyPlanValidationError::MissingMode)
    );

    let mut invalid_workspace = valid();
    invalid_workspace.workspace_id = "workspace/main".into();
    assert_eq!(
        validate_preview_skill_daily_plan_request(invalid_workspace),
        Err(SkillDailyPlanValidationError::InvalidWorkspace)
    );

    let mut invalid_focus = valid();
    invalid_focus.focus_skill_name = Some("skill demo".into());
    assert_eq!(
        validate_preview_skill_daily_plan_request(invalid_focus),
        Err(SkillDailyPlanValidationError::InvalidFocusSkillName)
    );

    let empty_prompt = PreviewSkillDailyPlanRequest {
        workspace_id: "workspace".into(),
        focus_skill_name: None,
        prompt_preview: Some("   ".into()),
        active_skill_names: vec![],
        limit: 5,
    };
    assert_eq!(
        validate_preview_skill_daily_plan_request(empty_prompt),
        Err(SkillDailyPlanValidationError::EmptyPrompt)
    );

    let oversized_prompt = PreviewSkillDailyPlanRequest {
        workspace_id: "workspace".into(),
        focus_skill_name: None,
        prompt_preview: Some("界".repeat(1366)),
        active_skill_names: vec![],
        limit: 5,
    };
    assert_eq!(
        validate_preview_skill_daily_plan_request(oversized_prompt),
        Err(SkillDailyPlanValidationError::PromptTooLarge {
            actual_bytes: 4098,
            maximum_bytes: 4096,
        })
    );

    let mut too_many_active = valid();
    too_many_active.active_skill_names = (0..65).map(|index| format!("skill-{index:02}")).collect();
    assert_eq!(
        validate_preview_skill_daily_plan_request(too_many_active),
        Err(SkillDailyPlanValidationError::TooManyActiveSkillNames {
            actual: 65,
            maximum: 64,
        })
    );

    let mut invalid_active = valid();
    invalid_active.active_skill_names = vec!["skill demo".into()];
    assert_eq!(
        validate_preview_skill_daily_plan_request(invalid_active),
        Err(SkillDailyPlanValidationError::InvalidActiveSkillName)
    );

    let mut invalid_limit = valid();
    invalid_limit.limit = 21;
    assert_eq!(
        validate_preview_skill_daily_plan_request(invalid_limit),
        Err(SkillDailyPlanValidationError::InvalidLimit {
            actual: 21,
            minimum: 1,
            maximum: 20,
        })
    );
}
#[test]
fn daily_action_projection_uses_allowlisted_hints_and_confirmation_posture() {
    let use_item = project_skill_daily_action_item(SkillDailyActionItemInput {
        stable_name: "skill.demo".into(),
        display_name: "Demo".into(),
        availability: SkillAvailability::Ready,
        recommendation_posture: Some(SkillRecommendationPosture::Recommended),
        recommendation_score: Some(42),
        reason_codes: vec![SkillReasonCode::RecommendationTagMatched],
        next_action: SkillActionReasonCode::UseRecommendedSkill,
        human_summary: "Demo matches the task.".into(),
    })
    .unwrap();
    assert_eq!(use_item.command_hint(), Some("/skill skill.demo"));
    assert!(use_item.requires_confirmation());
    assert!(use_item.is_directly_usable());

    let enable = action_input(SkillActionReasonCode::EnablePackage);
    let enable = project_skill_daily_action_item(enable).unwrap();
    assert_eq!(
        enable.command_hint(),
        Some("zen skill-packages enable skill.demo")
    );
    assert!(enable.requires_confirmation());
    assert!(!enable.is_directly_usable());
}

#[test]
fn daily_action_projection_never_invents_identifiers_or_mutation_chains() {
    for action in [
        SkillActionReasonCode::ReviewLifecycle,
        SkillActionReasonCode::CreateSkillPackage,
        SkillActionReasonCode::Unknown("future.action".into()),
    ] {
        let item = project_skill_daily_action_item(action_input(action)).unwrap();
        if let Some(hint) = item.command_hint() {
            let hint = hint.to_ascii_lowercase();
            for forbidden in [
                "candidate",
                "registry-entry",
                "version",
                "&&",
                ";",
                "import",
                "activate",
                "rollback",
            ] {
                assert!(
                    !hint.contains(forbidden),
                    "hint contained {forbidden}: {hint}"
                );
            }
        }
    }
}

#[test]
fn effectiveness_actions_remain_read_only_in_daily_plan_projection() {
    for action in [
        SkillActionReasonCode::GatherEffectivenessEvidence,
        SkillActionReasonCode::ReviewSkillEffectiveness,
        SkillActionReasonCode::ConsiderDisableSkill,
        SkillActionReasonCode::ContinueUsingSkill,
    ] {
        let item = project_skill_daily_action_item(action_input(action)).unwrap();
        assert_eq!(item.command_hint(), None);
        assert!(!item.requires_confirmation());
        assert!(!item.is_directly_usable());
    }
}

fn action_input(next_action: SkillActionReasonCode) -> SkillDailyActionItemInput {
    SkillDailyActionItemInput {
        stable_name: "skill.demo".into(),
        display_name: "Demo".into(),
        availability: SkillAvailability::Ready,
        recommendation_posture: Some(SkillRecommendationPosture::Recommended),
        recommendation_score: Some(10),
        reason_codes: vec![SkillReasonCode::RecommendationTagMatched],
        next_action,
        human_summary: "Demo matches the task.".into(),
    }
}
#[test]
fn focused_daily_plan_preserves_catalog_item_and_active_names() {
    let request = validated_focus_request();
    let item =
        project_skill_daily_action_item(action_input(SkillActionReasonCode::InspectDiagnostics))
            .unwrap();
    let catalog_time = time::OffsetDateTime::from_unix_timestamp(1_725_000_000).unwrap();
    let generated_at = time::OffsetDateTime::from_unix_timestamp(1_725_000_001).unwrap();
    let plan = build_focused_skill_daily_plan(
        &request,
        catalog_time,
        generated_at,
        item.clone(),
        "Inspect diagnostics before use.".into(),
    )
    .unwrap();
    assert_eq!(plan.mode(), &SkillDailyPlanMode::Focus);
    assert_eq!(plan.catalog_generated_at(), catalog_time);
    assert_eq!(plan.generated_at(), generated_at);
    assert_eq!(plan.active_skill_names(), ["skill.a", "skill.b"]);
    assert_eq!(plan.items(), [item]);
    assert!(plan.unknown_active_skill_names().is_empty());
    assert_eq!(
        plan.next_action(),
        Some(&SkillActionReasonCode::InspectDiagnostics)
    );
}

#[test]
fn focused_daily_plan_rejects_recommendation_intent() {
    let request = validate_preview_skill_daily_plan_request(PreviewSkillDailyPlanRequest {
        workspace_id: "workspace".into(),
        focus_skill_name: None,
        prompt_preview: Some("review this PDF".into()),
        active_skill_names: vec![],
        limit: 5,
    })
    .unwrap();
    let item = project_skill_daily_action_item(action_input(SkillActionReasonCode::InspectPackage))
        .unwrap();

    let result = build_focused_skill_daily_plan(
        &request,
        time::OffsetDateTime::UNIX_EPOCH,
        time::OffsetDateTime::UNIX_EPOCH,
        item,
        "Inspect package.".into(),
    );

    assert!(result.is_err());
}

fn validated_focus_request() -> zen_agent_app::ValidatedPreviewSkillDailyPlanRequest {
    validate_preview_skill_daily_plan_request(PreviewSkillDailyPlanRequest {
        workspace_id: "workspace".into(),
        focus_skill_name: Some("skill.demo".into()),
        prompt_preview: None,
        active_skill_names: vec!["skill.b".into(), "skill.a".into()],
        limit: 5,
    })
    .unwrap()
}
#[test]
fn recommended_daily_plan_preserves_scores_order_and_unknown_active_names() {
    let request = validated_recommendation_request();
    let first = projected_recommendation("skill.z", 11);
    let second = projected_recommendation("skill.a", 99);
    let plan = build_recommended_skill_daily_plan(
        &request,
        timestamp(10),
        timestamp(11),
        vec![first.clone(), second.clone()],
        vec!["skill.unknown".into()],
        Some(SkillActionReasonCode::UseRecommendedSkill),
        "Two recommendations.".into(),
    )
    .unwrap();
    assert_eq!(plan.mode(), &SkillDailyPlanMode::Recommendation);
    assert_eq!(plan.items(), [first, second]);
    assert_eq!(plan.items()[0].recommendation_score(), Some(11));
    assert_eq!(plan.items()[1].recommendation_score(), Some(99));
    assert_eq!(plan.unknown_active_skill_names(), ["skill.unknown"]);
}

#[test]
fn recommended_daily_plan_rejects_focus_intent_and_more_than_twenty_items() {
    let focus = validated_focus_request();
    let item = projected_recommendation("skill.demo", 1);
    let focus_result = build_recommended_skill_daily_plan(
        &focus,
        timestamp(10),
        timestamp(11),
        vec![item.clone()],
        vec![],
        Some(SkillActionReasonCode::UseRecommendedSkill),
        "One recommendation.".into(),
    );
    assert!(focus_result.is_err());

    let recommendation = validated_recommendation_request();
    let too_many = (0..21)
        .map(|index| projected_recommendation(&format!("skill.{index:02}"), index))
        .collect();
    let too_many_result = build_recommended_skill_daily_plan(
        &recommendation,
        timestamp(10),
        timestamp(11),
        too_many,
        vec![],
        Some(SkillActionReasonCode::UseRecommendedSkill),
        "Too many recommendations.".into(),
    );
    assert!(too_many_result.is_err());
}

fn validated_recommendation_request() -> zen_agent_app::ValidatedPreviewSkillDailyPlanRequest {
    validate_preview_skill_daily_plan_request(PreviewSkillDailyPlanRequest {
        workspace_id: "workspace".into(),
        focus_skill_name: None,
        prompt_preview: Some("review this PDF".into()),
        active_skill_names: vec!["skill.active".into()],
        limit: 5,
    })
    .unwrap()
}

fn projected_recommendation(stable_name: &str, score: u32) -> zen_agent_app::SkillDailyActionItem {
    project_skill_daily_action_item(SkillDailyActionItemInput {
        stable_name: stable_name.into(),
        display_name: "Demo".into(),
        availability: SkillAvailability::Ready,
        recommendation_posture: Some(SkillRecommendationPosture::Recommended),
        recommendation_score: Some(score),
        reason_codes: vec![SkillReasonCode::RecommendationTagMatched],
        next_action: SkillActionReasonCode::UseRecommendedSkill,
        human_summary: "Demo matches the task.".into(),
    })
    .unwrap()
}

fn timestamp(seconds: i64) -> time::OffsetDateTime {
    time::OffsetDateTime::from_unix_timestamp(seconds).unwrap()
}
#[test]
fn daily_plan_snapshot_bounds_utf8_and_rejects_sensitive_text() {
    let long = "界".repeat(300);
    let item = project_skill_daily_action_item(SkillDailyActionItemInput {
        human_summary: long,
        ..action_input(SkillActionReasonCode::InspectPackage)
    })
    .unwrap();
    assert!(item.human_summary().len() <= 512);
    assert!(std::str::from_utf8(item.human_summary().as_bytes()).is_ok());

    for unsafe_text in [
        "api_key=secret",
        "Bearer secret.token",
        "C:\\Users\\name\\skill",
        "see(C:\\Users\\name\\skill)",
        "/home/name/skill",
        "path=/home/name/skill",
        "file:///home/name/skill",
    ] {
        let result = project_skill_daily_action_item(SkillDailyActionItemInput {
            human_summary: unsafe_text.into(),
            ..action_input(SkillActionReasonCode::InspectPackage)
        });
        assert!(result.is_err(), "accepted unsafe summary: {unsafe_text}");
    }
}

#[test]
fn daily_plan_snapshot_rejects_unsafe_display_unknown_codes_hints_and_plan_summaries() {
    let unsafe_display = project_skill_daily_action_item(SkillDailyActionItemInput {
        display_name: "C:\\Users\\name\\skill".into(),
        ..action_input(SkillActionReasonCode::InspectPackage)
    });
    assert!(unsafe_display.is_err());

    let unsafe_reason = project_skill_daily_action_item(SkillDailyActionItemInput {
        reason_codes: vec![SkillReasonCode::Unknown("future reason".into())],
        ..action_input(SkillActionReasonCode::InspectPackage)
    });
    assert!(unsafe_reason.is_err());

    let unsafe_action = project_skill_daily_action_item(SkillDailyActionItemInput {
        next_action: SkillActionReasonCode::Unknown("future action".into()),
        ..action_input(SkillActionReasonCode::InspectPackage)
    });
    assert!(unsafe_action.is_err());

    let long_name = format!("skill.{}", "a".repeat(260));
    let long_hint = project_skill_daily_action_item(SkillDailyActionItemInput {
        stable_name: long_name,
        next_action: SkillActionReasonCode::DryRunSkillPackage,
        ..action_input(SkillActionReasonCode::InspectPackage)
    });
    assert!(long_hint.is_err());

    let item = project_skill_daily_action_item(action_input(SkillActionReasonCode::InspectPackage))
        .unwrap();
    let unsafe_plan = build_focused_skill_daily_plan(
        &validated_focus_request(),
        timestamp(10),
        timestamp(11),
        item,
        "secret=do-not-leak".into(),
    );
    assert!(unsafe_plan.is_err());

    let recommendation = validated_recommendation_request();
    let too_many = (0..21)
        .map(|index| projected_recommendation(&format!("skill.{index:02}"), index))
        .collect();
    let too_many_result = build_recommended_skill_daily_plan(
        &recommendation,
        timestamp(10),
        timestamp(11),
        too_many,
        vec![],
        Some(SkillActionReasonCode::UseRecommendedSkill),
        "Too many recommendations.".into(),
    );
    assert!(too_many_result.is_err());
}

#[test]
fn recommended_daily_plan_rejects_unsafe_top_level_next_action() {
    let result = build_recommended_skill_daily_plan(
        &validated_recommendation_request(),
        timestamp(10),
        timestamp(11),
        vec![projected_recommendation("skill.demo", 1)],
        vec![],
        Some(SkillActionReasonCode::Unknown("future action".into())),
        "One recommendation.".into(),
    );

    assert_eq!(result.unwrap_err().field, "next_action");
}

#[test]
fn recommended_daily_plan_bounds_unknown_active_skill_names() {
    let too_many_unknown_active = (0..65)
        .map(|index| format!("skill.unknown-{index:02}"))
        .collect();
    let result = build_recommended_skill_daily_plan(
        &validated_recommendation_request(),
        timestamp(10),
        timestamp(11),
        vec![projected_recommendation("skill.demo", 1)],
        too_many_unknown_active,
        Some(SkillActionReasonCode::UseRecommendedSkill),
        "One recommendation.".into(),
    );

    assert_eq!(result.unwrap_err().field, "unknown_active_skill_names");
}
