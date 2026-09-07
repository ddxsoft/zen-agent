use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};

use crate::app::{
    Action, ChatAction, ComposerAction, NavigationAction, OperatorAction, OverlayKind,
    SessionAction, TerminalAction, WorkViewKind,
};
use crate::runtime::RuntimeInput;

use super::{ActionRegistry, CommandId};

pub fn map_key_event(registry: &ActionRegistry, key: KeyEvent) -> Option<RuntimeInput> {
    if !matches!(key.kind, KeyEventKind::Press | KeyEventKind::Repeat) {
        return None;
    }
    if let Some(command) = registry.resolve(key) {
        return Some(map_command(command));
    }
    if let KeyCode::Char(character) = key.code {
        if !key
            .modifiers
            .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT)
        {
            return Some(RuntimeInput::Action(Action::Composer(
                ComposerAction::InsertText(character.to_string()),
            )));
        }
    }
    None
}

pub fn map_paste(text: String) -> Option<RuntimeInput> {
    (!text.is_empty()).then_some(RuntimeInput::Action(Action::Composer(
        ComposerAction::Paste(text),
    )))
}

fn map_command(command: CommandId) -> RuntimeInput {
    let action = match command {
        CommandId::Quit => return RuntimeInput::Terminal(TerminalAction::QuitRequested),
        CommandId::NewSession => Action::Session(SessionAction::Create),
        CommandId::Reconnect => Action::Session(SessionAction::Reconnect),
        CommandId::FocusNext => Action::Navigation(NavigationAction::FocusNext),
        CommandId::FocusPrevious => Action::Navigation(NavigationAction::FocusPrevious),
        CommandId::OpenCommand => {
            Action::Navigation(NavigationAction::OpenOverlay(OverlayKind::Command))
        }
        CommandId::OpenStatus => Action::Operator(OperatorAction::Open(WorkViewKind::Status)),
        CommandId::OpenTasks => Action::Operator(OperatorAction::Open(WorkViewKind::Tasks)),
        CommandId::OpenSkills => Action::Operator(OperatorAction::Open(WorkViewKind::Skills)),
        CommandId::OpenMcp => Action::Operator(OperatorAction::Open(WorkViewKind::Mcp)),
        CommandId::OpenChannels => Action::Operator(OperatorAction::Open(WorkViewKind::Channels)),
        CommandId::OpenDiagnostics => {
            Action::Operator(OperatorAction::Open(WorkViewKind::Diagnostics))
        }
        CommandId::OpenSessions => {
            Action::Navigation(NavigationAction::OpenOverlay(OverlayKind::Sessions))
        }
        CommandId::OpenContext => {
            Action::Navigation(NavigationAction::OpenOverlay(OverlayKind::Context))
        }
        CommandId::OpenHelp => Action::Navigation(NavigationAction::OpenOverlay(OverlayKind::Help)),
        CommandId::InterruptOrClear => Action::Navigation(NavigationAction::InterruptOrClear),
        CommandId::Escape => Action::Navigation(NavigationAction::Escape),
        CommandId::Activate => Action::Navigation(NavigationAction::Activate),
        CommandId::InsertNewline => Action::Composer(ComposerAction::InsertNewline),
        CommandId::Backspace => Action::Composer(ComposerAction::Backspace),
        CommandId::Delete => Action::Composer(ComposerAction::Delete),
        CommandId::MoveLeft => Action::Composer(ComposerAction::MoveLeft),
        CommandId::MoveRight => Action::Composer(ComposerAction::MoveRight),
        CommandId::MovePrevious => Action::Navigation(NavigationAction::MovePrevious),
        CommandId::MoveNext => Action::Navigation(NavigationAction::MoveNext),
        CommandId::PageUp => Action::Chat(ChatAction::ScrollBy(8)),
        CommandId::PageDown => Action::Chat(ChatAction::ScrollBy(-8)),
        CommandId::FollowLatest => Action::Chat(ChatAction::FollowLatest),
    };
    RuntimeInput::Action(action)
}
