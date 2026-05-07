use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_domain::{
    CompressionTriggerReason, ProjectionLifecycleSource, SessionContextProjectionId,
    SessionContextProjectionRecord, SessionId,
};

#[test]
fn projection_contract_exposes_stable_lifecycle_and_reason_names() {
    assert_eq!(
        CompressionTriggerReason::ThresholdExceeded.as_str(),
        "threshold_exceeded"
    );
    assert_eq!(ProjectionLifecycleSource::Persisted.as_str(), "persisted");
    assert_eq!(ProjectionLifecycleSource::Rebuilt.as_str(), "rebuilt");
    assert_eq!(ProjectionLifecycleSource::Degraded.as_str(), "degraded");
    assert_eq!(ProjectionLifecycleSource::None.as_str(), "none");
}

#[test]
fn session_context_projection_binds_session_workspace_and_sequence() {
    let now = OffsetDateTime::UNIX_EPOCH;
    let record = SessionContextProjectionRecord {
        projection_id: SessionContextProjectionId(Uuid::nil()),
        session_id: SessionId(Uuid::from_u128(1)),
        workspace_id: "default".to_owned(),
        through_sequence_no: 8,
        source_first_sequence_no: 1,
        source_last_sequence_no: 8,
        source_event_count: 8,
        compression_reason: CompressionTriggerReason::ThresholdExceeded
            .as_str()
            .to_owned(),
        compressed_transcript: "Earlier transcript context".to_owned(),
        created_at: now,
        updated_at: now,
    };

    assert_eq!(record.session_id.0, Uuid::from_u128(1));
    assert_eq!(record.workspace_id, "default");
    assert_eq!(record.through_sequence_no, 8);
    assert_eq!(record.source_first_sequence_no, 1);
    assert_eq!(record.source_last_sequence_no, 8);
    assert_eq!(record.source_event_count, 8);
    assert_eq!(
        record.compression_reason,
        CompressionTriggerReason::ThresholdExceeded.as_str()
    );
}

#[test]
fn session_context_projection_rejects_non_positive_sequence() {
    let now = OffsetDateTime::UNIX_EPOCH;
    let record = SessionContextProjectionRecord {
        projection_id: SessionContextProjectionId(Uuid::nil()),
        session_id: SessionId(Uuid::from_u128(2)),
        workspace_id: "default".to_owned(),
        through_sequence_no: 0,
        source_first_sequence_no: 0,
        source_last_sequence_no: 0,
        source_event_count: 0,
        compression_reason: String::new(),
        compressed_transcript: "Earlier transcript context".to_owned(),
        created_at: now,
        updated_at: now,
    };

    assert!(record.validate().is_err());
}

#[test]
fn session_context_projection_records_compression_range_and_reason() {
    let projection = SessionContextProjectionRecord::new_for_compression(
        SessionId(Uuid::new_v4()),
        "bootstrap-workspace".to_owned(),
        2,
        9,
        6,
        CompressionTriggerReason::ThresholdExceeded
            .as_str()
            .to_owned(),
        "COMPRESSED CONTEXT".to_owned(),
        OffsetDateTime::now_utc(),
    );

    projection.validate().expect("valid projection");
    assert_eq!(projection.source_first_sequence_no, 2);
    assert_eq!(projection.source_last_sequence_no, 9);
    assert_eq!(projection.source_event_count, 6);
    assert_eq!(
        projection.compression_reason,
        CompressionTriggerReason::ThresholdExceeded.as_str()
    );
}
