use anyhow::Result;
use async_trait::async_trait;
use time::OffsetDateTime;
use zen_agent_domain::{
    McpAuthorizationState, McpOAuthAuthorizationRecord, McpOAuthTokenBinding,
    McpOAuthTokenMaterial,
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
