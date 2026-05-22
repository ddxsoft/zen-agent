use anyhow::{anyhow, Result};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct McpServerId(String);

impl McpServerId {
    pub fn new(value: impl Into<String>) -> Result<Self> {
        let value = value.into();
        if value.is_empty()
            || value.len() > 64
            || !value
                .chars()
                .all(|ch| ch.is_ascii_alphanumeric() || ch == '-' || ch == '_')
        {
            return Err(anyhow!(
                "mcp server_id must be 1-64 ASCII alnum, dash, or underscore characters"
            ));
        }
        Ok(Self(value))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn source_name(&self) -> String {
        format!("mcp:{}", self.0)
    }

    pub fn normalized_tool_name(&self, raw_tool_name: &str) -> Result<String> {
        let raw_tool_name = raw_tool_name.trim();
        if raw_tool_name.is_empty()
            || raw_tool_name.len() > 128
            || raw_tool_name.contains(char::is_whitespace)
            || raw_tool_name.contains('/')
            || raw_tool_name.contains('\\')
        {
            return Err(anyhow!("mcp raw tool name is invalid"));
        }
        Ok(format!("mcp.{}.{}", self.0, raw_tool_name))
    }

    pub fn normalized_resource_uri(&self, raw_uri: &str) -> Result<String> {
        let raw_uri = raw_uri.trim();
        if raw_uri.is_empty() || raw_uri.len() > 512 {
            return Err(anyhow!("mcp resource uri is invalid"));
        }
        Ok(format!("mcp://{}/{}", self.0, raw_uri))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum McpTransport {
    Stdio,
}

impl McpTransport {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Stdio => "stdio",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum McpConnectionState {
    NotStarted,
    Ready,
    Degraded,
    Blocked,
}

impl McpConnectionState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::NotStarted => "not_started",
            Self::Ready => "ready",
            Self::Degraded => "degraded",
            Self::Blocked => "blocked",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum McpReadOnlyMode {
    ReadOnly,
    Blocked,
}

impl McpReadOnlyMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::ReadOnly => "read_only",
            Self::Blocked => "blocked",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum McpServerReadinessState {
    Configured,
    Disabled,
    InvalidConfig,
    SetupNeeded,
    TrustBlocked,
    CatalogVisible,
    Degraded,
    Conflicted,
}

impl McpServerReadinessState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Configured => "configured",
            Self::Disabled => "disabled",
            Self::InvalidConfig => "invalid_config",
            Self::SetupNeeded => "setup_needed",
            Self::TrustBlocked => "trust_blocked",
            Self::CatalogVisible => "catalog_visible",
            Self::Degraded => "degraded",
            Self::Conflicted => "conflicted",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum McpReadinessReasonCode {
    ConfigDisabled,
    InvalidShape,
    InvalidTransport,
    ReadOnlyRequired,
    CommandBlocked,
    TrustMissingPolicy,
    TrustBlocked,
    CatalogConflict,
    CatalogUnavailable,
    StaticReady,
    RuntimeConnectionDegraded,
    ResourcePrefixBlocked,
    ResourceReadSucceeded,
    ToolInvokeSucceeded,
    OutputTruncated,
}

impl McpReadinessReasonCode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::ConfigDisabled => "mcp.config.disabled",
            Self::InvalidShape => "mcp.config.invalid_shape",
            Self::InvalidTransport => "mcp.config.invalid_transport",
            Self::ReadOnlyRequired => "mcp.config.read_only_required",
            Self::CommandBlocked => "mcp.config.command_blocked",
            Self::TrustMissingPolicy => "mcp.trust.missing_policy",
            Self::TrustBlocked => "mcp.trust.blocked",
            Self::CatalogConflict => "mcp.catalog.conflict",
            Self::CatalogUnavailable => "mcp.catalog.unavailable",
            Self::StaticReady => "mcp.config.static_ready",
            Self::RuntimeConnectionDegraded => "mcp.runtime.connection_degraded",
            Self::ResourcePrefixBlocked => "mcp.resource.prefix_blocked",
            Self::ResourceReadSucceeded => "mcp.resource.read_succeeded",
            Self::ToolInvokeSucceeded => "mcp.tool.invoke_succeeded",
            Self::OutputTruncated => "mcp.output.truncated",
        }
    }
}
