use zen_agent_domain::WorkspaceId;

pub fn bootstrap_workspace(id: &str) -> WorkspaceId {
    WorkspaceId(id.to_owned())
}
