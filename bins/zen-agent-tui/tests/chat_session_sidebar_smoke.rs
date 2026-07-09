use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use zen_agent_tui::client::SessionListItemSnapshot;
use zen_agent_tui::dashboard::chat_tab::{ChatIntent, ChatTab};
use zen_agent_tui::dashboard::session_sidebar::{
    render_session_sidebar_lines, SessionSidebarState,
};
use zen_agent_tui::dashboard::DashboardTabPanel;
use zen_agent_tui::ui::InteractiveChatState;

#[test]
fn sidebar_renders_redacted_recent_sessions_and_selection() {
    const SENSITIVE_SUMMARY: &str = "ApprovalRequired api_key=sk-test-secret";

    let mut sidebar = SessionSidebarState::new();
    sidebar.apply_items(vec![
        item("session-2", "IDLE", "2026-07-09T00:02:00Z", "AssistantTurnCompleted"),
        item(
            "session-1",
            "INTERRUPTED",
            "2026-07-09T00:01:00Z",
            SENSITIVE_SUMMARY,
        ),
    ]);

    let rendered = render_session_sidebar_lines(&sidebar).join("\n");

    assert!(rendered.contains("Session Sidebar"));
    assert!(rendered.contains("> session-2"));
    assert!(rendered.contains("IDLE"));
    assert!(rendered.contains("AssistantTurnCompleted"));
    assert!(rendered.contains("n new"));
    assert!(!rendered.contains("api_key"));
    assert!(!rendered.contains("sk-test-secret"));
    assert!(rendered.contains("REDACTED"));
}

#[test]
fn sidebar_navigation_clamps_to_available_sessions() {
    let mut sidebar = SessionSidebarState::new();
    sidebar.apply_items(vec![
        item("session-2", "IDLE", "2026-07-09T00:02:00Z", "AssistantTurnCompleted"),
        item("session-1", "IDLE", "2026-07-09T00:01:00Z", "SessionStarted"),
    ]);

    sidebar.move_selection(1);
    assert_eq!(sidebar.selected_session_id(), Some("session-1"));
    sidebar.move_selection(1);
    assert_eq!(sidebar.selected_session_id(), Some("session-1"));
    sidebar.move_selection(-1);
    assert_eq!(sidebar.selected_session_id(), Some("session-2"));
}

#[test]
fn sidebar_records_pending_switch_confirmation() {
    let mut sidebar = SessionSidebarState::new();
    sidebar.request_confirm_switch("session-2".to_owned());

    assert_eq!(sidebar.confirming_switch_to(), Some("session-2"));
    assert!(render_session_sidebar_lines(&sidebar)
        .join("\n")
        .contains("confirm switch"));
}

#[test]
fn ctrl_e_toggles_session_sidebar_without_submitting_composer() {
    let mut panel = ChatTab::with_state(InteractiveChatState::for_session("session-1".to_owned()));

    let _ = panel.handle_key(key(KeyCode::Char('e'), KeyModifiers::CONTROL));

    assert!(panel.sidebar_visible_for_test());
    assert_eq!(panel.take_pending_intent(), None);
}

#[test]
fn sidebar_enter_requests_switch_for_selected_session() {
    let mut panel = ChatTab::with_state(InteractiveChatState::for_session("session-1".to_owned()));
    panel.apply_session_list(vec![
        item("session-2", "IDLE", "2026-07-09T00:02:00Z", "AssistantTurnCompleted"),
        item("session-1", "IDLE", "2026-07-09T00:01:00Z", "SessionStarted"),
    ]);
    let _ = panel.handle_key(key(KeyCode::Char('e'), KeyModifiers::CONTROL));

    let _ = panel.handle_key(key(KeyCode::Enter, KeyModifiers::NONE));

    assert_eq!(
        panel.take_pending_intent(),
        Some(ChatIntent::SwitchSession {
            session_id: "session-2".to_owned()
        })
    );
}

#[test]
fn sidebar_new_session_requests_service_start() {
    let mut panel = ChatTab::with_state(InteractiveChatState::for_session("session-1".to_owned()));
    let _ = panel.handle_key(key(KeyCode::Char('e'), KeyModifiers::CONTROL));

    let _ = panel.handle_key(key(KeyCode::Char('n'), KeyModifiers::NONE));

    assert_eq!(panel.take_pending_intent(), Some(ChatIntent::NewSession));
}

#[test]
fn sidebar_switch_with_pending_approval_requires_second_enter() {
    let mut state = InteractiveChatState::for_session("session-1".to_owned());
    state.latest_approval_request_id = Some("approval-1".to_owned());
    state.latest_approval_state = Some("PENDING".to_owned());
    let mut panel = ChatTab::with_state(state);
    panel.apply_session_list(vec![item(
        "session-2",
        "IDLE",
        "2026-07-09T00:02:00Z",
        "AssistantTurnCompleted",
    )]);
    let _ = panel.handle_key(key(KeyCode::Char('e'), KeyModifiers::CONTROL));

    let first = panel.handle_key(key(KeyCode::Enter, KeyModifiers::NONE));
    assert_eq!(panel.take_pending_intent(), None);
    assert!(format!("{first:?}").contains("confirm"));

    let _ = panel.handle_key(key(KeyCode::Enter, KeyModifiers::NONE));
    assert_eq!(
        panel.take_pending_intent(),
        Some(ChatIntent::SwitchSession {
            session_id: "session-2".to_owned()
        })
    );
}

fn key(code: KeyCode, modifiers: KeyModifiers) -> KeyEvent {
    KeyEvent::new(code, modifiers)
}

fn item(id: &str, state: &str, last_activity_at: &str, summary: &str) -> SessionListItemSnapshot {
    SessionListItemSnapshot {
        session_id: id.to_owned(),
        lifecycle_state: state.to_owned(),
        workspace_id: "bootstrap".to_owned(),
        runtime_event_count: 1,
        last_event_type: Some(summary.to_owned()),
        last_activity_at: last_activity_at.to_owned(),
        title_summary: summary.to_owned(),
    }
}
