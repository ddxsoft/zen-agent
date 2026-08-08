mod executor;
mod scope;

pub use executor::*;
pub use scope::*;

use crate::app::{ConversationBlock, SessionSummary};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Effect {
    pub id: EffectId,
    pub scope: EffectScope,
    pub kind: EffectKind,
}

impl Effect {
    pub fn new(id: EffectId, scope: EffectScope, kind: EffectKind) -> Self {
        Self { id, scope, kind }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EffectKind {
    Connect,
    ListSessions,
    LoadSession {
        session_id: String,
    },
    WatchEvents {
        session_id: String,
        after_sequence: u64,
    },
    SubmitPrompt {
        session_id: String,
        text: String,
        skills: Vec<String>,
    },
    InterruptSession {
        session_id: String,
    },
    Reconnect {
        attempt: u32,
    },
    CancelScope {
        cancelled_scope: EffectScope,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EffectCompletion {
    pub id: EffectId,
    pub scope: EffectScope,
    pub result: EffectResult,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EffectResult {
    Connected,
    SessionsListed(Vec<SessionSummary>),
    SessionLoaded {
        session_id: String,
        blocks: Vec<ConversationBlock>,
    },
    SubmitReconciled {
        session_id: String,
        blocks: Vec<ConversationBlock>,
    },
    Interrupted {
        session_id: String,
    },
    ScopeCancelled,
    Failed(EffectFailureCode),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EffectFailureCode {
    ConnectFailed,
    ListSessionsFailed,
    LoadSessionFailed,
    SubmitFailed,
    InterruptFailed,
    ReconnectFailed,
    Cancelled,
}
