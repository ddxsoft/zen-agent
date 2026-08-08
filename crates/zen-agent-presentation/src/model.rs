use crate::{BlockId, StreamKey};

pub const PRESENTATION_SCHEMA_VERSION: u16 = 1;
pub const UNKNOWN_PAYLOAD_OMITTED_MARKER: &str = "[omitted:unknown_or_malformed_payload]";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PresentationDocument {
    pub schema_version: u16,
    pub blocks: Vec<PresentationBlock>,
    pub warnings: Vec<ProjectionWarning>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlockMeta {
    pub id: BlockId,
    pub revision: u64,
    pub stream_key: Option<StreamKey>,
    pub sequence_no: Option<u64>,
    pub occurred_at: Option<String>,
    pub sensitivity: Sensitivity,
    pub collapse: CollapsePosture,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Sensitivity {
    OperatorSafe,
    RestrictedOmitted,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CollapsePosture {
    Expanded,
    Collapsed,
    NeverCollapse,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PresentationBlock {
    UserMessage(MessageBlock),
    AssistantMessage(MessageBlock),
    Reasoning(ReasoningBlock),
    ToolCall(ToolCallBlock),
    ToolResult(ToolResultBlock),
    Approval(ApprovalBlock),
    TaskStatus(TaskStatusBlock),
    Status(StatusBlock),
    Diagnostics(DiagnosticsBlock),
    Notice(NoticeBlock),
    Error(ErrorBlock),
    Unknown(UnknownBlock),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PresentationField {
    pub key: &'static str,
    pub value: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MessageBlock {
    pub meta: BlockMeta,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReasoningBlock {
    pub meta: BlockMeta,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolCallBlock {
    pub meta: BlockMeta,
    pub tool_name: String,
    pub state: String,
    pub summary: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolResultBlock {
    pub meta: BlockMeta,
    pub text: String,
    pub truncated: bool,
    pub original_bytes: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApprovalBlock {
    pub meta: BlockMeta,
    pub request_digest: String,
    pub state: String,
    pub summary: String,
    pub reason_code: Option<String>,
    pub fields: Vec<PresentationField>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskStatusBlock {
    pub meta: BlockMeta,
    pub task_id: String,
    pub state: String,
    pub fields: Vec<PresentationField>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatusBlock {
    pub meta: BlockMeta,
    pub category: &'static str,
    pub state: String,
    pub summary: String,
    pub fields: Vec<PresentationField>,
    pub reason_codes: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiagnosticsBlock {
    pub meta: BlockMeta,
    pub codes: Vec<String>,
    pub fields: Vec<PresentationField>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NoticeBlock {
    pub meta: BlockMeta,
    pub code: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ErrorBlock {
    pub meta: BlockMeta,
    pub code: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnknownBlock {
    pub meta: BlockMeta,
    pub event_type: String,
    pub omission_marker: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProjectionWarning {
    MissingField {
        block_kind: &'static str,
        field: &'static str,
    },
    MalformedPayload {
        event_type: String,
    },
    UnknownEventType {
        event_type: String,
    },
    Truncated {
        block_kind: &'static str,
        original_bytes: usize,
    },
    RestrictedOmitted {
        block_kind: &'static str,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProjectionError {
    InvariantViolation { message: String },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RestrictedReasonCode {
    ProviderPayload,
    Credential,
    AbsolutePath,
    ProviderError,
    Unspecified,
}
