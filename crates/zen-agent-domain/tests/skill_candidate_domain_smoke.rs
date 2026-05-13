use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_domain::{
    ExperienceRecordId, ProfileFactId, SkillCandidate, SkillCandidateContentBlock,
    SkillCandidateId, SkillCandidateReviewDecision, SkillCandidateRiskLabel,
    SkillCandidateSourceKind, SkillCandidateSourceLink, SkillCandidateState,
};

#[test]
fn skill_candidate_validates_review_queue_contract() {
    let now = OffsetDateTime::now_utc();
    let candidate = SkillCandidate {
        skill_candidate_id: SkillCandidateId(Uuid::new_v4()),
        dedupe_key: "skill-candidate:task_pattern:concise-plan:LOW".to_owned(),
        title: "Concise implementation plan workflow".to_owned(),
        rationale: "Repeated successful tasks asked for concise implementation plans.".to_owned(),
        proposed_blocks: vec![SkillCandidateContentBlock {
            title: "Planning style".to_owned(),
            content: "Prefer concise task-by-task implementation plans with focused validation."
                .to_owned(),
        }],
        source_links: vec![
            SkillCandidateSourceLink::experience(ExperienceRecordId(Uuid::new_v4())),
            SkillCandidateSourceLink::profile_fact(ProfileFactId(Uuid::new_v4())),
        ],
        risk_label: SkillCandidateRiskLabel::Low,
        state: SkillCandidateState::NeedsReview,
        confidence: 75,
        review_decision: None,
        created_at: now,
        updated_at: now,
    };

    candidate.validate().expect("candidate should be valid");
    assert_eq!(candidate.state.as_str(), "NEEDS_REVIEW");
    assert_eq!(candidate.risk_label.as_str(), "LOW");
    assert!(candidate
        .source_links
        .iter()
        .any(|source| source.source_kind == SkillCandidateSourceKind::ExperienceRecord));
}

#[test]
fn accepted_candidate_requires_operator_decision() {
    let now = OffsetDateTime::now_utc();
    let candidate = SkillCandidate {
        skill_candidate_id: SkillCandidateId(Uuid::new_v4()),
        dedupe_key: "skill-candidate:task_pattern:approval-risk:HIGH".to_owned(),
        title: "Approval risk checklist".to_owned(),
        rationale: "Operator denied a similar action before.".to_owned(),
        proposed_blocks: vec![SkillCandidateContentBlock {
            title: "Review gate".to_owned(),
            content: "Ask for explicit operator review before repeating denied actions."
                .to_owned(),
        }],
        source_links: vec![SkillCandidateSourceLink::experience(ExperienceRecordId(
            Uuid::new_v4(),
        ))],
        risk_label: SkillCandidateRiskLabel::High,
        state: SkillCandidateState::Accepted,
        confidence: 80,
        review_decision: Some(SkillCandidateReviewDecision {
            decision: "ACCEPTED".to_owned(),
            operator_note: "Reusable as review guidance only.".to_owned(),
            decided_at: now,
        }),
        created_at: now,
        updated_at: now,
    };

    candidate
        .validate()
        .expect("accepted candidate should carry review decision");
}
