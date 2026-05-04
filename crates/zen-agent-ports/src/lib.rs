use zen_agent_domain::WorkspaceId;

pub trait WorkspacePort {
    fn current_workspace(&self) -> WorkspaceId;
}
