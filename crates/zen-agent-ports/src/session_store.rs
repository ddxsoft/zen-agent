use anyhow::Result;
use async_trait::async_trait;
use zen_agent_domain::{SessionId, SessionLifecycleState, SessionRecord};

pub const SESSION_LIST_LIMIT_MAX: usize = 100;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionListQuery {
    pub limit: usize,
    pub status_filter: Option<SessionLifecycleState>,
}

impl SessionListQuery {
    pub fn bounded_limit(&self) -> usize {
        self.limit.clamp(1, SESSION_LIST_LIMIT_MAX)
    }
}

#[async_trait]
pub trait SessionStorePort: Send + Sync {
    async fn create_session(&self, session: SessionRecord) -> Result<SessionRecord>;

    async fn get_session(&self, session_id: &SessionId) -> Result<Option<SessionRecord>>;

    async fn update_session(&self, session: SessionRecord) -> Result<SessionRecord>;

    async fn list_sessions(&self, query: SessionListQuery) -> Result<Vec<SessionRecord>>;
}
