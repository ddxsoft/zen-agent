use anyhow::Result;
use async_trait::async_trait;
use zen_agent_domain::{SessionContextProjectionRecord, SessionId};

#[async_trait]
pub trait ContextProjectionStorePort: Send + Sync {
    async fn upsert_latest_session_projection(
        &self,
        projection: SessionContextProjectionRecord,
    ) -> Result<SessionContextProjectionRecord>;

    async fn get_latest_session_projection(
        &self,
        session_id: &SessionId,
    ) -> Result<Option<SessionContextProjectionRecord>>;
}
