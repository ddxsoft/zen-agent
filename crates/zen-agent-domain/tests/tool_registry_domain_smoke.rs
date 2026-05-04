use zen_agent_domain::{ToolExecutionMode, ToolInputSchema, ToolSpec};

#[test]
fn tool_spec_freezes_name_mode_and_schema_contract() {
    let spec = ToolSpec::native(
        "native.echo",
        "Echo text for smoke testing",
        ToolInputSchema::object(vec![("text".to_owned(), "string".to_owned())]),
    );

    assert_eq!(spec.name, "native.echo");
    assert_eq!(spec.execution_mode, ToolExecutionMode::Native);
    assert!(spec.input_schema.requires_field("text"));
    assert!(spec.is_high_frequency);
}
