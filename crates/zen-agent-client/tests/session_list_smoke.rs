use zen_agent_client::{list_sessions, SessionListItemSnapshot, SessionListSnapshot};

#[test]
fn session_list_types_and_helper_are_public() {
    let _: fn(String, u32, Option<String>) -> _ = list_sessions;
    let snapshot = SessionListSnapshot {
        items: vec![SessionListItemSnapshot {
            session_id: "session-1".to_owned(),
            lifecycle_state: "IDLE".to_owned(),
            workspace_id: "bootstrap".to_owned(),
            runtime_event_count: 1,
            last_event_type: Some("SessionStarted".to_owned()),
            last_activity_at: "2026-07-09T00:00:00Z".to_owned(),
            title_summary: "SessionStarted".to_owned(),
            authorization_root: "E:/workspace".into(),
            working_directory: "E:/workspace/project".into(),
        }],
    };

    assert_eq!(snapshot.items[0].session_id, "session-1");
    assert_eq!(snapshot.items[0].title_summary, "SessionStarted");
}

#[test]
fn client_session_source_calls_list_sessions_rpc() {
    let source = include_str!("../src/session.rs");

    assert!(source.contains("ListSessionsRequest"));
    assert!(source.contains(".list_sessions(ListSessionsRequest"));
}
