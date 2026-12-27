use std::collections::BTreeSet;

use anyhow::{anyhow, ensure, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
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

        ensure!(
            !input.scopes.is_empty(),
            "mcp oauth scopes must not be empty"
        );
        let mut seen = BTreeSet::new();
        let mut scopes = Vec::with_capacity(input.scopes.len());
        for scope in input.scopes {
            let scope = scope.trim().to_owned();
            ensure!(
                !scope.is_empty(),
                "mcp oauth scopes must not contain empty values"
            );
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
    DevicePending,
    Expired,
    Denied,
    Revoked,
    Stale,
    Failed,
}

impl McpAuthorizationState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::AuthorizationRequired => "authorization_required",
            Self::Authorized => "authorized",
            Self::RefreshRequired => "refresh_required",
            Self::DevicePending => "device_pending",
            Self::Expired => "expired",
            Self::Denied => "denied",
            Self::Revoked => "revoked",
            Self::Stale => "stale",
            Self::Failed => "failed",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum McpAuthorizationExpiry {
    NoExpiry,
    Current,
    RefreshRequired,
    Expired,
}

impl McpAuthorizationExpiry {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::NoExpiry => "no_expiry",
            Self::Current => "current",
            Self::RefreshRequired => "refresh_required",
            Self::Expired => "expired",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct McpAuthorizationLifecycleSnapshot {
    pub server_id: McpServerId,
    pub state: McpAuthorizationState,
    pub expiry: McpAuthorizationExpiry,
    pub reason_code: Option<String>,
    pub redaction_marker: String,
    pub next_action: Option<String>,
}

impl McpAuthorizationLifecycleSnapshot {
    pub fn from_record(record: &McpOAuthAuthorizationRecord, now: OffsetDateTime) -> Self {
        let expiry = match record.expires_at {
            None => McpAuthorizationExpiry::NoExpiry,
            Some(expires_at) if expires_at <= now => McpAuthorizationExpiry::Expired,
            Some(_) if record.state == McpAuthorizationState::RefreshRequired => {
                McpAuthorizationExpiry::RefreshRequired
            }
            Some(_) => McpAuthorizationExpiry::Current,
        };
        let state = if expiry == McpAuthorizationExpiry::Expired
            && record.state == McpAuthorizationState::Authorized
        {
            McpAuthorizationState::Expired
        } else {
            record.state
        };
        let next_action = match state {
            McpAuthorizationState::Authorized => {
                Some(format!("mcp check {}", record.binding.server_id.as_str()))
            }
            McpAuthorizationState::RefreshRequired | McpAuthorizationState::DevicePending => {
                Some(format!(
                    "mcp authorization-status {}",
                    record.binding.server_id.as_str()
                ))
            }
            McpAuthorizationState::AuthorizationRequired
            | McpAuthorizationState::Expired
            | McpAuthorizationState::Denied
            | McpAuthorizationState::Revoked
            | McpAuthorizationState::Stale
            | McpAuthorizationState::Failed => Some(format!(
                "mcp authorize {}",
                record.binding.server_id.as_str()
            )),
        };

        Self {
            server_id: record.binding.server_id.clone(),
            state,
            expiry,
            reason_code: record.reason_code.clone(),
            redaction_marker: "REDACTED".to_owned(),
            next_action,
        }
    }

    pub fn from_device_authorization_job(job: &McpOAuthDeviceAuthorizationJob) -> Self {
        let (state, expiry) = match job.state {
            McpOAuthDeviceAuthorizationJobState::Pending
            | McpOAuthDeviceAuthorizationJobState::SlowDown => (
                McpAuthorizationState::DevicePending,
                McpAuthorizationExpiry::Current,
            ),
            McpOAuthDeviceAuthorizationJobState::Authorized => (
                McpAuthorizationState::Authorized,
                McpAuthorizationExpiry::Current,
            ),
            McpOAuthDeviceAuthorizationJobState::Denied => (
                McpAuthorizationState::Denied,
                McpAuthorizationExpiry::NoExpiry,
            ),
            McpOAuthDeviceAuthorizationJobState::Expired => (
                McpAuthorizationState::Expired,
                McpAuthorizationExpiry::Expired,
            ),
        };
        let next_action = match state {
            McpAuthorizationState::Authorized => {
                Some(format!("mcp check {}", job.server_id.as_str()))
            }
            McpAuthorizationState::DevicePending => Some(format!(
                "mcp authorization-status {}",
                job.server_id.as_str()
            )),
            McpAuthorizationState::AuthorizationRequired
            | McpAuthorizationState::RefreshRequired
            | McpAuthorizationState::Expired
            | McpAuthorizationState::Denied
            | McpAuthorizationState::Revoked
            | McpAuthorizationState::Stale
            | McpAuthorizationState::Failed => {
                Some(format!("mcp authorize {}", job.server_id.as_str()))
            }
        };

        Self {
            server_id: job.server_id.clone(),
            state,
            expiry,
            reason_code: job
                .reason_code
                .clone()
                .or_else(|| Some(job.state.as_reason_code().to_owned())),
            redaction_marker: "REDACTED".to_owned(),
            next_action,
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum McpOAuthGrantType {
    DeviceAuthorization,
    AuthorizationCodePkce,
}

impl McpOAuthGrantType {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::DeviceAuthorization => "device_authorization",
            Self::AuthorizationCodePkce => "authorization_code_pkce",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum McpSseSessionState {
    NotStarted,
    Checking,
    Ready,
    Degraded,
    Closed,
}

impl McpSseSessionState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::NotStarted => "not_started",
            Self::Checking => "checking",
            Self::Ready => "ready",
            Self::Degraded => "degraded",
            Self::Closed => "closed",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum McpSseReasonCode {
    EndpointUntrusted,
    NegotiationFailed,
    SessionMissing,
    EventMalformed,
    RequestTimeout,
    ResponseUnmatched,
    StreamClosed,
    EventTooLarge,
    ReconnectRequired,
}

impl McpSseReasonCode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::EndpointUntrusted => "mcp.sse.endpoint_untrusted",
            Self::NegotiationFailed => "mcp.sse.negotiation_failed",
            Self::SessionMissing => "mcp.sse.session_missing",
            Self::EventMalformed => "mcp.sse.event_malformed",
            Self::RequestTimeout => "mcp.sse.request_timeout",
            Self::ResponseUnmatched => "mcp.sse.response_unmatched",
            Self::StreamClosed => "mcp.sse.stream_closed",
            Self::EventTooLarge => "mcp.sse.event_too_large",
            Self::ReconnectRequired => "mcp.sse.reconnect_required",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum McpPkceAuthorizationReasonCode {
    PkceRequired,
    CallbackBindFailed,
    CallbackTimeout,
    StateMismatch,
    NonceMismatch,
    CodeExchangeFailed,
    RedirectUriInvalid,
    JobReplayed,
    BindingStale,
}

impl McpPkceAuthorizationReasonCode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::PkceRequired => "mcp.authorization.pkce_required",
            Self::CallbackBindFailed => "mcp.authorization.callback_bind_failed",
            Self::CallbackTimeout => "mcp.authorization.callback_timeout",
            Self::StateMismatch => "mcp.authorization.state_mismatch",
            Self::NonceMismatch => "mcp.authorization.nonce_mismatch",
            Self::CodeExchangeFailed => "mcp.authorization.code_exchange_failed",
            Self::RedirectUriInvalid => "mcp.authorization.redirect_uri_invalid",
            Self::JobReplayed => "mcp.authorization.job_replayed",
            Self::BindingStale => "mcp.authorization.binding_stale",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct McpOAuthPkceAuthorizationJobId(String);

impl McpOAuthPkceAuthorizationJobId {
    pub fn new(value: impl Into<String>) -> Result<Self> {
        let value = value.into();
        ensure!(
            !value.trim().is_empty() && value.len() <= 128,
            "mcp oauth pkce authorization job id must be 1-128 characters"
        );
        Ok(Self(value))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum McpOAuthPkceAuthorizationJobState {
    Pending,
    Authorized,
    Denied,
    Expired,
    Failed,
}

impl McpOAuthPkceAuthorizationJobState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Authorized => "authorized",
            Self::Denied => "denied",
            Self::Expired => "expired",
            Self::Failed => "failed",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpOAuthPkceAuthorizationJobInput {
    pub job_id: McpOAuthPkceAuthorizationJobId,
    pub workspace_id: crate::WorkspaceId,
    pub server_id: McpServerId,
    pub binding: McpOAuthTokenBinding,
    pub redirect_uri: String,
    pub callback_address: String,
    pub state_digest: String,
    pub nonce_digest: String,
    pub code_challenge_digest: String,
    pub expires_at: OffsetDateTime,
    pub reason_code: Option<String>,
    pub now: OffsetDateTime,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct McpOAuthPkceAuthorizationJob {
    pub job_id: McpOAuthPkceAuthorizationJobId,
    pub workspace_id: crate::WorkspaceId,
    pub server_id: McpServerId,
    pub binding: McpOAuthTokenBinding,
    pub state: McpOAuthPkceAuthorizationJobState,
    pub redirect_uri: String,
    pub callback_address: String,
    pub state_digest: String,
    pub nonce_digest: String,
    pub code_challenge_digest: String,
    pub expires_at: OffsetDateTime,
    pub reason_code: Option<String>,
    pub created_at: OffsetDateTime,
    pub updated_at: OffsetDateTime,
}

impl McpOAuthPkceAuthorizationJob {
    pub fn new_pending(input: McpOAuthPkceAuthorizationJobInput) -> Result<Self> {
        ensure_loopback_callback(&input.redirect_uri, &input.callback_address)?;
        ensure_sha256_digest("state_digest", &input.state_digest)?;
        ensure_sha256_digest("nonce_digest", &input.nonce_digest)?;
        ensure_sha256_digest("code_challenge_digest", &input.code_challenge_digest)?;
        ensure!(
            input.expires_at > input.now,
            "mcp oauth pkce authorization job expiry must be after creation"
        );

        Ok(Self {
            job_id: input.job_id,
            workspace_id: input.workspace_id,
            server_id: input.server_id,
            binding: input.binding,
            state: McpOAuthPkceAuthorizationJobState::Pending,
            redirect_uri: input.redirect_uri,
            callback_address: input.callback_address,
            state_digest: input.state_digest,
            nonce_digest: input.nonce_digest,
            code_challenge_digest: input.code_challenge_digest,
            expires_at: input.expires_at,
            reason_code: input.reason_code,
            created_at: input.now,
            updated_at: input.now,
        })
    }

    pub fn grant_type(&self) -> McpOAuthGrantType {
        McpOAuthGrantType::AuthorizationCodePkce
    }

    pub fn with_state(
        mut self,
        state: McpOAuthPkceAuthorizationJobState,
        reason_code: Option<String>,
        updated_at: OffsetDateTime,
    ) -> Self {
        self.state = state;
        self.reason_code = reason_code;
        self.updated_at = updated_at;
        self
    }
}

fn ensure_loopback_callback(redirect_uri: &str, callback_address: &str) -> Result<()> {
    let redirect_uri = redirect_uri.trim();
    let callback_address = callback_address.trim();
    ensure!(
        redirect_uri.starts_with("http://127.0.0.1:")
            || redirect_uri.starts_with("http://localhost:")
            || redirect_uri.starts_with("http://[::1]:"),
        "mcp oauth pkce redirect uri must use loopback http"
    );
    ensure!(
        callback_address.starts_with("127.0.0.1:")
            || callback_address.starts_with("localhost:")
            || callback_address.starts_with("[::1]:"),
        "mcp oauth pkce callback address must be loopback"
    );
    ensure!(
        redirect_uri.len() <= 2048 && callback_address.len() <= 256,
        "mcp oauth pkce callback fields exceed length limits"
    );
    Ok(())
}

#[derive(Clone, PartialEq, Eq)]
pub struct McpOAuthTokenMaterial {
    access_token: String,
    refresh_token: Option<String>,
    expires_at: Option<OffsetDateTime>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum McpOAuthGrantPolicy {
    DeviceAuthorization,
    AuthorizationCodePkce,
}

impl McpOAuthGrantPolicy {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::DeviceAuthorization => "device_authorization",
            Self::AuthorizationCodePkce => "authorization_code_pkce",
        }
    }
}

impl TryFrom<&str> for McpOAuthGrantPolicy {
    type Error = anyhow::Error;

    fn try_from(value: &str) -> Result<Self> {
        match value.trim() {
            "device_authorization" => Ok(Self::DeviceAuthorization),
            "authorization_code_pkce" => Ok(Self::AuthorizationCodePkce),
            _ => Err(anyhow!("mcp oauth grant_policy is invalid")),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpOAuthRegistrationInput {
    pub issuer: String,
    pub client_id: String,
    pub scopes: Vec<String>,
    pub audience: Option<String>,
    pub resource: Option<String>,
    pub grant_policy: McpOAuthGrantPolicy,
    pub metadata_digest: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct McpOAuthRegistration {
    issuer: String,
    client_id: String,
    scopes: Vec<String>,
    audience: Option<String>,
    resource: Option<String>,
    grant_policy: McpOAuthGrantPolicy,
    metadata_digest: String,
}

impl McpOAuthRegistration {
    pub fn new(input: McpOAuthRegistrationInput) -> Result<Self> {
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

        ensure!(
            !input.scopes.is_empty(),
            "mcp oauth scopes must not be empty"
        );
        let mut seen = BTreeSet::new();
        let mut scopes = Vec::with_capacity(input.scopes.len());
        for scope in input.scopes {
            let scope = scope.trim().to_owned();
            ensure!(
                !scope.is_empty(),
                "mcp oauth scopes must not contain empty values"
            );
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
        ensure_sha256_digest("metadata_digest", &input.metadata_digest)?;

        Ok(Self {
            issuer,
            client_id,
            scopes,
            audience: input.audience.map(|value| value.trim().to_owned()),
            resource: input.resource.map(|value| value.trim().to_owned()),
            grant_policy: input.grant_policy,
            metadata_digest: input.metadata_digest,
        })
    }

    pub fn issuer(&self) -> &str {
        &self.issuer
    }

    pub fn client_id(&self) -> &str {
        &self.client_id
    }

    pub fn scopes(&self) -> &[String] {
        &self.scopes
    }

    pub fn audience(&self) -> Option<&str> {
        self.audience.as_deref()
    }

    pub fn resource(&self) -> Option<&str> {
        self.resource.as_deref()
    }

    pub fn grant_policy(&self) -> McpOAuthGrantPolicy {
        self.grant_policy
    }

    pub fn metadata_digest(&self) -> &str {
        &self.metadata_digest
    }

    pub fn to_token_binding(
        &self,
        workspace_id: crate::WorkspaceId,
        server_id: McpServerId,
        config_digest: String,
    ) -> Result<McpOAuthTokenBinding> {
        McpOAuthTokenBinding::new(McpOAuthTokenBindingInput {
            workspace_id,
            server_id,
            issuer: self.issuer.clone(),
            client_id: self.client_id.clone(),
            scopes: self.scopes.clone(),
            audience: self.audience.clone().or_else(|| self.resource.clone()),
            config_digest,
            metadata_digest: self.metadata_digest.clone(),
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpOAuthMetadataInput {
    pub issuer: String,
    pub authorization_endpoint: String,
    pub device_authorization_endpoint: String,
    pub token_endpoint: String,
    pub revocation_endpoint: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct McpOAuthMetadata {
    issuer: String,
    authorization_endpoint: String,
    device_authorization_endpoint: String,
    token_endpoint: String,
    revocation_endpoint: Option<String>,
}

impl McpOAuthMetadata {
    pub fn new(input: McpOAuthMetadataInput) -> Result<Self> {
        let issuer = input.issuer.trim().to_owned();
        ensure!(
            issuer.starts_with("https://") && issuer.len() <= 2048,
            "mcp oauth issuer must be an https URL"
        );
        let authorization_endpoint = validate_oauth_endpoint(
            "authorization_endpoint",
            &issuer,
            input.authorization_endpoint,
        )?;
        let device_authorization_endpoint = validate_oauth_endpoint(
            "device_authorization_endpoint",
            &issuer,
            input.device_authorization_endpoint,
        )?;
        let token_endpoint =
            validate_oauth_endpoint("token_endpoint", &issuer, input.token_endpoint)?;
        let revocation_endpoint = input
            .revocation_endpoint
            .map(|endpoint| validate_oauth_endpoint("revocation_endpoint", &issuer, endpoint))
            .transpose()?;

        Ok(Self {
            issuer,
            authorization_endpoint,
            device_authorization_endpoint,
            token_endpoint,
            revocation_endpoint,
        })
    }

    pub fn issuer(&self) -> &str {
        &self.issuer
    }

    pub fn authorization_endpoint(&self) -> &str {
        &self.authorization_endpoint
    }

    pub fn device_authorization_endpoint(&self) -> &str {
        &self.device_authorization_endpoint
    }

    pub fn token_endpoint(&self) -> &str {
        &self.token_endpoint
    }

    pub fn revocation_endpoint(&self) -> Option<&str> {
        self.revocation_endpoint.as_deref()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct McpOAuthDeviceAuthorizationJobId(String);

impl McpOAuthDeviceAuthorizationJobId {
    pub fn new(value: impl Into<String>) -> Result<Self> {
        let value = value.into();
        ensure!(
            !value.trim().is_empty() && value.len() <= 128,
            "mcp oauth device authorization job id must be 1-128 characters"
        );
        Ok(Self(value))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum McpOAuthDeviceAuthorizationJobState {
    Pending,
    SlowDown,
    Authorized,
    Denied,
    Expired,
}

impl McpOAuthDeviceAuthorizationJobState {
    pub fn as_reason_code(self) -> &'static str {
        match self {
            Self::Pending => "mcp.authorization.device_pending",
            Self::SlowDown => "mcp.authorization.device_slow_down",
            Self::Authorized => "mcp.authorization.authorized",
            Self::Denied => "mcp.authorization.device_denied",
            Self::Expired => "mcp.authorization.device_expired",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct McpOAuthDeviceAuthorizationJob {
    pub job_id: McpOAuthDeviceAuthorizationJobId,
    pub workspace_id: crate::WorkspaceId,
    pub server_id: McpServerId,
    pub binding: McpOAuthTokenBinding,
    pub state: McpOAuthDeviceAuthorizationJobState,
    pub verification_uri: String,
    pub expires_at: OffsetDateTime,
    pub poll_interval_secs: u64,
    pub reason_code: Option<String>,
    pub created_at: OffsetDateTime,
    pub updated_at: OffsetDateTime,
}

impl McpOAuthDeviceAuthorizationJob {
    #[allow(clippy::too_many_arguments)]
    pub fn new_pending(
        job_id: McpOAuthDeviceAuthorizationJobId,
        workspace_id: crate::WorkspaceId,
        server_id: McpServerId,
        binding: McpOAuthTokenBinding,
        verification_uri: String,
        expires_at: OffsetDateTime,
        poll_interval_secs: u64,
        reason_code: Option<String>,
        now: OffsetDateTime,
    ) -> Result<Self> {
        let verification_uri = verification_uri.trim().to_owned();
        ensure!(
            verification_uri.starts_with("https://") && verification_uri.len() <= 2048,
            "mcp oauth verification uri must be an https URL"
        );
        ensure!(
            expires_at > now,
            "mcp oauth device authorization job expiry must be after creation"
        );
        ensure!(
            poll_interval_secs > 0 && poll_interval_secs <= 3600,
            "mcp oauth device authorization poll interval must be 1-3600 seconds"
        );

        Ok(Self {
            job_id,
            workspace_id,
            server_id,
            binding,
            state: McpOAuthDeviceAuthorizationJobState::Pending,
            verification_uri,
            expires_at,
            poll_interval_secs,
            reason_code,
            created_at: now,
            updated_at: now,
        })
    }

    pub fn with_state(
        mut self,
        state: McpOAuthDeviceAuthorizationJobState,
        reason_code: Option<String>,
        poll_interval_secs: Option<u64>,
        updated_at: OffsetDateTime,
    ) -> Result<Self> {
        if let Some(poll_interval_secs) = poll_interval_secs {
            ensure!(
                poll_interval_secs > 0 && poll_interval_secs <= 3600,
                "mcp oauth device authorization poll interval must be 1-3600 seconds"
            );
            self.poll_interval_secs = poll_interval_secs;
        }
        self.state = state;
        self.reason_code = reason_code;
        self.updated_at = updated_at;
        Ok(self)
    }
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

fn ensure_prefixed_sha256_digest(label: &str, value: &str) -> Result<()> {
    let Some(hex) = value.strip_prefix("sha256:") else {
        return Err(anyhow!("{label} must use sha256:<hex>"));
    };
    ensure!(
        hex.len() == 64 && hex.chars().all(|ch| ch.is_ascii_hexdigit()),
        "{label} must use sha256:<64 hex characters>"
    );
    Ok(())
}

fn ensure_mcp_registry_label(label: &str, value: &str) -> Result<String> {
    let value = value.trim().to_owned();
    ensure!(
        !value.is_empty()
            && value.len() <= 128
            && value
                .chars()
                .all(|ch| ch.is_ascii_alphanumeric() || ch == '-' || ch == '_' || ch == '.'),
        "{label} must be 1-128 ASCII label characters"
    );
    Ok(value)
}

fn digest_mcp_registry_parts(parts: &[&str]) -> String {
    let mut hasher = Sha256::new();
    for part in parts {
        hasher.update((part.len() as u64).to_be_bytes());
        hasher.update(part.as_bytes());
    }
    format!("sha256:{:x}", hasher.finalize())
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct McpRegistryCandidateId(String);

impl McpRegistryCandidateId {
    pub fn parse(value: impl Into<String>) -> Result<Self> {
        let value = value.into();
        ensure_prefixed_sha256_digest("candidate_id", &value)?;
        Ok(Self(value))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum McpRegistryCandidateState {
    Validated,
    Approved,
    Revoked,
    Stale,
    Disabled,
}

impl McpRegistryCandidateState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Validated => "validated",
            Self::Approved => "approved",
            Self::Revoked => "revoked",
            Self::Stale => "stale",
            Self::Disabled => "disabled",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpRegistryCandidateInput {
    pub registry_id: String,
    pub server_package_id: String,
    pub version: String,
    pub manifest_digest: String,
    pub artifact_digest: Option<String>,
    pub publisher_key_id: String,
    pub registry_key_id: String,
    pub state: McpRegistryCandidateState,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct McpRegistryCandidate {
    candidate_id: McpRegistryCandidateId,
    registry_id: String,
    server_package_id: String,
    version: String,
    manifest_digest: String,
    artifact_digest: Option<String>,
    publisher_key_id: String,
    registry_key_id: String,
    state: McpRegistryCandidateState,
}

impl McpRegistryCandidate {
    pub fn new(input: McpRegistryCandidateInput) -> Result<Self> {
        let registry_id = ensure_mcp_registry_label("registry_id", &input.registry_id)?;
        let server_package_id =
            ensure_mcp_registry_label("server_package_id", &input.server_package_id)?;
        let version = input.version.trim().to_owned();
        ensure!(
            !version.is_empty() && version.len() <= 128,
            "version must be 1-128 characters"
        );
        ensure_prefixed_sha256_digest("manifest_digest", &input.manifest_digest)?;
        if let Some(artifact_digest) = &input.artifact_digest {
            ensure_prefixed_sha256_digest("artifact_digest", artifact_digest)?;
        }
        let publisher_key_id =
            ensure_mcp_registry_label("publisher_key_id", &input.publisher_key_id)?;
        let registry_key_id = ensure_mcp_registry_label("registry_key_id", &input.registry_key_id)?;
        let artifact_digest = input.artifact_digest.clone().unwrap_or_default();
        let candidate_id = McpRegistryCandidateId(digest_mcp_registry_parts(&[
            &registry_id,
            &server_package_id,
            &version,
            &input.manifest_digest,
            &artifact_digest,
            &publisher_key_id,
            &registry_key_id,
        ]));

        Ok(Self {
            candidate_id,
            registry_id,
            server_package_id,
            version,
            manifest_digest: input.manifest_digest,
            artifact_digest: input.artifact_digest,
            publisher_key_id,
            registry_key_id,
            state: input.state,
        })
    }

    pub fn candidate_id(&self) -> &McpRegistryCandidateId {
        &self.candidate_id
    }
    pub fn registry_id(&self) -> &str {
        &self.registry_id
    }
    pub fn server_package_id(&self) -> &str {
        &self.server_package_id
    }
    pub fn version(&self) -> &str {
        &self.version
    }
    pub fn manifest_digest(&self) -> &str {
        &self.manifest_digest
    }
    pub fn artifact_digest(&self) -> Option<&str> {
        self.artifact_digest.as_deref()
    }
    pub fn publisher_key_id(&self) -> &str {
        &self.publisher_key_id
    }
    pub fn registry_key_id(&self) -> &str {
        &self.registry_key_id
    }
    pub fn state(&self) -> McpRegistryCandidateState {
        self.state
    }

    pub fn with_state(mut self, state: McpRegistryCandidateState) -> Self {
        self.state = state;
        self
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpRegistryDraftInput {
    pub candidate: McpRegistryCandidate,
    pub transport: McpTransport,
    pub endpoint_or_command: String,
    pub args: Vec<String>,
    pub allowed_tool_names: Vec<String>,
    pub trust_policy_digest: String,
    pub artifact_reference: String,
    pub oauth_registration_id: Option<String>,
    pub expires_at: Option<OffsetDateTime>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct McpRegistryDraft {
    candidate: McpRegistryCandidate,
    transport: McpTransport,
    endpoint_or_command: String,
    args: Vec<String>,
    allowed_tool_names: Vec<String>,
    trust_policy_digest: String,
    artifact_reference: String,
    oauth_registration_id: Option<String>,
    expires_at: Option<OffsetDateTime>,
    draft_digest: String,
}

impl McpRegistryDraft {
    pub fn new(input: McpRegistryDraftInput) -> Result<Self> {
        let endpoint_or_command = input.endpoint_or_command.trim().to_owned();
        ensure!(
            !endpoint_or_command.is_empty() && endpoint_or_command.len() <= 2048,
            "endpoint_or_command must be 1-2048 characters"
        );
        ensure_prefixed_sha256_digest("trust_policy_digest", &input.trust_policy_digest)?;
        let artifact_reference = input.artifact_reference.trim().to_owned();
        ensure!(
            !artifact_reference.is_empty() && artifact_reference.len() <= 2048,
            "artifact_reference must be 1-2048 characters"
        );
        ensure!(
            !input.allowed_tool_names.is_empty(),
            "allowed_tool_names must not be empty"
        );
        let mut allowed_tool_names = input.allowed_tool_names;
        for tool_name in &allowed_tool_names {
            ensure!(
                tool_name.starts_with("mcp.")
                    && tool_name.len() <= 256
                    && !tool_name.chars().any(char::is_whitespace),
                "allowed tool name must be an exact normalized MCP name"
            );
        }
        allowed_tool_names.sort();
        allowed_tool_names.dedup();
        let args = input.args;
        ensure!(
            args.iter()
                .all(|arg| !arg.contains('\0') && arg.len() <= 2048),
            "args must be bounded and contain no NUL bytes"
        );
        let oauth_registration_id = input
            .oauth_registration_id
            .map(|value| ensure_mcp_registry_label("oauth_registration_id", &value))
            .transpose()?;
        let expires_at = input.expires_at;
        let mut parts = vec![
            input.candidate.candidate_id.as_str(),
            input.candidate.registry_id(),
            input.candidate.server_package_id(),
            input.candidate.version(),
            input.candidate.manifest_digest(),
            input.transport.as_str(),
            &endpoint_or_command,
            &input.trust_policy_digest,
            &artifact_reference,
        ];
        for arg in &args {
            parts.push(arg);
        }
        for tool_name in &allowed_tool_names {
            parts.push(tool_name);
        }
        if let Some(oauth_registration_id) = &oauth_registration_id {
            parts.push(oauth_registration_id);
        }
        let expires_at_string = expires_at.map(|value| value.unix_timestamp().to_string());
        if let Some(expires_at) = &expires_at_string {
            parts.push(expires_at);
        }
        let draft_digest = digest_mcp_registry_parts(&parts);

        Ok(Self {
            candidate: input.candidate,
            transport: input.transport,
            endpoint_or_command,
            args,
            allowed_tool_names,
            trust_policy_digest: input.trust_policy_digest,
            artifact_reference,
            oauth_registration_id,
            expires_at,
            draft_digest,
        })
    }

    pub fn candidate(&self) -> &McpRegistryCandidate {
        &self.candidate
    }
    pub fn transport(&self) -> McpTransport {
        self.transport
    }
    pub fn endpoint_or_command(&self) -> &str {
        &self.endpoint_or_command
    }
    pub fn args(&self) -> &[String] {
        &self.args
    }
    pub fn allowed_tool_names(&self) -> &[String] {
        &self.allowed_tool_names
    }
    pub fn trust_policy_digest(&self) -> &str {
        &self.trust_policy_digest
    }
    pub fn artifact_reference(&self) -> &str {
        &self.artifact_reference
    }
    pub fn oauth_registration_id(&self) -> Option<&str> {
        self.oauth_registration_id.as_deref()
    }
    pub fn expires_at(&self) -> Option<OffsetDateTime> {
        self.expires_at
    }
    pub fn digest(&self) -> &str {
        &self.draft_digest
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum McpRegistryReasonCode {
    RegistryNotAllowed,
    RegistryKeyUnknown,
    PublisherKeyUnknown,
    SignatureInvalid,
    DigestMismatch,
    DraftDigestMismatch,
    ConfigRevisionConflict,
}

impl McpRegistryReasonCode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::RegistryNotAllowed => "mcp.registry.not_allowlisted",
            Self::RegistryKeyUnknown => "mcp.registry.registry_key_unknown",
            Self::PublisherKeyUnknown => "mcp.registry.publisher_key_unknown",
            Self::SignatureInvalid => "mcp.registry.signature_invalid",
            Self::DigestMismatch => "mcp.registry.digest_mismatch",
            Self::DraftDigestMismatch => "mcp.registry.draft_digest_mismatch",
            Self::ConfigRevisionConflict => "mcp.registry.config_revision_conflict",
        }
    }
}

fn validate_oauth_endpoint(label: &str, issuer: &str, value: String) -> Result<String> {
    let value = value.trim().to_owned();
    ensure!(
        value.starts_with("https://"),
        "mcp oauth {label} must be an https URL"
    );
    ensure!(
        value == issuer || value.starts_with(&format!("{issuer}/")),
        "mcp oauth {label} must match issuer"
    );
    ensure!(value.len() <= 2048, "mcp oauth {label} is too long");
    Ok(value)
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
    TransportForbidden,
    TransportSessionExpired,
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
            Self::TransportForbidden => "mcp.operator.transport.forbidden",
            Self::TransportSessionExpired => "mcp.operator.transport.session_expired",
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

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub grant_status: Option<String>,
    #[serde(default)]
    pub active_mutation_grant_count: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mutation_scope: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub descriptor_hint_conflicts: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct McpOperatorOAuthRegistrationSummary {
    pub issuer: String,
    pub client_id: String,
    pub scopes: Vec<String>,
    pub audience: Option<String>,
    pub resource: Option<String>,
    pub grant_policy: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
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
    #[serde(default)]
    pub catalog_digest: String,
    pub startup_policy: String,
    pub read_only: bool,
    #[serde(default)]
    pub operator_attest_read_only: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub read_only_source: Option<String>,
    pub credential_refs: Vec<String>,
    pub trust_state: Option<String>,
    pub allowed_tool_name_prefixes: Vec<String>,
    pub allowed_resource_uri_prefixes: Vec<String>,
    pub latest_check: Option<McpServerCheckEvidence>,
    pub next_action: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub authorization_state: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub authorization_reason_code: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub authorization_expiry: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub authorization_redaction_marker: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub runtime_resolution: Option<RuntimeResolutionEvidence>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub oauth_registration: Option<McpOperatorOAuthRegistrationSummary>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub grant_status: Option<String>,
    #[serde(default)]
    pub active_mutation_grant_count: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mutation_scope: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub descriptor_hint_conflicts: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mutation_risk_class: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub network_scope: Option<String>,
}

/// Sanitized MCP tool descriptor persisted in catalog snapshots.
/// Must not contain secret values, raw server payloads, or mutable tool output.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct McpCatalogSanitizedToolDescriptor {
    pub name: String,
    pub description: String,
    pub input_schema_json: String,
    pub read_only: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub read_only_hint: Option<bool>,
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
