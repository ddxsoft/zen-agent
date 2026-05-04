mod llm;
mod tools;

use zen_agent_domain::WorkspaceId;
use zen_agent_ports::WorkspacePort;

mod sqlite;

pub struct InMemoryWorkspacePort;
pub use llm::StubChatModel;
pub use sqlite::SqliteRuntimeStateStore;
pub use tools::{
    LegacyToolCompatibilityExecutor, NativeAndLegacyToolExecutor, NativeToolExecutor,
    StaticToolRegistry, StubToolExecutor,
};

impl WorkspacePort for InMemoryWorkspacePort {
    fn current_workspace(&self) -> WorkspaceId {
        WorkspaceId("default".to_owned())
    }
}
