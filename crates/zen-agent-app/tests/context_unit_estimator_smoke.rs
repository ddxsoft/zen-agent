use zen_agent_domain::{ChatCompletionRequest, ModelMessage, ToolInputSchema, ToolSpec};

#[test]
fn char_fallback_estimator_is_revisioned_stable_and_accounts_request_parts_once() {
    let tool = ToolSpec::native(
        "native.echo",
        "Echo one value",
        ToolInputSchema::object(vec![]),
    );
    let request = ChatCompletionRequest {
        messages: vec![ModelMessage::system("abcd"), ModelMessage::user("efghijkl")],
        tools: vec![tool],
    };

    let first = zen_agent_app::estimate_request_units_for_test(&request, 7);
    let second = zen_agent_app::estimate_request_units_for_test(&request, 7);
    assert_eq!(first, second);
    assert_eq!(first.estimator_revision, 1);
    assert!(first.message_units >= 3);
    assert!(first.tool_schema_units > 0);
    assert_eq!(first.protocol_overhead_units, 7);
    assert_eq!(
        first.total_input_units,
        first
            .message_units
            .saturating_add(first.tool_schema_units)
            .saturating_add(first.protocol_overhead_units)
    );
}

#[test]
fn char_fallback_estimator_saturates_without_panicking() {
    let request = ChatCompletionRequest {
        messages: vec![ModelMessage::user("x".repeat(16_384))],
        tools: vec![],
    };
    let estimate = zen_agent_app::estimate_request_units_for_test(&request, u32::MAX);
    assert_eq!(estimate.total_input_units, u32::MAX);
}
