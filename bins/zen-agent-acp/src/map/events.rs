use serde::Deserialize;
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
    TurnCancelled {
        sequence: u64,
        session_id: String,
        turn_id: String,
        cancel_request_id: String,
    },
    ToolCall(ToolProjectionEvent),
    Ignored {
        sequence: u64,
        reason: EventIgnoreReason,
    },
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
        "AssistantThinkingDelta" | "ProviderUsageRecorded" | "PlanUpdated" | "SessionInfo" => {
            Ok(ignored(event, EventIgnoreReason::UnsupportedProjection))
        }
        _ => Ok(ignored(event, EventIgnoreReason::UnknownEvent)),
    }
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
