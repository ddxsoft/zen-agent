use serde::{Deserialize, Serialize};
use zen_agent_client::RuntimeEventSnapshot;

use crate::{
    error::{BridgeError, BridgeErrorKind},
    map::tool_calls::{bound_tool_title, map_terminal_projection_value, ToolTerminalProjection},
    permission::ApprovalResolution,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EventIgnoreReason {
    WrongTurn,
    UnsupportedProjection,
    UnknownEvent,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MappedZenEvent {
    AgentText {
        sequence: u64,
        text: String,
    },
    ApprovalRequired {
        sequence: u64,
        approval_request_id: String,
        turn_id: String,
        tool_call_id: String,
        expires_at: Option<String>,
    },
    ApprovalResolved {
        sequence: u64,
        approval_request_id: String,
        turn_id: String,
        tool_call_id: String,
        resolution: ApprovalResolution,
    },
    Completed {
        sequence: u64,
    },
    RecoveryProgress {
        sequence: u64,
        kind: String,
        message: String,
    },
    Failed {
        sequence: u64,
        category: String,
        message: String,
        recovery_path: String,
    },
    Interrupted {
        sequence: u64,
        category: String,
        message: String,
        partial_text: String,
        partial_output_preserved: bool,
        recovery_path: String,
    },
    TurnCancelled {
        sequence: u64,
        session_id: String,
        turn_id: String,
        cancel_request_id: String,
    },
    ToolCall(ToolProjectionEvent),
    Skill {
        sequence: u64,
        projection: SkillEventProjection,
    },
    ProcessProgress {
        sequence: u64,
        projection: ProcessEventProjection,
    },
    ProcessFinished {
        sequence: u64,
        projection: ProcessEventProjection,
    },
    Ignored {
        sequence: u64,
        reason: EventIgnoreReason,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SkillEventProjection {
    pub skill_name: String,
    pub status: &'static str,
    pub reason_codes: Vec<String>,
    pub safe_summary: &'static str,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProcessEventProjection {
    pub event_type: String,
    pub summary: String,
    pub meta: ProcessEventMeta,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProcessEventMeta {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub program_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub run_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub execution_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub handle_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stream: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub line: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub command_preview: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cwd_relative: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub classification: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub timeout_secs: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub elapsed_ms: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub outcome: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason_code: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub wakeup_disposition: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub artifact_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub promoted_async: Option<bool>,
}

#[derive(Deserialize)]
struct SkillEventWire {
    turn_id: Option<String>,
    skill_name: Option<String>,
    stable_skill_name: Option<String>,
    reason_code: Option<String>,
    #[serde(default)]
    reason_codes: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ToolProjectionEvent {
    Requested {
        sequence: u64,
        turn_id: String,
        tool_call_id: String,
        title: String,
    },
    Started {
        sequence: u64,
        turn_id: String,
        tool_call_id: String,
        title: String,
    },
    Completed {
        sequence: u64,
        turn_id: String,
        tool_call_id: String,
        title: String,
        terminal: ToolTerminalProjection,
    },
}

#[derive(Deserialize)]
struct AssistantDeltaWire {
    #[serde(default)]
    turn_id: String,
    delta_text: String,
}

#[derive(Deserialize)]
struct AssistantTurnCompletedWire {
    #[serde(default)]
    turn_id: String,
}

#[derive(Deserialize)]
struct ModelRetryScheduledWire {
    next_attempt_no: u32,
    delay_ms: u64,
}

#[derive(Deserialize)]
struct AssistantTerminalWire {
    #[serde(default)]
    turn_id: String,
    #[serde(default)]
    category: String,
    #[serde(default)]
    partial_text: String,
    #[serde(default)]
    partial_output_preserved: bool,
    #[serde(default)]
    recovery_path: String,
}

#[derive(Deserialize)]
struct TurnCancelledWire {
    #[serde(default)]
    session_id: String,
    #[serde(default)]
    turn_id: String,
    #[serde(default)]
    cancel_request_id: String,
    #[serde(default)]
    terminal_outcome: String,
}

#[derive(Deserialize)]
struct ApprovalWire {
    approval_request_id: String,
    #[serde(default)]
    turn_id: String,
    #[serde(default)]
    tool_call_id: String,
    #[serde(default)]
    decision: String,
    #[serde(default)]
    expires_at: Option<String>,
}

#[derive(Deserialize)]
struct ToolCallLifecycleWire {
    #[serde(default)]
    turn_id: String,
    #[serde(default)]
    tool_call_id: String,
    #[serde(default)]
    tool_name: String,
}

#[derive(Deserialize)]
struct ToolCallCompletedWire {
    #[serde(default)]
    turn_id: String,
    #[serde(default)]
    tool_call_id: String,
    #[serde(default)]
    tool_name: String,
    #[serde(default)]
    outcome: String,
    #[serde(default)]
    output_projection_json: Option<serde_json::Value>,
}

pub fn map_zen_event(
    event: &RuntimeEventSnapshot,
    expected_turn_id: &str,
) -> Result<MappedZenEvent, BridgeError> {
    match event.event_type.as_str() {
        "SkillContextAttached" => Ok(map_skill_event(
            event,
            expected_turn_id,
            "attached",
            "Skill context attached.",
        )),
        "SkillContextSkipped" => Ok(map_skill_event(
            event,
            expected_turn_id,
            "skipped",
            "Skill context skipped.",
        )),
        "SkillAttachmentStale" | "SkillAttachmentProposalStale" => Ok(map_skill_event(
            event,
            expected_turn_id,
            "stale",
            "Skill attachment is stale.",
        )),
        "AssistantDelta" => {
            let payload: AssistantDeltaWire = decode(&event.payload_json)?;
            correlate(&payload.turn_id, expected_turn_id, event.sequence_no)?;
            if payload.turn_id != expected_turn_id {
                return Ok(ignored(event, EventIgnoreReason::WrongTurn));
            }
            Ok(MappedZenEvent::AgentText {
                sequence: event.sequence_no,
                text: payload.delta_text,
            })
        }
        "AssistantTurnCompleted" => {
            let payload: AssistantTurnCompletedWire = decode(&event.payload_json)?;
            correlate(&payload.turn_id, expected_turn_id, event.sequence_no)?;
            if payload.turn_id != expected_turn_id {
                return Ok(ignored(event, EventIgnoreReason::WrongTurn));
            }
            Ok(MappedZenEvent::Completed {
                sequence: event.sequence_no,
            })
        }
        "ModelRetryScheduled" => {
            let payload: ModelRetryScheduledWire = decode(&event.payload_json)?;
            Ok(MappedZenEvent::RecoveryProgress {
                sequence: event.sequence_no,
                kind: "retry".to_owned(),
                message: format!(
                    "retry attempt {} in {}ms",
                    payload.next_attempt_no, payload.delay_ms
                ),
            })
        }
        "ProviderClientRebuilt" => Ok(MappedZenEvent::RecoveryProgress {
            sequence: event.sequence_no,
            kind: "client_rebuilt".to_owned(),
            message: "provider client rebuilt".to_owned(),
        }),
        "ModelFallbackSelected" => Ok(MappedZenEvent::RecoveryProgress {
            sequence: event.sequence_no,
            kind: "fallback_selected".to_owned(),
            message: "fallback route selected".to_owned(),
        }),
        "AssistantTurnFailed" => {
            let payload: AssistantTerminalWire = decode(&event.payload_json)?;
            correlate(&payload.turn_id, expected_turn_id, event.sequence_no)?;
            if payload.turn_id != expected_turn_id {
                return Ok(ignored(event, EventIgnoreReason::WrongTurn));
            }
            Ok(MappedZenEvent::Failed {
                sequence: event.sequence_no,
                message: safe_terminal_message(&payload.category),
                category: payload.category,
                recovery_path: payload.recovery_path,
            })
        }
        "AssistantTurnInterrupted" => {
            let mut payload: AssistantTerminalWire = decode(&event.payload_json)?;
            correlate(&payload.turn_id, expected_turn_id, event.sequence_no)?;
            if payload.turn_id != expected_turn_id {
                return Ok(ignored(event, EventIgnoreReason::WrongTurn));
            }
            payload.partial_text = bounded_partial_text(&payload.partial_text);
            Ok(MappedZenEvent::Interrupted {
                sequence: event.sequence_no,
                message: "model call interrupted".to_owned(),
                category: payload.category,
                partial_text: payload.partial_text,
                partial_output_preserved: payload.partial_output_preserved,
                recovery_path: payload.recovery_path,
            })
        }
        "TurnCancelled" => {
            let payload: TurnCancelledWire = decode(&event.payload_json)?;
            if payload.session_id.is_empty()
                || payload.session_id != event.session_id
                || payload.turn_id.is_empty()
                || payload.cancel_request_id.is_empty()
                || payload.terminal_outcome != "CANCELLED"
            {
                return Err(BridgeError::new(
                    BridgeErrorKind::Internal,
                    "acp.event.invalid",
                ));
            }
            if payload.turn_id != expected_turn_id {
                return Ok(ignored(event, EventIgnoreReason::WrongTurn));
            }
            Ok(MappedZenEvent::TurnCancelled {
                sequence: event.sequence_no,
                session_id: payload.session_id,
                turn_id: payload.turn_id,
                cancel_request_id: payload.cancel_request_id,
            })
        }
        "ApprovalRequired" => {
            let payload: ApprovalWire = decode_projection(&event.payload_json)?;
            validate_approval(&payload)?;
            validate_tool_turn(&payload.turn_id)?;
            if payload.turn_id != expected_turn_id {
                return Ok(ignored(event, EventIgnoreReason::WrongTurn));
            }
            Ok(MappedZenEvent::ApprovalRequired {
                sequence: event.sequence_no,
                approval_request_id: payload.approval_request_id,
                turn_id: payload.turn_id,
                tool_call_id: payload.tool_call_id,
                expires_at: payload.expires_at,
            })
        }
        "ApprovalResolved" => {
            let payload: ApprovalWire = decode_projection(&event.payload_json)?;
            validate_approval(&payload)?;
            validate_tool_turn(&payload.turn_id)?;
            if payload.turn_id != expected_turn_id {
                return Ok(ignored(event, EventIgnoreReason::WrongTurn));
            }
            let resolution = if payload.decision.eq_ignore_ascii_case("approved")
                || payload.decision.eq_ignore_ascii_case("approve")
            {
                ApprovalResolution::Approved
            } else if payload.decision.eq_ignore_ascii_case("denied")
                || payload.decision.eq_ignore_ascii_case("deny")
            {
                ApprovalResolution::Denied
            } else {
                return Ok(ignored(event, EventIgnoreReason::UnsupportedProjection));
            };
            Ok(MappedZenEvent::ApprovalResolved {
                sequence: event.sequence_no,
                approval_request_id: payload.approval_request_id,
                turn_id: payload.turn_id,
                tool_call_id: payload.tool_call_id,
                resolution,
            })
        }
        "ToolCallRequested" | "ToolCallStarted" => {
            let payload: ToolCallLifecycleWire = decode_projection(&event.payload_json)?;
            validate_tool_turn(&payload.turn_id)?;
            if payload.turn_id != expected_turn_id {
                return Ok(ignored(event, EventIgnoreReason::WrongTurn));
            }
            validate_tool_identity(&payload.tool_call_id, &payload.tool_name)?;
            let projection = if event.event_type == "ToolCallRequested" {
                ToolProjectionEvent::Requested {
                    sequence: event.sequence_no,
                    turn_id: payload.turn_id,
                    tool_call_id: payload.tool_call_id,
                    title: bound_tool_title(&payload.tool_name),
                }
            } else {
                ToolProjectionEvent::Started {
                    sequence: event.sequence_no,
                    turn_id: payload.turn_id,
                    tool_call_id: payload.tool_call_id,
                    title: bound_tool_title(&payload.tool_name),
                }
            };
            Ok(MappedZenEvent::ToolCall(projection))
        }
        "ToolCallCompleted" => {
            let payload: ToolCallCompletedWire = decode_projection(&event.payload_json)?;
            validate_tool_turn(&payload.turn_id)?;
            if payload.turn_id != expected_turn_id {
                return Ok(ignored(event, EventIgnoreReason::WrongTurn));
            }
            validate_tool_identity(&payload.tool_call_id, &payload.tool_name)?;
            Ok(MappedZenEvent::ToolCall(ToolProjectionEvent::Completed {
                sequence: event.sequence_no,
                turn_id: payload.turn_id,
                tool_call_id: payload.tool_call_id,
                title: bound_tool_title(&payload.tool_name),
                terminal: map_terminal_projection_value(
                    &payload.outcome,
                    payload.output_projection_json.as_ref(),
                ),
            }))
        }
        "program.run.progress" => Ok(map_program_run_progress(event)),
        "program.run.finished" => Ok(map_program_run_finished(event)),
        "shell.run.started" => Ok(map_shell_run_started(event)),
        "shell.run.progress" => Ok(map_shell_run_progress(event)),
        "shell.run.finished" => Ok(map_shell_run_finished(event)),
        "AssistantThinkingDelta" | "ProviderUsageRecorded" | "PlanUpdated" | "SessionInfo" => {
            Ok(ignored(event, EventIgnoreReason::UnsupportedProjection))
        }
        _ => Ok(ignored(event, EventIgnoreReason::UnknownEvent)),
    }
}

const PROCESS_EVENT_SUMMARY_MAX_BYTES: usize = 600;
const PROCESS_EVENT_FIELD_MAX_BYTES: usize = 256;

#[derive(Deserialize)]
struct ProgramRunProgressWire {
    #[serde(default)]
    program_id: String,
    #[serde(default)]
    execution_id: Option<String>,
    #[serde(default)]
    run_id: Option<String>,
    #[serde(default)]
    elapsed_ms: Option<u64>,
    line_redacted: String,
}

#[derive(Deserialize)]
struct ProgramRunFinishedWire {
    #[serde(default)]
    program_id: String,
    #[serde(default)]
    run_id: String,
    #[serde(default)]
    execution_id: Option<String>,
    #[serde(default)]
    handle_id: Option<String>,
    outcome: String,
    #[serde(default)]
    reason_code: Option<String>,
    #[serde(default)]
    exit_code: Option<i32>,
    #[serde(default)]
    elapsed_ms: Option<u64>,
    #[serde(default)]
    wakeup_disposition: Option<String>,
    #[serde(default)]
    artifact_id: Option<String>,
}

#[derive(Deserialize)]
struct ShellRunStartedWire {
    #[serde(default)]
    execution_id: String,
    #[serde(default)]
    handle_id: Option<String>,
    command_preview: String,
    #[serde(default)]
    cwd_relative: String,
    #[serde(default)]
    classification: Option<String>,
    #[serde(default)]
    timeout_secs: Option<u64>,
    #[serde(default)]
    promoted_async: Option<bool>,
}

#[derive(Deserialize)]
struct ShellRunProgressWire {
    #[serde(default)]
    execution_id: String,
    #[serde(default)]
    handle_id: Option<String>,
    #[serde(default = "default_shell_stream")]
    stream: String,
    #[serde(default)]
    elapsed_ms: u64,
    line: String,
}

#[derive(Deserialize)]
struct ShellRunFinishedWire {
    #[serde(default)]
    execution_id: String,
    #[serde(default)]
    handle_id: Option<String>,
    status: String,
    #[serde(default)]
    exit_code: Option<i32>,
    #[serde(default)]
    elapsed_ms: u64,
    #[serde(default)]
    artifact_id: Option<String>,
    #[serde(default)]
    wakeup_disposition: Option<String>,
}

fn default_shell_stream() -> String {
    "stdout".to_owned()
}

fn truncate_utf8_bytes(text: &str, max_bytes: usize) -> String {
    if text.len() <= max_bytes {
        return text.to_owned();
    }
    let mut end = max_bytes;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    text[..end].to_owned()
}

fn bounded_field(value: &str) -> String {
    truncate_utf8_bytes(value, PROCESS_EVENT_FIELD_MAX_BYTES)
}

fn bounded_optional_field(value: Option<String>) -> Option<String> {
    value.map(|value| bounded_field(&value))
}

fn bounded_optional_string(value: String) -> Option<String> {
    (!value.is_empty()).then(|| bounded_field(&value))
}

fn bounded_summary(text: &str) -> String {
    truncate_utf8_bytes(text, PROCESS_EVENT_SUMMARY_MAX_BYTES)
}

fn map_program_run_progress(event: &RuntimeEventSnapshot) -> MappedZenEvent {
    let Ok(wire) = serde_json::from_str::<ProgramRunProgressWire>(&event.payload_json) else {
        return ignored(event, EventIgnoreReason::UnsupportedProjection);
    };
    let program_id = bounded_field(&wire.program_id);
    let line = truncate_utf8_bytes(&wire.line_redacted, PROCESS_EVENT_SUMMARY_MAX_BYTES);
    let summary = bounded_summary(&format!("program {program_id}: {line}"));
    MappedZenEvent::ProcessProgress {
        sequence: event.sequence_no,
        projection: ProcessEventProjection {
            event_type: "program.run.progress".to_owned(),
            summary,
            meta: ProcessEventMeta {
                program_id: Some(program_id),
                run_id: bounded_optional_field(wire.run_id),
                execution_id: bounded_optional_field(wire.execution_id),
                stream: Some("stderr".to_owned()),
                line: Some(line),
                elapsed_ms: wire.elapsed_ms,
                ..ProcessEventMeta::default()
            },
        },
    }
}

fn map_program_run_finished(event: &RuntimeEventSnapshot) -> MappedZenEvent {
    let Ok(wire) = serde_json::from_str::<ProgramRunFinishedWire>(&event.payload_json) else {
        return ignored(event, EventIgnoreReason::UnsupportedProjection);
    };
    let program_id = bounded_field(&wire.program_id);
    let run_id = bounded_field(&wire.run_id);
    let outcome = bounded_field(&wire.outcome);
    let mut summary = format!("program {program_id} finished outcome={outcome}");
    if let Some(exit_code) = wire.exit_code {
        summary.push_str(&format!(" exit_code={exit_code}"));
    }
    if let Some(wakeup) = wire.wakeup_disposition.as_deref() {
        summary.push_str(&format!(" wakeup={wakeup}"));
    }
    let summary = bounded_summary(&summary);
    MappedZenEvent::ProcessFinished {
        sequence: event.sequence_no,
        projection: ProcessEventProjection {
            event_type: "program.run.finished".to_owned(),
            summary,
            meta: ProcessEventMeta {
                program_id: Some(program_id),
                run_id: Some(run_id),
                execution_id: bounded_optional_field(wire.execution_id),
                handle_id: bounded_optional_field(wire.handle_id),
                outcome: Some(outcome),
                reason_code: bounded_optional_field(wire.reason_code),
                exit_code: wire.exit_code,
                elapsed_ms: wire.elapsed_ms,
                wakeup_disposition: bounded_optional_field(wire.wakeup_disposition),
                artifact_id: bounded_optional_field(wire.artifact_id),
                ..ProcessEventMeta::default()
            },
        },
    }
}

fn map_shell_run_started(event: &RuntimeEventSnapshot) -> MappedZenEvent {
    let Ok(wire) = serde_json::from_str::<ShellRunStartedWire>(&event.payload_json) else {
        return ignored(event, EventIgnoreReason::UnsupportedProjection);
    };
    let command_preview = truncate_utf8_bytes(&wire.command_preview, PROCESS_EVENT_SUMMARY_MAX_BYTES);
    let cwd_relative = bounded_field(&wire.cwd_relative);
    let mut details = Vec::new();
    if !cwd_relative.is_empty() {
        details.push(format!("cwd: {cwd_relative}"));
    }
    if let Some(timeout_secs) = wire.timeout_secs {
        details.push(format!("timeout: {timeout_secs}s"));
    }
    let summary = if details.is_empty() {
        bounded_summary(&format!("shell started: {command_preview}"))
    } else {
        bounded_summary(&format!(
            "shell started: {command_preview} ({})",
            details.join(", ")
        ))
    };
    MappedZenEvent::ProcessProgress {
        sequence: event.sequence_no,
        projection: ProcessEventProjection {
            event_type: "shell.run.started".to_owned(),
            summary,
            meta: ProcessEventMeta {
                execution_id: bounded_optional_string(wire.execution_id),
                handle_id: bounded_optional_field(wire.handle_id),
                command_preview: Some(command_preview),
                cwd_relative: Some(cwd_relative),
                classification: bounded_optional_field(wire.classification),
                timeout_secs: wire.timeout_secs,
                promoted_async: wire.promoted_async,
                ..ProcessEventMeta::default()
            },
        },
    }
}

fn map_shell_run_progress(event: &RuntimeEventSnapshot) -> MappedZenEvent {
    let Ok(wire) = serde_json::from_str::<ShellRunProgressWire>(&event.payload_json) else {
        return ignored(event, EventIgnoreReason::UnsupportedProjection);
    };
    let stream = bounded_field(&wire.stream);
    let line = truncate_utf8_bytes(&wire.line, PROCESS_EVENT_SUMMARY_MAX_BYTES);
    let summary = bounded_summary(&format!("shell[{stream}] {line}"));
    MappedZenEvent::ProcessProgress {
        sequence: event.sequence_no,
        projection: ProcessEventProjection {
            event_type: "shell.run.progress".to_owned(),
            summary,
            meta: ProcessEventMeta {
                execution_id: bounded_optional_string(wire.execution_id),
                handle_id: bounded_optional_field(wire.handle_id),
                stream: Some(stream),
                line: Some(line),
                elapsed_ms: Some(wire.elapsed_ms),
                ..ProcessEventMeta::default()
            },
        },
    }
}

fn map_shell_run_finished(event: &RuntimeEventSnapshot) -> MappedZenEvent {
    let Ok(wire) = serde_json::from_str::<ShellRunFinishedWire>(&event.payload_json) else {
        return ignored(event, EventIgnoreReason::UnsupportedProjection);
    };
    let status = bounded_field(&wire.status);
    let mut summary = format!("shell finished status={status}");
    if let Some(exit_code) = wire.exit_code {
        summary.push_str(&format!(" exit_code={exit_code}"));
    }
    summary.push_str(&format!(" elapsed_ms={}", wire.elapsed_ms));
    if let Some(wakeup) = wire.wakeup_disposition.as_deref() {
        summary.push_str(&format!(" wakeup={wakeup}"));
    }
    let summary = bounded_summary(&summary);
    MappedZenEvent::ProcessFinished {
        sequence: event.sequence_no,
        projection: ProcessEventProjection {
            event_type: "shell.run.finished".to_owned(),
            summary,
            meta: ProcessEventMeta {
                execution_id: bounded_optional_string(wire.execution_id),
                handle_id: bounded_optional_field(wire.handle_id),
                status: Some(status),
                exit_code: wire.exit_code,
                elapsed_ms: Some(wire.elapsed_ms),
                artifact_id: bounded_optional_field(wire.artifact_id),
                wakeup_disposition: bounded_optional_field(wire.wakeup_disposition),
                ..ProcessEventMeta::default()
            },
        },
    }
}

fn map_skill_event(
    event: &RuntimeEventSnapshot,
    expected_turn_id: &str,
    status: &'static str,
    safe_summary: &'static str,
) -> MappedZenEvent {
    let Ok(wire) = serde_json::from_str::<SkillEventWire>(&event.payload_json) else {
        return ignored(event, EventIgnoreReason::UnsupportedProjection);
    };
    if wire
        .turn_id
        .as_deref()
        .is_some_and(|id| !id.is_empty() && id != expected_turn_id)
    {
        return ignored(event, EventIgnoreReason::WrongTurn);
    }
    let Some(skill_name) = wire
        .stable_skill_name
        .or(wire.skill_name)
        .filter(|name| is_safe_skill_code(name))
    else {
        return ignored(event, EventIgnoreReason::UnsupportedProjection);
    };
    let reason_codes = wire
        .reason_code
        .into_iter()
        .chain(wire.reason_codes)
        .filter(|code| {
            (code.starts_with("skill.") && is_safe_skill_code(code))
                || matches!(
                    code.as_str(),
                    "missing"
                        | "disabled"
                        | "blocked_scan"
                        | "inactive_lifecycle"
                        | "invalid_context"
                        | "platform_mismatch"
                        | "missing_required_toolset"
                        | "missing_required_tool"
                        | "fallback_toolset_available"
                        | "fallback_tool_available"
                        | "setup_needed"
                        | "budget_blocked"
                        | "context_budget"
                )
        })
        .take(16)
        .collect();
    MappedZenEvent::Skill {
        sequence: event.sequence_no,
        projection: SkillEventProjection {
            skill_name,
            status,
            reason_codes,
            safe_summary,
        },
    }
}

fn is_safe_skill_code(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 128
        && !value.starts_with('.')
        && !value.ends_with('.')
        && !value.contains("..")
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'))
}

fn bounded_partial_text(text: &str) -> String {
    const MAX_CHARS: usize = 4_000;
    let mut chars = text.chars();
    let bounded = chars.by_ref().take(MAX_CHARS).collect::<String>();
    if chars.next().is_some() {
        format!("{bounded}\n[partial output truncated]")
    } else {
        bounded
    }
}

fn safe_terminal_message(category: &str) -> String {
    match category {
        "timeout" => "model request timed out",
        "rate_limited" => "model request was rate limited",
        "unavailable" => "model service is temporarily unavailable",
        "authentication" => "model authentication failed",
        "invalid_request" => "model request was invalid",
        _ => "model call failed",
    }
    .to_owned()
}

fn decode<T: for<'de> Deserialize<'de>>(payload: &str) -> Result<T, BridgeError> {
    serde_json::from_str(payload)
        .map_err(|_| BridgeError::new(BridgeErrorKind::Internal, "acp.event.invalid"))
}

fn decode_projection<T: for<'de> Deserialize<'de>>(payload: &str) -> Result<T, BridgeError> {
    serde_json::from_str(payload).map_err(|_| invalid_tool_event())
}

fn correlate(
    actual_turn_id: &str,
    _expected_turn_id: &str,
    _sequence: u64,
) -> Result<(), BridgeError> {
    if actual_turn_id.is_empty() {
        return Err(BridgeError::new(
            BridgeErrorKind::Internal,
            "acp.event.invalid",
        ));
    }
    Ok(())
}

fn validate_approval(payload: &ApprovalWire) -> Result<(), BridgeError> {
    if payload.approval_request_id.is_empty() || payload.tool_call_id.is_empty() {
        return Err(invalid_tool_event());
    }
    Ok(())
}

fn validate_tool_turn(turn_id: &str) -> Result<(), BridgeError> {
    if turn_id.is_empty() {
        return Err(invalid_tool_event());
    }
    Ok(())
}

fn validate_tool_identity(tool_call_id: &str, tool_name: &str) -> Result<(), BridgeError> {
    if tool_call_id.is_empty() || tool_name.is_empty() {
        return Err(invalid_tool_event());
    }
    Ok(())
}

fn invalid_tool_event() -> BridgeError {
    BridgeError::new(
        BridgeErrorKind::Internal,
        "acp.tool_projection.invalid_event",
    )
}

fn ignored(event: &RuntimeEventSnapshot, reason: EventIgnoreReason) -> MappedZenEvent {
    MappedZenEvent::Ignored {
        sequence: event.sequence_no,
        reason,
    }
}

#[cfg(test)]
mod tests {
    use super::{map_zen_event, EventIgnoreReason, MappedZenEvent};
    use serde_json::json;
    use zen_agent_client::RuntimeEventSnapshot;

    fn event(event_type: &str, payload: serde_json::Value) -> RuntimeEventSnapshot {
        RuntimeEventSnapshot {
            session_id: "session-1".to_owned(),
            sequence_no: 7,
            event_type: event_type.to_owned(),
            payload_json: payload.to_string(),
            recorded_at: "2026-12-22T00:00:00Z".to_owned(),
            requested_after_sequence_no: 0,
            latest_sequence_no: 7,
            replay_kind: "live".to_owned(),
            stream_terminal: false,
        }
    }

    #[test]
    fn map_zen_event_maps_real_program_and_shell_event_payloads() {
        let progress = map_zen_event(
            &event(
                "program.run.progress",
                json!({
                    "execution_id": "exec-1",
                    "run_id": "run-1",
                    "program_id": "demo-program",
                    "subcommand": "run",
                    "classification": "read",
                    "elapsed_ms": 150,
                    "line_redacted": "line one"
                }),
            ),
            "turn-1",
        )
        .expect("progress maps");
        let MappedZenEvent::ProcessProgress {
            projection, ..
        } = progress
        else {
            panic!("expected ProcessProgress: {progress:?}");
        };
        assert_eq!(projection.event_type, "program.run.progress");
        assert_eq!(projection.meta.program_id.as_deref(), Some("demo-program"));
        assert_eq!(projection.meta.elapsed_ms, Some(150));
        assert_eq!(projection.meta.stream.as_deref(), Some("stderr"));
        assert_eq!(projection.meta.line.as_deref(), Some("line one"));
        assert!(projection.summary.contains("line one"));
        assert!(projection.summary.len() <= 600);

        let finished = map_zen_event(
            &event(
                "program.run.finished",
                json!({
                    "execution_id": "exec-1",
                    "handle_id": "prog_1",
                    "run_id": "run-1",
                    "program_id": "demo-program",
                    "outcome": "succeeded",
                    "reason_code": "ok",
                    "exit_code": 0,
                    "elapsed_ms": 1000,
                    "wakeup_disposition": "inline",
                    "artifact_id": "run_run-1"
                }),
            ),
            "turn-1",
        )
        .expect("finished maps");
        let MappedZenEvent::ProcessFinished {
            projection, ..
        } = finished
        else {
            panic!("expected ProcessFinished: {finished:?}");
        };
        assert_eq!(projection.event_type, "program.run.finished");
        assert_eq!(projection.meta.program_id.as_deref(), Some("demo-program"));
        assert_eq!(projection.meta.run_id.as_deref(), Some("run-1"));
        assert_eq!(projection.meta.execution_id.as_deref(), Some("exec-1"));
        assert_eq!(projection.meta.handle_id.as_deref(), Some("prog_1"));
        assert_eq!(projection.meta.outcome.as_deref(), Some("succeeded"));
        assert_eq!(projection.meta.reason_code.as_deref(), Some("ok"));
        assert_eq!(projection.meta.exit_code, Some(0));
        assert_eq!(projection.meta.elapsed_ms, Some(1000));
        assert_eq!(projection.meta.wakeup_disposition.as_deref(), Some("inline"));
        assert_eq!(projection.meta.artifact_id.as_deref(), Some("run_run-1"));
        assert!(projection.summary.contains("exit_code=0"), "{}", projection.summary);
        assert!(projection.summary.contains("wakeup=inline"), "{}", projection.summary);
        assert!(!projection.summary.contains("Some("), "{}", projection.summary);
        assert!(!projection.summary.contains("None"), "{}", projection.summary);

        let started = map_zen_event(
            &event(
                "shell.run.started",
                json!({
                    "execution_id": "exec-2",
                    "handle_id": "sh_2",
                    "command_preview": "echo hi",
                    "cwd_relative": "crates/app",
                    "classification": "read",
                    "timeout_secs": 300,
                    "promoted_async": true
                }),
            ),
            "turn-1",
        )
        .expect("shell started maps");
        let MappedZenEvent::ProcessProgress {
            projection, ..
        } = started
        else {
            panic!("expected ProcessProgress: {started:?}");
        };
        assert_eq!(projection.event_type, "shell.run.started");
        assert_eq!(projection.meta.command_preview.as_deref(), Some("echo hi"));
        assert_eq!(projection.meta.cwd_relative.as_deref(), Some("crates/app"));
        assert_eq!(projection.meta.timeout_secs, Some(300));
        assert_eq!(projection.meta.classification.as_deref(), Some("read"));
        assert_eq!(projection.meta.handle_id.as_deref(), Some("sh_2"));
        assert!(projection.summary.contains("timeout: 300s"), "{}", projection.summary);
        assert!(!projection.summary.contains("Some("), "{}", projection.summary);
        assert!(!projection.summary.contains("None"), "{}", projection.summary);

        let started_no_timeout = map_zen_event(
            &event(
                "shell.run.started",
                json!({
                    "command_preview": "echo hi",
                    "cwd_relative": "."
                }),
            ),
            "turn-1",
        )
        .expect("shell started without timeout maps");
        let MappedZenEvent::ProcessProgress {
            projection: no_timeout_proj,
            ..
        } = started_no_timeout
        else {
            panic!("expected ProcessProgress");
        };
        assert!(!no_timeout_proj.summary.contains("None"), "{}", no_timeout_proj.summary);

        let shell_progress = map_zen_event(
            &event(
                "shell.run.progress",
                json!({
                    "execution_id": "exec-2",
                    "handle_id": "sh_2",
                    "stream": "stdout",
                    "elapsed_ms": 120,
                    "line": "hello shell"
                }),
            ),
            "turn-1",
        )
        .expect("shell progress maps");
        let MappedZenEvent::ProcessProgress {
            projection, ..
        } = shell_progress
        else {
            panic!("expected ProcessProgress: {shell_progress:?}");
        };
        assert_eq!(projection.event_type, "shell.run.progress");
        assert_eq!(projection.meta.stream.as_deref(), Some("stdout"));
        assert_eq!(projection.meta.line.as_deref(), Some("hello shell"));
        assert_eq!(projection.meta.elapsed_ms, Some(120));
        assert!(projection.summary.contains("hello shell"));

        let shell_finished = map_zen_event(
            &event(
                "shell.run.finished",
                json!({
                    "execution_id": "exec-2",
                    "handle_id": "sh_2",
                    "status": "succeeded",
                    "exit_code": 0,
                    "elapsed_ms": 900,
                    "artifact_id": "shell_sh_2",
                    "stdout_bytes": 12,
                    "stderr_bytes": 0,
                    "truncated": false,
                    "wakeup_disposition": "notified"
                }),
            ),
            "turn-1",
        )
        .expect("shell finished maps");
        let MappedZenEvent::ProcessFinished {
            projection, ..
        } = shell_finished
        else {
            panic!("expected ProcessFinished: {shell_finished:?}");
        };
        assert_eq!(projection.event_type, "shell.run.finished");
        assert_eq!(projection.meta.status.as_deref(), Some("succeeded"));
        assert_eq!(projection.meta.exit_code, Some(0));
        assert_eq!(projection.meta.elapsed_ms, Some(900));
        assert_eq!(projection.meta.artifact_id.as_deref(), Some("shell_sh_2"));
        assert_eq!(projection.meta.wakeup_disposition.as_deref(), Some("notified"));
        assert!(projection.summary.contains("exit_code=0"), "{}", projection.summary);
        assert!(projection.summary.contains("wakeup=notified"), "{}", projection.summary);
        assert!(!projection.summary.contains("Some("), "{}", projection.summary);
        assert!(!projection.summary.contains("None"), "{}", projection.summary);

        let long_line = "中".repeat(1000);
        let long = map_zen_event(
            &event(
                "program.run.progress",
                json!({
                    "program_id": "demo",
                    "line_redacted": long_line
                }),
            ),
            "turn-1",
        )
        .expect("long progress maps");
        let MappedZenEvent::ProcessProgress {
            projection, ..
        } = long
        else {
            panic!("expected ProcessProgress");
        };
        assert!(projection.summary.len() <= 600, "{}", projection.summary.len());
        assert!(std::str::from_utf8(projection.summary.as_bytes()).is_ok());
        assert!(
            projection
                .meta
                .line
                .as_deref()
                .is_some_and(|line| line.len() <= 600)
        );
        let serialized = serde_json::to_string(&projection).expect("serialize projection");
        assert!(serialized.contains("program.run.progress"));
    }

    #[test]
    fn map_zen_event_ignores_malformed_process_event_without_aborting_turn() {
        let event_types = [
            "program.run.progress",
            "program.run.finished",
            "shell.run.started",
            "shell.run.progress",
            "shell.run.finished",
        ];
        for event_type in event_types {
            let malformed = RuntimeEventSnapshot {
                session_id: "session-1".to_owned(),
                sequence_no: 9,
                event_type: event_type.to_owned(),
                payload_json: "{not json".to_owned(),
                recorded_at: "2026-12-22T00:00:00Z".to_owned(),
                requested_after_sequence_no: 0,
                latest_sequence_no: 9,
                replay_kind: "live".to_owned(),
                stream_terminal: false,
            };
            let mapped = map_zen_event(&malformed, "turn-1").expect("malformed must not error");
            assert!(
                matches!(
                    mapped,
                    MappedZenEvent::Ignored {
                        reason: EventIgnoreReason::UnsupportedProjection,
                        ..
                    }
                ),
                "{event_type}: {mapped:?}"
            );
            let missing_fields = map_zen_event(&event(event_type, json!({})), "turn-1")
                .expect("missing fields must not error");
            assert!(
                matches!(
                    missing_fields,
                    MappedZenEvent::Ignored {
                        reason: EventIgnoreReason::UnsupportedProjection,
                        ..
                    }
                ),
                "{event_type}: {missing_fields:?}"
            );
            let wrong_type = map_zen_event(
                &event(event_type, json!({"line_redacted": 42, "line": 42})),
                "turn-1",
            )
            .expect("wrong field type must not error");
            assert!(
                matches!(
                    wrong_type,
                    MappedZenEvent::Ignored {
                        reason: EventIgnoreReason::UnsupportedProjection,
                        ..
                    }
                ),
                "{event_type}: {wrong_type:?}"
            );
        }
    }
}
