use anyhow::Result;
use async_trait::async_trait;
use zen_agent_domain::{
    CompactionCheckpointRecord, LlmCompactionAttemptRecord, LlmCompactionBreakerRecord,
    SessionContextProjectionRecord, SessionId, ToolOutputContextProjectionRecord,
};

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

    async fn insert_tool_output_projection(
        &self,
        projection: ToolOutputContextProjectionRecord,
    ) -> Result<ToolOutputContextProjectionRecord>;

    async fn get_tool_output_projection(
        &self,
        tool_call_id: &str,
    ) -> Result<Option<ToolOutputContextProjectionRecord>>;

    async fn insert_compaction_checkpoint(
        &self,
        checkpoint: CompactionCheckpointRecord,
    ) -> Result<CompactionCheckpointRecord>;

    async fn get_latest_compaction_checkpoint(
        &self,
        session_id: &SessionId,
    ) -> Result<Option<CompactionCheckpointRecord>>;

    async fn upsert_llm_compaction_breaker(
        &self,
        breaker: LlmCompactionBreakerRecord,
    ) -> Result<LlmCompactionBreakerRecord> {
        breaker.validate()?;
        Ok(breaker)
    }

    async fn get_llm_compaction_breaker(
        &self,
        _session_id: &SessionId,
    ) -> Result<Option<LlmCompactionBreakerRecord>> {
        Ok(None)
    }

    async fn insert_llm_compaction_attempt(
        &self,
        attempt: LlmCompactionAttemptRecord,
    ) -> Result<LlmCompactionAttemptRecord> {
        attempt.validate()?;
        Ok(attempt)
    }

    async fn get_latest_llm_compaction_attempt(
        &self,
        _session_id: &SessionId,
    ) -> Result<Option<LlmCompactionAttemptRecord>> {
        Ok(None)
    }
}
