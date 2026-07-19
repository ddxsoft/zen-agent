pub const TOOL_TITLE_MAX_BYTES: usize = 256;
pub const TOOL_OUTPUT_MAX_BYTES: usize = 16_384;
pub const LEGACY_OUTPUT_UNAVAILABLE: &str = "tool output unavailable for legacy event";
pub const TOOL_OUTPUT_TRUNCATED_MARKER: &str = "\n…[zen-agent: tool output truncated]";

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
}

pub fn bound_tool_title(tool_name: &str) -> String {
    tool_name.chars().take(TOOL_TITLE_MAX_BYTES).collect()
}

pub fn project_tool_output(output_projection_json: Option<&str>) -> String {
    output_projection_json
        .filter(|projection| !projection.is_empty())
        .unwrap_or(LEGACY_OUTPUT_UNAVAILABLE)
        .to_owned()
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
    }
}
