use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_domain::{
    ExperienceExtractionStatus, ExperienceOutcome, ExperienceRecord, ExperienceRecordId,
    LearningIntent, LearningIntentId, LearningIntentKind, LearningIntentReviewState,
    LearningIntentRiskLabel, LearningIntentRouteResult, LearningIntentRouteTarget,
    LearningIntentSourceLink, LearningSignal, LearningSignalKind, SessionId, TaskId,
};

#[test]
fn experience_contract_names_are_stable() {
    assert_eq!(ExperienceOutcome::Succeeded.as_str(), "SUCCEEDED");
    assert_eq!(ExperienceOutcome::Failed.as_str(), "FAILED");
    assert_eq!(ExperienceOutcome::Blocked.as_str(), "BLOCKED");
    assert_eq!(ExperienceOutcome::Abandoned.as_str(), "ABANDONED");

    assert_eq!(ExperienceExtractionStatus::Extracted.as_str(), "EXTRACTED");
    assert_eq!(ExperienceExtractionStatus::Degraded.as_str(), "DEGRADED");
    assert_eq!(ExperienceExtractionStatus::Skipped.as_str(), "SKIPPED");

    assert_eq!(LearningSignalKind::TaskSucceeded.as_str(), "task_succeeded");
    assert_eq!(LearningSignalKind::ToolFailed.as_str(), "tool_failed");
    assert_eq!(
        LearningSignalKind::ProviderFailed.as_str(),
        "provider_failed"
    );
}

#[test]
fn experience_record_validates_source_range_and_confidence() {
    let now = OffsetDateTime::UNIX_EPOCH;
    let record = ExperienceRecord {
        experience_id: ExperienceRecordId(Uuid::new_v4()),
        session_id: SessionId(Uuid::new_v4()),
        task_id: TaskId(Uuid::new_v4()),
        outcome: ExperienceOutcome::Succeeded,
        extraction_status: ExperienceExtractionStatus::Extracted,
        source_first_sequence_no: 1,
        source_last_sequence_no: 4,
        summary: "Task succeeded after one model turn.".to_owned(),
        signals: vec![LearningSignal {
            kind: LearningSignalKind::TaskSucceeded,
            detail: "task_state=SUCCEEDED".to_owned(),
        }],
        confidence: 100,
        created_at: now,
        updated_at: now,
    };

    record.validate().expect("valid experience record");
}

#[test]
fn experience_record_rejects_invalid_range_and_confidence() {
    let now = OffsetDateTime::UNIX_EPOCH;
    let mut record = ExperienceRecord {
        experience_id: ExperienceRecordId(Uuid::new_v4()),
        session_id: SessionId(Uuid::new_v4()),
        task_id: TaskId(Uuid::new_v4()),
        outcome: ExperienceOutcome::Failed,
        extraction_status: ExperienceExtractionStatus::Degraded,
        source_first_sequence_no: 5,
        source_last_sequence_no: 4,
        summary: String::new(),
        signals: Vec::new(),
        confidence: 101,
        created_at: now,
        updated_at: now,
    };

    assert!(record.validate().is_err());

    record.source_first_sequence_no = 1;
    record.source_last_sequence_no = 1;
    record.confidence = 100;
    record.summary = "degraded extraction".to_owned();
    record.validate().expect("fixed record");
}

#[test]
fn learning_intent_validates_kind_dedupe_review_and_risk() {
    let intent = LearningIntent::new(
        LearningIntentId(Uuid::new_v4()),
        "default",
        LearningIntentKind::ProfileFactUpdate,
        "prefer concise implementation plans",
        88,
        LearningIntentRiskLabel::Low,
        "profile:preference.output.concise_plans:concise",
        vec![LearningIntentSourceLink::experience(ExperienceRecordId(
            Uuid::new_v4(),
        ))],
        Some(SessionId(Uuid::new_v4())),
        Some(TaskId(Uuid::new_v4())),
        None,
        OffsetDateTime::UNIX_EPOCH,
    )
    .expect("valid intent");

    assert_eq!(intent.kind.as_str(), "PROFILE_FACT_UPDATE");
    assert_eq!(intent.review_state.as_str(), "PENDING_REVIEW");
    assert_eq!(intent.risk_label.as_str(), "LOW");
    assert_eq!(
        intent.dedupe_key,
        "profile:preference.output.concise_plans:concise"
    );
}

#[test]
fn learning_intent_rejects_invalid_content_confidence_and_dedupe() {
    let base_id = LearningIntentId(Uuid::new_v4());
    let source = LearningIntentSourceLink::experience(ExperienceRecordId(Uuid::new_v4()));

    assert!(LearningIntent::new(
        base_id.clone(),
        "default",
        LearningIntentKind::MemoryNote,
        "",
        50,
        LearningIntentRiskLabel::Low,
        "memory:key",
        vec![source.clone()],
        None,
        None,
        None,
        OffsetDateTime::UNIX_EPOCH,
    )
    .is_err());

    assert!(LearningIntent::new(
        base_id.clone(),
        "default",
        LearningIntentKind::MemoryNote,
        "remember this",
        101,
        LearningIntentRiskLabel::Low,
        "memory:key",
        vec![source.clone()],
        None,
        None,
        None,
        OffsetDateTime::UNIX_EPOCH,
    )
    .is_err());

    assert!(LearningIntent::new(
        base_id,
        "default",
        LearningIntentKind::MemoryNote,
        "remember this",
        50,
        LearningIntentRiskLabel::Low,
        "",
        vec![source],
        None,
        None,
        None,
        OffsetDateTime::UNIX_EPOCH,
    )
    .is_err());
}

#[test]
fn high_risk_learning_intent_starts_pending_review() {
    let intent = LearningIntent::new(
        LearningIntentId(Uuid::new_v4()),
        "default",
        LearningIntentKind::SkillCandidate,
        "extract this workflow into a skill candidate",
        99,
        LearningIntentRiskLabel::High,
        "skill:workflow:extract",
        vec![LearningIntentSourceLink::experience(ExperienceRecordId(
            Uuid::new_v4(),
        ))],
        None,
        None,
        None,
        OffsetDateTime::UNIX_EPOCH,
    )
    .expect("valid high-risk intent");

    assert_eq!(
        intent.review_state,
        LearningIntentReviewState::PendingReview
    );
}

#[test]
fn duplicate_source_links_are_normalized_deterministically() {
    let source_id = ExperienceRecordId(Uuid::new_v4());
    let intent = LearningIntent::new(
        LearningIntentId(Uuid::new_v4()),
        "default",
        LearningIntentKind::GoalLearningSummary,
        "summarize stable goal learning",
        81,
        LearningIntentRiskLabel::Medium,
        "goal:learning:summary",
        vec![
            LearningIntentSourceLink::experience(source_id.clone()),
            LearningIntentSourceLink::experience(source_id),
        ],
        None,
        None,
        None,
        OffsetDateTime::UNIX_EPOCH,
    )
    .expect("duplicate links normalized");

    assert_eq!(intent.source_links.len(), 1);
}

#[test]
fn learning_intent_review_and_route_transitions_are_stable() {
    let mut intent = LearningIntent::new(
        LearningIntentId(Uuid::new_v4()),
        "default",
        LearningIntentKind::SkillCandidate,
        "candidate skill content",
        90,
        LearningIntentRiskLabel::Low,
        "skill:candidate:content",
        vec![LearningIntentSourceLink::experience(ExperienceRecordId(
            Uuid::new_v4(),
        ))],
        None,
        None,
        None,
        OffsetDateTime::UNIX_EPOCH,
    )
    .expect("valid intent");

    intent
        .approve(OffsetDateTime::UNIX_EPOCH)
        .expect("approve pending intent");
    assert_eq!(intent.review_state.as_str(), "APPROVED");

    intent
        .mark_routed(
            LearningIntentRouteResult {
                target: LearningIntentRouteTarget::SkillCandidate,
                target_id: Some("skill-candidate-1".to_owned()),
                status: "ROUTED".to_owned(),
                degraded_reason: None,
            },
            OffsetDateTime::UNIX_EPOCH,
        )
        .expect("route approved intent");
    assert_eq!(intent.review_state.as_str(), "ROUTED");
    assert_eq!(
        intent
            .route_result
            .as_ref()
            .expect("route result")
            .target
            .as_str(),
        "SKILL_CANDIDATE"
    );
}
