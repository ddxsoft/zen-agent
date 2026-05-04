mod approval;
mod background_job;
mod context_projection;
mod llm;
mod memory;
mod runtime_event;
mod session;
mod task;
mod task_event;
mod tool_call;
mod tool_registry;
mod transcript;

pub use approval::{ApprovalRequestId, ApprovalRequestRecord, ApprovalRequestState};
pub use background_job::{BackgroundJobId, BackgroundJobLifecycleState, BackgroundJobRecord};
pub use context_projection::{SessionContextProjectionId, SessionContextProjectionRecord};
pub use llm::{ChatCompletionRequest, ChatCompletionResult, ModelMessage, ModelMessageRole};
pub use memory::{MemoryId, MemoryRecord, MemoryScope};
pub use runtime_event::{
    ApprovalRequiredPayload, ApprovalResolvedPayload, AssistantTurnCompletedPayload,
    BackgroundJobCompletedPayload, BackgroundJobScheduledPayload, BackgroundJobStartedPayload,
    RuntimeEventId, RuntimeEventKind, RuntimeEventRecord, SessionInterruptedPayload,
    SessionResumedPayload, ToolCallCompletedPayload, ToolCallRequestedPayload,
    UserPromptSubmittedPayload,
};
pub use session::{SessionId, SessionLifecycleState, SessionRecord};
pub use task::{TaskId, TaskLifecycleState, TaskRecord};
pub use task_event::{
    TaskCreatedPayload, TaskEventId, TaskEventKind, TaskEventRecord, TaskTransitionedPayload,
};
pub use tool_call::{ToolCallId, ToolCallLifecycleState, ToolCallRecord};
pub use tool_registry::{ToolExecutionMode, ToolInputField, ToolInputSchema, ToolSpec};
pub use transcript::{TranscriptItem, TranscriptItemRole};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkspaceId(pub String);
