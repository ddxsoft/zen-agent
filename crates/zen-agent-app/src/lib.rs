use zen_agent_core::bootstrap_workspace;
use zen_agent_domain::WorkspaceId;

pub fn build_bootstrap_workspace() -> WorkspaceId {
    bootstrap_workspace("default")
}
