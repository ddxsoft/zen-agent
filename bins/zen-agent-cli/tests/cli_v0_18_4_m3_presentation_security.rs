use std::path::Path;

use zen_agent_cli::client::RuntimeEventSnapshot;
use zen_agent_presentation::{
    project_runtime_tool_completion, PresentationBlock, ProjectionSession, TOOL_RESULT_MAX_BYTES,
};

fn completed_event(payload_json: String) -> RuntimeEventSnapshot {
    RuntimeEventSnapshot {
        session_id: "session-1".to_owned(),
        sequence_no: 7,
        event_type: "ToolCallCompleted".to_owned(),
        payload_json,
        recorded_at: "2026-08-12T00:00:00Z".to_owned(),
        requested_after_sequence_no: 6,
        latest_sequence_no: 7,
        replay_kind: "LIVE".to_owned(),
        stream_terminal: false,
    }
}

#[test]
fn completed_tool_runtime_line_uses_bounded_projected_output() {
    let raw = format!(
        "{}M3_RAW_TOOL_SECRET",
        "x".repeat(TOOL_RESULT_MAX_BYTES + 1)
    );
    let event = completed_event(
        serde_json::json!({
            "tool_call_id": "tool-1",
            "task_id": "task-1",
            "tool_name": "native.fs.read",
            "outcome": "SUCCEEDED",
            "output_json": raw,
            "output_projection_json": "safe projected output"
        })
        .to_string(),
    );

    let line = zen_agent_cli::format_runtime_event_line(&event);

    assert!(line.contains("ToolCallCompleted"));
    assert!(line.contains("safe projected output"));
    assert!(!line.contains("M3_RAW_TOOL_SECRET"));
    assert!(!line.contains("output_projection_json"));
}

#[test]
fn malformed_completed_tool_payload_uses_fixed_omission_not_raw_json() {
    let event = completed_event("{M3_MALFORMED_PAYLOAD_SENTINEL".to_owned());

    let line = zen_agent_cli::format_runtime_event_line(&event);

    assert!(line.contains("ToolCallCompleted"));
    assert!(line.contains("payload_omitted") || line.contains("malformed"));
    assert!(!line.contains("M3_MALFORMED_PAYLOAD_SENTINEL"));
}

#[test]
fn cli_adapter_formats_only_the_projected_tool_result_block() {
    let event = completed_event(
        serde_json::json!({
            "tool_call_id": "tool-1",
            "task_id": "task-1",
            "tool_name": "native.fs.read",
            "outcome": "SUCCEEDED",
            "output_json": "safe result"
        })
        .to_string(),
    );
    let parsed = event.parse_tool_completion().unwrap();
    let mut session = ProjectionSession::new("m3-cli-tool-result");
    let document = project_runtime_tool_completion(&parsed, &mut session);
    let PresentationBlock::ToolResult(block) = &document.blocks[0] else {
        panic!("expected ToolResultBlock");
    };

    assert_eq!(
        zen_agent_cli::output::presentation::format_tool_result(&document).unwrap(),
        block.text
    );
}

#[test]
fn cli_source_has_no_raw_payload_or_legacy_tool_result_fallback() {
    assert!(!Path::new(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/src/output/tool_result_legacy.rs"
    ))
    .exists());
    let output_mod = include_str!("../src/output/mod.rs");
    assert!(!output_mod.contains("event.payload_json.clone()"));
    assert!(!output_mod.contains("tool_result_legacy"));
}
