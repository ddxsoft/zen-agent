use zen_agent_client::{
    AssistantDeltaSnapshot, ProgramRunProgressSnapshot, RuntimeEventPayloadError,
    RuntimeEventSnapshot,
};

fn event(payload_json: &str) -> RuntimeEventSnapshot {
    RuntimeEventSnapshot {
        session_id: "session-1".to_owned(),
        sequence_no: 7,
        event_type: "AssistantDelta".to_owned(),
        payload_json: payload_json.to_owned(),
        recorded_at: "now".to_owned(),
        requested_after_sequence_no: 6,
        latest_sequence_no: 7,
        replay_kind: "LIVE".to_owned(),
        stream_terminal: false,
    }
}

#[test]
fn parses_typed_assistant_delta() {
    assert_eq!(
        event(r#"{"stream_id":"turn-7","delta_text":"hello"}"#).parse_assistant_delta(),
        Ok(AssistantDeltaSnapshot {
            stream_id: "turn-7".to_owned(),
            accumulated_text: "hello".to_owned(),
        })
    );
}

#[test]
fn defaults_missing_stream_id() {
    assert_eq!(
        event(r#"{"delta_text":"hello"}"#).parse_assistant_delta(),
        Ok(AssistantDeltaSnapshot {
            stream_id: "turn-default".to_owned(),
            accumulated_text: "hello".to_owned(),
        })
    );
}

#[test]
fn rejects_malformed_payload_without_exposing_content() {
    assert_eq!(
        event("not-json-secret").parse_assistant_delta(),
        Err(RuntimeEventPayloadError::Malformed)
    );
}

#[test]
fn rejects_missing_delta_text() {
    assert_eq!(
        event(r#"{"stream_id":"turn-7"}"#).parse_assistant_delta(),
        Err(RuntimeEventPayloadError::MissingField("delta_text"))
    );
}

#[test]
fn parses_typed_program_run_progress_and_rejects_malformed_or_missing() {
    let mut progress_event = event(
        r#"{"run_id":"run_42","program_id":"anim","subcommand":"shot generate","elapsed_ms":1200,"line_redacted":"rendering frame 12/24"}"#,
    );
    progress_event.event_type = "program.run.progress".to_owned();
    assert_eq!(
        progress_event.parse_program_run_progress(),
        Ok(ProgramRunProgressSnapshot {
            run_id: "run_42".to_owned(),
            program_id: "anim".to_owned(),
            subcommand: Some("shot generate".to_owned()),
            elapsed_ms: 1200,
            line_redacted: "rendering frame 12/24".to_owned(),
        })
    );

    let mut fallback_event =
        event(r#"{"run_id":"run_43","program_id":"anim","redacted_line":"step 2"}"#);
    fallback_event.event_type = "program.run.progress".to_owned();
    assert_eq!(
        fallback_event.parse_program_run_progress(),
        Ok(ProgramRunProgressSnapshot {
            run_id: "run_43".to_owned(),
            program_id: "anim".to_owned(),
            subcommand: None,
            elapsed_ms: 0,
            line_redacted: "step 2".to_owned(),
        })
    );

    let mut missing_line = event(r#"{"run_id":"run_44","program_id":"anim"}"#);
    missing_line.event_type = "program.run.progress".to_owned();
    assert_eq!(
        missing_line.parse_program_run_progress(),
        Err(RuntimeEventPayloadError::MissingField("line_redacted"))
    );

    let mut malformed = event("not-json");
    malformed.event_type = "program.run.progress".to_owned();
    assert_eq!(
        malformed.parse_program_run_progress(),
        Err(RuntimeEventPayloadError::Malformed)
    );
}
