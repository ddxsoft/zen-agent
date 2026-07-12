use time::OffsetDateTime;
use zen_agent_app::{
    ExplicitSkillFeedbackChoice, SkillFeedbackDiagnostic, SkillFeedbackDiagnostics,
    SkillFeedbackFailureCategory, SkillFeedbackOperation, SKILL_FEEDBACK_DIAGNOSTIC_CAPACITY,
};

#[test]
fn contract_explicit_choice_is_closed_to_three_operator_values() {
    fn code(choice: ExplicitSkillFeedbackChoice) -> &'static str {
        match choice {
            ExplicitSkillFeedbackChoice::Helpful => "helpful",
            ExplicitSkillFeedbackChoice::Unhelpful => "unhelpful",
            ExplicitSkillFeedbackChoice::NeedsReview => "needs-review",
        }
    }

    assert_eq!(code(ExplicitSkillFeedbackChoice::Helpful), "helpful");
    assert_eq!(code(ExplicitSkillFeedbackChoice::Unhelpful), "unhelpful");
    assert_eq!(
        code(ExplicitSkillFeedbackChoice::NeedsReview),
        "needs-review"
    );
}

#[test]
fn diagnostics_keep_latest_128_without_raw_payload_fields() {
    let diagnostics = SkillFeedbackDiagnostics::new();
    for sequence in 0..129 {
        diagnostics.record(SkillFeedbackDiagnostic::recording_failed(
            OffsetDateTime::UNIX_EPOCH,
            SkillFeedbackOperation::Recommendation,
            "workspace-main",
            Some("skill.rust"),
            SkillFeedbackFailureCategory::StoreUnavailable,
            sequence,
        ));
    }

    let snapshot = diagnostics.snapshot();
    assert_eq!(snapshot.len(), SKILL_FEEDBACK_DIAGNOSTIC_CAPACITY);
    assert_eq!(snapshot.first().unwrap().sequence, 1);
    assert_eq!(snapshot.last().unwrap().sequence, 128);
}
