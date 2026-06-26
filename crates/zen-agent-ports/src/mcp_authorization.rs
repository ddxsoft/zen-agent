use anyhow::Result;
use async_trait::async_trait;
use std::{sync::Arc, time::Duration as StdDuration};
use time::OffsetDateTime;
use zen_agent_domain::{
    McpAuthorizationState, McpOAuthAuthorizationRecord, McpOAuthDeviceAuthorizationJob,
    McpOAuthDeviceAuthorizationJobId, McpOAuthDeviceAuthorizationJobState, McpOAuthMetadata,
    McpOAuthPkceAuthorizationJob, McpOAuthPkceAuthorizationJobId,
    McpOAuthPkceAuthorizationJobState, McpOAuthRegistration, McpOAuthTokenBinding,
    McpOAuthTokenMaterial, McpServerId, WorkspaceId,
};

#[async_trait]
pub trait McpAuthorizationStorePort: Send + Sync {
    async fn upsert_authorization(&self, record: McpOAuthAuthorizationRecord) -> Result<()>;

    async fn current_authorization(
        &self,
        binding: &McpOAuthTokenBinding,
    ) -> Result<Option<McpOAuthAuthorizationRecord>>;

    async fn mark_authorization_state(
        &self,
        binding: &McpOAuthTokenBinding,
        state: McpAuthorizationState,
        reason_code: Option<String>,
        updated_at: OffsetDateTime,
    ) -> Result<()>;
}

#[async_trait]
pub trait McpOAuthTokenStorePort: Send + Sync {
    async fn store_tokens(
        &self,
        binding: &McpOAuthTokenBinding,
        material: McpOAuthTokenMaterial,
    ) -> Result<()>;

    async fn resolve_access_token(
        &self,
        binding: &McpOAuthTokenBinding,
    ) -> Result<Option<McpOAuthAccessToken>>;

    async fn take_refresh_token_for_authorization(
        &self,
        binding: &McpOAuthTokenBinding,
    ) -> Result<Option<McpOAuthRefreshToken>>;

    async fn delete_tokens(&self, binding: &McpOAuthTokenBinding) -> Result<()>;
}

#[derive(Clone, PartialEq, Eq)]
pub struct McpOAuthAccessToken {
    secret: String,
}

impl McpOAuthAccessToken {
    pub fn new(secret: String) -> Self {
        Self { secret }
    }

    pub fn expose_secret(&self) -> &str {
        &self.secret
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct McpOAuthRefreshToken {
    secret: String,
}

impl McpOAuthRefreshToken {
    pub fn new(secret: String) -> Self {
        Self { secret }
    }

    pub fn expose_secret(&self) -> &str {
        &self.secret
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpOAuthMetadataDiscoveryRequest {
    pub metadata_url: String,
    pub expected_issuer: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpOAuthDeviceAuthorizationStartRequest {
    pub workspace_id: WorkspaceId,
    pub server_id: McpServerId,
    pub binding: McpOAuthTokenBinding,
    pub metadata: McpOAuthMetadata,
    pub registration: McpOAuthRegistration,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpOAuthDeviceAuthorizationStart {
    pub job: McpOAuthDeviceAuthorizationJob,
    pub verification_uri: String,
    pub user_code: String,
    pub poll_interval_secs: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpOAuthDevicePollRequest {
    pub job_id: McpOAuthDeviceAuthorizationJobId,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpOAuthPkceAuthorizationUrlRequest {
    pub metadata: McpOAuthMetadata,
    pub registration: McpOAuthRegistration,
    pub redirect_uri: String,
    pub state: String,
    pub nonce: String,
    pub code_challenge: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpOAuthPkceAuthorizationUrlStart {
    pub authorization_url: String,
    pub expires_at: OffsetDateTime,
    pub redaction_marker: String,
}

#[derive(Clone, PartialEq, Eq)]
pub struct McpOAuthPkceTokenExchangeRequest {
    pub binding: McpOAuthTokenBinding,
    pub metadata: McpOAuthMetadata,
    pub authorization_code: String,
    pub redirect_uri: String,
    pub code_verifier: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpOAuthPkceCallback {
    pub authorization_code: String,
    pub state: String,
}

#[async_trait]
pub trait McpOAuthPkceCallbackSessionPort: Send + Sync {
    fn redirect_uri(&self) -> &str;

    fn callback_address(&self) -> &str;

    async fn wait_for_callback(&self, timeout: StdDuration) -> Result<McpOAuthPkceCallback>;
}

#[async_trait]
pub trait McpOAuthPkceCallbackListenerFactoryPort: Send + Sync {
    async fn bind_random_loopback(&self) -> Result<Arc<dyn McpOAuthPkceCallbackSessionPort>>;
}

impl std::fmt::Debug for McpOAuthPkceTokenExchangeRequest {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("McpOAuthPkceTokenExchangeRequest")
            .field("binding", &self.binding)
            .field("metadata", &self.metadata)
            .field("authorization_code", &"REDACTED")
            .field("redirect_uri", &self.redirect_uri)
            .field("code_verifier", &"REDACTED")
            .finish()
    }
}

#[derive(Clone, PartialEq, Eq)]
pub enum McpOAuthPkceTokenExchangeOutcome {
    Authorized {
        token_material: McpOAuthTokenMaterial,
    },
    Failed {
        reason_code: String,
    },
}

impl std::fmt::Debug for McpOAuthPkceTokenExchangeOutcome {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Authorized { .. } => formatter
                .debug_struct("Authorized")
                .field("token_material", &"REDACTED")
                .finish(),
            Self::Failed { reason_code } => formatter
                .debug_struct("Failed")
                .field("reason_code", reason_code)
                .finish(),
        }
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct McpOAuthRefreshRequest {
    pub binding: McpOAuthTokenBinding,
    pub metadata: McpOAuthMetadata,
    pub refresh_token: McpOAuthRefreshToken,
}

impl std::fmt::Debug for McpOAuthRefreshRequest {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("McpOAuthRefreshRequest")
            .field("binding", &self.binding)
            .field("metadata", &self.metadata)
            .field("refresh_token", &"REDACTED")
            .finish()
    }
}

#[derive(Clone, PartialEq, Eq)]
pub enum McpOAuthRefreshOutcome {
    Refreshed {
        token_material: McpOAuthTokenMaterial,
    },
    Failed {
        reason_code: String,
    },
}

impl std::fmt::Debug for McpOAuthRefreshOutcome {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Refreshed { .. } => formatter
                .debug_struct("Refreshed")
                .field("token_material", &"REDACTED")
                .finish(),
            Self::Failed { reason_code } => formatter
                .debug_struct("Failed")
                .field("reason_code", reason_code)
                .finish(),
        }
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct McpOAuthRevokeRequest {
    pub binding: McpOAuthTokenBinding,
    pub metadata: McpOAuthMetadata,
    pub refresh_token: McpOAuthRefreshToken,
}

impl std::fmt::Debug for McpOAuthRevokeRequest {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("McpOAuthRevokeRequest")
            .field("binding", &self.binding)
            .field("metadata", &self.metadata)
            .field("refresh_token", &"REDACTED")
            .finish()
    }
}

#[derive(Clone, PartialEq, Eq)]
pub enum McpOAuthRevokeOutcome {
    Revoked,
    NotSupported,
    RemoteFailed { reason_code: String },
}

impl McpOAuthRevokeOutcome {
    pub fn reason_code(&self) -> &str {
        match self {
            Self::Revoked => "mcp.authorization.revoked",
            Self::NotSupported => "mcp.authorization.revoke_not_supported",
            Self::RemoteFailed { reason_code } => reason_code,
        }
    }
}

impl std::fmt::Debug for McpOAuthRevokeOutcome {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Revoked => formatter.write_str("Revoked"),
            Self::NotSupported => formatter.write_str("NotSupported"),
            Self::RemoteFailed { reason_code } => formatter
                .debug_struct("RemoteFailed")
                .field("reason_code", reason_code)
                .finish(),
        }
    }
}

#[derive(Clone, PartialEq, Eq)]
pub enum McpOAuthDevicePollOutcome {
    Pending {
        job: McpOAuthDeviceAuthorizationJob,
    },
    SlowDown {
        job: McpOAuthDeviceAuthorizationJob,
        poll_interval_secs: u64,
    },
    Authorized {
        job: McpOAuthDeviceAuthorizationJob,
        token_material: McpOAuthTokenMaterial,
    },
    Denied {
        job: McpOAuthDeviceAuthorizationJob,
    },
    Expired {
        job: McpOAuthDeviceAuthorizationJob,
    },
}

impl std::fmt::Debug for McpOAuthDevicePollOutcome {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Pending { job } => formatter.debug_struct("Pending").field("job", job).finish(),
            Self::SlowDown {
                job,
                poll_interval_secs,
            } => formatter
                .debug_struct("SlowDown")
                .field("job", job)
                .field("poll_interval_secs", poll_interval_secs)
                .finish(),
            Self::Authorized { job, .. } => formatter
                .debug_struct("Authorized")
                .field("job", job)
                .field("token_material", &"REDACTED")
                .finish(),
            Self::Denied { job } => formatter.debug_struct("Denied").field("job", job).finish(),
            Self::Expired { job } => formatter.debug_struct("Expired").field("job", job).finish(),
        }
    }
}

#[async_trait]
pub trait McpOAuthAuthorizationWorkflowPort: Send + Sync {
    async fn discover_metadata(
        &self,
        request: McpOAuthMetadataDiscoveryRequest,
    ) -> Result<McpOAuthMetadata>;

    async fn start_device_authorization(
        &self,
        request: McpOAuthDeviceAuthorizationStartRequest,
    ) -> Result<McpOAuthDeviceAuthorizationStart>;

    async fn poll_device_authorization(
        &self,
        request: McpOAuthDevicePollRequest,
    ) -> Result<McpOAuthDevicePollOutcome>;

    async fn start_pkce_authorization(
        &self,
        _request: McpOAuthPkceAuthorizationUrlRequest,
    ) -> Result<McpOAuthPkceAuthorizationUrlStart> {
        anyhow::bail!("mcp.authorization.workflow_unconfigured")
    }

    async fn exchange_pkce_authorization_code(
        &self,
        _request: McpOAuthPkceTokenExchangeRequest,
    ) -> Result<McpOAuthPkceTokenExchangeOutcome> {
        Ok(McpOAuthPkceTokenExchangeOutcome::Failed {
            reason_code: "mcp.authorization.code_exchange_failed".to_owned(),
        })
    }

    async fn authorization_job_status(
        &self,
        job_id: &McpOAuthDeviceAuthorizationJobId,
    ) -> Result<Option<McpOAuthDeviceAuthorizationJob>>;

    async fn refresh_authorization(
        &self,
        _request: McpOAuthRefreshRequest,
    ) -> Result<McpOAuthRefreshOutcome> {
        Ok(McpOAuthRefreshOutcome::Failed {
            reason_code: "mcp.authorization.refresh_not_supported".to_owned(),
        })
    }

    async fn revoke_authorization(
        &self,
        _request: McpOAuthRevokeRequest,
    ) -> Result<McpOAuthRevokeOutcome> {
        Ok(McpOAuthRevokeOutcome::NotSupported)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpOAuthMetadataRecord {
    pub workspace_id: WorkspaceId,
    pub server_id: McpServerId,
    pub registration: McpOAuthRegistration,
    pub config_digest: String,
    pub metadata: McpOAuthMetadata,
    pub updated_at: OffsetDateTime,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpOAuthMetadataQuery {
    pub workspace_id: WorkspaceId,
    pub server_id: McpServerId,
    pub registration: McpOAuthRegistration,
    pub config_digest: String,
}

#[async_trait]
pub trait McpOAuthDeviceAuthorizationStorePort: Send + Sync {
    async fn upsert_oauth_metadata(&self, record: McpOAuthMetadataRecord) -> Result<()>;

    async fn current_oauth_metadata(
        &self,
        query: &McpOAuthMetadataQuery,
    ) -> Result<Option<McpOAuthMetadataRecord>>;

    async fn current_oauth_metadata_for_server(
        &self,
        _workspace_id: &WorkspaceId,
        _server_id: &McpServerId,
        _config_digest: &str,
    ) -> Result<Option<McpOAuthMetadataRecord>> {
        Ok(None)
    }

    async fn upsert_device_authorization_job(
        &self,
        job: McpOAuthDeviceAuthorizationJob,
    ) -> Result<()>;

    async fn current_device_authorization_job(
        &self,
        workspace_id: &WorkspaceId,
        server_id: &McpServerId,
    ) -> Result<Option<McpOAuthDeviceAuthorizationJob>>;

    async fn device_authorization_job_by_id(
        &self,
        job_id: &McpOAuthDeviceAuthorizationJobId,
    ) -> Result<Option<McpOAuthDeviceAuthorizationJob>>;

    async fn mark_device_authorization_job_state(
        &self,
        job_id: &McpOAuthDeviceAuthorizationJobId,
        state: McpOAuthDeviceAuthorizationJobState,
        reason_code: Option<String>,
        poll_interval_secs: Option<u64>,
        updated_at: OffsetDateTime,
    ) -> Result<()>;
}

#[async_trait]
pub trait McpOAuthPkceAuthorizationStorePort: Send + Sync {
    async fn upsert_pkce_authorization_job(&self, job: McpOAuthPkceAuthorizationJob) -> Result<()>;

    async fn current_pkce_authorization_job(
        &self,
        workspace_id: &WorkspaceId,
        server_id: &McpServerId,
    ) -> Result<Option<McpOAuthPkceAuthorizationJob>>;

    async fn mark_pkce_authorization_job_state(
        &self,
        job_id: &McpOAuthPkceAuthorizationJobId,
        state: McpOAuthPkceAuthorizationJobState,
        reason_code: Option<String>,
        updated_at: OffsetDateTime,
    ) -> Result<()>;
}
