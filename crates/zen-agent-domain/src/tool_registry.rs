use serde::{Deserialize, Serialize};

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
}
