use anyhow::{ensure, Result};
use serde::{Deserialize, Serialize};

use crate::McpServerId;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum McpToolRiskClass {
    ReadOnly,
    WriteWorkspace,
    VcsMutation,
    WriteExternal,
}

impl McpToolRiskClass {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::ReadOnly => "read_only",
            Self::WriteWorkspace => "write_workspace",
            Self::VcsMutation => "vcs_mutation",
            Self::WriteExternal => "write_external",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct McpToolGrant {
    server_id: McpServerId,
    normalized_tool_name: String,
    risk_class: McpToolRiskClass,
    sandbox_profile: Option<String>,
}

impl McpToolGrant {
    pub fn new(
        server_id: McpServerId,
        normalized_tool_name: String,
        risk_class: McpToolRiskClass,
        sandbox_profile: Option<String>,
    ) -> Result<Self> {
        ensure!(risk_class != McpToolRiskClass::WriteExternal, "write_external is never grantable");
        let normalized_tool_name = normalized_tool_name.trim().to_owned();
        let expected_prefix = format!("mcp.{}.", server_id.as_str());
        ensure!(
            normalized_tool_name.starts_with(&expected_prefix)
                && normalized_tool_name.len() <= 256
                && !normalized_tool_name.chars().any(char::is_whitespace),
            "normalized_tool_name must be an exact normalized MCP tool name"
        );
        let sandbox_profile = sandbox_profile.map(|value| value.trim().to_owned()).filter(|value| !value.is_empty());
        if matches!(risk_class, McpToolRiskClass::WriteWorkspace | McpToolRiskClass::VcsMutation) {
            ensure!(sandbox_profile.is_some(), "sandboxed stdio grant requires a sandbox profile");
        }
        Ok(Self { server_id, normalized_tool_name, risk_class, sandbox_profile })
    }

    pub fn server_id(&self) -> &McpServerId { &self.server_id }
    pub fn normalized_tool_name(&self) -> &str { &self.normalized_tool_name }
    pub fn risk_class(&self) -> McpToolRiskClass { self.risk_class }
    pub fn sandbox_profile(&self) -> Option<&str> { self.sandbox_profile.as_deref() }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ToolExecutionMode {
    Native,
    LegacyCompat,
}

impl ToolExecutionMode {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Native => "NATIVE",
            Self::LegacyCompat => "LEGACY_COMPAT",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ToolBackend {
    NativeBuiltin,
    LegacyCompat,
    Mcp,
    McpStdio,
    LocalPluginExecutable,
    LocalSkillExecutable,
}

impl ToolBackend {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::NativeBuiltin => "native_builtin",
            Self::LegacyCompat => "legacy_compat",
            Self::Mcp => "mcp",
            Self::McpStdio => "mcp_stdio",
            Self::LocalPluginExecutable => "local_plugin_executable",
            Self::LocalSkillExecutable => "local_skill_executable",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ToolCategory {
    System,
    Filesystem,
    Shell,
    Memory,
    Scheduler,
    Integration,
    Agent,
    Legacy,
}

impl ToolCategory {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::System => "system",
            Self::Filesystem => "filesystem",
            Self::Shell => "shell",
            Self::Memory => "memory",
            Self::Scheduler => "scheduler",
            Self::Integration => "integration",
            Self::Agent => "agent",
            Self::Legacy => "legacy",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ToolScope {
    ModelVisible,
    CliRpcOnly,
    InternalOnly,
}

impl ToolScope {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::ModelVisible => "model_visible",
            Self::CliRpcOnly => "cli_rpc_only",
            Self::InternalOnly => "internal_only",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ToolPermissionLevel {
    None,
    Read,
    Write,
    Execute,
    Dangerous,
}

impl ToolPermissionLevel {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Read => "read",
            Self::Write => "write",
            Self::Execute => "execute",
            Self::Dangerous => "dangerous",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ToolSource {
    StaticBuiltin,
    LegacyCompat,
    Mcp,
    Plugin,
    SkillPackage,
}

impl ToolSource {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::StaticBuiltin => "static_builtin",
            Self::LegacyCompat => "legacy_compat",
            Self::Mcp => "mcp",
            Self::Plugin => "plugin",
            Self::SkillPackage => "skill_package",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ExecutableSourceKind {
    PluginLocal,
    SkillPackageLocal,
}

impl ExecutableSourceKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::PluginLocal => "plugin.local",
            Self::SkillPackageLocal => "skill_package.local",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ExecutableSourceState {
    Configured,
    Disabled,
    InvalidManifest,
    SetupNeeded,
    TrustBlocked,
    SandboxBlocked,
    ApprovalRequired,
    CatalogVisible,
    Degraded,
    Conflicted,
}

impl ExecutableSourceState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Configured => "configured",
            Self::Disabled => "disabled",
            Self::InvalidManifest => "invalid_manifest",
            Self::SetupNeeded => "setup_needed",
            Self::TrustBlocked => "trust_blocked",
            Self::SandboxBlocked => "sandbox_blocked",
            Self::ApprovalRequired => "approval_required",
            Self::CatalogVisible => "catalog_visible",
            Self::Degraded => "degraded",
            Self::Conflicted => "conflicted",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ExecutableSourceReasonCode {
    ConfigDisabled,
    ManifestInvalidShape,
    ManifestMissingToolMetadata,
    TrustMissingPolicy,
    TrustBlocked,
    SandboxMissingCapability,
    ApprovalRequired,
    CatalogConflict,
    CatalogVisible,
    RuntimeDegraded,
    RuntimeSetupNeeded,
    OutputTruncated,
    ExecutionSucceeded,
    ExecutionFailed,
}

impl ExecutableSourceReasonCode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::ConfigDisabled => "executable_source.config.disabled",
            Self::ManifestInvalidShape => "executable_source.manifest.invalid_shape",
            Self::ManifestMissingToolMetadata => "executable_source.manifest.missing_tool_metadata",
            Self::TrustMissingPolicy => "executable_source.trust.missing_policy",
            Self::TrustBlocked => "executable_source.trust.blocked",
            Self::SandboxMissingCapability => "executable_source.sandbox.missing_capability",
            Self::ApprovalRequired => "executable_source.approval.required",
            Self::CatalogConflict => "executable_source.catalog.conflict",
            Self::CatalogVisible => "executable_source.catalog.visible",
            Self::RuntimeDegraded => "executable_source.runtime.degraded",
            Self::RuntimeSetupNeeded => "executable_source.runtime.setup_needed",
            Self::OutputTruncated => "executable_source.output.truncated",
            Self::ExecutionSucceeded => "executable_source.execution.succeeded",
            Self::ExecutionFailed => "executable_source.execution.failed",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ToolAvailability {
    Available,
    Unavailable,
    SetupNeeded,
    Disabled,
    Degraded,
}

impl ToolAvailability {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Available => "available",
            Self::Unavailable => "unavailable",
            Self::SetupNeeded => "setup_needed",
            Self::Disabled => "disabled",
            Self::Degraded => "degraded",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolInputSchema {
    pub required_fields: Vec<ToolInputField>,
}

impl ToolInputSchema {
    pub fn object(fields: Vec<(String, String)>) -> Self {
        Self {
            required_fields: fields
                .into_iter()
                .map(|(name, value_type)| ToolInputField { name, value_type })
                .collect(),
        }
    }

    pub fn requires_field(&self, name: &str) -> bool {
        self.required_fields.iter().any(|field| field.name == name)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolInputField {
    pub name: String,
    pub value_type: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolSpec {
    pub name: String,
    pub description: String,
    pub execution_mode: ToolExecutionMode,
    pub backend: ToolBackend,
    pub input_schema: ToolInputSchema,
    pub is_high_frequency: bool,
    pub category: ToolCategory,
    pub scope: ToolScope,
    pub permission_level: ToolPermissionLevel,
    pub toolset: String,
    pub required_sandbox_capabilities: Vec<String>,
    pub requires_approval_hint: bool,
    pub max_result_bytes: Option<usize>,
    pub default_compaction_rule: String,
    pub concurrency_safe: bool,
    pub source: ToolSource,
    pub availability: ToolAvailability,
}

impl ToolSpec {
    pub fn native(
        name: impl Into<String>,
        description: impl Into<String>,
        input_schema: ToolInputSchema,
    ) -> Self {
        Self {
            name: name.into(),
            description: description.into(),
            execution_mode: ToolExecutionMode::Native,
            backend: ToolBackend::NativeBuiltin,
            input_schema,
            is_high_frequency: true,
            category: ToolCategory::System,
            scope: ToolScope::ModelVisible,
            permission_level: ToolPermissionLevel::None,
            toolset: "core".to_owned(),
            required_sandbox_capabilities: Vec::new(),
            requires_approval_hint: false,
            max_result_bytes: Some(16 * 1024),
            default_compaction_rule: "builtin_default".to_owned(),
            concurrency_safe: true,
            source: ToolSource::StaticBuiltin,
            availability: ToolAvailability::Available,
        }
    }

    pub fn legacy_compat(
        name: impl Into<String>,
        description: impl Into<String>,
        input_schema: ToolInputSchema,
    ) -> Self {
        Self {
            name: name.into(),
            description: description.into(),
            execution_mode: ToolExecutionMode::LegacyCompat,
            backend: ToolBackend::LegacyCompat,
            input_schema,
            is_high_frequency: false,
            category: ToolCategory::Legacy,
            scope: ToolScope::ModelVisible,
            permission_level: ToolPermissionLevel::None,
            toolset: "legacy".to_owned(),
            required_sandbox_capabilities: Vec::new(),
            requires_approval_hint: false,
            max_result_bytes: Some(16 * 1024),
            default_compaction_rule: "builtin_default".to_owned(),
            concurrency_safe: true,
            source: ToolSource::LegacyCompat,
            availability: ToolAvailability::Available,
        }
    }

    pub fn with_category(mut self, category: ToolCategory) -> Self {
        self.category = category;
        self
    }

    pub fn with_backend(mut self, backend: ToolBackend) -> Self {
        self.backend = backend;
        self
    }

    pub fn with_scope(mut self, scope: ToolScope) -> Self {
        self.scope = scope;
        self
    }

    pub fn with_permission_level(mut self, permission_level: ToolPermissionLevel) -> Self {
        self.permission_level = permission_level;
        self
    }

    pub fn with_toolset(mut self, toolset: impl Into<String>) -> Self {
        self.toolset = toolset.into();
        self
    }

    pub fn with_required_sandbox_capabilities(mut self, capabilities: Vec<String>) -> Self {
        self.required_sandbox_capabilities = capabilities;
        self
    }

    pub fn with_requires_approval_hint(mut self, requires_approval_hint: bool) -> Self {
        self.requires_approval_hint = requires_approval_hint;
        self
    }

    pub fn with_max_result_bytes(mut self, max_result_bytes: Option<usize>) -> Self {
        self.max_result_bytes = max_result_bytes;
        self
    }

    pub fn with_default_compaction_rule(
        mut self,
        default_compaction_rule: impl Into<String>,
    ) -> Self {
        self.default_compaction_rule = default_compaction_rule.into();
        self
    }

    pub fn with_concurrency_safe(mut self, concurrency_safe: bool) -> Self {
        self.concurrency_safe = concurrency_safe;
        self
    }

    pub fn with_availability(mut self, availability: ToolAvailability) -> Self {
        self.availability = availability;
        self
    }
}
