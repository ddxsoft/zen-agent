use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_domain::{
    RuntimeEventId, RuntimeEventKind, RuntimeEventRecord, SessionId, SessionLifecycleState,
    SessionRecord,
};

#[test]
fn session_domain_smoke() {
    let session_id = SessionId(Uuid::nil());
    let timestamp = OffsetDateTime::UNIX_EPOCH;
    let session = SessionRecord {
        session_id: session_id.clone(),
        workspace_id: "default".to_owned(),
        lifecycle_state: SessionLifecycleState::Idle,
        created_at: timestamp,
        updated_at: timestamp,
    };

    let event = RuntimeEventRecord {
        event_id: RuntimeEventId(Uuid::nil()),
        session_id: session.session_id.clone(),
        sequence_no: 1,
        event_kind: RuntimeEventKind::SessionStarted,
        payload_json: "{}".to_owned(),
        recorded_at: timestamp,
    };

    assert_eq!(session.workspace_id, "default");
    assert_eq!(session.lifecycle_state, SessionLifecycleState::Idle);
    assert_eq!(SessionLifecycleState::Interrupted.as_str(), "INTERRUPTED");
    assert_eq!(event.event_kind, RuntimeEventKind::SessionStarted);
    assert_eq!(event.sequence_no, 1);
}
