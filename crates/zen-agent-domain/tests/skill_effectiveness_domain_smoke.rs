use zen_agent_domain::{
    validate_skill_feedback_signal, RecordSkillFeedbackSignalRequest, SkillActionReasonCode,
    SkillEffectivenessContractError, SkillEffectivenessFeedbackSnapshot, SkillEffectivenessPosture,
    SkillEffectivenessSnapshotInput, SkillFeedbackEvidence, SkillFeedbackReasonCount,
    SkillFeedbackSignalKind, SkillReasonCode,
};

fn feedback_request(signal_kind: SkillFeedbackSignalKind) -> RecordSkillFeedbackSignalRequest {
    RecordSkillFeedbackSignalRequest {
        workspace_id: " Workspace.Main ".to_owned(),
        stable_skill_name: " Skill.Rust-Review ".to_owned(),
        lifecycle_version_id: Some("version-1".to_owned()),
        session_id: Some("session-1".to_owned()),
        task_id: Some("task-1".to_owned()),
        signal_kind,
        reason_code: None,
        occurred_at: "2026-07-12T08:00:00Z".to_owned(),
        idempotency_key: "feedback:session-1:skill.rust-review:1".to_owned(),
    }
}

#[test]
fn effectiveness_signal_and_posture_codes_are_stable_and_unknown_compatible() {
    let cases = [
        (
            SkillFeedbackSignalKind::Recommended,
            "skill.feedback.recommended",
        ),
        (SkillFeedbackSignalKind::Selected, "skill.feedback.selected"),
        (SkillFeedbackSignalKind::Attached, "skill.feedback.attached"),
        (SkillFeedbackSignalKind::Skipped, "skill.feedback.skipped"),
        (
            SkillFeedbackSignalKind::TaskSucceeded,
            "skill.feedback.task_succeeded",
        ),
        (
            SkillFeedbackSignalKind::TaskFailed,
            "skill.feedback.task_failed",
        ),
        (
            SkillFeedbackSignalKind::OperatorHelpful,
            "skill.feedback.operator_helpful",
        ),
        (
            SkillFeedbackSignalKind::OperatorUnhelpful,
            "skill.feedback.operator_unhelpful",
        ),
        (
            SkillFeedbackSignalKind::OperatorNeedsReview,
            "skill.feedback.operator_needs_review",
        ),
    ];
    for (value, expected) in cases {
        assert_eq!(value.as_str(), expected);
        assert_eq!(
            serde_json::to_string(&value).unwrap(),
            format!("\"{expected}\"")
        );
    }

    assert_eq!(
        SkillEffectivenessPosture::InsufficientData.as_str(),
        "skill.effectiveness.insufficient_data"
    );
    assert_eq!(
        SkillEffectivenessPosture::Healthy.as_str(),
        "skill.effectiveness.healthy"
    );
    assert_eq!(
        SkillEffectivenessPosture::NeedsReview.as_str(),
        "skill.effectiveness.needs_review"
    );
    assert_eq!(
        SkillEffectivenessPosture::ConsiderDisable.as_str(),
        "skill.effectiveness.consider_disable"
    );

    let signal: SkillFeedbackSignalKind =
        serde_json::from_str("\"skill.feedback.future\"").unwrap();
    let posture: SkillEffectivenessPosture =
        serde_json::from_str("\"skill.effectiveness.future\"").unwrap();
    assert_eq!(signal.as_str(), "skill.feedback.future");
    assert_eq!(posture.as_str(), "skill.effectiveness.future");
    assert_eq!(
        serde_json::to_string(&posture).unwrap(),
        "\"skill.effectiveness.future\""
    );
}

#[test]
fn effectiveness_reason_and_action_codes_are_centralized() {
    assert_eq!(
        SkillReasonCode::EffectivenessHealthy.as_str(),
        "skill.effectiveness.healthy"
    );
    assert_eq!(
        SkillReasonCode::EffectivenessNegativeRatioHigh.as_str(),
        "skill.effectiveness.negative_ratio_high"
    );
    assert_eq!(
        SkillReasonCode::EffectivenessOperatorNeedsReview.as_str(),
        "skill.effectiveness.operator_needs_review"
    );
    assert_eq!(
        SkillActionReasonCode::GatherEffectivenessEvidence.as_str(),
        "skill.effectiveness.gather_evidence"
    );
    assert_eq!(
        SkillActionReasonCode::ReviewSkillEffectiveness.as_str(),
        "skill.effectiveness.review"
    );
    assert_eq!(
        SkillActionReasonCode::ConsiderDisableSkill.as_str(),
        "skill.effectiveness.consider_disable"
    );
    assert_eq!(
        SkillActionReasonCode::ContinueUsingSkill.as_str(),
        "skill.effectiveness.continue_using"
    );
}

#[test]
fn feedback_request_normalizes_bounded_identifiers() {
    let validated =
        validate_skill_feedback_signal(feedback_request(SkillFeedbackSignalKind::OperatorHelpful))
            .unwrap();
    assert_eq!(validated.workspace_id(), "workspace.main");
    assert_eq!(validated.stable_skill_name(), "skill.rust-review");
    assert_eq!(validated.lifecycle_version_id(), Some("version-1"));
    assert_eq!(validated.session_id(), Some("session-1"));
    assert_eq!(validated.task_id(), Some("task-1"));
    assert_eq!(
        validated.signal_kind(),
        &SkillFeedbackSignalKind::OperatorHelpful
    );
    assert_eq!(
        validated.idempotency_key(),
        "feedback:session-1:skill.rust-review:1"
    );
}

#[test]
fn feedback_request_rejects_invalid_identifiers_and_time() {
    let mut request = feedback_request(SkillFeedbackSignalKind::Selected);
    request.workspace_id = "bad workspace".to_owned();
    assert_eq!(
        validate_skill_feedback_signal(request),
        Err(SkillEffectivenessContractError::InvalidWorkspaceId)
    );

    let mut request = feedback_request(SkillFeedbackSignalKind::Selected);
    request.occurred_at = "yesterday".to_owned();
    assert_eq!(
        validate_skill_feedback_signal(request),
        Err(SkillEffectivenessContractError::InvalidOccurredAt)
    );
}

#[test]
fn skipped_signal_requires_a_typed_reason() {
    assert_eq!(
        validate_skill_feedback_signal(feedback_request(SkillFeedbackSignalKind::Skipped)),
        Err(SkillEffectivenessContractError::MissingSkipReason),
    );
    let mut request = feedback_request(SkillFeedbackSignalKind::Skipped);
    request.reason_code = Some(SkillReasonCode::SetupRequired);
    assert!(validate_skill_feedback_signal(request).is_ok());
}

#[test]
fn unknown_signal_is_read_compatible_but_not_writable() {
    assert_eq!(
        validate_skill_feedback_signal(feedback_request(SkillFeedbackSignalKind::Unknown(
            "skill.feedback.future".to_owned()
        ),)),
        Err(SkillEffectivenessContractError::UnknownSignalKind),
    );
}

fn snapshot_input() -> SkillEffectivenessSnapshotInput {
    SkillEffectivenessSnapshotInput {
        stable_skill_name: "skill.rust-review".to_owned(),
        lifecycle_version_id: Some("version-1".to_owned()),
        generated_at: time::OffsetDateTime::UNIX_EPOCH,
        recommended_count: 8,
        selected_count: 7,
        attached_count: 6,
        skipped_reason_histogram: vec![SkillFeedbackReasonCount {
            reason_code: SkillReasonCode::SetupRequired,
            count: 1,
        }],
        succeeded_outcome_count: 2,
        failed_outcome_count: 1,
        helpful_count: 1,
        unhelpful_count: 1,
        needs_review_count: 1,
        posture: SkillEffectivenessPosture::NeedsReview,
        reason_codes: vec![SkillReasonCode::EffectivenessNeedsReview],
        next_action: SkillActionReasonCode::ReviewSkillEffectiveness,
        latest_positive_evidence: vec![],
        latest_negative_evidence: vec![],
    }
}

#[test]
fn snapshot_derives_sample_count() {
    let snapshot = SkillEffectivenessFeedbackSnapshot::new(snapshot_input()).unwrap();
    assert_eq!(snapshot.sample_count, 6);
}

#[test]
fn snapshot_enforces_histogram_and_evidence_bounds() {
    let mut input = snapshot_input();
    input.skipped_reason_histogram = (0..33)
        .map(|_| SkillFeedbackReasonCount {
            reason_code: SkillReasonCode::SetupRequired,
            count: 1,
        })
        .collect();
    assert_eq!(
        SkillEffectivenessFeedbackSnapshot::new(input),
        Err(
            SkillEffectivenessContractError::TooManyReasonHistogramEntries {
                actual: 33,
                maximum: 32,
            }
        )
    );

    let evidence = SkillFeedbackEvidence {
        occurred_at: time::OffsetDateTime::UNIX_EPOCH,
        signal_kind: SkillFeedbackSignalKind::TaskSucceeded,
        reason_code: None,
        session_id: None,
        task_id: None,
    };
    let mut input = snapshot_input();
    input.latest_positive_evidence = vec![evidence.clone(); 21];
    assert_eq!(
        SkillEffectivenessFeedbackSnapshot::new(input),
        Err(SkillEffectivenessContractError::TooManyPositiveEvidence {
            actual: 21,
            maximum: 20,
        })
    );
    let mut input = snapshot_input();
    input.latest_negative_evidence = vec![evidence; 21];
    assert_eq!(
        SkillEffectivenessFeedbackSnapshot::new(input),
        Err(SkillEffectivenessContractError::TooManyNegativeEvidence {
            actual: 21,
            maximum: 20,
        })
    );
}

#[test]
fn snapshot_rejects_counter_overflow() {
    let mut input = snapshot_input();
    input.succeeded_outcome_count = u64::MAX;
    assert_eq!(
        SkillEffectivenessFeedbackSnapshot::new(input),
        Err(SkillEffectivenessContractError::CounterOverflow)
    );
}

#[test]
fn terminal_outcome_is_attributed_only_to_one_attached_skill() {
    assert_eq!(
        zen_agent_domain::attribute_skill_terminal_outcome(
            &["skill.rust-review".to_owned()],
            zen_agent_domain::SkillTerminalOutcome::Succeeded,
        ),
        zen_agent_domain::SkillOutcomeAttribution::Attributed {
            stable_skill_name: "skill.rust-review".to_owned(),
            signal_kind: SkillFeedbackSignalKind::TaskSucceeded,
        },
    );
    assert_eq!(
        zen_agent_domain::attribute_skill_terminal_outcome(
            &["skill.rust-review".to_owned()],
            zen_agent_domain::SkillTerminalOutcome::Failed,
        ),
        zen_agent_domain::SkillOutcomeAttribution::Attributed {
            stable_skill_name: "skill.rust-review".to_owned(),
            signal_kind: SkillFeedbackSignalKind::TaskFailed,
        },
    );
}

#[test]
fn no_skill_multi_skill_and_non_terminal_outcomes_are_not_attributed() {
    assert_eq!(
        zen_agent_domain::attribute_skill_terminal_outcome(
            &[],
            zen_agent_domain::SkillTerminalOutcome::Succeeded,
        ),
        zen_agent_domain::SkillOutcomeAttribution::NoAttachedSkill,
    );
    assert_eq!(
        zen_agent_domain::attribute_skill_terminal_outcome(
            &["skill.a".to_owned(), "skill.b".to_owned()],
            zen_agent_domain::SkillTerminalOutcome::Failed,
        ),
        zen_agent_domain::SkillOutcomeAttribution::AmbiguousMultipleSkills { attached_count: 2 },
    );
    assert_eq!(
        zen_agent_domain::attribute_skill_terminal_outcome(
            &["skill.a".to_owned()],
            zen_agent_domain::SkillTerminalOutcome::Other("CANCELED".to_owned()),
        ),
        zen_agent_domain::SkillOutcomeAttribution::UnsupportedOutcome {
            raw: "CANCELED".to_owned(),
        },
    );
    assert_eq!(
        zen_agent_domain::attribute_skill_terminal_outcome(
            &["bad skill".to_owned()],
            zen_agent_domain::SkillTerminalOutcome::Succeeded,
        ),
        zen_agent_domain::SkillOutcomeAttribution::InvalidAttachedSkillName,
    );
}

#[test]
fn effectiveness_posture_thresholds_are_deterministic() {
    use zen_agent_domain::{evaluate_skill_effectiveness, SkillEffectivenessEvaluationInput};

    let cases = [
        (
            SkillEffectivenessEvaluationInput {
                succeeded_outcome_count: 4,
                ..Default::default()
            },
            SkillEffectivenessPosture::InsufficientData,
            SkillActionReasonCode::GatherEffectivenessEvidence,
        ),
        (
            SkillEffectivenessEvaluationInput {
                succeeded_outcome_count: 5,
                ..Default::default()
            },
            SkillEffectivenessPosture::Healthy,
            SkillActionReasonCode::ContinueUsingSkill,
        ),
        (
            SkillEffectivenessEvaluationInput {
                succeeded_outcome_count: 7,
                failed_outcome_count: 3,
                ..Default::default()
            },
            SkillEffectivenessPosture::NeedsReview,
            SkillActionReasonCode::ReviewSkillEffectiveness,
        ),
        (
            SkillEffectivenessEvaluationInput {
                succeeded_outcome_count: 4,
                failed_outcome_count: 6,
                ..Default::default()
            },
            SkillEffectivenessPosture::ConsiderDisable,
            SkillActionReasonCode::ConsiderDisableSkill,
        ),
        (
            SkillEffectivenessEvaluationInput {
                succeeded_outcome_count: 5,
                unhelpful_count: 5,
                ..Default::default()
            },
            SkillEffectivenessPosture::ConsiderDisable,
            SkillActionReasonCode::ConsiderDisableSkill,
        ),
        (
            SkillEffectivenessEvaluationInput {
                succeeded_outcome_count: 3,
                failed_outcome_count: 2,
                needs_review_count: 2,
                ..Default::default()
            },
            SkillEffectivenessPosture::ConsiderDisable,
            SkillActionReasonCode::ConsiderDisableSkill,
        ),
    ];

    for (input, posture, next_action) in cases {
        let result = evaluate_skill_effectiveness(input).unwrap();
        assert_eq!(result.posture, posture);
        assert_eq!(result.next_action, next_action);
    }
}

#[test]
fn repeated_skip_is_review_guidance_but_not_an_outcome_sample() {
    let result = zen_agent_domain::evaluate_skill_effectiveness(
        zen_agent_domain::SkillEffectivenessEvaluationInput {
            repeated_setup_or_blocked_skip_count: 3,
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(result.sample_count, 0);
    assert_eq!(result.posture, SkillEffectivenessPosture::InsufficientData);
    assert!(result
        .reason_codes
        .contains(&SkillReasonCode::EffectivenessRepeatedSkip));
}

#[test]
fn effectiveness_ratio_boundaries_are_exact() {
    use zen_agent_domain::{evaluate_skill_effectiveness, SkillEffectivenessEvaluationInput};

    let at_29 = evaluate_skill_effectiveness(SkillEffectivenessEvaluationInput {
        succeeded_outcome_count: 71,
        failed_outcome_count: 29,
        ..Default::default()
    })
    .unwrap();
    assert_eq!(at_29.negative_ratio_basis_points, 2_900);
    assert_eq!(at_29.posture, SkillEffectivenessPosture::Healthy);

    let at_30 = evaluate_skill_effectiveness(SkillEffectivenessEvaluationInput {
        succeeded_outcome_count: 70,
        failed_outcome_count: 30,
        ..Default::default()
    })
    .unwrap();
    assert_eq!(at_30.negative_ratio_basis_points, 3_000);
    assert_eq!(at_30.posture, SkillEffectivenessPosture::NeedsReview);

    let at_59 = evaluate_skill_effectiveness(SkillEffectivenessEvaluationInput {
        succeeded_outcome_count: 41,
        failed_outcome_count: 59,
        ..Default::default()
    })
    .unwrap();
    assert_eq!(at_59.negative_ratio_basis_points, 5_900);
    assert_eq!(at_59.posture, SkillEffectivenessPosture::NeedsReview);

    let at_60 = evaluate_skill_effectiveness(SkillEffectivenessEvaluationInput {
        succeeded_outcome_count: 40,
        failed_outcome_count: 60,
        ..Default::default()
    })
    .unwrap();
    assert_eq!(at_60.negative_ratio_basis_points, 6_000);
    assert_eq!(at_60.posture, SkillEffectivenessPosture::ConsiderDisable);
}

#[test]
fn zero_denominator_and_helpful_skip_guidance_are_stable() {
    let zero = zen_agent_domain::evaluate_skill_effectiveness(Default::default()).unwrap();
    assert_eq!(zero.negative_ratio_basis_points, 0);

    let result = zen_agent_domain::evaluate_skill_effectiveness(
        zen_agent_domain::SkillEffectivenessEvaluationInput {
            helpful_count: 5,
            repeated_setup_or_blocked_skip_count: 3,
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(result.posture, SkillEffectivenessPosture::Healthy);
    assert!(result
        .reason_codes
        .contains(&SkillReasonCode::EffectivenessRepeatedSkip));
}

#[test]
fn effectiveness_counter_overflow_is_rejected() {
    let result = zen_agent_domain::evaluate_skill_effectiveness(
        zen_agent_domain::SkillEffectivenessEvaluationInput {
            succeeded_outcome_count: u64::MAX,
            failed_outcome_count: 1,
            ..Default::default()
        },
    );
    assert_eq!(
        result,
        Err(SkillEffectivenessContractError::CounterOverflow)
    );
}

#[test]
fn effectiveness_recovers_from_early_negatives_and_avoids_cold_start_reason_leakage() {
    use zen_agent_domain::{evaluate_skill_effectiveness, SkillEffectivenessEvaluationInput};

    let recovered = evaluate_skill_effectiveness(SkillEffectivenessEvaluationInput {
        succeeded_outcome_count: 200,
        unhelpful_count: 5,
        ..Default::default()
    })
    .unwrap();
    assert_eq!(recovered.posture, SkillEffectivenessPosture::Healthy);
    assert!(!recovered
        .reason_codes
        .contains(&SkillReasonCode::EffectivenessOperatorUnhelpful));

    let cold_start_failure = evaluate_skill_effectiveness(SkillEffectivenessEvaluationInput {
        failed_outcome_count: 1,
        ..Default::default()
    })
    .unwrap();
    assert_eq!(
        cold_start_failure.posture,
        SkillEffectivenessPosture::InsufficientData
    );
    assert!(!cold_start_failure
        .reason_codes
        .contains(&SkillReasonCode::EffectivenessNegativeRatioHigh));
}

#[test]
fn m1_effectiveness_contract_is_pure_and_privacy_bounded() {
    let source = std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/skill_effectiveness.rs"),
    )
    .unwrap();

    for forbidden in [
        "async_trait",
        "tokio::",
        "sqlx::",
        "rusqlite",
        "std::fs",
        "tokio::fs",
        "std::process",
        "reqwest",
        "tonic",
        "SkillEffectivenessFeedbackStorePort",
        "preview_skill_daily_plan",
        "recommend_skills(",
        "disable_skill",
        "rollback_skill",
    ] {
        assert!(
            !source.contains(forbidden),
            "M1 gained forbidden capability: {forbidden}"
        );
    }

    for forbidden_field in [
        "prompt_preview",
        "transcript",
        "assistant_response",
        "tool_output",
        "operator_note",
        "feedback_note",
        "metadata_json",
    ] {
        assert!(
            !source.contains(forbidden_field),
            "M1 retained forbidden content: {forbidden_field}"
        );
    }
}
