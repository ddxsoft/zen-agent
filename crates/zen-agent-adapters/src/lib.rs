mod llm;

use zen_agent_domain::WorkspaceId;
use zen_agent_ports::WorkspacePort;

mod sqlite;

pub struct InMemoryWorkspacePort;
pub use llm::StubChatModel;
pub use sqlite::SqliteRuntimeStateStore;

impl WorkspacePort for InMemoryWorkspacePort {
    fn current_workspace(&self) -> WorkspaceId {
        WorkspaceId("default".to_owned())
    }
}
