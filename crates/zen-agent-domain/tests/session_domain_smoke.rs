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
        owner_id: zen_agent_domain::UserId::local_single_user(),
        project_id: None,
        repository_binding_id: None,
        repository_binding_version: None,
        base_sha: None,
        head_branch: None,
        session_id: session_id.clone(),
        workspace_id: "default".to_owned(),
        authorization_root: std::path::PathBuf::from("C:/workspace"),
        working_directory: std::path::PathBuf::from("C:/workspace/project-a"),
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
    assert_eq!(
        session.authorization_root,
        std::path::PathBuf::from("C:/workspace")
    );
    assert_eq!(
        session.working_directory,
        std::path::PathBuf::from("C:/workspace/project-a")
    );
    assert_eq!(session.lifecycle_state, SessionLifecycleState::Idle);
    assert_eq!(SessionLifecycleState::Interrupted.as_str(), "INTERRUPTED");
    assert_eq!(event.event_kind, RuntimeEventKind::SessionStarted);
    assert_eq!(event.sequence_no, 1);
}

#[test]
fn session_workspace_binding_keeps_authorization_and_working_directory_distinct() {
    let session = SessionRecord {
        owner_id: zen_agent_domain::UserId::local_single_user(),
        project_id: None,
        repository_binding_id: None,
        repository_binding_version: None,
        base_sha: None,
        head_branch: None,
        session_id: SessionId(Uuid::new_v4()),
        workspace_id: "workspace-binding".to_owned(),
        authorization_root: std::path::PathBuf::from("C:/workspace"),
        working_directory: std::path::PathBuf::from("C:/workspace/project-a"),
        lifecycle_state: SessionLifecycleState::Idle,
        created_at: OffsetDateTime::UNIX_EPOCH,
        updated_at: OffsetDateTime::UNIX_EPOCH,
    };

    assert_ne!(session.authorization_root, session.working_directory);
    assert!(session
        .working_directory
        .starts_with(&session.authorization_root));
}
