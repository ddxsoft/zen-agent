use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyEventState, KeyModifiers};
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
