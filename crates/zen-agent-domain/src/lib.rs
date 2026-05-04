mod llm;
mod runtime_event;
mod session;
mod transcript;

pub use llm::{ChatCompletionRequest, ChatCompletionResult, ModelMessage, ModelMessageRole};
pub use runtime_event::{
    AssistantTurnCompletedPayload, RuntimeEventId, RuntimeEventKind, RuntimeEventRecord,
    SessionInterruptedPayload, SessionResumedPayload, UserPromptSubmittedPayload,
};
pub use session::{SessionId, SessionLifecycleState, SessionRecord};
pub use transcript::{TranscriptItem, TranscriptItemRole};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkspaceId(pub String);
