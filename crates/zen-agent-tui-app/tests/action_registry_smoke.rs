use std::collections::HashSet;

use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use zen_agent_tui_app::app::{
    Action, ChatAction, ComposerAction, NavigationAction, OverlayKind, TerminalAction,
};
use zen_agent_tui_app::input::{map_key_event, map_paste, ActionRegistry, CommandId, KeyChord};
use zen_agent_tui_app::runtime::RuntimeInput;

fn key(code: KeyCode, modifiers: KeyModifiers) -> KeyEvent {
    KeyEvent::new(code, modifiers)
}

#[test]
fn visible_descriptors_are_complete_unique_views_of_one_registry() {
    let registry = ActionRegistry;
    let descriptors = registry.descriptors();
    let mut visible_keys = HashSet::new();
    let mut chords = HashSet::new();

    for descriptor in descriptors {
        if descriptor.show_in_help || descriptor.show_in_command_overlay {
            assert!(!descriptor.key.is_empty());
            assert!(!descriptor.label.is_empty());
            assert!(visible_keys.insert(descriptor.key));
        }
        assert!(!descriptor.bindings.is_empty());
        for binding in descriptor.bindings {
            assert!(
                chords.insert(*binding),
                "duplicate chord for {:?}",
                descriptor.id
            );
            assert_eq!(
                registry.resolve(binding.to_key_event()),
                Some(descriptor.id)
            );
        }
    }

    let help = descriptors
        .iter()
        .filter(|descriptor| descriptor.show_in_help)
        .map(|descriptor| (descriptor.key, descriptor.label))
        .collect::<Vec<_>>();
    let commands = descriptors
        .iter()
        .filter(|descriptor| descriptor.show_in_command_overlay)
        .map(|descriptor| (descriptor.key, descriptor.label))
        .collect::<Vec<_>>();
    assert_eq!(registry.help_rows(), help);
    assert_eq!(registry.command_rows(), commands);
}

#[test]
fn new_session_is_exposed_by_the_shared_slash_registry() {
    let registry = ActionRegistry;

    assert!(registry
        .slash_candidates("/new")
        .iter()
        .any(|(_, slash)| *slash == "/new"));
    assert!(registry.command_rows().contains(&("Ctrl+N", "New session")));
}

#[test]
fn reconnect_is_exposed_by_the_shared_slash_registry() {
    let registry = ActionRegistry;

    assert!(registry
        .slash_candidates("/reconnect")
        .iter()
        .any(|(_, slash)| *slash == "/reconnect"));
}

#[test]
fn required_chords_resolve_to_the_frozen_commands() {
    let registry = ActionRegistry;
    let cases = [
        (key(KeyCode::Tab, KeyModifiers::NONE), CommandId::FocusNext),
        (
            key(KeyCode::Tab, KeyModifiers::SHIFT),
            CommandId::FocusPrevious,
        ),
        (
            key(KeyCode::BackTab, KeyModifiers::SHIFT),
            CommandId::FocusPrevious,
        ),
        (
            key(KeyCode::BackTab, KeyModifiers::NONE),
            CommandId::FocusPrevious,
        ),
        (
            key(KeyCode::Char('k'), KeyModifiers::CONTROL),
            CommandId::OpenCommand,
        ),
        (
            key(KeyCode::Char('e'), KeyModifiers::CONTROL),
            CommandId::OpenSessions,
        ),
        (
            key(KeyCode::Char('\\'), KeyModifiers::CONTROL),
            CommandId::OpenContext,
        ),
        (key(KeyCode::F(1), KeyModifiers::NONE), CommandId::OpenHelp),
        (
            key(KeyCode::Char('c'), KeyModifiers::CONTROL),
            CommandId::InterruptOrClear,
        ),
        (
            key(KeyCode::Char('q'), KeyModifiers::CONTROL),
            CommandId::Quit,
        ),
        (key(KeyCode::Esc, KeyModifiers::NONE), CommandId::Escape),
        (key(KeyCode::Enter, KeyModifiers::NONE), CommandId::Activate),
        (
            key(KeyCode::Enter, KeyModifiers::ALT),
            CommandId::InsertNewline,
        ),
        (
            key(KeyCode::Backspace, KeyModifiers::NONE),
            CommandId::Backspace,
        ),
        (key(KeyCode::Delete, KeyModifiers::NONE), CommandId::Delete),
        (key(KeyCode::Left, KeyModifiers::NONE), CommandId::MoveLeft),
        (
            key(KeyCode::Right, KeyModifiers::NONE),
            CommandId::MoveRight,
        ),
        (
            key(KeyCode::Up, KeyModifiers::NONE),
            CommandId::MovePrevious,
        ),
        (key(KeyCode::Down, KeyModifiers::NONE), CommandId::MoveNext),
        (key(KeyCode::PageUp, KeyModifiers::NONE), CommandId::PageUp),
        (
            key(KeyCode::PageDown, KeyModifiers::NONE),
            CommandId::PageDown,
        ),
        (
            key(KeyCode::End, KeyModifiers::NONE),
            CommandId::FollowLatest,
        ),
    ];

    for (event, command) in cases {
        assert_eq!(registry.resolve(event), Some(command));
    }
    assert_eq!(
        registry.resolve(key(KeyCode::Char('q'), KeyModifiers::NONE)),
        None
    );
    assert_eq!(
        registry.resolve(key(KeyCode::Char('c'), KeyModifiers::NONE)),
        None
    );
    assert_eq!(
        registry.resolve(KeyEvent::new_with_kind(
            KeyCode::Char('q'),
            KeyModifiers::CONTROL,
            KeyEventKind::Release,
        )),
        None
    );
}

#[test]
fn key_mapping_emits_only_semantic_actions_or_terminal_lifecycle() {
    let registry = ActionRegistry;
    let cases = [
        (
            key(KeyCode::Char('q'), KeyModifiers::CONTROL),
            RuntimeInput::Terminal(TerminalAction::QuitRequested),
        ),
        (
            key(KeyCode::Tab, KeyModifiers::NONE),
            RuntimeInput::Action(Action::Navigation(NavigationAction::FocusNext)),
        ),
        (
            key(KeyCode::Char('k'), KeyModifiers::CONTROL),
            RuntimeInput::Action(Action::Navigation(NavigationAction::OpenOverlay(
                OverlayKind::Command,
            ))),
        ),
        (
            key(KeyCode::Char('e'), KeyModifiers::CONTROL),
            RuntimeInput::Action(Action::Navigation(NavigationAction::OpenOverlay(
                OverlayKind::Sessions,
            ))),
        ),
        (
            key(KeyCode::Char('\\'), KeyModifiers::CONTROL),
            RuntimeInput::Action(Action::Navigation(NavigationAction::OpenOverlay(
                OverlayKind::Context,
            ))),
        ),
        (
            key(KeyCode::F(1), KeyModifiers::NONE),
            RuntimeInput::Action(Action::Navigation(NavigationAction::OpenOverlay(
                OverlayKind::Help,
            ))),
        ),
        (
            key(KeyCode::Enter, KeyModifiers::NONE),
            RuntimeInput::Action(Action::Navigation(NavigationAction::Activate)),
        ),
        (
            key(KeyCode::Enter, KeyModifiers::ALT),
            RuntimeInput::Action(Action::Composer(ComposerAction::InsertNewline)),
        ),
        (
            key(KeyCode::PageUp, KeyModifiers::NONE),
            RuntimeInput::Action(Action::Chat(ChatAction::ScrollBy(8))),
        ),
        (
            key(KeyCode::PageDown, KeyModifiers::NONE),
            RuntimeInput::Action(Action::Chat(ChatAction::ScrollBy(-8))),
        ),
        (
            key(KeyCode::End, KeyModifiers::NONE),
            RuntimeInput::Action(Action::Chat(ChatAction::FollowLatest)),
        ),
        (
            key(KeyCode::Char('你'), KeyModifiers::NONE),
            RuntimeInput::Action(Action::Composer(ComposerAction::InsertText(
                "你".to_owned(),
            ))),
        ),
    ];

    for (event, expected) in cases {
        assert_eq!(map_key_event(&registry, event), Some(expected));
    }
    assert_eq!(
        map_paste("a\nb".to_owned()),
        Some(RuntimeInput::Action(Action::Composer(
            ComposerAction::Paste("a\nb".to_owned())
        )))
    );
    assert_eq!(map_paste(String::new()), None);
    assert_eq!(
        map_key_event(
            &registry,
            KeyEvent::new_with_kind(
                KeyCode::Char('x'),
                KeyModifiers::NONE,
                KeyEventKind::Release,
            ),
        ),
        None
    );
}

#[test]
fn every_binding_is_hashable_and_normalized() {
    let registry = ActionRegistry;
    let bindings = registry
        .descriptors()
        .iter()
        .flat_map(|descriptor| descriptor.bindings)
        .copied()
        .collect::<HashSet<KeyChord>>();
    assert!(bindings.len() >= 20);
}
