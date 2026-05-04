mod llm;
mod runtime_event;
mod session;

pub use llm::{ChatCompletionRequest, ChatCompletionResult, ModelMessage, ModelMessageRole};
pub use runtime_event::{
    AssistantTurnCompletedPayload, RuntimeEventId, RuntimeEventKind, RuntimeEventRecord,
    UserPromptSubmittedPayload,
};
pub use session::{SessionId, SessionLifecycleState, SessionRecord};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkspaceId(pub String);
