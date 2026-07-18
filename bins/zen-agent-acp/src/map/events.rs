use serde::Deserialize;
use zen_agent_client::RuntimeEventSnapshot;

use crate::error::{BridgeError, BridgeErrorKind};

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
    },
    ApprovalDenied {
        sequence: u64,
        approval_request_id: String,
        turn_id: String,
        tool_call_id: String,
    },
    Completed {
        sequence: u64,
    },
    Ignored {
        sequence: u64,
        reason: EventIgnoreReason,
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
struct ApprovalWire {
    approval_request_id: String,
    #[serde(default)]
    turn_id: String,
    #[serde(default)]
    tool_call_id: String,
    #[serde(default)]
    decision: String,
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
        "ApprovalRequired" => {
            let payload: ApprovalWire = decode(&event.payload_json)?;
            validate_approval(&payload)?;
            correlate(&payload.turn_id, expected_turn_id, event.sequence_no)?;
            if payload.turn_id != expected_turn_id {
                return Ok(ignored(event, EventIgnoreReason::WrongTurn));
            }
            Ok(MappedZenEvent::ApprovalRequired {
                sequence: event.sequence_no,
                approval_request_id: payload.approval_request_id,
                turn_id: payload.turn_id,
                tool_call_id: payload.tool_call_id,
            })
        }
        "ApprovalResolved" => {
            let payload: ApprovalWire = decode(&event.payload_json)?;
            validate_approval(&payload)?;
            correlate(&payload.turn_id, expected_turn_id, event.sequence_no)?;
            if payload.turn_id != expected_turn_id {
                return Ok(ignored(event, EventIgnoreReason::WrongTurn));
            }
            if payload.decision.eq_ignore_ascii_case("denied")
                || payload.decision.eq_ignore_ascii_case("deny")
            {
                Ok(MappedZenEvent::ApprovalDenied {
                    sequence: event.sequence_no,
                    approval_request_id: payload.approval_request_id,
                    turn_id: payload.turn_id,
                    tool_call_id: payload.tool_call_id,
                })
            } else {
                Ok(ignored(event, EventIgnoreReason::UnsupportedProjection))
            }
        }
        "AssistantThinkingDelta"
        | "ProviderUsageRecorded"
        | "ToolCallStarted"
        | "ToolCallCompleted"
        | "PlanUpdated"
        | "SessionInfo" => Ok(ignored(event, EventIgnoreReason::UnsupportedProjection)),
        _ => Ok(ignored(event, EventIgnoreReason::UnknownEvent)),
    }
}

fn decode<T: for<'de> Deserialize<'de>>(payload: &str) -> Result<T, BridgeError> {
    serde_json::from_str(payload)
        .map_err(|_| BridgeError::new(BridgeErrorKind::Internal, "acp.event.invalid"))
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
        return Err(BridgeError::new(
            BridgeErrorKind::Internal,
            "acp.event.invalid",
        ));
    }
    Ok(())
}

fn ignored(event: &RuntimeEventSnapshot, reason: EventIgnoreReason) -> MappedZenEvent {
    MappedZenEvent::Ignored {
        sequence: event.sequence_no,
        reason,
    }
}
