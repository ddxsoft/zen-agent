use std::path::PathBuf;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use zen_agent_client::{RuntimeEventSnapshot, SessionDiagnosticsSnapshot, SessionListItemSnapshot};
use zen_agent_tui::dashboard::{
    handle_dashboard_key, render_dashboard_to_string, render_dashboard_with_panels_to_string,
    DashboardPanels, DashboardState, DashboardTab,
};
use zen_agent_tui::ui::{
    render_interactive_chat_to_string, render_session_diagnostics_to_string, InteractiveChatState,
};

const RAW_PAYLOAD_SENTINEL: &str = "ZEN_RAW_PAYLOAD_SENTINEL_v0_18_0";

fn assert_frame(name: &str, actual: &str, expected: &str) {
    assert_eq!(
        actual, expected,
        "frame mismatch: {name} (len actual={} expected={})",
        actual.len(),
        expected.len()
    );
}

fn session_list_item(
    id: &str,
    state: &str,
    last_activity_at: &str,
    summary: &str,
) -> SessionListItemSnapshot {
    SessionListItemSnapshot {
        session_id: id.to_owned(),
        lifecycle_state: state.to_owned(),
        workspace_id: "bootstrap".to_owned(),
        authorization_root: PathBuf::from("bootstrap"),
        working_directory: PathBuf::from("bootstrap"),
        runtime_event_count: 1,
        last_event_type: Some(summary.to_owned()),
        last_activity_at: last_activity_at.to_owned(),
        title_summary: summary.to_owned(),
    }
}

fn runtime_event(event_type: &str, payload_json: &str) -> RuntimeEventSnapshot {
    RuntimeEventSnapshot {
        session_id: "session-1".to_owned(),
        sequence_no: 7,
        event_type: event_type.to_owned(),
        payload_json: payload_json.to_owned(),
        recorded_at: "2026-08-07T00:00:00Z".to_owned(),
        requested_after_sequence_no: 0,
        latest_sequence_no: 7,
        replay_kind: "LIVE".to_owned(),
        stream_terminal: false,
    }
}

#[test]
fn dashboard_default_status_120x32_is_byte_stable() {
    let state = DashboardState::new(
        "http://127.0.0.1:9".to_owned(),
        DashboardTab::Status,
        None,
    );
    let actual = render_dashboard_to_string(&state, 120, 32);
    assert_frame(
        "dashboard_status_120x32",
        &actual,
        include_str!("fixtures/tui_contract/dashboard_status_120x32.frame.txt"),
    );
}

#[test]
fn dashboard_default_status_80x24_is_byte_stable() {
    let state = DashboardState::new(
        "http://127.0.0.1:9".to_owned(),
        DashboardTab::Status,
        None,
    );
    let actual = render_dashboard_to_string(&state, 80, 24);
    assert_frame(
        "dashboard_status_80x24",
        &actual,
        include_str!("fixtures/tui_contract/dashboard_status_80x24.frame.txt"),
    );
}

#[test]
fn dashboard_default_status_60x16_is_byte_stable() {
    let state = DashboardState::new(
        "http://127.0.0.1:9".to_owned(),
        DashboardTab::Status,
        None,
    );
    let actual = render_dashboard_to_string(&state, 60, 16);
    assert_frame(
        "dashboard_status_60x16",
        &actual,
        include_str!("fixtures/tui_contract/dashboard_status_60x16.frame.txt"),
    );
}

#[test]
fn interactive_chat_empty_120x32_is_byte_stable() {
    let state = InteractiveChatState::for_session("session-1".to_owned());
    let actual = render_interactive_chat_to_string(&state, 120, 32);
    assert_frame(
        "interactive_chat_empty_120x32",
        &actual,
        include_str!("fixtures/tui_contract/interactive_chat_empty_120x32.frame.txt"),
    );
}

#[test]
fn interactive_chat_streaming_120x32_is_byte_stable() {
    let mut state = InteractiveChatState::for_session("session-1".to_owned());
    state.transcript_lines = vec!["user: hello".to_owned()];
    state.assistant_stream_text = "streaming reply".to_owned();
    let actual = render_interactive_chat_to_string(&state, 120, 32);
    assert_frame(
        "interactive_chat_streaming_120x32",
        &actual,
        include_str!("fixtures/tui_contract/interactive_chat_streaming_120x32.frame.txt"),
    );
}

#[test]
fn interactive_chat_approval_overlay_120x24_is_byte_stable() {
    let mut state = InteractiveChatState::for_session("session-1".to_owned());
    state.apply_runtime_event(&RuntimeEventSnapshot {
        session_id: "session-1".to_owned(),
        sequence_no: 2,
        event_type: "ApprovalRequired".to_owned(),
        payload_json: r#"{"approval_request_id":"approval-1","task_id":"task-1","requested_action":"native.fs.write","reason":"requires approval","command":null,"path":"guess_number.py","workspace_root":"E:/work","sandbox_profile_name":"WORKSPACE_WRITE","estimated_tool_units":1,"risk_reason":"writes file","pattern_key":"native.fs.write:guess_number.py","operator_explanation":"file write requires approval"}"#.to_owned(),
        recorded_at: "now".to_owned(),
        requested_after_sequence_no: 1,
        latest_sequence_no: 2,
        replay_kind: "LIVE".to_owned(),
        stream_terminal: false,
    });
    let actual = render_interactive_chat_to_string(&state, 120, 24);
    assert_frame(
        "interactive_chat_approval_overlay_120x24",
        &actual,
        include_str!("fixtures/tui_contract/interactive_chat_approval_overlay_120x24.frame.txt"),
    );
}

#[test]
fn dashboard_chat_sidebar_open_120x32_is_byte_stable() {
    let mut state = DashboardState::new(
        "http://127.0.0.1:9".to_owned(),
        DashboardTab::Chat,
        Some("session-1".to_owned()),
    );
    let mut panels = DashboardPanels::operator_m5(Some("session-1".to_owned()), Vec::new());
    panels.apply_chat_session_list(vec![
        session_list_item(
            "session-2",
            "IDLE",
            "2026-07-09T00:02:00Z",
            "AssistantTurnCompleted",
        ),
        session_list_item(
            "session-1",
            "IDLE",
            "2026-07-09T00:01:00Z",
            "SessionStarted",
        ),
    ]);
    let _ = handle_dashboard_key(
        &mut state,
        &mut panels,
        KeyEvent::new(KeyCode::Char('e'), KeyModifiers::CONTROL),
    );
    let _ = handle_dashboard_key(
        &mut state,
        &mut panels,
        KeyEvent::new(KeyCode::Down, KeyModifiers::NONE),
    );
    let actual = render_dashboard_with_panels_to_string(&state, &panels, 120, 32);
    assert_frame(
        "dashboard_chat_sidebar_open_120x32",
        &actual,
        include_str!("fixtures/tui_contract/dashboard_chat_sidebar_open_120x32.frame.txt"),
    );
}

#[test]
fn session_diagnostics_unknown_event_120x30_is_byte_stable() {
    let mut snapshot = SessionDiagnosticsSnapshot::empty_for_test();
    snapshot.session.session_id = "session-1".to_owned();
    snapshot.session.lifecycle_state = "IDLE".to_owned();
    snapshot.runtime_events = vec![runtime_event(
        "TotallyUnknownEventType",
        &format!(r#"{{"marker":"{RAW_PAYLOAD_SENTINEL}"}}"#),
    )];
    let actual = render_session_diagnostics_to_string(&snapshot, 120, 30);
    let provenance = if actual.contains(RAW_PAYLOAD_SENTINEL) {
        "RAW_FORWARDED"
    } else {
        "OMITTED_OR_TRANSFORMED"
    };
    eprintln!("TUI_UNKNOWN_EVENT_PAYLOAD_PROVENANCE={provenance}");
    assert_frame(
        "session_diagnostics_unknown_event_120x30",
        &actual,
        include_str!("fixtures/tui_contract/session_diagnostics_unknown_event_120x30.frame.txt"),
    );
}

#[test]
fn session_diagnostics_malformed_payload_120x30_is_byte_stable() {
    let mut snapshot = SessionDiagnosticsSnapshot::empty_for_test();
    snapshot.session.session_id = "session-1".to_owned();
    snapshot.session.lifecycle_state = "IDLE".to_owned();
    snapshot.runtime_events = vec![runtime_event("AssistantDelta", "{")];
    let actual = render_session_diagnostics_to_string(&snapshot, 120, 30);
    assert_frame(
        "session_diagnostics_malformed_payload_120x30",
        &actual,
        include_str!(
            "fixtures/tui_contract/session_diagnostics_malformed_payload_120x30.frame.txt"
        ),
    );
}
