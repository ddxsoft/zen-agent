use zen_agent_presentation::{
    allowlist_str, project_malformed_payload, project_unknown_runtime_event, ProjectionWarning,
    Sensitivity, UNKNOWN_PAYLOAD_OMITTED_MARKER,
};

#[test]
fn unknown_event_keeps_type_sequence_and_fixed_omission_marker() {
    let (block, warning) = project_unknown_runtime_event("BrandNewEvent", 99);
    assert_eq!(block.event_type, "BrandNewEvent");
    assert_eq!(block.meta.sequence_no, Some(99));
    assert_eq!(block.omission_marker, UNKNOWN_PAYLOAD_OMITTED_MARKER);
    assert!(matches!(
        warning,
        ProjectionWarning::UnknownEventType { event_type } if event_type == "BrandNewEvent"
    ));
}

#[test]
fn malformed_payload_degrades_to_warning_not_programmer_error() {
    let (block, warning) = project_malformed_payload("AssistantDelta", 7);
    assert_eq!(block.event_type, "AssistantDelta");
    assert_eq!(block.omission_marker, UNKNOWN_PAYLOAD_OMITTED_MARKER);
    assert!(matches!(
        warning,
        ProjectionWarning::MalformedPayload { event_type } if event_type == "AssistantDelta"
    ));
    assert_eq!(block.meta.sensitivity, Sensitivity::OperatorSafe);
}

#[test]
fn allowlist_missing_field_returns_warning_without_raw_json() {
    let value = serde_json::json!({"other": {"credential": "sk-secret-sentinel"}});
    let err = allowlist_str(&value, "delta_text").unwrap_err();
    assert!(matches!(
        &err,
        ProjectionWarning::MissingField {
            block_kind: "payload",
            field: "delta_text"
        }
    ));
    let text = format!("{err:?}");
    assert!(!text.contains("sk-secret-sentinel"));
    assert!(!text.contains("credential"));
}

#[test]
fn allowlist_reads_only_the_requested_string_field() {
    let value = serde_json::json!({
        "delta_text": "operator-safe",
        "credential": "sk-secret-sentinel",
        "unknown": {"raw": true}
    });
    assert_eq!(
        allowlist_str(&value, "delta_text").unwrap(),
        "operator-safe"
    );
}
