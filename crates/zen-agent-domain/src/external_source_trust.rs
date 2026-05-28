use anyhow::{anyhow, Result};
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use uuid::Uuid;

use crate::{CredentialScope, ToolPermissionLevel};

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ExternalSourceTrustPolicyId(pub Uuid);

impl ExternalSourceTrustPolicyId {
    pub fn new_for_test(value: &str) -> Result<Self> {
        Ok(Self(Uuid::parse_str(value)?))
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ExternalSourceId(String);

impl ExternalSourceId {
    pub fn new(value: impl Into<String>) -> Result<Self> {
        let value = value.into();
        if value.is_empty()
            || value.len() > 128
            || !value
                .chars()
                .all(|ch| ch.is_ascii_alphanumeric() || ch == '-' || ch == '_' || ch == '.')
        {
            return Err(anyhow!(
                "external source id must be 1-128 ASCII alnum, dash, underscore, or dot characters"
            ));
        }
        Ok(Self(value))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ExternalSourceKind {
    Provider,
    Mcp,
    Plugin,
    Channel,
    Hook,
    Registry,
}

impl ExternalSourceKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Provider => "provider",
            Self::Mcp => "mcp",
            Self::Plugin => "plugin",
            Self::Channel => "channel",
            Self::Hook => "hook",
            Self::Registry => "registry",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SourceTransport {
    Stdio,
    Http,
    Sse,
    Local,
    File,
}

impl SourceTransport {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Stdio => "stdio",
            Self::Http => "http",
            Self::Sse => "sse",
            Self::Local => "local",
            Self::File => "file",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SecretInjectionMode {
    None,
    EnvReferenceOnly,
    FileReferenceOnly,
}

impl SecretInjectionMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::EnvReferenceOnly => "env_reference_only",
            Self::FileReferenceOnly => "file_reference_only",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SourceDiagnosticsVisibility {
    Hidden,
    RedactedSummary,
    FullMetadata,
}

impl SourceDiagnosticsVisibility {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Hidden => "hidden",
            Self::RedactedSummary => "redacted_summary",
            Self::FullMetadata => "full_metadata",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TrustApprovalRequirement {
    Default,
    Always,
    NeverAutoApprove,
}

impl TrustApprovalRequirement {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Default => "default",
            Self::Always => "always",
            Self::NeverAutoApprove => "never_auto_approve",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ExternalSourceTrustReadinessState {
    Trusted,
    NeedsReview,
    Blocked,
}

impl ExternalSourceTrustReadinessState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Trusted => "trusted",
            Self::NeedsReview => "needs_review",
            Self::Blocked => "blocked",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExternalSourceTrustPolicy {
    pub policy_id: ExternalSourceTrustPolicyId,
    pub source_kind: ExternalSourceKind,
    pub source_id: ExternalSourceId,
    pub allowed_credential_scopes: Vec<CredentialScope>,
    pub allowed_tool_permission_levels: Vec<ToolPermissionLevel>,
    pub allowed_transports: Vec<SourceTransport>,
    pub allow_network_egress: bool,
    pub allow_local_process: bool,
    pub secret_injection_mode: SecretInjectionMode,
    pub diagnostics_visibility: SourceDiagnosticsVisibility,
    pub approval_requirement_override: Option<TrustApprovalRequirement>,
    pub redaction_policy_ref: Option<String>,
    pub readiness_state: ExternalSourceTrustReadinessState,
    pub created_at: OffsetDateTime,
    pub updated_at: OffsetDateTime,
}

impl ExternalSourceTrustPolicy {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        policy_id: ExternalSourceTrustPolicyId,
        source_kind: ExternalSourceKind,
        source_id: ExternalSourceId,
        allowed_credential_scopes: Vec<CredentialScope>,
        allowed_tool_permission_levels: Vec<ToolPermissionLevel>,
        allowed_transports: Vec<SourceTransport>,
        allow_network_egress: bool,
        allow_local_process: bool,
        secret_injection_mode: SecretInjectionMode,
        diagnostics_visibility: SourceDiagnosticsVisibility,
        approval_requirement_override: impl Into<Option<TrustApprovalRequirement>>,
        redaction_policy_ref: Option<String>,
        readiness_state: ExternalSourceTrustReadinessState,
    ) -> Result<Self> {
        let now = OffsetDateTime::now_utc();
        let policy = Self {
            policy_id,
            source_kind,
            source_id,
            allowed_credential_scopes,
            allowed_tool_permission_levels,
            allowed_transports,
            allow_network_egress,
            allow_local_process,
            secret_injection_mode,
            diagnostics_visibility,
            approval_requirement_override: approval_requirement_override.into(),
            redaction_policy_ref,
            readiness_state,
            created_at: now,
            updated_at: now,
        };
        policy.validate()?;
        Ok(policy)
    }

    pub fn validate(&self) -> Result<()> {
        if self.allowed_tool_permission_levels.is_empty() {
            return Err(anyhow!(
                "trust policy must include at least one tool permission level"
            ));
        }
        if self.allowed_transports.is_empty() {
            return Err(anyhow!("trust policy must include at least one transport"));
        }
        if self.secret_injection_mode != SecretInjectionMode::None
            && self.allowed_credential_scopes.is_empty()
        {
            return Err(anyhow!(
                "secret injection mode requires at least one allowed credential scope"
            ));
        }
        let mcp_remote_transport = self.source_kind == ExternalSourceKind::Mcp
            && (self.allowed_transports.contains(&SourceTransport::Http)
                || self.allowed_transports.contains(&SourceTransport::Sse));
        if mcp_remote_transport && !self.allow_network_egress {
            return Err(anyhow!(
                "MCP HTTP/SSE trust policy requires explicit network egress"
            ));
        }
        if mcp_remote_transport
            && self.secret_injection_mode == SecretInjectionMode::FileReferenceOnly
        {
            return Err(anyhow!(
                "MCP HTTP/SSE trust policy must use env reference or no secret injection"
            ));
        }
        let provider_http_transport = self.source_kind == ExternalSourceKind::Provider
            && self.allowed_transports.contains(&SourceTransport::Http);
        if provider_http_transport && !self.allow_network_egress {
            return Err(anyhow!(
                "provider HTTP trust policy requires explicit network egress"
            ));
        }
        if provider_http_transport
            && !self
                .allowed_credential_scopes
                .iter()
                .any(|scope| *scope == CredentialScope::Provider)
        {
            return Err(anyhow!(
                "provider HTTP trust policy requires provider credential scope"
            ));
        }
        if provider_http_transport
            && self.secret_injection_mode == SecretInjectionMode::FileReferenceOnly
        {
            return Err(anyhow!(
                "provider HTTP trust policy must use env reference or no secret injection"
            ));
        }
        let registry_source = self.source_kind == ExternalSourceKind::Registry;
        if registry_source
            && !self
                .allowed_credential_scopes
                .iter()
                .any(|scope| *scope == CredentialScope::Registry)
        {
            return Err(anyhow!(
                "registry trust policy requires registry credential scope"
            ));
        }
        if registry_source
            && self.allowed_transports.contains(&SourceTransport::Http)
            && !self.allow_network_egress
        {
            return Err(anyhow!(
                "registry HTTP trust policy requires explicit network egress"
            ));
        }
        if registry_source && self.allow_local_process {
            return Err(anyhow!(
                "registry trust policy must not allow local process execution"
            ));
        }
        if registry_source
            && self.diagnostics_visibility == SourceDiagnosticsVisibility::FullMetadata
        {
            return Err(anyhow!(
                "registry trust policy must use hidden or redacted diagnostics"
            ));
        }
        if registry_source
            && self.approval_requirement_override == Some(TrustApprovalRequirement::Default)
        {
            return Err(anyhow!(
                "registry trust policy must use explicit approval posture"
            ));
        }
        let channel_http_transport = self.source_kind == ExternalSourceKind::Channel
            && self.allowed_transports.contains(&SourceTransport::Http);
        if channel_http_transport && !self.allow_network_egress {
            return Err(anyhow!(
                "channel HTTP trust policy requires explicit network egress"
            ));
        }
        if channel_http_transport
            && !self
                .allowed_credential_scopes
                .iter()
                .any(|scope| *scope == CredentialScope::Channel)
        {
            return Err(anyhow!(
                "channel HTTP trust policy requires channel credential scope"
            ));
        }
        if self.source_kind == ExternalSourceKind::Channel
            && self.diagnostics_visibility == SourceDiagnosticsVisibility::FullMetadata
        {
            return Err(anyhow!(
                "channel trust policy must use hidden or redacted diagnostics"
            ));
        }
        if self.source_kind == ExternalSourceKind::Channel
            && self
                .redaction_policy_ref
                .as_deref()
                .is_some_and(looks_like_raw_secret_summary)
        {
            return Err(anyhow!(
                "channel trust policy redaction summary must not contain raw secret material"
            ));
        }
        Ok(())
    }

    pub fn allows_credential_scope(&self, scope: CredentialScope) -> bool {
        self.allowed_credential_scopes.contains(&scope)
    }
}

fn looks_like_raw_secret_summary(value: &str) -> bool {
    let lower = value.to_ascii_lowercase();
    lower.contains("sk-live")
        || lower.contains("app_secret")
        || lower.contains("verification_token")
        || lower.contains("encrypt_key")
        || lower.contains("token=")
        || lower.contains("secret=")
        || lower.contains("key=")
}
