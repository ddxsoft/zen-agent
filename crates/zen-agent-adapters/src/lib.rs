mod channels;
mod compatibility;
mod extensions;
mod llm;
mod policy;
mod tools;

use zen_agent_domain::WorkspaceId;
use zen_agent_ports::WorkspacePort;

mod sqlite;

pub struct InMemoryWorkspacePort;
pub use channels::{EmailChannelAdapter, FeishuChannelAdapter};
pub use compatibility::StaticCompatibilityCatalog;
pub use extensions::{FilesystemSkillCatalog, StaticExtensionCatalog};
pub use llm::{OpenAiCompatibleChatModel, StubChatModel};
pub use policy::{
    BuiltinPromptInjectionGuard, StaticPersonalPolicyEvaluator, StaticSandboxProfileCatalog,
};
pub use sqlite::SqliteRuntimeStateStore;
pub use tools::{
    BuiltinToolOutputCompactor, CompositeToolRegistry, LegacyCompatToolRegistry,
    LegacyToolCompatibilityExecutor, NativeAndLegacyToolExecutor, NativeToolExecutor,
    StaticNativeToolRegistry, StaticToolRegistry, StubToolExecutor, ToolRegistrySource,
};

impl WorkspacePort for InMemoryWorkspacePort {
    fn current_workspace(&self) -> WorkspaceId {
        WorkspaceId("default".to_owned())
    }
}
