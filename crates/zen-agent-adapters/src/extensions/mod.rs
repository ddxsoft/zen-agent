mod filesystem_skill_catalog;
mod filesystem_skill_package_writer;
mod local_plugin_executable_catalog;
mod local_skill_executable_catalog;
mod remote_registry_catalog;
pub(crate) mod skill_catalog_io;
mod static_extension_catalog;
mod workspace_skill_target_policy;

pub use filesystem_skill_catalog::FilesystemSkillCatalog;
pub use filesystem_skill_package_writer::FilesystemSkillPackageWriter;
pub use local_plugin_executable_catalog::local_plugin_executable_tool_spec_from_manifest;
pub use local_skill_executable_catalog::local_skill_executable_tool_spec_from_manifest;
pub use remote_registry_catalog::{
    normalize_remote_registry_index, verify_signed_mcp_registry_index, FileRemoteRegistryCatalog,
    HttpRemoteRegistryCatalog, McpRegistryIndexAllowlist, McpRegistryVerificationEvidence,
    McpRegistryVerificationOutcome, McpRegistryVerificationStatus, NormalizedRemoteRegistryIndex,
};
pub use static_extension_catalog::StaticExtensionCatalog;

pub use workspace_skill_target_policy::{
    WorkspaceSkillTargetPlan, WorkspaceSkillTargetPolicy, WorkspaceSkillTargetPolicyError,
};
