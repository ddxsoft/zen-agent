use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyEventState, KeyModifiers};
use zen_agent_tui::dashboard::chat_tab::{render_chat_tab_lines, ChatIntent, ChatTab};
use zen_agent_tui::dashboard::DashboardTabPanel;
use zen_agent_tui::{ui, InteractiveKeyAction};

fn key(code: KeyCode, modifiers: KeyModifiers) -> KeyEvent {
    KeyEvent {
        code,
        modifiers,
        kind: KeyEventKind::Press,
        state: KeyEventState::NONE,
    }
}

#[test]
fn shared_interactive_key_contract_exposes_chat_actions() {
    let mut state = ui::InteractiveChatState::for_session("session-1".to_owned());

    assert_eq!(
        zen_agent_tui::handle_interactive_key_event(
            &mut state,
            key(KeyCode::Char('a'), KeyModifiers::CONTROL),
        ),
        InteractiveKeyAction::Approve
    );
    assert_eq!(
        zen_agent_tui::handle_interactive_key_event(
            &mut state,
            key(KeyCode::Char('d'), KeyModifiers::CONTROL),
        ),
        InteractiveKeyAction::Deny
    );
    assert_eq!(
        zen_agent_tui::handle_interactive_key_event(
            &mut state,
            key(KeyCode::Char('i'), KeyModifiers::CONTROL),
        ),
        InteractiveKeyAction::Interrupt
    );
    assert_eq!(
        zen_agent_tui::handle_interactive_key_event(
            &mut state,
            key(KeyCode::Char('r'), KeyModifiers::CONTROL),
        ),
        InteractiveKeyAction::Resume
    );
    assert_eq!(
        zen_agent_tui::handle_interactive_key_event(
            &mut state,
            key(KeyCode::Char('x'), KeyModifiers::CONTROL),
        ),
        InteractiveKeyAction::CancelLatestTask
    );
}

#[test]
fn shared_interactive_key_contract_keeps_composer_characters_local() {
    let mut state = ui::InteractiveChatState::for_session("session-1".to_owned());

    assert_eq!(
        zen_agent_tui::handle_interactive_key_event(
            &mut state,
            key(KeyCode::Char('/'), KeyModifiers::NONE),
        ),
        InteractiveKeyAction::Noop
    );
    assert_eq!(state.composer_text, "/");
}

#[test]
fn chat_tab_without_session_renders_non_blocking_placeholder() {
    let rendered = render_chat_tab_lines(None, None, true).join("\n");

    assert!(rendered.contains("Active: Chat"));
    assert!(rendered.contains("no session selected"));
    assert!(rendered.contains("launch with --session-id"));
    assert!(rendered.contains("F1-F6 remain available"));
    assert!(!rendered.contains("Chat panel will be implemented in V0.12.1-M3"));
}

#[test]
fn chat_tab_with_state_renders_transcript_activity_and_composer() {
    let mut chat = ui::InteractiveChatState::for_session("session-1".to_owned());
    chat.transcript_lines = vec!["user: hello".to_owned(), "assistant: hi".to_owned()];
    chat.latest_tool_activity = vec!["ToolCallCompleted native.fs.read ok".to_owned()];
    chat.composer_text = "next".to_owned();
    chat.status_line = "ready".to_owned();

    let rendered = render_chat_tab_lines(Some(&chat), Some("session-1"), true).join("\n");

    assert!(rendered.contains("Active: Chat"));
    assert!(rendered.contains("Header"));
    assert!(rendered.contains("Transcript"));
    assert!(rendered.contains("Activity"));
    assert!(rendered.contains("Composer"));
    assert!(rendered.contains("user: hello"));
    assert!(rendered.contains("assistant: hi"));
    assert!(rendered.contains("ToolCallCompleted native.fs.read ok"));
    assert!(rendered.contains("composer: next"));
}

#[test]
fn chat_tab_ctrl_actions_queue_intents_without_async_work() {
    let mut panel =
        ChatTab::with_state(ui::InteractiveChatState::for_session("session-1".to_owned()));
    panel.state_mut_for_test().latest_approval_request_id = Some("approval-1".to_owned());
    panel.state_mut_for_test().latest_task_id = Some("task-1".to_owned());

    assert_eq!(
        panel.handle_key(key(KeyCode::Char('a'), KeyModifiers::CONTROL)),
        zen_agent_tui::dashboard::TabAction::Status("Chat approve requested".to_owned())
    );
    assert_eq!(
        panel.take_pending_intent(),
        Some(ChatIntent::Approve {
            approval_request_id: "approval-1".to_owned(),
            note: "approved from tui dashboard".to_owned(),
        })
    );

    assert_eq!(
        panel.handle_key(key(KeyCode::Char('x'), KeyModifiers::CONTROL)),
        zen_agent_tui::dashboard::TabAction::Status("Chat cancel requested".to_owned())
    );
    assert_eq!(
        panel.take_pending_intent(),
        Some(ChatIntent::CancelLatestTask {
            task_id: "task-1".to_owned(),
            note: "canceled from tui dashboard".to_owned(),
        })
    );
}

#[test]
fn chat_tab_esc_does_not_queue_exit_intent() {
    let mut panel =
        ChatTab::with_state(ui::InteractiveChatState::for_session("session-1".to_owned()));

    assert_eq!(
        panel.handle_key(key(KeyCode::Esc, KeyModifiers::NONE)),
        zen_agent_tui::dashboard::TabAction::Status(
            "Dashboard Chat ignores Esc; use Ctrl+Q to quit".to_owned()
        )
    );
    assert_eq!(panel.take_pending_intent(), None);
}
