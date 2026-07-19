use zen_agent_acp::map::{
    events::map_zen_event,
    tool_calls::{
        bound_tool_title, map_terminal_projection, project_tool_output, ToolFailureReason,
        ToolProjectionStatus, LEGACY_OUTPUT_UNAVAILABLE, TOOL_OUTPUT_MAX_BYTES,
        TOOL_OUTPUT_TRUNCATED_MARKER, TOOL_TITLE_MAX_BYTES,
    },
};
use zen_agent_client::RuntimeEventSnapshot;

fn event(payload: String) -> RuntimeEventSnapshot {
    RuntimeEventSnapshot {
        session_id: "zen-1".into(),
        sequence_no: 1,
        event_type: "ToolCallCompleted".into(),
        payload_json: payload,
        recorded_at: String::new(),
        requested_after_sequence_no: 0,
        latest_sequence_no: 1,
        replay_kind: String::new(),
        stream_terminal: false,
    }
}

#[test]
fn short_and_exact_limit_outputs_are_unchanged() {
    assert_eq!(project_tool_output(Some("short summary")), "short summary");

    let exact = "a".repeat(TOOL_OUTPUT_MAX_BYTES);
    let projected = project_tool_output(Some(&exact));
    assert_eq!(projected, exact);
    assert_eq!(projected.len(), TOOL_OUTPUT_MAX_BYTES);
    assert!(!projected.ends_with(TOOL_OUTPUT_TRUNCATED_MARKER));
}

#[test]
fn over_limit_output_is_truncated_with_marker_inside_final_limit() {
    let over = "a".repeat(TOOL_OUTPUT_MAX_BYTES + 1);
    let projected = project_tool_output(Some(&over));

    assert!(projected.ends_with(TOOL_OUTPUT_TRUNCATED_MARKER));
    assert_eq!(projected.len(), TOOL_OUTPUT_MAX_BYTES);
}

#[test]
fn multibyte_title_and_output_cut_points_remain_utf8_safe() {
    let title = format!("{}界", "a".repeat(TOOL_TITLE_MAX_BYTES - 1));
    let bounded_title = bound_tool_title(&title);
    assert!(bounded_title.len() <= TOOL_TITLE_MAX_BYTES);
    assert_eq!(bounded_title, "a".repeat(TOOL_TITLE_MAX_BYTES - 1));

    let budget = TOOL_OUTPUT_MAX_BYTES - TOOL_OUTPUT_TRUNCATED_MARKER.len();
    let output = format!("{}界{}", "a".repeat(budget - 1), "b".repeat(100));
    let projected = project_tool_output(Some(&output));
    assert!(projected.len() <= TOOL_OUTPUT_MAX_BYTES);
    assert!(projected.ends_with(TOOL_OUTPUT_TRUNCATED_MARKER));
    assert!(projected.is_char_boundary(projected.len()));
    assert!(!projected.contains('界'));
}

#[test]
fn nul_is_removed_before_sizing_and_nul_only_projection_stays_empty() {
    let exact_plus_nul = format!("{}\0", "a".repeat(TOOL_OUTPUT_MAX_BYTES));
    let projected = project_tool_output(Some(&exact_plus_nul));
    assert_eq!(projected, "a".repeat(TOOL_OUTPUT_MAX_BYTES));
    assert!(!projected.contains('\0'));
    assert!(!projected.ends_with(TOOL_OUTPUT_TRUNCATED_MARKER));

    assert_eq!(project_tool_output(Some("\0\0")), "");
}

#[test]
fn missing_and_originally_empty_projection_use_fixed_legacy_text() {
    assert_eq!(project_tool_output(None), LEGACY_OUTPUT_UNAVAILABLE);
    assert_eq!(project_tool_output(Some("")), LEGACY_OUTPUT_UNAVAILABLE);
}

#[test]
fn failed_and_unknown_outcomes_keep_fixed_status_while_summary_is_bounded() {
    let output = format!("{}\0secret", "x".repeat(TOOL_OUTPUT_MAX_BYTES + 100));
    let failed = map_terminal_projection("FAILED", Some(&output));
    assert_eq!(failed.status, ToolProjectionStatus::Failed);
    assert_eq!(failed.failure_reason, Some(ToolFailureReason::Failed));
    assert!(failed.output_summary.len() <= TOOL_OUTPUT_MAX_BYTES);
    assert!(!failed.output_summary.contains('\0'));
    assert!(failed
        .output_summary
        .ends_with(TOOL_OUTPUT_TRUNCATED_MARKER));

    let unknown = map_terminal_projection("future-outcome", Some("summary"));
    assert_eq!(unknown.status, ToolProjectionStatus::Failed);
    assert_eq!(
        unknown.failure_reason,
        Some(ToolFailureReason::UnknownOutcome)
    );
}

#[test]
fn title_exact_limit_is_unchanged_and_over_limit_is_byte_bounded() {
    let exact = "t".repeat(TOOL_TITLE_MAX_BYTES);
    assert_eq!(bound_tool_title(&exact), exact);

    let over = "t".repeat(TOOL_TITLE_MAX_BYTES + 1);
    let bounded = bound_tool_title(&over);
    assert_eq!(bounded, "t".repeat(TOOL_TITLE_MAX_BYTES));
    assert_eq!(bounded.len(), TOOL_TITLE_MAX_BYTES);
}

#[test]
fn mapper_never_retains_raw_or_structured_bait_fields() {
    let payload = serde_json::json!({
        "turn_id": "turn-1",
        "tool_call_id": "call-1",
        "tool_name": "shell",
        "outcome": "FAILED",
        "output_projection_json": "safe summary",
        "raw_input": "RAW_INPUT_BAIT",
        "raw_output": "RAW_OUTPUT_BAIT",
        "diff": "DIFF_BAIT",
        "terminal": "TERMINAL_BAIT",
        "locations": ["LOCATION_BAIT"],
    })
    .to_string();

    let mapped = map_zen_event(&event(payload), "turn-1").unwrap();
    let debug = format!("{mapped:?}");
    assert!(debug.contains("safe summary"));
    for bait in [
        "RAW_INPUT_BAIT",
        "RAW_OUTPUT_BAIT",
        "DIFF_BAIT",
        "TERMINAL_BAIT",
        "LOCATION_BAIT",
    ] {
        assert!(!debug.contains(bait));
    }
}
