use zen_agent_acp::map::{
    events::{map_zen_event, EventIgnoreReason, MappedZenEvent, ToolProjectionEvent},
    tool_calls::{
        ToolFailureReason, ToolProjectionStatus, ToolTerminalProjection, LEGACY_OUTPUT_UNAVAILABLE,
    },
};
use zen_agent_acp::permission::ApprovalResolution;
use zen_agent_client::RuntimeEventSnapshot;

fn event(sequence: u64, event_type: &str, payload: &str) -> RuntimeEventSnapshot {
    RuntimeEventSnapshot {
        session_id: "zen-1".into(),
        sequence_no: sequence,
        event_type: event_type.into(),
        payload_json: payload.into(),
        recorded_at: String::new(),
        requested_after_sequence_no: 0,
        latest_sequence_no: sequence,
        replay_kind: String::new(),
        stream_terminal: false,
    }
}

#[test]
fn maps_requested_started_and_succeeded_completion_for_current_turn() {
    assert_eq!(
        map_zen_event(
            &event(
                8,
                "ToolCallRequested",
                r#"{"turn_id":"turn-1","tool_call_id":"call-1","tool_name":"read_file"}"#,
            ),
            "turn-1",
        )
        .unwrap(),
        MappedZenEvent::ToolCall(ToolProjectionEvent::Requested {
            sequence: 8,
            turn_id: "turn-1".into(),
            tool_call_id: "call-1".into(),
            title: "read_file".into(),
        })
    );
    assert_eq!(
        map_zen_event(
            &event(
                9,
                "ToolCallStarted",
                r#"{"turn_id":"turn-1","tool_call_id":"call-1","tool_name":"read_file"}"#,
            ),
            "turn-1",
        )
        .unwrap(),
        MappedZenEvent::ToolCall(ToolProjectionEvent::Started {
            sequence: 9,
            turn_id: "turn-1".into(),
            tool_call_id: "call-1".into(),
            title: "read_file".into(),
        })
    );
    assert_eq!(
        map_zen_event(
            &event(
                10,
                "ToolCallCompleted",
                r#"{"turn_id":"turn-1","tool_call_id":"call-1","tool_name":"read_file","outcome":"SUCCEEDED","output_projection_json":"done"}"#,
            ),
            "turn-1",
        )
        .unwrap(),
        MappedZenEvent::ToolCall(ToolProjectionEvent::Completed {
            sequence: 10,
            turn_id: "turn-1".into(),
            tool_call_id: "call-1".into(),
            title: "read_file".into(),
            terminal: ToolTerminalProjection {
                status: ToolProjectionStatus::Completed,
                failure_reason: None,
                output_summary: "done".into(),
                diagnostic_reason: None,
            },
        })
    );
}

#[test]
fn maps_locked_terminal_outcomes_and_unknown_fail_closed() {
    let cases = [
        ("SUCCEEDED", ToolProjectionStatus::Completed, None),
        (
            "DENIED",
            ToolProjectionStatus::Failed,
            Some(ToolFailureReason::Denied),
        ),
        (
            "REJECTED",
            ToolProjectionStatus::Failed,
            Some(ToolFailureReason::Failed),
        ),
        (
            "FAILED",
            ToolProjectionStatus::Failed,
            Some(ToolFailureReason::Failed),
        ),
        (
            "CANCELLED",
            ToolProjectionStatus::Failed,
            Some(ToolFailureReason::Cancelled),
        ),
        (
            "future-status-with-sensitive-detail",
            ToolProjectionStatus::Failed,
            Some(ToolFailureReason::UnknownOutcome),
        ),
        (
            "",
            ToolProjectionStatus::Failed,
            Some(ToolFailureReason::UnknownOutcome),
        ),
    ];

    for (outcome, expected_status, expected_reason) in cases {
        let payload = serde_json::json!({
            "turn_id": "turn-1",
            "tool_call_id": "call-1",
            "tool_name": "shell",
            "outcome": outcome,
            "output_projection_json": "summary",
        })
        .to_string();
        let mapped = map_zen_event(&event(12, "ToolCallCompleted", &payload), "turn-1").unwrap();

        let MappedZenEvent::ToolCall(ToolProjectionEvent::Completed { terminal, .. }) = mapped
        else {
            panic!("expected completed tool projection");
        };
        assert_eq!(terminal.status, expected_status, "outcome {outcome:?}");
        assert_eq!(
            terminal.failure_reason, expected_reason,
            "outcome {outcome:?}"
        );
        assert_eq!(terminal.output_summary, "summary");
        assert!(!format!("{terminal:?}").contains("sensitive-detail"));
    }
}

#[test]
fn ignores_wrong_turn_before_projection_and_rejects_missing_identity() {
    let wrong = map_zen_event(
        &event(
            20,
            "ToolCallCompleted",
            r#"{"turn_id":"other-turn","tool_call_id":"call-secret","tool_name":"secret-tool","outcome":"SUCCEEDED","output_projection_json":"SECRET_OUTPUT"}"#,
        ),
        "turn-1",
    )
    .unwrap();
    assert_eq!(
        wrong,
        MappedZenEvent::Ignored {
            sequence: 20,
            reason: EventIgnoreReason::WrongTurn,
        }
    );
    let debug = format!("{wrong:?}");
    assert!(!debug.contains("SECRET_OUTPUT"));
    assert!(!debug.contains("secret-tool"));

    for payload in [
        r#"{"tool_call_id":"call-1","tool_name":"shell"}"#,
        r#"{"turn_id":"turn-1","tool_name":"shell"}"#,
        r#"{"turn_id":"turn-1","tool_call_id":"call-1"}"#,
    ] {
        let error = map_zen_event(&event(21, "ToolCallRequested", payload), "turn-1").unwrap_err();
        assert_eq!(error.public_code(), "acp.tool_projection.invalid_event");
    }
}

#[test]
fn legacy_completion_uses_unavailable_summary_and_never_raw_output() {
    let mapped = map_zen_event(
        &event(
            30,
            "ToolCallCompleted",
            r#"{"turn_id":"turn-1","tool_call_id":"call-1","tool_name":"shell","outcome":"FAILED","output_json":"RAW_SECRET_BAIT"}"#,
        ),
        "turn-1",
    )
    .unwrap();
    let debug = format!("{mapped:?}");
    assert!(!debug.contains("RAW_SECRET_BAIT"));

    let MappedZenEvent::ToolCall(ToolProjectionEvent::Completed { terminal, .. }) = mapped else {
        panic!("expected completed tool projection");
    };
    assert_eq!(terminal.output_summary, LEGACY_OUTPUT_UNAVAILABLE);
}

#[test]
fn malformed_and_unknown_events_preserve_existing_contract() {
    let error =
        map_zen_event(&event(40, "ToolCallStarted", "not-json-secret"), "turn-1").unwrap_err();
    assert_eq!(error.public_code(), "acp.tool_projection.invalid_event");
    assert!(!error.to_string().contains("secret"));

    assert_eq!(
        map_zen_event(
            &event(41, "FutureToolEvent", r#"{"secret":"bait"}"#),
            "turn-1"
        )
        .unwrap(),
        MappedZenEvent::Ignored {
            sequence: 41,
            reason: EventIgnoreReason::UnknownEvent,
        }
    );
}

#[test]
fn approval_events_with_missing_correlation_use_projection_error_code() {
    for payload in [
        r#"{"turn_id":"turn-1","tool_call_id":"tool-1"}"#,
        r#"{"turn_id":"turn-1","approval_request_id":"approval-1"}"#,
        r#"{"approval_request_id":"approval-1","tool_call_id":"tool-1"}"#,
    ] {
        let error = map_zen_event(&event(41, "ApprovalRequired", payload), "turn-1").unwrap_err();
        assert_eq!(error.public_code(), "acp.tool_projection.invalid_event");
    }
}

#[test]
fn approval_events_preserve_expiry_and_promote_exact_resolutions() {
    assert_eq!(
        map_zen_event(
            &event(
                42,
                "ApprovalRequired",
                r#"{"approval_request_id":"approval-1","turn_id":"turn-1","tool_call_id":"tool-1","expires_at":"2026-07-20T00:02:00Z"}"#,
            ),
            "turn-1",
        )
        .unwrap(),
        MappedZenEvent::ApprovalRequired {
            sequence: 42,
            approval_request_id: "approval-1".into(),
            turn_id: "turn-1".into(),
            tool_call_id: "tool-1".into(),
            expires_at: Some("2026-07-20T00:02:00Z".into()),
        }
    );

    for (sequence, decision, resolution) in [
        (43, "approved", ApprovalResolution::Approved),
        (44, "deny", ApprovalResolution::Denied),
    ] {
        let payload = serde_json::json!({
            "approval_request_id": "approval-1",
            "turn_id": "turn-1",
            "tool_call_id": "tool-1",
            "decision": decision,
        })
        .to_string();
        assert_eq!(
            map_zen_event(&event(sequence, "ApprovalResolved", &payload), "turn-1").unwrap(),
            MappedZenEvent::ApprovalResolved {
                sequence,
                approval_request_id: "approval-1".into(),
                turn_id: "turn-1".into(),
                tool_call_id: "tool-1".into(),
                resolution,
            }
        );
    }
}

#[test]
fn unknown_approval_resolution_is_ignored() {
    assert_eq!(
        map_zen_event(
            &event(
                45,
                "ApprovalResolved",
                r#"{"approval_request_id":"approval-1","turn_id":"turn-1","tool_call_id":"tool-1","decision":"future"}"#,
            ),
            "turn-1",
        )
        .unwrap(),
        MappedZenEvent::Ignored {
            sequence: 45,
            reason: EventIgnoreReason::UnsupportedProjection,
        }
    );
}

#[test]
fn completion_wire_source_does_not_declare_legacy_output_json() {
    let source = include_str!("../src/map/events.rs");
    let completed = source
        .split("struct ToolCallCompletedWire")
        .nth(1)
        .expect("completion wire")
        .split('}')
        .next()
        .expect("completion wire body");
    assert!(!completed.contains("output_json"));
}
