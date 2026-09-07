use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};

use crate::app::{LocalSlashCommand, COMPLETION_LIMIT};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CommandId {
    NewSession,
    Reconnect,
    FocusNext,
    FocusPrevious,
    OpenCommand,
    OpenSessions,
    OpenContext,
    OpenHelp,
    InterruptOrClear,
    Quit,
    Escape,
    Activate,
    InsertNewline,
    Backspace,
    Delete,
    MoveLeft,
    MoveRight,
    MovePrevious,
    MoveNext,
    PageUp,
    PageDown,
    FollowLatest,
    OpenStatus,
    OpenTasks,
    OpenSkills,
    OpenMcp,
    OpenChannels,
    OpenDiagnostics,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct KeyChord {
    pub code: KeyCode,
    pub modifiers: KeyModifiers,
}

impl KeyChord {
    pub const fn new(code: KeyCode, modifiers: KeyModifiers) -> Self {
        Self { code, modifiers }
    }

    pub fn to_key_event(self) -> KeyEvent {
        KeyEvent::new(self.code, self.modifiers)
    }

    fn matches(self, event: KeyEvent) -> bool {
        self.code == event.code && self.modifiers == event.modifiers
    }
}

#[derive(Debug)]
pub struct ActionDescriptor {
    pub id: CommandId,
    pub key: &'static str,
    pub label: &'static str,
    pub bindings: &'static [KeyChord],
    pub show_in_help: bool,
    pub show_in_command_overlay: bool,
    pub slash: Option<(LocalSlashCommand, &'static str)>,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct ActionRegistry;

impl ActionRegistry {
    pub fn descriptors(&self) -> &'static [ActionDescriptor] {
        DESCRIPTORS
    }

    pub fn resolve(&self, key: KeyEvent) -> Option<CommandId> {
        if !matches!(key.kind, KeyEventKind::Press | KeyEventKind::Repeat) {
            return None;
        }
        self.descriptors()
            .iter()
            .find(|descriptor| {
                descriptor
                    .bindings
                    .iter()
                    .any(|binding| binding.matches(key))
            })
            .map(|descriptor| descriptor.id)
    }

    pub fn help_rows(&self) -> Vec<(&'static str, &'static str)> {
        self.descriptors()
            .iter()
            .filter(|descriptor| descriptor.show_in_help)
            .map(|descriptor| (descriptor.key, descriptor.label))
            .collect()
    }

    pub fn command_rows(&self) -> Vec<(&'static str, &'static str)> {
        self.descriptors()
            .iter()
            .filter(|descriptor| descriptor.show_in_command_overlay)
            .map(|descriptor| (descriptor.key, descriptor.label))
            .collect()
    }

    pub fn slash_candidates(&self, prefix: &str) -> Vec<(LocalSlashCommand, &'static str)> {
        self.descriptors()
            .iter()
            .filter_map(|descriptor| descriptor.slash)
            .filter(|(_, command)| command.starts_with(prefix))
            .take(COMPLETION_LIMIT)
            .collect()
    }
}

const NONE: KeyModifiers = KeyModifiers::NONE;
const SHIFT: KeyModifiers = KeyModifiers::SHIFT;
const CONTROL: KeyModifiers = KeyModifiers::CONTROL;
const ALT: KeyModifiers = KeyModifiers::ALT;

static DESCRIPTORS: &[ActionDescriptor] = &[
    slash_descriptor(
        CommandId::NewSession,
        "Ctrl+N",
        "New session",
        &[chord(KeyCode::Char('n'), CONTROL)],
        true,
        true,
        LocalSlashCommand::NewSession,
        "/new",
    ),
    slash_descriptor(
        CommandId::Reconnect,
        "Ctrl+R",
        "Reconnect",
        &[chord(KeyCode::Char('r'), CONTROL)],
        true,
        true,
        LocalSlashCommand::Reconnect,
        "/reconnect",
    ),
    descriptor(
        CommandId::FocusNext,
        "Tab",
        "Focus next",
        &[chord(KeyCode::Tab, NONE)],
        true,
        false,
    ),
    descriptor(
        CommandId::FocusPrevious,
        "Shift+Tab",
        "Focus previous",
        &[
            chord(KeyCode::Tab, SHIFT),
            chord(KeyCode::BackTab, SHIFT),
            chord(KeyCode::BackTab, NONE),
        ],
        true,
        false,
    ),
    descriptor(
        CommandId::OpenCommand,
        "Ctrl+K",
        "Open commands",
        &[chord(KeyCode::Char('k'), CONTROL)],
        true,
        true,
    ),
    slash_descriptor(
        CommandId::OpenStatus,
        "Alt+1",
        "Status",
        &[chord(KeyCode::Char('1'), ALT)],
        true,
        true,
        LocalSlashCommand::Status,
        "/status",
    ),
    slash_descriptor(
        CommandId::OpenTasks,
        "Alt+2",
        "Tasks",
        &[chord(KeyCode::Char('2'), ALT)],
        true,
        true,
        LocalSlashCommand::Tasks,
        "/tasks",
    ),
    slash_descriptor(
        CommandId::OpenSkills,
        "Alt+3",
        "Skills",
        &[chord(KeyCode::Char('3'), ALT)],
        true,
        true,
        LocalSlashCommand::Skills,
        "/skills",
    ),
    slash_descriptor(
        CommandId::OpenMcp,
        "Alt+4",
        "MCP",
        &[chord(KeyCode::Char('4'), ALT)],
        true,
        true,
        LocalSlashCommand::Mcp,
        "/mcp",
    ),
    slash_descriptor(
        CommandId::OpenChannels,
        "Alt+5",
        "Channels",
        &[chord(KeyCode::Char('5'), ALT)],
        true,
        true,
        LocalSlashCommand::Channels,
        "/channels",
    ),
    slash_descriptor(
        CommandId::OpenDiagnostics,
        "Alt+6",
        "Diagnostics",
        &[chord(KeyCode::Char('6'), ALT)],
        true,
        true,
        LocalSlashCommand::Diagnostics,
        "/diagnostics",
    ),
    slash_descriptor(
        CommandId::OpenSessions,
        "Ctrl+E",
        "Open sessions",
        &[chord(KeyCode::Char('e'), CONTROL)],
        true,
        true,
        LocalSlashCommand::Sessions,
        "/sessions",
    ),
    slash_descriptor(
        CommandId::OpenContext,
        "Ctrl+\\",
        "Open context",
        &[chord(KeyCode::Char('\\'), CONTROL)],
        true,
        true,
        LocalSlashCommand::Context,
        "/context",
    ),
    slash_descriptor(
        CommandId::OpenHelp,
        "F1",
        "Open help",
        &[chord(KeyCode::F(1), NONE)],
        true,
        true,
        LocalSlashCommand::Help,
        "/help",
    ),
    slash_descriptor(
        CommandId::InterruptOrClear,
        "Ctrl+C",
        "Interrupt or clear",
        &[chord(KeyCode::Char('c'), CONTROL)],
        true,
        true,
        LocalSlashCommand::Clear,
        "/clear",
    ),
    descriptor(
        CommandId::Quit,
        "Ctrl+Q",
        "Quit",
        &[chord(KeyCode::Char('q'), CONTROL)],
        true,
        true,
    ),
    descriptor(
        CommandId::Escape,
        "Esc",
        "Close current layer",
        &[chord(KeyCode::Esc, NONE)],
        true,
        false,
    ),
    descriptor(
        CommandId::Activate,
        "Enter",
        "Activate or submit",
        &[chord(KeyCode::Enter, NONE)],
        true,
        false,
    ),
    descriptor(
        CommandId::InsertNewline,
        "Alt+Enter",
        "Insert newline",
        &[chord(KeyCode::Enter, ALT)],
        true,
        false,
    ),
    descriptor(
        CommandId::Backspace,
        "Backspace",
        "Delete previous character",
        &[chord(KeyCode::Backspace, NONE)],
        false,
        false,
    ),
    descriptor(
        CommandId::Delete,
        "Delete",
        "Delete next character",
        &[chord(KeyCode::Delete, NONE)],
        false,
        false,
    ),
    descriptor(
        CommandId::MoveLeft,
        "Left",
        "Move cursor left",
        &[chord(KeyCode::Left, NONE)],
        false,
        false,
    ),
    descriptor(
        CommandId::MoveRight,
        "Right",
        "Move cursor right",
        &[chord(KeyCode::Right, NONE)],
        false,
        false,
    ),
    descriptor(
        CommandId::MovePrevious,
        "Up",
        "Move to previous item",
        &[chord(KeyCode::Up, NONE)],
        false,
        false,
    ),
    descriptor(
        CommandId::MoveNext,
        "Down",
        "Move to next item",
        &[chord(KeyCode::Down, NONE)],
        false,
        false,
    ),
    descriptor(
        CommandId::PageUp,
        "PageUp",
        "Scroll toward older blocks",
        &[chord(KeyCode::PageUp, NONE)],
        true,
        false,
    ),
    descriptor(
        CommandId::PageDown,
        "PageDown",
        "Scroll toward latest blocks",
        &[chord(KeyCode::PageDown, NONE)],
        true,
        false,
    ),
    descriptor(
        CommandId::FollowLatest,
        "End",
        "Follow latest",
        &[chord(KeyCode::End, NONE)],
        true,
        false,
    ),
];

const fn chord(code: KeyCode, modifiers: KeyModifiers) -> KeyChord {
    KeyChord::new(code, modifiers)
}

const fn descriptor(
    id: CommandId,
    key: &'static str,
    label: &'static str,
    bindings: &'static [KeyChord],
    show_in_help: bool,
    show_in_command_overlay: bool,
) -> ActionDescriptor {
    ActionDescriptor {
        id,
        key,
        label,
        bindings,
        show_in_help,
        show_in_command_overlay,
        slash: None,
    }
}

#[allow(clippy::too_many_arguments)] // Const registry rows keep every visible command field explicit.
const fn slash_descriptor(
    id: CommandId,
    key: &'static str,
    label: &'static str,
    bindings: &'static [KeyChord],
    show_in_help: bool,
    show_in_command_overlay: bool,
    command: LocalSlashCommand,
    slash: &'static str,
) -> ActionDescriptor {
    ActionDescriptor {
        id,
        key,
        label,
        bindings,
        show_in_help,
        show_in_command_overlay,
        slash: Some((command, slash)),
    }
}
