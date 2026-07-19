use agent_client_protocol::schema::v1::{
    ContentBlock, SessionUpdate, TextContent, ToolCall, ToolCallContent, ToolCallStatus,
    ToolCallUpdate, ToolCallUpdateFields, ToolKind,
};
use serde_json::{Map, Value};

use crate::{
    error::{BridgeError, BridgeErrorKind},
    tool_projection::ProjectionAction,
};

pub const TOOL_TITLE_MAX_BYTES: usize = 256;
pub const TOOL_OUTPUT_MAX_BYTES: usize = 16_384;
pub const LEGACY_OUTPUT_UNAVAILABLE: &str = "tool output unavailable for legacy event";
pub const TOOL_OUTPUT_TRUNCATED_MARKER: &str = "\n…[zen-agent: tool output truncated]";
pub const TOOL_FAILURE_REASON_META_KEY: &str = "zen-agent/tool_failure_reason";
pub const APPROVAL_DENIED_SUMMARY: &str = "tool execution denied";
pub const INVALID_OUTPUT_SUMMARY: &str = "tool output unavailable: invalid projection";
pub const OUTPUT_INVALID_CODE: &str = "acp.tool_projection.output_invalid";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ToolProjectionStatus {
    Pending,
    InProgress,
    Completed,
    Failed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ToolFailureReason {
    Denied,
    Failed,
    Cancelled,
    UnknownOutcome,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolTerminalProjection {
    pub status: ToolProjectionStatus,
    pub failure_reason: Option<ToolFailureReason>,
    pub output_summary: String,
    pub diagnostic_reason: Option<&'static str>,
}

pub fn bound_tool_title(tool_name: &str) -> String {
    utf8_prefix(tool_name, TOOL_TITLE_MAX_BYTES).to_owned()
}

pub fn project_tool_output(output_projection_json: Option<&str>) -> String {
    let source = output_projection_json
        .filter(|projection| !projection.is_empty())
        .unwrap_or(LEGACY_OUTPUT_UNAVAILABLE);
    let sanitized: String = source
        .chars()
        .filter(|character| *character != '\0')
        .collect();
    if sanitized.len() <= TOOL_OUTPUT_MAX_BYTES {
        return sanitized;
    }

    let prefix_budget = TOOL_OUTPUT_MAX_BYTES - TOOL_OUTPUT_TRUNCATED_MARKER.len();
    let mut projected = String::with_capacity(TOOL_OUTPUT_MAX_BYTES);
    projected.push_str(utf8_prefix(&sanitized, prefix_budget));
    projected.push_str(TOOL_OUTPUT_TRUNCATED_MARKER);
    debug_assert!(projected.len() <= TOOL_OUTPUT_MAX_BYTES);
    projected
}

pub fn map_terminal_projection(
    outcome: &str,
    output_projection_json: Option<&str>,
) -> ToolTerminalProjection {
    let (status, failure_reason) = if outcome.eq_ignore_ascii_case("SUCCEEDED") {
        (ToolProjectionStatus::Completed, None)
    } else if outcome.eq_ignore_ascii_case("DENIED") {
        (
            ToolProjectionStatus::Failed,
            Some(ToolFailureReason::Denied),
        )
    } else if outcome.eq_ignore_ascii_case("REJECTED") || outcome.eq_ignore_ascii_case("FAILED") {
        (
            ToolProjectionStatus::Failed,
            Some(ToolFailureReason::Failed),
        )
    } else if outcome.eq_ignore_ascii_case("CANCELLED") {
        (
            ToolProjectionStatus::Failed,
            Some(ToolFailureReason::Cancelled),
        )
    } else {
        (
            ToolProjectionStatus::Failed,
            Some(ToolFailureReason::UnknownOutcome),
        )
    };

    ToolTerminalProjection {
        status,
        failure_reason,
        output_summary: project_tool_output(output_projection_json),
        diagnostic_reason: None,
    }
}

pub fn map_terminal_projection_value(
    outcome: &str,
    value: Option<&Value>,
) -> ToolTerminalProjection {
    match value {
        None | Some(Value::Null) => map_terminal_projection(outcome, None),
        Some(Value::String(text)) => map_terminal_projection(outcome, Some(text)),
        Some(_) => ToolTerminalProjection {
            status: ToolProjectionStatus::Failed,
            failure_reason: Some(ToolFailureReason::Failed),
            output_summary: INVALID_OUTPUT_SUMMARY.to_owned(),
            diagnostic_reason: Some(OUTPUT_INVALID_CODE),
        },
    }
}

pub fn map_projection_action(
    action: ProjectionAction,
) -> Result<Option<SessionUpdate>, BridgeError> {
    match action {
        ProjectionAction::EmitInitial {
            tool_call_id,
            title,
        } => Ok(Some(SessionUpdate::ToolCall(
            ToolCall::new(tool_call_id, title)
                .kind(ToolKind::Other)
                .status(ToolCallStatus::Pending),
        ))),
        ProjectionAction::EmitStatus {
            tool_call_id,
            status,
            failure_reason,
            output_summary,
        } => map_status_update(tool_call_id, status, failure_reason, output_summary).map(Some),
        ProjectionAction::IgnoreDuplicate => Ok(None),
    }
}

fn map_status_update(
    tool_call_id: String,
    status: ToolProjectionStatus,
    failure_reason: Option<ToolFailureReason>,
    output_summary: Option<String>,
) -> Result<SessionUpdate, BridgeError> {
    let (status, content, meta) = match (status, failure_reason, output_summary) {
        (ToolProjectionStatus::Pending, None, None) => (ToolCallStatus::Pending, None, None),
        (ToolProjectionStatus::InProgress, None, None) => (ToolCallStatus::InProgress, None, None),
        (ToolProjectionStatus::Completed, None, Some(summary)) => (
            ToolCallStatus::Completed,
            Some(vec![ToolCallContent::from(ContentBlock::Text(
                TextContent::new(summary),
            ))]),
            None,
        ),
        (ToolProjectionStatus::Failed, Some(reason), Some(summary)) => (
            ToolCallStatus::Failed,
            Some(vec![ToolCallContent::from(ContentBlock::Text(
                TextContent::new(summary),
            ))]),
            Some(failure_meta(reason)),
        ),
        _ => return Err(invalid_transition()),
    };

    let mut fields = ToolCallUpdateFields::new().status(status);
    if let Some(content) = content {
        fields = fields.content(content);
    }
    let mut update = ToolCallUpdate::new(tool_call_id, fields);
    if let Some(meta) = meta {
        update = update.meta(meta);
    }
    Ok(SessionUpdate::ToolCallUpdate(update))
}

fn failure_meta(reason: ToolFailureReason) -> Map<String, Value> {
    Map::from_iter([(
        TOOL_FAILURE_REASON_META_KEY.to_owned(),
        Value::String(failure_reason_value(reason).to_owned()),
    )])
}

const fn failure_reason_value(reason: ToolFailureReason) -> &'static str {
    match reason {
        ToolFailureReason::Denied => "denied",
        ToolFailureReason::Failed => "failed",
        ToolFailureReason::Cancelled => "cancelled",
        ToolFailureReason::UnknownOutcome => "unknown_outcome",
    }
}

fn invalid_transition() -> BridgeError {
    BridgeError::new(
        BridgeErrorKind::Internal,
        "acp.tool_projection.invalid_transition",
    )
}

fn utf8_prefix(input: &str, max_bytes: usize) -> &str {
    let mut end = input.len().min(max_bytes);
    while !input.is_char_boundary(end) {
        end -= 1;
    }
    &input[..end]
}
