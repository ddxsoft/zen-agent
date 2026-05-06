use anyhow::Result;
use async_trait::async_trait;
use zen_agent_domain::{RuntimeEventRecord, SessionId};

#[async_trait]
pub trait RuntimeEventStorePort: Send + Sync {
    async fn append_event(&self, event: RuntimeEventRecord) -> Result<RuntimeEventRecord>;

    async fn list_session_events(&self, session_id: &SessionId) -> Result<Vec<RuntimeEventRecord>>;

    async fn list_session_events_after(
        &self,
        session_id: &SessionId,
        after_sequence_no: i64,
    ) -> Result<Vec<RuntimeEventRecord>>;

    async fn list_session_events_after_bounded(
        &self,
        session_id: &SessionId,
        after_sequence_no: i64,
        limit: usize,
    ) -> Result<Vec<RuntimeEventRecord>>;
}
