mod service_shell;

use zen_agent_core::bootstrap_workspace;
use zen_agent_domain::WorkspaceId;

pub use service_shell::{
    HealthSnapshot, ServiceShellAppService, SessionShellSnapshot, VersionSnapshot,
};

pub fn build_bootstrap_workspace() -> WorkspaceId {
    bootstrap_workspace("default")
}
