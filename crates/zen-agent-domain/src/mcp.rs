use std::collections::BTreeSet;

use anyhow::{anyhow, ensure, Result};
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;

use crate::RuntimeResolutionEvidence;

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

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpOAuthTokenBindingInput {
    pub workspace_id: crate::WorkspaceId,
    pub server_id: McpServerId,
    pub issuer: String,
    pub client_id: String,
    pub scopes: Vec<String>,
    pub audience: Option<String>,
    pub config_digest: String,
    pub metadata_digest: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct McpOAuthTokenBinding {
    pub workspace_id: crate::WorkspaceId,
    pub server_id: McpServerId,
    pub issuer: String,
    pub client_id: String,
    pub scopes: Vec<String>,
    pub audience: Option<String>,
    pub config_digest: String,
    pub metadata_digest: String,
}

impl McpOAuthTokenBinding {
    pub fn new(input: McpOAuthTokenBindingInput) -> Result<Self> {
        let issuer = input.issuer.trim().to_owned();
        ensure!(
            issuer.starts_with("https://") && issuer.len() <= 2048,
            "mcp oauth issuer must be an https URL"
        );

        let client_id = input.client_id.trim().to_owned();
        ensure!(
            !client_id.is_empty() && client_id.len() <= 256,
            "mcp oauth client_id must be 1-256 characters"
        );

        ensure!(!input.scopes.is_empty(), "mcp oauth scopes must not be empty");
        let mut seen = BTreeSet::new();
        let mut scopes = Vec::with_capacity(input.scopes.len());
        for scope in input.scopes {
            let scope = scope.trim().to_owned();
            ensure!(!scope.is_empty(), "mcp oauth scopes must not contain empty values");
            ensure!(
                scope.len() <= 256 && !scope.chars().any(char::is_whitespace),
                "mcp oauth scopes must be non-whitespace tokens up to 256 characters"
            );
            ensure!(
                seen.insert(scope.clone()),
                "mcp oauth scopes must not contain duplicates"
            );
            scopes.push(scope);
        }
        scopes.sort();

        ensure_sha256_digest("config_digest", &input.config_digest)?;
        ensure_sha256_digest("metadata_digest", &input.metadata_digest)?;

        Ok(Self {
            workspace_id: input.workspace_id,
            server_id: input.server_id,
            issuer,
            client_id,
            scopes,
            audience: input.audience.map(|value| value.trim().to_owned()),
            config_digest: input.config_digest,
            metadata_digest: input.metadata_digest,
        })
    }

    pub fn matches(&self, other: &Self) -> bool {
        self == other
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum McpAuthorizationState {
    AuthorizationRequired,
    Authorized,
    RefreshRequired,
    Revoked,
    Failed,
}

impl McpAuthorizationState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::AuthorizationRequired => "authorization_required",
            Self::Authorized => "authorized",
            Self::RefreshRequired => "refresh_required",
            Self::Revoked => "revoked",
            Self::Failed => "failed",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct McpOAuthAuthorizationRecord {
    pub binding: McpOAuthTokenBinding,
    pub state: McpAuthorizationState,
    pub created_at: OffsetDateTime,
    pub expires_at: Option<OffsetDateTime>,
    pub reason_code: Option<String>,
    pub updated_at: OffsetDateTime,
}

impl McpOAuthAuthorizationRecord {
    pub fn new(
        binding: McpOAuthTokenBinding,
        state: McpAuthorizationState,
        created_at: OffsetDateTime,
        expires_at: Option<OffsetDateTime>,
        reason_code: Option<String>,
    ) -> Result<Self> {
        if let Some(expires_at) = expires_at {
            ensure!(
                expires_at >= created_at,
                "mcp oauth authorization expiry must not be before creation"
            );
        }

        Ok(Self {
            binding,
            state,
            created_at,
            expires_at,
            reason_code,
            updated_at: created_at,
        })
    }

    pub fn with_state(
        mut self,
        state: McpAuthorizationState,
        reason_code: Option<String>,
        updated_at: OffsetDateTime,
    ) -> Self {
        self.state = state;
        self.reason_code = reason_code;
        self.updated_at = updated_at;
        self
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct McpOAuthTokenMaterial {
    access_token: String,
    refresh_token: Option<String>,
    expires_at: Option<OffsetDateTime>,
}

impl McpOAuthTokenMaterial {
    pub fn new(
        access_token: String,
        refresh_token: Option<String>,
        expires_at: Option<OffsetDateTime>,
    ) -> Result<Self> {
        ensure!(
            !access_token.trim().is_empty(),
            "mcp oauth access token must not be empty"
        );
        Ok(Self {
            access_token,
            refresh_token,
            expires_at,
        })
    }

    pub fn access_token(&self) -> &str {
        &self.access_token
    }

    pub fn refresh_token(&self) -> Option<&str> {
        self.refresh_token.as_deref()
    }

    pub fn expires_at(&self) -> Option<OffsetDateTime> {
        self.expires_at
    }
}

fn ensure_sha256_digest(label: &str, value: &str) -> Result<()> {
    ensure!(
        value.len() == 64 && value.chars().all(|ch| ch.is_ascii_hexdigit()),
        "mcp oauth {label} must be a 64-character SHA-256 hex digest"
    );
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum McpTransport {
    Stdio,
    Http,
    Sse,
}

impl McpTransport {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Stdio => "stdio",
            Self::Http => "http",
            Self::Sse => "sse",
        }
    }

    pub fn parse(value: &str) -> Result<Self> {
        match value {
            "stdio" => Ok(Self::Stdio),
            "http" => Ok(Self::Http),
            "sse" => Ok(Self::Sse),
            _ => Err(anyhow!("unsupported mcp transport: {value}")),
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
    TransportUnsupported,
    EndpointInvalid,
    TlsRequired,
    LocalhostDenied,
    NetworkEgressDenied,
    CredentialRefMissing,
    TrustTransportDenied,
    TrustNetworkEgressDenied,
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
            Self::TransportUnsupported => "mcp.transport.unsupported",
            Self::EndpointInvalid => "mcp.transport.endpoint.invalid",
            Self::TlsRequired => "mcp.transport.tls_required",
            Self::LocalhostDenied => "mcp.transport.localhost_denied",
            Self::NetworkEgressDenied => "mcp.transport.network_egress_denied",
            Self::CredentialRefMissing => "mcp.transport.credential_ref_missing",
            Self::TrustTransportDenied => "mcp.trust.transport_denied",
            Self::TrustNetworkEgressDenied => "mcp.trust.network_egress_denied",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum McpOperatorAction {
    List,
    Inspect,
    Enable,
    Disable,
    Check,
}

impl McpOperatorAction {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::List => "list",
            Self::Inspect => "inspect",
            Self::Enable => "enable",
            Self::Disable => "disable",
            Self::Check => "check",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum McpOperatorServerRuntimeState {
    Enabled,
    Disabled,
    Checking,
    Ready,
    Degraded,
    Blocked,
}

impl McpOperatorServerRuntimeState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Enabled => "enabled",
            Self::Disabled => "disabled",
            Self::Checking => "checking",
            Self::Ready => "ready",
            Self::Degraded => "degraded",
            Self::Blocked => "blocked",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum McpOperatorReasonCode {
    ConfigReady,
    ConfigDisabled,
    ConfigInvalid,
    TrustBlocked,
    CredentialMissing,
    CheckStarted,
    CheckSucceeded,
    CheckFailed,
    CatalogConflict,
    ResourceDegraded,
    ToolDegraded,
    TransportConnectFailed,
    TransportTlsFailed,
    TransportUnauthorized,
    TransportTimeout,
    TransportProtocolInvalid,
    CatalogDegraded,
    RuntimeSetupNeeded,
    OutputTruncated,
}

impl McpOperatorReasonCode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::ConfigReady => "mcp.operator.config.ready",
            Self::ConfigDisabled => "mcp.operator.config.disabled",
            Self::ConfigInvalid => "mcp.operator.config.invalid",
            Self::TrustBlocked => "mcp.operator.trust.blocked",
            Self::CredentialMissing => "mcp.operator.credential.missing",
            Self::CheckStarted => "mcp.operator.check.started",
            Self::CheckSucceeded => "mcp.operator.check.succeeded",
            Self::CheckFailed => "mcp.operator.check.failed",
            Self::CatalogConflict => "mcp.operator.catalog.conflict",
            Self::ResourceDegraded => "mcp.operator.resource.degraded",
            Self::ToolDegraded => "mcp.operator.tool.degraded",
            Self::TransportConnectFailed => "mcp.operator.transport.connect_failed",
            Self::TransportTlsFailed => "mcp.operator.transport.tls_failed",
            Self::TransportUnauthorized => "mcp.operator.transport.unauthorized",
            Self::TransportTimeout => "mcp.operator.transport.timeout",
            Self::TransportProtocolInvalid => "mcp.operator.transport.protocol_invalid",
            Self::CatalogDegraded => "mcp.operator.catalog.degraded",
            Self::RuntimeSetupNeeded => "mcp.operator.runtime.setup_needed",
            Self::OutputTruncated => "mcp.operator.output.truncated",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct McpServerEnabledOverride {
    pub workspace_id: String,
    pub server_id: String,
    pub enabled: bool,
    pub disabled_reason: Option<String>,
    pub updated_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct McpServerCheckEvidence {
    pub evidence_id: String,
    pub workspace_id: String,
    pub server_id: String,
    pub config_digest: String,
    pub runtime_state: String,
    pub reason_code: String,
    pub message: String,
    pub credential_refs: Vec<String>,
    pub trust_state: Option<String>,
    pub startup_result: String,
    pub timeout_ms: u64,
    pub tool_count: u32,
    pub resource_count: u32,
    pub degraded_resource_count: u32,
    pub degraded_tool_count: u32,
    pub transport: String,
    pub endpoint_summary: Option<String>,
    pub network_egress_posture: String,
    pub tls_policy: String,
    pub response_byte_bound: u64,
    pub transport_error_category: Option<String>,
    pub redaction_marker: String,
    pub checked_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub runtime_resolution: Option<RuntimeResolutionEvidence>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct McpServerOperatorSnapshot {
    pub server_id: String,
    pub display_name: String,
    pub enabled: bool,
    pub transport: String,
    pub endpoint_summary: Option<String>,
    pub network_egress_posture: String,
    pub tls_policy: String,
    pub runtime_state: String,
    pub reason_code: String,
    pub config_digest: String,
    pub startup_policy: String,
    pub read_only: bool,
    pub credential_refs: Vec<String>,
    pub trust_state: Option<String>,
    pub allowed_tool_name_prefixes: Vec<String>,
    pub allowed_resource_uri_prefixes: Vec<String>,
    pub latest_check: Option<McpServerCheckEvidence>,
    pub next_action: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub runtime_resolution: Option<RuntimeResolutionEvidence>,
}

/// Sanitized MCP tool descriptor persisted in catalog snapshots.
/// Must not contain secret values, raw server payloads, or mutable tool output.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct McpCatalogSanitizedToolDescriptor {
    pub name: String,
    pub description: String,
    pub input_schema_json: String,
    pub read_only: bool,
}

/// Sanitized MCP resource descriptor persisted in catalog snapshots.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct McpCatalogSanitizedResourceDescriptor {
    pub uri: String,
    pub name: String,
    pub content_type: Option<String>,
}

/// Bounded catalog snapshot keyed by workspace, server, config digest, and policy revision.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct McpCatalogSnapshot {
    pub workspace_id: String,
    pub server_id: String,
    pub config_digest: String,
    pub policy_revision: String,
    pub tools: Vec<McpCatalogSanitizedToolDescriptor>,
    pub resources: Vec<McpCatalogSanitizedResourceDescriptor>,
    pub tool_count: u32,
    pub resource_count: u32,
    pub degraded_tool_count: u32,
    pub degraded_resource_count: u32,
    pub captured_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct McpCatalogSnapshotQuery {
    pub workspace_id: String,
    pub server_id: String,
    pub config_digest: String,
    pub policy_revision: String,
}
