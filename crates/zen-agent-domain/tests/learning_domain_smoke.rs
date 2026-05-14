use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_domain::{
    ExperienceExtractionStatus, ExperienceOutcome, ExperienceRecord, ExperienceRecordId,
    LearningSignal, LearningSignalKind, SessionId, TaskId,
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
