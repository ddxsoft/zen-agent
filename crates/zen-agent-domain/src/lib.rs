mod runtime_event;
mod session;

pub use runtime_event::{RuntimeEventId, RuntimeEventKind, RuntimeEventRecord};
pub use session::{SessionId, SessionLifecycleState, SessionRecord};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkspaceId(pub String);
