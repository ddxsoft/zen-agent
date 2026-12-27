use anyhow::{ensure, Result};
use serde::{Deserialize, Serialize};

use crate::{is_sensitive_workspace_path, McpServerId, SecurityDigest};

fn is_valid_mcp_grant_approval_mode(approval_mode: &str) -> bool {
    matches!(approval_mode, "single_use" | "once_or_session")
}

fn deserialize_optional_approval_mode<'de, D>(
    deserializer: D,
) -> std::result::Result<Option<String>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let value = Option::<String>::deserialize(deserializer)?;
    if let Some(mode) = value.as_deref() {
        if !is_valid_mcp_grant_approval_mode(mode) {
            return Err(serde::de::Error::custom(
                "approval_mode must be single_use or once_or_session",
            ));
        }
    }
    Ok(value)
}

fn deserialize_optional_config_digest<'de, D>(
    deserializer: D,
) -> std::result::Result<Option<String>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    Option::<String>::deserialize(deserializer)?
        .map(|digest| {
            SecurityDigest::parse(&digest)
                .map(|parsed| parsed.as_str().to_owned())
                .map_err(serde::de::Error::custom)
        })
        .transpose()
}

/// Hardened relative subdirectory rule for MCP stdio write grants: returns a
/// normalized POSIX relative path that never addresses the workspace root or
/// sensitive workspace locations.
pub fn normalize_mcp_mutation_scope(raw: &str) -> Result<String> {
    const INVALID: &str = "mcp.mutation_scope.invalid";
    ensure!(!raw.is_empty(), INVALID);
    ensure!(raw.trim() == raw, INVALID);
    ensure!(
        !raw.chars().any(char::is_control) && !raw.contains(['\\', ':']),
        INVALID
    );
    ensure!(!raw.starts_with('/') && !raw.ends_with('/'), INVALID);
    ensure!(!is_sensitive_workspace_path(raw), INVALID);

    let mut segments = raw.split('/');
    let first = segments.next().unwrap_or_default();
    for segment in std::iter::once(first).chain(segments) {
        ensure!(
            !segment.is_empty() && segment != "." && segment != "..",
            INVALID
        );
        ensure!(!segment.ends_with(['.', ' ']), INVALID);
        ensure!(
            !matches!(
                segment.to_ascii_lowercase().as_str(),
                ".zen-agent" | ".git" | ".ssh" | ".env" | ".vscode" | ".idea"
            ),
            INVALID
        );
        let stem = segment
            .split('.')
            .next()
            .unwrap_or_default()
            .trim_end_matches(['.', ' '])
            .to_ascii_uppercase();
        ensure!(
            !matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
                && !(stem.len() == 4
                    && (stem.starts_with("COM") || stem.starts_with("LPT"))
                    && (b'1'..=b'9').contains(&stem.as_bytes()[3])),
            INVALID
        );
    }
    Ok(raw.to_owned())
}

/// Hardened Origin normalization for remote HTTP/SSE MCP write grants.
/// Enforces TLS by default, permitting `http://` only for exact loopback hosts
/// (`localhost`, `127.0.0.1`, `[::1]`) when `allow_localhost` is true.
pub fn normalize_mcp_network_scope(endpoint_url: &str, allow_localhost: bool) -> Result<String> {
    const INVALID: &str = "mcp.network_scope.invalid";
    const WRITE_REQUIRES_TLS: &str = "mcp.config.write_requires_tls";

    ensure!(!endpoint_url.is_empty(), INVALID);
    ensure!(endpoint_url.trim() == endpoint_url, INVALID);
    ensure!(!endpoint_url.chars().any(char::is_control), INVALID);

    let parsed = url::Url::parse(endpoint_url).map_err(|_| anyhow::anyhow!(INVALID))?;
    ensure!(
        parsed.username().is_empty() && parsed.password().is_none(),
        INVALID
    );
    ensure!(matches!(parsed.scheme(), "http" | "https"), INVALID);
    let Some(host) = parsed.host() else {
        anyhow::bail!(INVALID);
    };
    let is_loopback = match host {
        url::Host::Domain(domain) => domain.eq_ignore_ascii_case("localhost"),
        url::Host::Ipv4(ip) => ip.is_loopback(),
        url::Host::Ipv6(ip) => ip.is_loopback(),
    };
    if parsed.scheme() == "http" {
        ensure!(allow_localhost && is_loopback, WRITE_REQUIRES_TLS);
    }

    let origin = parsed.origin().ascii_serialization();
    ensure!(origin != "null" && !origin.is_empty(), INVALID);
    Ok(origin)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum McpToolRiskClass {
    Unknown,
    ReadOnly,
    WriteWorkspace,
    VcsMutation,
    WriteExternal,
}

impl McpToolRiskClass {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Unknown => "unknown",
            Self::ReadOnly => "read_only",
            Self::WriteWorkspace => "write_workspace",
            Self::VcsMutation => "vcs_mutation",
            Self::WriteExternal => "write_external",
        }
    }

    pub fn parse_canonical(value: &str) -> Result<Self> {
        match value {
            "read_only" => Ok(Self::ReadOnly),
            "write_workspace" => Ok(Self::WriteWorkspace),
            "vcs_mutation" => Ok(Self::VcsMutation),
            "write_external" => Ok(Self::WriteExternal),
            _ => anyhow::bail!("unknown or ungrantable McpToolRiskClass value"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
struct RawMcpToolGrant {
    server_id: McpServerId,
    normalized_tool_name: String,
    risk_class: McpToolRiskClass,
    sandbox_profile: Option<String>,
    workspace_scope: Option<String>,
    network_scope: Option<String>,
    max_input_bytes: Option<usize>,
    max_output_bytes: Option<usize>,
    #[serde(default, deserialize_with = "deserialize_optional_approval_mode")]
    approval_mode: Option<String>,
    expires_at: Option<String>,
    policy_revision: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_optional_config_digest"
    )]
    config_digest: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "RawMcpToolGrant")]
pub struct McpToolGrant {
    server_id: McpServerId,
    normalized_tool_name: String,
    risk_class: McpToolRiskClass,
    sandbox_profile: Option<String>,
    workspace_scope: Option<String>,
    network_scope: Option<String>,
    max_input_bytes: Option<usize>,
    max_output_bytes: Option<usize>,
    #[serde(default, deserialize_with = "deserialize_optional_approval_mode")]
    approval_mode: Option<String>,
    expires_at: Option<String>,
    policy_revision: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_optional_config_digest"
    )]
    config_digest: Option<String>,
}

impl TryFrom<RawMcpToolGrant> for McpToolGrant {
    type Error = anyhow::Error;

    fn try_from(raw: RawMcpToolGrant) -> Result<Self> {
        let normalized_tool_name = raw.normalized_tool_name.trim().to_owned();
        let expected_prefix = format!("mcp.{}.", raw.server_id.as_str());
        ensure!(
            normalized_tool_name.starts_with(&expected_prefix)
                && normalized_tool_name.len() <= 256
                && !normalized_tool_name.chars().any(char::is_whitespace),
            "normalized_tool_name must be an exact normalized MCP tool name"
        );
        let sandbox_profile = raw
            .sandbox_profile
            .map(|value| value.trim().to_owned())
            .filter(|value| !value.is_empty());

        match raw.risk_class {
            McpToolRiskClass::Unknown => {
                anyhow::bail!("unknown risk_class is never grantable");
            }
            McpToolRiskClass::ReadOnly => {}
            McpToolRiskClass::WriteWorkspace => {
                ensure!(
                    sandbox_profile.is_some(),
                    "sandboxed stdio grant requires a sandbox profile"
                );
                if let Some(net) = raw.network_scope.as_deref() {
                    ensure!(
                        matches!(net, "none" | "no_external_access"),
                        "workspace write grant network_scope must be none or no_external_access"
                    );
                }
            }
            McpToolRiskClass::WriteExternal | McpToolRiskClass::VcsMutation => {
                ensure!(
                    sandbox_profile.as_deref() == Some("EXTERNAL_MUTATION"),
                    "remote mutation grant requires EXTERNAL_MUTATION sandbox profile"
                );
                ensure!(
                    raw.workspace_scope.is_none(),
                    "remote mutation grant must not declare workspace_scope"
                );
                let net = raw
                    .network_scope
                    .as_deref()
                    .ok_or_else(|| anyhow::anyhow!("remote mutation grant requires network_scope"))?;
                let canonical = normalize_mcp_network_scope(net, true)?;
                ensure!(
                    canonical == net,
                    "remote mutation grant network_scope must be a canonical origin"
                );
                ensure!(
                    raw.approval_mode.as_deref() == Some("single_use"),
                    "remote mutation grant requires single_use approval_mode"
                );
            }
        }

        Ok(Self {
            server_id: raw.server_id,
            normalized_tool_name,
            risk_class: raw.risk_class,
            sandbox_profile,
            workspace_scope: raw.workspace_scope,
            network_scope: raw.network_scope,
            max_input_bytes: raw.max_input_bytes,
            max_output_bytes: raw.max_output_bytes,
            approval_mode: raw.approval_mode,
            expires_at: raw.expires_at,
            policy_revision: raw.policy_revision,
            config_digest: raw.config_digest,
        })
    }
}

impl McpToolGrant {
    pub fn new(
        server_id: McpServerId,
        normalized_tool_name: String,
        risk_class: McpToolRiskClass,
        sandbox_profile: Option<String>,
    ) -> Result<Self> {
        ensure!(
            risk_class != McpToolRiskClass::Unknown,
            "unknown risk_class is never grantable"
        );
        let normalized_tool_name = normalized_tool_name.trim().to_owned();
        let expected_prefix = format!("mcp.{}.", server_id.as_str());
        ensure!(
            normalized_tool_name.starts_with(&expected_prefix)
                && normalized_tool_name.len() <= 256
                && !normalized_tool_name.chars().any(char::is_whitespace),
            "normalized_tool_name must be an exact normalized MCP tool name"
        );
        let sandbox_profile = sandbox_profile
            .map(|value| value.trim().to_owned())
            .filter(|value| !value.is_empty());
        match risk_class {
            McpToolRiskClass::WriteWorkspace => {
                ensure!(
                    sandbox_profile.is_some(),
                    "sandboxed stdio grant requires a sandbox profile"
                );
            }
            McpToolRiskClass::WriteExternal | McpToolRiskClass::VcsMutation => {
                ensure!(
                    sandbox_profile.as_deref() == Some("EXTERNAL_MUTATION"),
                    "remote mutation grant requires EXTERNAL_MUTATION sandbox profile"
                );
            }
            McpToolRiskClass::ReadOnly | McpToolRiskClass::Unknown => {}
        }
        Ok(Self {
            server_id,
            normalized_tool_name,
            risk_class,
            sandbox_profile,
            workspace_scope: None,
            network_scope: None,
            max_input_bytes: None,
            max_output_bytes: None,
            approval_mode: None,
            expires_at: None,
            policy_revision: None,
            config_digest: None,
        })
    }

    #[allow(clippy::too_many_arguments)]
    pub fn mutation(
        server_id: McpServerId,
        normalized_tool_name: String,
        risk_class: McpToolRiskClass,
        sandbox_profile: Option<String>,
        workspace_scope: impl Into<String>,
        network_scope: impl Into<String>,
        max_input_bytes: usize,
        max_output_bytes: usize,
        approval_mode: impl Into<String>,
        expires_at: Option<String>,
        policy_revision: impl Into<String>,
    ) -> Result<Self> {
        ensure!(
            risk_class == McpToolRiskClass::WriteWorkspace,
            "mutation grant requires write_workspace risk class"
        );
        ensure!(max_input_bytes > 0, "max_input_bytes must be positive");
        ensure!(max_output_bytes > 0, "max_output_bytes must be positive");

        let workspace_scope = normalize_mcp_mutation_scope(&workspace_scope.into())?;
        let network_scope = network_scope.into().trim().to_owned();
        let approval_mode = approval_mode.into().trim().to_owned();
        let policy_revision = policy_revision.into().trim().to_owned();
        ensure!(!network_scope.is_empty(), "network_scope must not be empty");
        ensure!(
            is_valid_mcp_grant_approval_mode(&approval_mode),
            "approval_mode must be single_use or once_or_session"
        );
        ensure!(
            !policy_revision.is_empty(),
            "policy_revision must not be empty"
        );

        let mut grant = Self::new(server_id, normalized_tool_name, risk_class, sandbox_profile)?;
        grant.workspace_scope = Some(workspace_scope);
        grant.network_scope = Some(network_scope);
        grant.max_input_bytes = Some(max_input_bytes);
        grant.max_output_bytes = Some(max_output_bytes);
        grant.approval_mode = Some(approval_mode);
        grant.expires_at = expires_at
            .map(|value| value.trim().to_owned())
            .filter(|value| !value.is_empty());
        grant.policy_revision = Some(policy_revision);
        Ok(grant)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn remote_mutation(
        server_id: McpServerId,
        normalized_tool_name: String,
        risk_class: McpToolRiskClass,
        network_scope: impl Into<String>,
        max_input_bytes: usize,
        max_output_bytes: usize,
        expires_at: Option<String>,
        policy_revision: impl Into<String>,
    ) -> Result<Self> {
        ensure!(
            matches!(
                risk_class,
                McpToolRiskClass::WriteExternal | McpToolRiskClass::VcsMutation
            ),
            "remote mutation grant requires write_external or vcs_mutation risk class"
        );
        ensure!(max_input_bytes > 0, "max_input_bytes must be positive");
        ensure!(max_output_bytes > 0, "max_output_bytes must be positive");

        let canonical_origin = normalize_mcp_network_scope(&network_scope.into(), true)?;
        let policy_revision = policy_revision.into().trim().to_owned();
        ensure!(
            !policy_revision.is_empty(),
            "policy_revision must not be empty"
        );

        let mut grant = Self::new(
            server_id,
            normalized_tool_name,
            risk_class,
            Some("EXTERNAL_MUTATION".to_owned()),
        )?;
        grant.workspace_scope = None;
        grant.network_scope = Some(canonical_origin);
        grant.max_input_bytes = Some(max_input_bytes);
        grant.max_output_bytes = Some(max_output_bytes);
        grant.approval_mode = Some("single_use".to_owned());
        grant.expires_at = expires_at
            .map(|value| value.trim().to_owned())
            .filter(|value| !value.is_empty());
        grant.policy_revision = Some(policy_revision);
        Ok(grant)
    }

    pub fn server_id(&self) -> &McpServerId {
        &self.server_id
    }
    pub fn normalized_tool_name(&self) -> &str {
        &self.normalized_tool_name
    }
    pub fn risk_class(&self) -> McpToolRiskClass {
        self.risk_class
    }
    pub fn sandbox_profile(&self) -> Option<&str> {
        self.sandbox_profile.as_deref()
    }
    pub fn workspace_scope(&self) -> Option<&str> {
        self.workspace_scope.as_deref()
    }
    pub fn network_scope(&self) -> Option<&str> {
        self.network_scope.as_deref()
    }
    pub fn max_input_bytes(&self) -> Option<usize> {
        self.max_input_bytes
    }
    pub fn max_output_bytes(&self) -> Option<usize> {
        self.max_output_bytes
    }
    pub fn approval_mode(&self) -> Option<&str> {
        self.approval_mode.as_deref()
    }
    pub fn expires_at(&self) -> Option<&str> {
        self.expires_at.as_deref()
    }
    pub fn policy_revision(&self) -> Option<&str> {
        self.policy_revision.as_deref()
    }
    pub fn config_digest(&self) -> Option<&str> {
        self.config_digest.as_deref()
    }

    pub fn with_config_digest(mut self, digest: impl Into<String>) -> Result<Self> {
        let digest = SecurityDigest::parse(digest.into())?;
        self.config_digest = Some(digest.as_str().to_owned());
        Ok(self)
    }

    /// Fail-closed active-grant check: requires a parseable, unexpired expiry,
    /// an exact config digest match, and an exact workspace scope match.
    pub fn is_active_for(
        &self,
        now: time::OffsetDateTime,
        expected_config_digest: &str,
        expected_workspace_scope: &str,
    ) -> bool {
        let Some(expires_at) = self.expires_at.as_deref().and_then(|value| {
            time::OffsetDateTime::parse(value, &time::format_description::well_known::Rfc3339).ok()
        }) else {
            return false;
        };
        if expires_at <= now {
            return false;
        }
        if self.config_digest.as_deref() != Some(expected_config_digest) {
            return false;
        }
        self.workspace_scope.as_deref() == Some(expected_workspace_scope)
    }

    /// Fail-closed active-grant check for remote HTTP/SSE write tools:
    /// requires remote mutation risk class, EXTERNAL_MUTATION profile, no
    /// workspace scope, single_use approval mode, exact origin and config
    /// digest match, and a parseable unexpired RFC3339 expiry.
    pub fn is_active_for_remote(
        &self,
        now: time::OffsetDateTime,
        expected_config_digest: &str,
        expected_network_scope: &str,
    ) -> bool {
        if !matches!(
            self.risk_class,
            McpToolRiskClass::WriteExternal | McpToolRiskClass::VcsMutation
        ) {
            return false;
        }
        if self.sandbox_profile.as_deref() != Some("EXTERNAL_MUTATION") {
            return false;
        }
        if self.workspace_scope.is_some() {
            return false;
        }
        if self.approval_mode.as_deref() != Some("single_use") {
            return false;
        }
        let Some(expires_at) = self.expires_at.as_deref().and_then(|value| {
            time::OffsetDateTime::parse(value, &time::format_description::well_known::Rfc3339).ok()
        }) else {
            return false;
        };
        if expires_at <= now {
            return false;
        }
        if self.config_digest.as_deref() != Some(expected_config_digest) {
            return false;
        }
        self.network_scope.as_deref() == Some(expected_network_scope)
    }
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
    pub optional_fields: Vec<ToolInputField>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw_json_schema: Option<serde_json::Value>,
}

impl ToolInputSchema {
    pub fn object(fields: Vec<(String, String)>) -> Self {
        Self::object_with_optional(fields, Vec::new())
    }

    pub fn object_with_optional(
        required: Vec<(String, String)>,
        optional: Vec<(String, String)>,
    ) -> Self {
        let required_fields = required
            .into_iter()
            .map(|(name, value_type)| ToolInputField { name, value_type })
            .collect::<Vec<_>>();
        let optional_fields = optional
            .into_iter()
            .map(|(name, value_type)| ToolInputField { name, value_type })
            .collect::<Vec<_>>();
        assert!(
            required_fields.iter().all(|required| optional_fields
                .iter()
                .all(|optional| optional.name != required.name)),
            "tool schema property cannot be both required and optional"
        );
        Self {
            required_fields,
            optional_fields,
            raw_json_schema: None,
        }
    }

    pub fn from_json_schema(schema: serde_json::Value) -> Result<Self> {
        ensure!(schema.is_object(), "mcp.schema.invalid");
        ensure!(
            schema.get("type").is_none_or(|kind| kind == "object"),
            "mcp.schema.invalid"
        );
        ensure!(
            serde_json::to_vec(&schema)?.len() <= 16 * 1024,
            "mcp.schema.too_large"
        );
        let required = schema.get("required").and_then(serde_json::Value::as_array);
        ensure!(
            schema.get("required").is_none() || required.is_some(),
            "mcp.schema.invalid"
        );
        if let Some(required) = required {
            ensure!(
                required.iter().all(serde_json::Value::is_string),
                "mcp.schema.invalid"
            );
        }
        let properties = schema
            .get("properties")
            .and_then(serde_json::Value::as_object);
        ensure!(
            schema.get("properties").is_none() || properties.is_some(),
            "mcp.schema.invalid"
        );
        let mut required_fields = Vec::new();
        let mut optional_fields = Vec::new();
        if let Some(properties) = properties {
            for (name, property) in properties {
                let field = ToolInputField {
                    name: name.clone(),
                    value_type: property
                        .get("type")
                        .and_then(serde_json::Value::as_str)
                        .unwrap_or("json")
                        .to_owned(),
                };
                if required.is_some_and(|fields| fields.iter().any(|value| value == name)) {
                    required_fields.push(field);
                } else {
                    optional_fields.push(field);
                }
            }
        }
        Ok(Self {
            required_fields,
            optional_fields,
            raw_json_schema: Some(schema),
        })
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

/// Team policy grades R0–R4, distinct from sandbox capability risk tags.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolRiskClass {
    ReadWorkspace,
    WriteWorkspace,
    ExecuteProcess,
    ExternalMutation,
    SensitiveShared,
}

impl ToolRiskClass {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::ReadWorkspace => "read_workspace",
            Self::WriteWorkspace => "write_workspace",
            Self::ExecuteProcess => "execute_process",
            Self::ExternalMutation => "external_mutation",
            Self::SensitiveShared => "sensitive_shared",
        }
    }

    pub fn parse_canonical(value: &str) -> Result<Self> {
        match value {
            "read_workspace" => Ok(Self::ReadWorkspace),
            "write_workspace" => Ok(Self::WriteWorkspace),
            "execute_process" => Ok(Self::ExecuteProcess),
            "external_mutation" => Ok(Self::ExternalMutation),
            "sensitive_shared" => Ok(Self::SensitiveShared),
            _ => anyhow::bail!("unknown ToolRiskClass value"),
        }
    }

    pub fn default_security_risk_classes(self) -> std::collections::BTreeSet<crate::RiskClass> {
        use crate::RiskClass;
        match self {
            Self::ReadWorkspace => [RiskClass::Read].into_iter().collect(),
            Self::WriteWorkspace => [RiskClass::WorkspaceWrite].into_iter().collect(),
            Self::ExecuteProcess => [RiskClass::ProcessExecute].into_iter().collect(),
            Self::ExternalMutation | Self::SensitiveShared => {
                [RiskClass::Network].into_iter().collect()
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolSpec {
    pub name: String,
    pub description: String,
    pub execution_mode: ToolExecutionMode,
    pub backend: ToolBackend,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub risk_class: Option<ToolRiskClass>,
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
            risk_class: None,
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
            risk_class: None,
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

    pub fn with_risk_class(mut self, risk_class: ToolRiskClass) -> Self {
        self.risk_class = Some(risk_class);
        self
    }

    /// Apply trusted backend floors without inventing a missing declaration.
    pub fn effective_risk_class(&self) -> Option<ToolRiskClass> {
        let floor = match self.backend {
            ToolBackend::Mcp => ToolRiskClass::ExternalMutation,
            ToolBackend::McpStdio
            | ToolBackend::LocalPluginExecutable
            | ToolBackend::LocalSkillExecutable => ToolRiskClass::ExecuteProcess,
            _ if self.name == "native.shell.run" => ToolRiskClass::ExecuteProcess,
            _ => ToolRiskClass::ReadWorkspace,
        };
        self.risk_class.map(|risk| risk.max(floor))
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::normalize_mcp_mutation_scope;
    use time::format_description::well_known::Rfc3339;
    use time::OffsetDateTime;

    fn test_digest(fill: char) -> String {
        format!("sha256:{}", fill.to_string().repeat(64))
    }

    fn write_grant(
        workspace_scope: &str,
        approval_mode: &str,
        expires_at: Option<&str>,
    ) -> Result<McpToolGrant> {
        McpToolGrant::mutation(
            McpServerId::new("patcher")?,
            "mcp.patcher.apply_patch".to_owned(),
            McpToolRiskClass::WriteWorkspace,
            Some("docker-stdio-write-workspace-v1".to_owned()),
            workspace_scope,
            "none",
            65_536,
            65_536,
            approval_mode,
            expires_at.map(str::to_owned),
            "v0.32.0-mcp-stdio-write",
        )
    }

    fn legacy_grant_json() -> serde_json::Value {
        serde_json::json!({
            "server_id": "patcher",
            "normalized_tool_name": "mcp.patcher.apply_patch",
            "risk_class": "WriteWorkspace",
            "sandbox_profile": "docker-stdio-write-workspace-v1",
            "workspace_scope": "docs/out",
            "network_scope": "none",
            "max_input_bytes": 65536,
            "max_output_bytes": 65536,
            "approval_mode": "single_use",
            "expires_at": "2030-01-01T00:00:00Z",
            "policy_revision": "policy-v1"
        })
    }

    #[test]
    fn mcp_tool_grant_accepts_once_or_session_and_optional_config_digest_roundtrip() -> Result<()> {
        let grant = write_grant("docs/out", "once_or_session", Some("2030-01-01T00:00:00Z"))?;
        assert_eq!(grant.approval_mode(), Some("once_or_session"));
        assert_eq!(grant.workspace_scope(), Some("docs/out"));
        assert_eq!(grant.config_digest(), None);

        let digest = test_digest('a');
        let grant = grant.with_config_digest(digest.clone())?;
        assert_eq!(grant.config_digest(), Some(digest.as_str()));

        let encoded = serde_json::to_value(&grant)?;
        assert_eq!(
            encoded["config_digest"],
            serde_json::Value::String(digest.clone())
        );
        let decoded: McpToolGrant = serde_json::from_value(encoded)?;
        assert_eq!(decoded, grant);

        let without_digest = write_grant("docs/out", "single_use", Some("2030-01-01T00:00:00Z"))?;
        let encoded_without = serde_json::to_value(&without_digest)?;
        assert!(encoded_without.get("config_digest").is_none());

        let legacy: McpToolGrant = serde_json::from_value(legacy_grant_json())?;
        assert_eq!(legacy.config_digest(), None);
        assert_eq!(legacy.approval_mode(), Some("single_use"));
        assert_eq!(legacy.workspace_scope(), Some("docs/out"));

        assert!(write_grant("docs/out", "always", Some("2030-01-01T00:00:00Z")).is_err());
        assert!(write_grant("docs/out", "auto", Some("2030-01-01T00:00:00Z")).is_err());
        let mut bad_mode = legacy_grant_json();
        bad_mode["approval_mode"] = serde_json::json!("always");
        assert!(serde_json::from_value::<McpToolGrant>(bad_mode).is_err());
        let mut bad_digest = legacy_grant_json();
        bad_digest["config_digest"] = serde_json::json!("sha256:not-a-digest");
        assert!(serde_json::from_value::<McpToolGrant>(bad_digest).is_err());
        assert!(grant.clone().with_config_digest("sha256:short").is_err());
        assert!(grant
            .clone()
            .with_config_digest(format!("sha256:{}", "A".repeat(64)))
            .is_err());

        let now = OffsetDateTime::parse("2029-01-01T00:00:00Z", &Rfc3339)
            .expect("parse reference time");
        assert!(grant.is_active_for(now, &digest, "docs/out"));

        let other_digest = test_digest('b');
        assert!(!grant.is_active_for(now, &other_digest, "docs/out"));
        assert!(!grant.is_active_for(now, &digest, "docs/other"));

        let no_digest = write_grant("docs/out", "once_or_session", Some("2030-01-01T00:00:00Z"))?;
        assert!(!no_digest.is_active_for(now, &digest, "docs/out"));

        let expired = write_grant("docs/out", "once_or_session", Some("2028-12-31T23:59:59Z"))?
            .with_config_digest(digest.clone())?;
        assert!(!expired.is_active_for(now, &digest, "docs/out"));

        let expires_exactly_now =
            write_grant("docs/out", "once_or_session", Some("2029-01-01T00:00:00Z"))?
                .with_config_digest(digest.clone())?;
        assert!(!expires_exactly_now.is_active_for(now, &digest, "docs/out"));

        let no_expiry = write_grant("docs/out", "once_or_session", None)?
            .with_config_digest(digest.clone())?;
        assert!(!no_expiry.is_active_for(now, &digest, "docs/out"));

        let invalid_expiry = write_grant("docs/out", "once_or_session", Some("not-a-timestamp"))?
            .with_config_digest(digest.clone())?;
        assert!(!invalid_expiry.is_active_for(now, &digest, "docs/out"));
        Ok(())
    }

    #[test]
    fn normalize_mcp_mutation_scope_enforces_hardened_subpath_rules() {
        for accepted in ["src/generated", "docs/out", "output", "a/b/c"] {
            assert_eq!(
                normalize_mcp_mutation_scope(accepted).expect("accepted scope"),
                accepted
            );
        }

        let rejected = [
            "",
            ".",
            "./",
            "/abs",
            "C:\\abs",
            "../escape",
            "a/../b",
            "a\\b",
            "a//b",
            "./docs/out",
            "docs/out/",
            "docs/out/.",
            "a/./b",
            ".zen-agent",
            ".zen-agent/mcp",
            ".ZEN-AGENT",
            ".git",
            ".git/hooks",
            ".GIT",
            ".ssh",
            ".SSH/config",
            ".env",
            ".env.local",
            ".ENV",
            ".vscode",
            ".idea",
            "out:stream",
            "out.",
            "out ",
            "docs/out ",
            "docs /out",
            " docs/out",
            "output\n",
            "docs/\u{0}out",
            "docs/\u{7}out",
            "docs/\u{1b}[31m",
            "CON",
            "con",
            "nul.txt",
            "COM1",
            "COM9.json",
            "LPT1",
            "docs/PRN",
            "nested/.ssh/config",
            "nested/.zen-agent/state.sqlite3",
            "nested/.zen-agent/skills/manifest.json",
            "nested/.git/config",
            "nested/.vscode/settings.json",
            "nested/.idea/workspace.xml",
            "nested/.env",
            "CON .txt",
            "COM1 .json",
            "nul .txt",
        ];
        for raw in rejected {
            assert!(
                normalize_mcp_mutation_scope(raw).is_err(),
                "expected {raw:?} to be rejected"
            );
        }
    }
}
