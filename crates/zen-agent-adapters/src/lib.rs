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
    classify_glob_pattern as classify_glob_pattern_for_test,
    classify_shell_command, classify_shell_command as classify_shell_command_for_test,
    classify_workspace_path, classify_workspace_path as classify_workspace_path_for_test,
    BuiltinToolOutputCompactor, CompositeToolRegistry, LegacyCompatToolRegistry,
    LegacyToolCompatibilityExecutor, NativeAndLegacyToolExecutor, NativeToolExecutor,
    PathSafetyClassification, ShellCommandClassification, StaticNativeToolRegistry,
    StaticToolRegistry, StubToolExecutor, ToolRegistrySource,
};

impl WorkspacePort for InMemoryWorkspacePort {
    fn current_workspace(&self) -> WorkspaceId {
        WorkspaceId("default".to_owned())
    }
}
