use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use uuid::Uuid;

use crate::{session::SessionId, task::TaskId};

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ToolCallId(pub Uuid);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ToolRuntimeOutcome {
    Succeeded,
    Denied,
    Rejected,
    Failed,
}

impl ToolRuntimeOutcome {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Succeeded => "SUCCEEDED",
            Self::Denied => "DENIED",
            Self::Rejected => "REJECTED",
            Self::Failed => "FAILED",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ToolRuntimeContractKind {
    ApprovalDenied,
    PolicyRejected,
    SandboxRejected,
    ToolFailed,
    ToolSucceeded,
}

impl ToolRuntimeContractKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::ApprovalDenied => "approval_denied",
            Self::PolicyRejected => "policy_rejected",
            Self::SandboxRejected => "sandbox_rejected",
            Self::ToolFailed => "tool_failed",
            Self::ToolSucceeded => "tool_succeeded",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ToolCallLifecycleState {
    Requested,
    Running,
    Succeeded,
    Failed,
    Denied,
}

impl ToolCallLifecycleState {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Requested => "REQUESTED",
            Self::Running => "RUNNING",
            Self::Succeeded => "SUCCEEDED",
            Self::Failed => "FAILED",
            Self::Denied => "DENIED",
        }
    }

    pub fn can_transition_to(&self, next: Self) -> bool {
        matches!(
            (self, next),
            (Self::Requested, Self::Running)
                | (Self::Requested, Self::Denied)
                | (Self::Running, Self::Succeeded)
                | (Self::Running, Self::Failed)
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolCallRecord {
    pub tool_call_id: ToolCallId,
    pub task_id: TaskId,
    pub session_id: SessionId,
    pub tool_name: String,
    pub input_json: String,
    pub lifecycle_state: ToolCallLifecycleState,
    pub output_json: Option<String>,
    pub created_at: OffsetDateTime,
    pub updated_at: OffsetDateTime,
}
