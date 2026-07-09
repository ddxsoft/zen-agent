use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyEventState, KeyModifiers};
use std::fs;
use std::path::Path;
use zen_agent_tui::composer::{ComposerState, DEFAULT_HISTORY_CAPACITY};
use zen_agent_tui::{handle_interactive_key_event, InteractiveKeyAction};
use zen_agent_tui::ui::InteractiveChatState;

fn key(code: KeyCode, modifiers: KeyModifiers) -> KeyEvent {
    KeyEvent {
        code,
        modifiers,
        kind: KeyEventKind::Press,
        state: KeyEventState::NONE,
    }
}

fn read(path: &str) -> String {
    fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join(path))
        .unwrap_or_else(|err| panic!("failed to read {path}: {err}"))
}

#[test]
fn multiline_submit_preserves_newlines() {
    let mut state = InteractiveChatState::for_session("session-1".to_owned());
    let _ = handle_interactive_key_event(&mut state, key(KeyCode::Char('a'), KeyModifiers::NONE));
    let _ = handle_interactive_key_event(
        &mut state,
        key(KeyCode::Enter, KeyModifiers::ALT),
    );
    let _ = handle_interactive_key_event(&mut state, key(KeyCode::Char('b'), KeyModifiers::NONE));

    let action = handle_interactive_key_event(&mut state, key(KeyCode::Enter, KeyModifiers::NONE));
    assert_eq!(action, InteractiveKeyAction::SubmitComposer);

    let submitted = state
        .composer
        .take_submit_text()
        .expect("submit should capture text");
    assert_eq!(submitted, "a\nb");
    assert!(state.composer.is_empty());
}

#[test]
fn history_recall_cycles() {
    let mut state = InteractiveChatState::for_session("session-1".to_owned());
    for text in ["one", "two", "three"] {
        state.composer.insert_str(text);
        let action =
            handle_interactive_key_event(&mut state, key(KeyCode::Enter, KeyModifiers::NONE));
        assert_eq!(action, InteractiveKeyAction::SubmitComposer);
        let _ = state.composer.take_submit_text();
    }

    let _ = handle_interactive_key_event(&mut state, key(KeyCode::Up, KeyModifiers::NONE));
    assert_eq!(state.composer.display_text(), "three");
    let _ = handle_interactive_key_event(&mut state, key(KeyCode::Up, KeyModifiers::NONE));
    assert_eq!(state.composer.display_text(), "two");
    let _ = handle_interactive_key_event(&mut state, key(KeyCode::Down, KeyModifiers::NONE));
    assert_eq!(state.composer.display_text(), "three");
}

#[test]
fn empty_submit_is_ignored() {
    let mut state = InteractiveChatState::for_session("session-1".to_owned());
    let action = handle_interactive_key_event(&mut state, key(KeyCode::Enter, KeyModifiers::NONE));
    assert_eq!(action, InteractiveKeyAction::Noop);
    assert_eq!(state.composer.history_len(), 0);
}

#[test]
fn submit_trims_leading_and_trailing_blank_lines_only() {
    let mut composer = ComposerState::new();
    composer.insert_str("\n\nhello\nworld\n\n");
    let text = composer.take_submit_text().expect("non-empty after trim");
    assert_eq!(text, "hello\nworld");
    assert_eq!(composer.history_len(), 1);
    composer.history_prev();
    assert_eq!(composer.display_text(), "hello\nworld");
}

#[test]
fn history_capacity_defaults_to_fifty_and_is_memory_only() {
    assert_eq!(DEFAULT_HISTORY_CAPACITY, 50);
    let mut composer = ComposerState::new();
    for i in 0..60 {
        composer.insert_str(&format!("p{i}"));
        let _ = composer.take_submit_text();
    }
    assert_eq!(composer.history_len(), 50);
    composer.history_prev();
    assert_eq!(composer.display_text(), "p59");
    for _ in 0..49 {
        composer.history_prev();
    }
    assert_eq!(composer.display_text(), "p10");

    let src = read("src/composer.rs");
    assert!(
        !src.contains("std::fs::") && !src.contains("OpenOptions"),
        "composer history must not touch the filesystem"
    );
}

#[test]
fn approval_hotkeys_still_fire_with_composer_content() {
    let mut state = InteractiveChatState::for_session("session-1".to_owned());
    state.composer.insert_str("draft");
    let action =
        handle_interactive_key_event(&mut state, key(KeyCode::Char('a'), KeyModifiers::CONTROL));
    assert_eq!(action, InteractiveKeyAction::Approve);
    assert_eq!(state.composer.display_text(), "draft");
}

#[test]
fn ctrl_u_clears_composer_without_submit() {
    let mut state = InteractiveChatState::for_session("session-1".to_owned());
    state.composer.insert_str("draft\nline");
    let action =
        handle_interactive_key_event(&mut state, key(KeyCode::Char('u'), KeyModifiers::CONTROL));
    assert_eq!(action, InteractiveKeyAction::Noop);
    assert!(state.composer.is_empty());
}

#[test]
fn alt_enter_inserts_newline_without_submit() {
    let mut state = InteractiveChatState::for_session("session-1".to_owned());
    state.composer.insert_str("line1");
    let action =
        handle_interactive_key_event(&mut state, key(KeyCode::Enter, KeyModifiers::ALT));
    assert_eq!(action, InteractiveKeyAction::Noop);
    assert_eq!(state.composer.display_text(), "line1\n");
}

#[test]
fn paste_insert_str_preserves_embedded_newlines_without_submit() {
    let mut composer = ComposerState::new();
    composer.insert_str("alpha\nbeta");
    assert_eq!(composer.display_text(), "alpha\nbeta");
    assert_eq!(composer.history_len(), 0);
}
