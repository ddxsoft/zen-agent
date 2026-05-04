use zen_agent_ports::WorkspacePort;

#[test]
fn adapter_implements_workspace_port() {
    let port = zen_agent_adapters::InMemoryWorkspacePort;
    assert_eq!(port.current_workspace().0, "default");
}
