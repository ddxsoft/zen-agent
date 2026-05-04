mod chat_model;
mod runtime_event_store;
mod session_store;

use zen_agent_domain::WorkspaceId;

pub use chat_model::ChatModelPort;
pub use runtime_event_store::RuntimeEventStorePort;
pub use session_store::SessionStorePort;

pub trait WorkspacePort {
    fn current_workspace(&self) -> WorkspaceId;
}
