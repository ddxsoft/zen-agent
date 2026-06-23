use anyhow::Result;
use async_trait::async_trait;
use time::OffsetDateTime;
use zen_agent_domain::{
    McpAuthorizationState, McpOAuthAuthorizationRecord, McpOAuthDeviceAuthorizationJob,
    McpOAuthDeviceAuthorizationJobId, McpOAuthDeviceAuthorizationJobState, McpOAuthMetadata,
    McpOAuthRegistration, McpOAuthTokenBinding, McpOAuthTokenMaterial, McpServerId, WorkspaceId,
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

    async fn authorization_job_status(
        &self,
        job_id: &McpOAuthDeviceAuthorizationJobId,
    ) -> Result<Option<McpOAuthDeviceAuthorizationJob>>;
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
