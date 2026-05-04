use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use uuid::Uuid;

use crate::session::SessionId;

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct RuntimeEventId(pub Uuid);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum RuntimeEventKind {
    SessionStarted,
    UserPromptSubmitted,
    AssistantTurnCompleted,
    SessionInterrupted,
    SessionResumed,
}

impl RuntimeEventKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::SessionStarted => "SessionStarted",
            Self::UserPromptSubmitted => "UserPromptSubmitted",
            Self::AssistantTurnCompleted => "AssistantTurnCompleted",
            Self::SessionInterrupted => "SessionInterrupted",
            Self::SessionResumed => "SessionResumed",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UserPromptSubmittedPayload {
    pub prompt_text: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AssistantTurnCompletedPayload {
    pub assistant_text: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionInterruptedPayload {
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionResumedPayload {
    pub resumed_from: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuntimeEventRecord {
    pub event_id: RuntimeEventId,
    pub session_id: SessionId,
    pub sequence_no: i64,
    pub event_kind: RuntimeEventKind,
    pub payload_json: String,
    pub recorded_at: OffsetDateTime,
}
