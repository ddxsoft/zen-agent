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
    GatewayIngressReceived,
    SkillContextAttached,
    PolicyDecisionRecorded,
    SandboxProfileSelected,
    ToolCallRequested,
    ToolCallStarted,
    ToolCallCompleted,
    BudgetCharged,
    ApprovalRequired,
    ApprovalResolved,
    BackgroundJobScheduled,
    BackgroundJobStarted,
    BackgroundJobCompleted,
}

impl RuntimeEventKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::SessionStarted => "SessionStarted",
            Self::UserPromptSubmitted => "UserPromptSubmitted",
            Self::AssistantTurnCompleted => "AssistantTurnCompleted",
            Self::SessionInterrupted => "SessionInterrupted",
            Self::SessionResumed => "SessionResumed",
            Self::GatewayIngressReceived => "GatewayIngressReceived",
            Self::SkillContextAttached => "SkillContextAttached",
            Self::PolicyDecisionRecorded => "PolicyDecisionRecorded",
            Self::SandboxProfileSelected => "SandboxProfileSelected",
            Self::ToolCallRequested => "ToolCallRequested",
            Self::ToolCallStarted => "ToolCallStarted",
            Self::ToolCallCompleted => "ToolCallCompleted",
            Self::BudgetCharged => "BudgetCharged",
            Self::ApprovalRequired => "ApprovalRequired",
            Self::ApprovalResolved => "ApprovalResolved",
            Self::BackgroundJobScheduled => "BackgroundJobScheduled",
            Self::BackgroundJobStarted => "BackgroundJobStarted",
            Self::BackgroundJobCompleted => "BackgroundJobCompleted",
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
pub struct GatewayIngressReceivedPayload {
    pub gateway_name: String,
    pub external_thread_id: String,
    pub session_id: String,
    pub task_id: String,
    pub binding_state: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillContextAttachedPayload {
    pub task_id: String,
    pub skill_name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PolicyDecisionRecordedPayload {
    pub task_id: String,
    pub tool_name: String,
    pub outcome: String,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SandboxProfileSelectedPayload {
    pub task_id: String,
    pub tool_name: String,
    pub sandbox_profile_name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolCallRequestedPayload {
    pub tool_call_id: String,
    pub task_id: String,
    pub tool_name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolCallCompletedPayload {
    pub tool_call_id: String,
    pub outcome: String,
    pub output_json: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BudgetChargedPayload {
    pub task_id: String,
    pub tool_name: String,
    pub tool_units: u32,
    pub consumed_tool_units: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApprovalRequiredPayload {
    pub approval_request_id: String,
    pub task_id: String,
    pub requested_action: String,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApprovalResolvedPayload {
    pub approval_request_id: String,
    pub decision: String,
    pub note: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackgroundJobScheduledPayload {
    pub background_job_id: String,
    pub task_id: String,
    pub job_type: String,
    pub due_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackgroundJobStartedPayload {
    pub background_job_id: String,
    pub task_id: String,
    pub job_type: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackgroundJobCompletedPayload {
    pub background_job_id: String,
    pub outcome: String,
    pub output_json: String,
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
