use zen_agent_domain::{
    SkillActionReasonCode, SkillEffectivenessPosture, SkillFeedbackSignalKind, SkillReasonCode,
};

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
