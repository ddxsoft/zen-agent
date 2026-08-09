use std::time::Instant;

use zen_agent_presentation::BlockId;

use crate::effect::{EffectCompletion, EffectScope};

use super::{ConnectionState, OverlayKind, ProjectedServiceBatch, WatchMode};

#[derive(Debug, Clone, PartialEq, Eq)]
// M3 freezes owned Action messages; boxing Service would change the public runtime contract.
#[allow(clippy::large_enum_variant)]
pub enum Action {
    Bootstrap { watch_mode: WatchMode },
    Terminal(TerminalAction),
    Navigation(NavigationAction),
    Composer(ComposerAction),
    Approval(ApprovalAction),
    Confirmation(ConfirmationAction),
    Operator(OperatorAction),
    Chat(ChatAction),
    Session(SessionAction),
    Service(ServiceAction),
    EffectCompleted(EffectCompletion),
    Tick(Instant),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TerminalAction {
    QuitRequested,
    Resized { width: u16, height: u16 },
    RenderProfileChanged { theme_id: u64, color_depth: u8 },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NavigationAction {
    FocusNext,
    FocusPrevious,
    MovePrevious,
    MoveNext,
    Activate,
    OpenOverlay(OverlayKind),
    CloseOverlay,
    Escape,
    InterruptOrClear,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LocalSlashCommand {
    Help,
    Sessions,
    Context,
    Clear,
    Status,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OperatorAction {
    Open(super::WorkViewKind),
    ReturnToChat,
    Refresh,
    MovePrevious,
    MoveNext,
    Activate,
    Escape,
    SetFilter(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ApprovalDecision {
    Approve,
    Deny,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ApprovalChoice {
    Approve,
    Deny,
    Cancel,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ApprovalAction {
    Open,
    MovePrevious,
    MoveNext,
    Submit,
    Retry,
    Cancel,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConfirmationAction {
    Confirm,
    Cancel,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ComposerAction {
    ConfigureSkills(Vec<String>),
    ReplaceBuffer(String),
    InsertText(String),
    Paste(String),
    Backspace,
    Delete,
    MoveLeft,
    MoveRight,
    InsertNewline,
    HistoryPrevious,
    HistoryNext,
    RefreshCompletion,
    AcceptCompletion,
    Clear,
    Submit { skills: Vec<String> },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChatAction {
    ScrollBy(i32),
    FollowLatest,
    ToggleFold(BlockId),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SessionAction {
    HighlightPrevious,
    HighlightNext,
    ActivateHighlighted,
    Select(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
// ProjectedServiceBatch intentionally owns all safe projections as one atomic reducer input.
#[allow(clippy::large_enum_variant)]
pub enum ServiceAction {
    ConnectionChanged(ConnectionState),
    EventsApplied(ProjectedServiceBatch),
    SequenceGap {
        scope: EffectScope,
        session_id: String,
        expected: u64,
        observed: u64,
    },
    WatchModeChanged {
        scope: EffectScope,
        mode: WatchMode,
    },
}
