use anyhow::{anyhow, Result};
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use uuid::Uuid;

use crate::CredentialReference;

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ProviderProfileId(pub Uuid);

impl ProviderProfileId {
    pub fn new_for_test(value: &str) -> Result<Self> {
        Ok(Self(Uuid::parse_str(value)?))
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ProviderProfileName(String);

impl ProviderProfileName {
    pub fn new(value: impl Into<String>) -> Result<Self> {
        let value = value.into();
        if value.is_empty()
            || value.len() > 96
            || !value
                .chars()
                .all(|ch| ch.is_ascii_alphanumeric() || ch == '-' || ch == '_' || ch == '.')
        {
            return Err(anyhow!(
                "provider profile name must be 1-96 ASCII alnum, dash, underscore, or dot characters"
            ));
        }
        Ok(Self(value))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ProviderApiFormat {
    Stub,
    OpenAiCompatible,
    AnthropicCompatible,
}

impl ProviderApiFormat {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Stub => "stub",
            Self::OpenAiCompatible => "openai_compatible",
            Self::AnthropicCompatible => "anthropic_compatible",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ProviderFamily {
    Stub,
    OpenAiCompatible,
    Anthropic,
}

impl ProviderFamily {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Stub => "stub",
            Self::OpenAiCompatible => "openai_compatible",
            Self::Anthropic => "anthropic",
        }
    }

    pub fn parse(value: &str) -> Result<Self> {
        match value {
            "stub" => Ok(Self::Stub),
            "openai_compatible" => Ok(Self::OpenAiCompatible),
            "anthropic" => Ok(Self::Anthropic),
            other => Err(anyhow!("unknown provider family: {other}")),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ProviderEndpointPosture {
    DefaultHost,
    CustomHost,
    BlockedInsecureHttp,
    NetworkEgressDenied,
}

impl ProviderEndpointPosture {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::DefaultHost => "default_host",
            Self::CustomHost => "custom_host",
            Self::BlockedInsecureHttp => "blocked_insecure_http",
            Self::NetworkEgressDenied => "network_egress_denied",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ProviderProfileReasonCode {
    AnthropicProfileReady,
    AnthropicCredentialMissing,
    AnthropicTrustBlocked,
    AnthropicEndpointInvalid,
    AnthropicApiVersionMissing,
}

impl ProviderProfileReasonCode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::AnthropicProfileReady => "provider.anthropic.profile.ready",
            Self::AnthropicCredentialMissing => "provider.anthropic.credential.missing",
            Self::AnthropicTrustBlocked => "provider.anthropic.trust.blocked",
            Self::AnthropicEndpointInvalid => "provider.anthropic.endpoint.invalid",
            Self::AnthropicApiVersionMissing => "provider.anthropic.api_version.missing",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ProviderCheckStatus {
    Ready,
    Blocked,
    Failed,
}

impl ProviderCheckStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ready => "ready",
            Self::Blocked => "blocked",
            Self::Failed => "failed",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProviderCheckEvidenceInput {
    pub provider: String,
    pub provider_family: String,
    pub profile_name: String,
    pub profile_id: String,
    pub active_model: String,
    pub api_format: String,
    pub api_version: Option<String>,
    pub base_url_host_summary: Option<String>,
    pub transport: String,
    pub credential_ref: Option<String>,
    pub trust_state: String,
    pub endpoint_posture: String,
    pub checked_at: String,
    pub status: String,
    pub reason_code: String,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProviderCheckEvidence {
    pub provider: String,
    pub provider_family: String,
    pub profile_name: String,
    pub profile_id: String,
    pub active_model: String,
    pub api_format: String,
    pub api_version: Option<String>,
    pub base_url_host_summary: Option<String>,
    pub transport: String,
    pub credential_ref: Option<String>,
    pub trust_state: String,
    pub endpoint_posture: String,
    pub redaction_marker: String,
    pub checked_at: String,
    pub status: String,
    pub reason_code: String,
    pub message: String,
}

impl ProviderCheckEvidence {
    pub fn new(input: ProviderCheckEvidenceInput) -> Result<Self> {
        require_non_empty("provider", &input.provider)?;
        require_non_empty("provider_family", &input.provider_family)?;
        require_non_empty("profile_name", &input.profile_name)?;
        require_non_empty("profile_id", &input.profile_id)?;
        require_non_empty("active_model", &input.active_model)?;
        require_non_empty("api_format", &input.api_format)?;
        require_non_empty("transport", &input.transport)?;
        require_non_empty("trust_state", &input.trust_state)?;
        require_non_empty("endpoint_posture", &input.endpoint_posture)?;
        require_non_empty("checked_at", &input.checked_at)?;
        require_non_empty("status", &input.status)?;
        require_non_empty("reason_code", &input.reason_code)?;
        require_non_empty("message", &input.message)?;
        if let Some(credential_ref) = input.credential_ref.as_deref() {
            reject_secret_like_credential_ref(credential_ref)?;
        }

        Ok(Self {
            provider: input.provider,
            provider_family: input.provider_family,
            profile_name: input.profile_name,
            profile_id: input.profile_id,
            active_model: input.active_model,
            api_format: input.api_format,
            api_version: input.api_version,
            base_url_host_summary: input.base_url_host_summary,
            transport: input.transport,
            credential_ref: input.credential_ref,
            trust_state: input.trust_state,
            endpoint_posture: input.endpoint_posture,
            redaction_marker: "secret_redacted".to_owned(),
            checked_at: input.checked_at,
            status: input.status,
            reason_code: input.reason_code,
            message: input.message,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ProviderAuthSource {
    None,
    CredentialRef,
}

impl ProviderAuthSource {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::CredentialRef => "credential_ref",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ProviderProfileReadinessState {
    Ready,
    Warning,
    Blocked,
}

impl ProviderProfileReadinessState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ready => "ready",
            Self::Warning => "warning",
            Self::Blocked => "blocked",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProviderModelDescriptor {
    pub model: String,
    pub display_name: String,
    pub max_context_units: Option<u32>,
    pub supports_tools: bool,
    pub supports_streaming: bool,
    pub tool_calls_state: String,
    pub tool_calls_unsupported_reason: Option<String>,
    pub streaming_state: String,
    pub streaming_unsupported_reason: Option<String>,
}

impl ProviderModelDescriptor {
    pub fn new(
        model: impl Into<String>,
        display_name: impl Into<String>,
        max_context_units: Option<u32>,
        supports_tools: bool,
        supports_streaming: bool,
    ) -> Self {
        Self {
            model: model.into(),
            display_name: display_name.into(),
            max_context_units,
            supports_tools,
            supports_streaming,
            tool_calls_state: if supports_tools {
                "supported"
            } else {
                "unsupported"
            }
            .to_owned(),
            tool_calls_unsupported_reason: (!supports_tools)
                .then(|| "model_unsupported".to_owned()),
            streaming_state: if supports_streaming {
                "supported"
            } else {
                "unsupported"
            }
            .to_owned(),
            streaming_unsupported_reason: (!supports_streaming)
                .then(|| "model_unsupported".to_owned()),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProviderProfile {
    pub profile_id: ProviderProfileId,
    pub profile_name: ProviderProfileName,
    pub provider: String,
    pub api_format: ProviderApiFormat,
    pub auth_source: ProviderAuthSource,
    pub credential_ref: Option<CredentialReference>,
    pub base_url: Option<String>,
    pub base_url_host_summary: Option<String>,
    pub api_version: Option<String>,
    pub default_model: String,
    pub active_model: String,
    pub allowed_models: Vec<ProviderModelDescriptor>,
    pub tool_calls_state: String,
    pub tool_calls_unsupported_reason: Option<String>,
    pub streaming_state: String,
    pub streaming_unsupported_reason: Option<String>,
    pub max_context_units: u32,
    pub auto_compact_threshold: u32,
    pub readiness_state: ProviderProfileReadinessState,
    pub trust_policy_ref: Option<String>,
    pub created_at: OffsetDateTime,
    pub updated_at: OffsetDateTime,
}

impl ProviderProfile {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        profile_id: ProviderProfileId,
        profile_name: ProviderProfileName,
        provider: String,
        api_format: ProviderApiFormat,
        auth_source: ProviderAuthSource,
        credential_ref: Option<CredentialReference>,
        base_url: Option<String>,
        api_version: Option<String>,
        default_model: String,
        active_model: String,
        allowed_models: Vec<ProviderModelDescriptor>,
        tool_calls_state: String,
        tool_calls_unsupported_reason: Option<String>,
        streaming_state: String,
        streaming_unsupported_reason: Option<String>,
        max_context_units: u32,
        auto_compact_threshold: u32,
        readiness_state: ProviderProfileReadinessState,
        trust_policy_ref: Option<String>,
    ) -> Result<Self> {
        let now = OffsetDateTime::now_utc();
        let profile = Self {
            profile_id,
            profile_name,
            provider,
            api_format,
            auth_source,
            credential_ref,
            base_url_host_summary: base_url.as_deref().and_then(host_summary),
            base_url,
            api_version,
            default_model,
            active_model,
            allowed_models,
            tool_calls_state,
            tool_calls_unsupported_reason,
            streaming_state,
            streaming_unsupported_reason,
            max_context_units,
            auto_compact_threshold,
            readiness_state,
            trust_policy_ref,
            created_at: now,
            updated_at: now,
        };
        profile.validate()?;
        Ok(profile)
    }

    pub fn validate(&self) -> Result<()> {
        if self.provider.trim().is_empty() {
            return Err(anyhow!("provider must not be empty"));
        }
        if self.allowed_models.is_empty() {
            return Err(anyhow!(
                "provider profile must include at least one allowed model"
            ));
        }
        if !self
            .allowed_models
            .iter()
            .any(|model| model.model == self.default_model)
        {
            return Err(anyhow!("default model must be present in allowed models"));
        }
        if !self
            .allowed_models
            .iter()
            .any(|model| model.model == self.active_model)
        {
            return Err(anyhow!("active model must be present in allowed models"));
        }
        if self.max_context_units == 0 {
            return Err(anyhow!("max_context_units must be greater than 0"));
        }
        if self.auto_compact_threshold == 0 || self.auto_compact_threshold >= self.max_context_units
        {
            return Err(anyhow!(
                "auto_compact_threshold must be greater than 0 and less than max_context_units"
            ));
        }
        if self.auth_source == ProviderAuthSource::CredentialRef && self.credential_ref.is_none() {
            return Err(anyhow!(
                "credential_ref is required when auth_source is credential_ref"
            ));
        }
        if self.auth_source == ProviderAuthSource::None && self.credential_ref.is_some() {
            return Err(anyhow!(
                "credential_ref must be absent when auth_source is none"
            ));
        }
        if self.api_format == ProviderApiFormat::AnthropicCompatible {
            if self.provider != "anthropic" {
                return Err(anyhow!(
                    "anthropic-compatible provider profile must use provider anthropic"
                ));
            }
            if self.auth_source != ProviderAuthSource::CredentialRef
                || self.credential_ref.is_none()
            {
                return Err(anyhow!(
                    "credential_ref is required for anthropic-compatible provider profile"
                ));
            }
            if self
                .api_version
                .as_deref()
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .is_none()
            {
                return Err(anyhow!(
                    "api_version is required for anthropic-compatible provider profile"
                ));
            }
            if self.endpoint_posture(true) == ProviderEndpointPosture::BlockedInsecureHttp {
                return Err(anyhow!(
                    "anthropic-compatible provider profile blocks insecure http endpoint"
                ));
            }
        }
        Ok(())
    }

    pub fn provider_family(&self) -> ProviderFamily {
        match self.api_format {
            ProviderApiFormat::Stub => ProviderFamily::Stub,
            ProviderApiFormat::OpenAiCompatible => ProviderFamily::OpenAiCompatible,
            ProviderApiFormat::AnthropicCompatible => ProviderFamily::Anthropic,
        }
    }

    pub fn endpoint_posture(&self, allow_network_egress: bool) -> ProviderEndpointPosture {
        if !allow_network_egress {
            return ProviderEndpointPosture::NetworkEgressDenied;
        }
        let Some(base_url) = self.base_url.as_deref() else {
            return ProviderEndpointPosture::CustomHost;
        };
        if base_url.starts_with("http://")
            && !base_url.contains("://localhost")
            && !base_url.contains("://127.0.0.1")
        {
            return ProviderEndpointPosture::BlockedInsecureHttp;
        }
        if self.api_format == ProviderApiFormat::AnthropicCompatible
            && self.base_url_host_summary.as_deref() == Some("api.anthropic.com")
        {
            ProviderEndpointPosture::DefaultHost
        } else {
            ProviderEndpointPosture::CustomHost
        }
    }

    pub fn active_model_descriptor(&self) -> Option<&ProviderModelDescriptor> {
        self.allowed_models
            .iter()
            .find(|model| model.model == self.active_model)
    }
}

fn host_summary(value: &str) -> Option<String> {
    value
        .split_once("://")
        .map(|(_, rest)| rest)
        .unwrap_or(value)
        .split('/')
        .next()
        .filter(|host| !host.is_empty())
        .map(str::to_owned)
}

fn require_non_empty(field: &str, value: &str) -> Result<()> {
    if value.trim().is_empty() {
        return Err(anyhow!("{field} must not be empty"));
    }
    Ok(())
}

fn reject_secret_like_credential_ref(value: &str) -> Result<()> {
    let lower = value.to_ascii_lowercase();
    if lower.starts_with("sk-") || lower.contains("secret") {
        return Err(anyhow!(
            "credential_ref must be a redacted reference, not a secret value"
        ));
    }
    Ok(())
}
