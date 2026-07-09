use zen_agent_client::{events, RuntimeEventSnapshot};
use zen_agent_proto::control::WatchSessionEventsReply;

#[test]
fn map_watch_session_event_reply_preserves_cursor_metadata() {
    let event = events::map_watch_session_event_reply_for_test(WatchSessionEventsReply {
        session_id: "session-1".to_owned(),
        sequence_no: 7,
        event_type: "AssistantDelta".to_owned(),
        payload_json: r#"{"delta":"hi"}"#.to_owned(),
        recorded_at: "2026-07-09T00:00:00Z".to_owned(),
        requested_after_sequence_no: 3,
        latest_sequence_no: 9,
        replay_kind: "live".to_owned(),
        stream_terminal: false,
    });

    assert_eq!(
        event,
        RuntimeEventSnapshot {
            session_id: "session-1".to_owned(),
            sequence_no: 7,
            event_type: "AssistantDelta".to_owned(),
            payload_json: r#"{"delta":"hi"}"#.to_owned(),
            recorded_at: "2026-07-09T00:00:00Z".to_owned(),
            requested_after_sequence_no: 3,
            latest_sequence_no: 9,
            replay_kind: "live".to_owned(),
            stream_terminal: false,
        }
    );
}

#[test]
fn events_module_exposes_stream_constructor() {
    let _: fn(String, String, u64, u32) -> _ = zen_agent_client::watch_session_events_stream;
}

#[test]
fn tui_module_exposes_chat_event_watcher_helper() {
    let _: fn(String, String, u64, zen_agent_client::ChatEventLoopConfig) -> _ =
        zen_agent_client::tui::chat_event_watcher;
}

#[test]
fn tui_module_keeps_mode_aware_one_batch_helper() {
    let _: fn(String, String, u64, usize, usize, zen_agent_client::ChatEventMode) -> _ =
        zen_agent_client::tui::watch_chat_runtime_events_with_mode;
}
