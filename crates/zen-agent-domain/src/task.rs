use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use uuid::Uuid;

use crate::session::SessionId;

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct TaskId(pub Uuid);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum TaskLifecycleState {
    Queued,
    Planned,
    Executing,
    WaitingTool,
    WaitingApproval,
    Completed,
    Failed,
    Canceled,
}

impl TaskLifecycleState {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Queued => "QUEUED",
            Self::Planned => "PLANNED",
            Self::Executing => "EXECUTING",
            Self::WaitingTool => "WAITING_TOOL",
            Self::WaitingApproval => "WAITING_APPROVAL",
            Self::Completed => "COMPLETED",
            Self::Failed => "FAILED",
            Self::Canceled => "CANCELED",
        }
    }

    pub fn can_transition_to(&self, next: Self) -> bool {
        matches!(
            (self, next),
            (Self::Queued, Self::Planned)
                | (Self::Queued, Self::Canceled)
                | (Self::Planned, Self::Executing)
                | (Self::Planned, Self::Canceled)
                | (Self::Planned, Self::Failed)
                | (Self::Executing, Self::WaitingTool)
                | (Self::Executing, Self::WaitingApproval)
                | (Self::Executing, Self::Completed)
                | (Self::Executing, Self::Failed)
                | (Self::Executing, Self::Canceled)
                | (Self::WaitingTool, Self::Executing)
                | (Self::WaitingTool, Self::Failed)
                | (Self::WaitingTool, Self::Canceled)
                | (Self::WaitingApproval, Self::Planned)
                | (Self::WaitingApproval, Self::Executing)
                | (Self::WaitingApproval, Self::Failed)
                | (Self::WaitingApproval, Self::Canceled)
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskRecord {
    pub task_id: TaskId,
    pub session_id: SessionId,
    pub workspace_id: String,
    pub input_text: String,
    pub lifecycle_state: TaskLifecycleState,
    pub created_at: OffsetDateTime,
    pub updated_at: OffsetDateTime,
}
