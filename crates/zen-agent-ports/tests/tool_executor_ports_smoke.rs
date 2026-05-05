#[test]
fn tool_execution_context_carries_workspace_root() {
    let context = zen_agent_ports::ToolExecutionContext::test_default();

    assert_eq!(context.workspace_id, "default");
    assert!(context.workspace_root.ends_with("workspace-root"));
}
