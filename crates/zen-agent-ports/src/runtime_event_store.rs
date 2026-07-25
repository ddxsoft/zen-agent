use anyhow::Result;
use async_trait::async_trait;
use time::OffsetDateTime;
use zen_agent_domain::{RuntimeEventRecord, SessionId};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionRuntimeEventSummary {
    pub event_count: usize,
    pub last_sequence_no: Option<i64>,
    pub last_event_kind: Option<String>,
    pub last_recorded_at: Option<OffsetDateTime>,
}

#[async_trait]
pub trait RuntimeEventStorePort: Send + Sync {
    async fn append_event(&self, event: RuntimeEventRecord) -> Result<RuntimeEventRecord>;

    async fn list_session_events(&self, session_id: &SessionId) -> Result<Vec<RuntimeEventRecord>>;

    async fn summarize_session_events(
        &self,
        session_id: &SessionId,
    ) -> Result<SessionRuntimeEventSummary>;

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

    async fn list_session_events_by_kinds(
        &self,
        session_id: &SessionId,
        event_kinds: &[&str],
    ) -> Result<Vec<RuntimeEventRecord>>;
}
