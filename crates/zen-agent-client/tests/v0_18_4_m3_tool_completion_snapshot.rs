use zen_agent_client::{RuntimeEventPayloadError, RuntimeEventSnapshot};

fn completed_event(payload_json: &str) -> RuntimeEventSnapshot {
    RuntimeEventSnapshot {
        session_id: "session-1".to_owned(),
        sequence_no: 7,
        event_type: "ToolCallCompleted".to_owned(),
        payload_json: payload_json.to_owned(),
        recorded_at: "2026-08-12T00:00:00Z".to_owned(),
        requested_after_sequence_no: 6,
        latest_sequence_no: 7,
        replay_kind: "LIVE".to_owned(),
        stream_terminal: false,
    }
}

#[test]
fn projected_output_is_preferred_over_raw_output() {
    let event = completed_event(
        r#"{
          "tool_call_id":"tool-1",
          "task_id":"task-1",
          "tool_name":"native.fs.read",
          "outcome":"SUCCEEDED",
          "output_json":"RAW_SENTINEL",
          "output_projection_json":"safe projection"
        }"#,
    );

    let parsed = event.parse_tool_completion().unwrap();

    assert_eq!(parsed.tool_call_id, "tool-1");
    assert_eq!(parsed.task_id, "task-1");
    assert_eq!(parsed.tool_name, "native.fs.read");
    assert_eq!(parsed.outcome, "SUCCEEDED");
    assert_eq!(parsed.output_text, "safe projection");
    assert!(!format!("{parsed:?}").contains("RAW_SENTINEL"));
}

#[test]
fn raw_output_is_used_only_when_projected_output_is_missing_or_empty() {
    for projected in [None, Some("")] {
        let payload = serde_json::json!({
            "tool_call_id": "tool-1",
            "task_id": "task-1",
            "tool_name": "native.fs.read",
            "outcome": "SUCCEEDED",
            "output_json": "fallback output",
            "output_projection_json": projected,
            "unknown_secret": "IGNORED_UNKNOWN_SENTINEL"
        });

        let parsed = completed_event(&payload.to_string())
            .parse_tool_completion()
            .unwrap();

        assert_eq!(parsed.output_text, "fallback output");
        assert!(!format!("{parsed:?}").contains("IGNORED_UNKNOWN_SENTINEL"));
    }
}

#[test]
fn malformed_and_missing_required_fields_are_typed_failures() {
    assert_eq!(
        completed_event("{").parse_tool_completion(),
        Err(RuntimeEventPayloadError::Malformed)
    );

    for (field, payload) in [
        (
            "tool_call_id",
            serde_json::json!({
                "task_id": "task-1", "tool_name": "native.fs.read", "outcome": "SUCCEEDED"
            }),
        ),
        (
            "task_id",
            serde_json::json!({
                "tool_call_id": "tool-1", "tool_name": "native.fs.read", "outcome": "SUCCEEDED"
            }),
        ),
        (
            "tool_name",
            serde_json::json!({
                "tool_call_id": "tool-1", "task_id": "task-1", "outcome": "SUCCEEDED"
            }),
        ),
        (
            "outcome",
            serde_json::json!({
                "tool_call_id": "tool-1", "task_id": "task-1", "tool_name": "native.fs.read"
            }),
        ),
    ] {
        assert_eq!(
            completed_event(&payload.to_string()).parse_tool_completion(),
            Err(RuntimeEventPayloadError::MissingField(field)),
            "{field}"
        );
    }
}

#[test]
fn blank_required_fields_are_rejected() {
    let payload = serde_json::json!({
        "tool_call_id": " ",
        "task_id": "task-1",
        "tool_name": "native.fs.read",
        "outcome": "SUCCEEDED"
    });

    assert_eq!(
        completed_event(&payload.to_string()).parse_tool_completion(),
        Err(RuntimeEventPayloadError::MissingField("tool_call_id"))
    );
}
