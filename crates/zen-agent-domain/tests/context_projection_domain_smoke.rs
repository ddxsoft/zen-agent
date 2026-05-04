use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_domain::{
    SessionContextProjectionId, SessionContextProjectionRecord, SessionId,
};

#[test]
fn session_context_projection_binds_session_workspace_and_sequence() {
    let now = OffsetDateTime::UNIX_EPOCH;
    let record = SessionContextProjectionRecord {
        projection_id: SessionContextProjectionId(Uuid::nil()),
        session_id: SessionId(Uuid::from_u128(1)),
        workspace_id: "default".to_owned(),
        through_sequence_no: 8,
        compressed_transcript: "Earlier transcript context".to_owned(),
        created_at: now,
        updated_at: now,
    };

    assert_eq!(record.session_id.0, Uuid::from_u128(1));
    assert_eq!(record.workspace_id, "default");
    assert_eq!(record.through_sequence_no, 8);
}

#[test]
fn session_context_projection_rejects_non_positive_sequence() {
    let now = OffsetDateTime::UNIX_EPOCH;
    let record = SessionContextProjectionRecord {
        projection_id: SessionContextProjectionId(Uuid::nil()),
        session_id: SessionId(Uuid::from_u128(2)),
        workspace_id: "default".to_owned(),
        through_sequence_no: 0,
        compressed_transcript: "Earlier transcript context".to_owned(),
        created_at: now,
        updated_at: now,
    };

    assert!(record.validate().is_err());
}
