use std::path::PathBuf;

use zen_agent_acp::{
    error::BridgeErrorKind,
    map::{
        events::map_zen_event,
        tool_calls::{
            map_terminal_projection_value, ToolFailureReason, ToolProjectionStatus,
            INVALID_OUTPUT_SUMMARY, OUTPUT_INVALID_CODE,
        },
    },
    session_runtime::{AcpSessionRegistry, AcpSessionState, SessionHealth},
};
use zen_agent_client::RuntimeEventSnapshot;

fn event(event_type: &str, payload: &str) -> RuntimeEventSnapshot {
    RuntimeEventSnapshot {
        session_id: "zen-1".into(),
        sequence_no: 8,
        event_type: event_type.into(),
        payload_json: payload.into(),
        recorded_at: String::new(),
        requested_after_sequence_no: 0,
        latest_sequence_no: 8,
        replay_kind: String::new(),
        stream_terminal: false,
    }
}

#[test]
fn malformed_tool_payload_uses_projection_invalid_event_code() {
    let error = map_zen_event(&event("ToolCallStarted", "not-json-secret"), "turn-1").unwrap_err();
    assert_eq!(error.public_code(), "acp.tool_projection.invalid_event");
}

#[test]
fn invalid_projection_becomes_fixed_failed_summary_without_raw_value() {
    let terminal = map_terminal_projection_value(
        "SUCCEEDED",
        Some(&serde_json::json!({"secret": "SECRET_OUTPUT_BAIT"})),
    );
    assert_eq!(terminal.status, ToolProjectionStatus::Failed);
    assert_eq!(terminal.failure_reason, Some(ToolFailureReason::Failed));
    assert_eq!(terminal.output_summary, INVALID_OUTPUT_SUMMARY);
    assert_eq!(terminal.diagnostic_reason, Some(OUTPUT_INVALID_CODE));
    assert!(!terminal.output_summary.contains("SECRET_OUTPUT_BAIT"));
}

#[test]
fn missing_or_null_projection_keeps_legacy_unavailable_behavior() {
    let missing = map_terminal_projection_value("SUCCEEDED", None);
    let null = map_terminal_projection_value("SUCCEEDED", Some(&serde_json::Value::Null));
    assert_eq!(missing.status, ToolProjectionStatus::Completed);
    assert_eq!(null.status, ToolProjectionStatus::Completed);
    assert_eq!(missing.output_summary, null.output_summary);
    assert_eq!(missing.diagnostic_reason, None);
}

#[test]
fn diagnostic_formatter_accepts_only_bounded_fields() {
    let line = zen_agent_acp::session_runtime::format_tool_projection_diagnostic(
        "acp.tool_projection.invalid_transition",
        8,
        "ToolCallStarted",
        42,
        false,
    );
    assert!(line.contains("acp.tool_projection.invalid_transition"));
    assert!(line.contains("sequence=8"));
    assert!(!line.contains("SECRET_COMMAND"));
    assert!(!line.contains("SECRET_PATH"));
    assert!(!line.contains("SECRET_OUTPUT"));
}

#[tokio::test]
async fn quarantine_preserves_specific_projection_reason_and_blocks_new_turn() {
    let registry = AcpSessionRegistry::new(1);
    registry
        .insert(AcpSessionState {
            acp_session_id: "acp-1".into(),
            zen_session_id: "zen-1".into(),
            authorization_root: PathBuf::from("E:/workspace"),
            working_directory: PathBuf::from("E:/workspace"),
            cursor: 7,
            health: SessionHealth::Ready,
            in_flight: None,
        })
        .await
        .unwrap();
    registry
        .quarantine_session("acp-1", "acp.tool_projection.invalid_transition")
        .await
        .unwrap();
    let state = registry.get_by_acp("acp-1").await.unwrap();
    assert_eq!(
        state.health,
        SessionHealth::Quarantined {
            reason_code: "acp.tool_projection.invalid_transition"
        }
    );
    let error = registry
        .begin_turn(
            "acp-1",
            zen_agent_acp::turn::InFlightTurn::new(
                "request-1".into(),
                "turn-1".into(),
                7,
                std::time::Duration::from_secs(1),
            ),
        )
        .await
        .unwrap_err();
    assert_eq!(error.kind(), BridgeErrorKind::Quarantined);
}
