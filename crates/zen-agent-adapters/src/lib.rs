use zen_agent_domain::WorkspaceId;
use zen_agent_ports::WorkspacePort;

pub struct InMemoryWorkspacePort;

impl WorkspacePort for InMemoryWorkspacePort {
    fn current_workspace(&self) -> WorkspaceId {
        WorkspaceId("default".to_owned())
    }
}
