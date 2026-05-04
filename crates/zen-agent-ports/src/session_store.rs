use anyhow::Result;
use async_trait::async_trait;
use zen_agent_domain::{SessionId, SessionRecord};

#[async_trait]
pub trait SessionStorePort: Send + Sync {
    async fn create_session(&self, session: SessionRecord) -> Result<SessionRecord>;

    async fn get_session(&self, session_id: &SessionId) -> Result<Option<SessionRecord>>;

    async fn update_session(&self, session: SessionRecord) -> Result<SessionRecord>;
}
