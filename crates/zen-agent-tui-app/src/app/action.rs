use std::time::Instant;

use crate::effect::EffectCompletion;

use super::{ConnectionState, OverlayKind};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    Terminal(TerminalAction),
    Navigation(NavigationAction),
    Composer(ComposerAction),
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
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NavigationAction {
    FocusNext,
    FocusPrevious,
    OpenOverlay(OverlayKind),
    CloseOverlay,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ComposerAction {
    ReplaceBuffer(String),
    Clear,
    Submit { skills: Vec<String> },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChatAction {
    ScrollBy(i32),
    FollowLatest,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SessionAction {
    Select(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ServiceAction {
    ConnectionChanged(ConnectionState),
}
