use zen_agent_domain::WorkspaceId;
use zen_agent_ports::WorkspacePort;

struct FakePort;

impl WorkspacePort for FakePort {
    fn current_workspace(&self) -> WorkspaceId {
        WorkspaceId("ports".to_owned())
    }
}

#[test]
fn workspace_port_contract_is_implementable() {
    assert_eq!(FakePort.current_workspace().0, "ports");
}
