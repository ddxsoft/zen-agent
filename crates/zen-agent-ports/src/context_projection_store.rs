use anyhow::Result;
use async_trait::async_trait;
use time::OffsetDateTime;
use zen_agent_domain::{
    CompactionCheckpointRecord, LlmCompactionAttemptRecord, LlmCompactionBreakerRecord,
    SessionContextProjectionId, SessionContextProjectionRecord, SessionId,
    ToolOutputContextProjectionRecord,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionProjectionRowToken {
    pub session_id: SessionId,
    pub workspace_id: String,
    pub projection_id: SessionContextProjectionId,
    pub through_sequence_no: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionProjectionPayloadEncoding {
    LegacyTranscriptV0190,
    DeterministicFrontierJsonV1,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionProjectionRowEnvelope {
    pub token: SessionProjectionRowToken,
    pub source_first_sequence_no: i64,
    pub source_last_sequence_no: i64,
    pub source_event_count: usize,
    pub compression_reason: String,
    pub payload_encoding: SessionProjectionPayloadEncoding,
    pub encoded_payload: String,
    pub created_at: OffsetDateTime,
    pub updated_at: OffsetDateTime,
}

impl SessionProjectionRowEnvelope {
    pub fn validate_metadata(&self) -> Result<()> {
        if self.token.workspace_id.trim().is_empty() {
            anyhow::bail!("projection row workspace id must not be blank");
        }
        if self.token.through_sequence_no < 1 {
            anyhow::bail!("projection row frontier must be positive");
        }
        if self.source_first_sequence_no < 1
            || self.source_last_sequence_no < self.source_first_sequence_no
            || self.source_last_sequence_no != self.token.through_sequence_no
        {
            anyhow::bail!("projection row source range is invalid");
        }
        if self.source_event_count == 0 {
            anyhow::bail!("projection row source event count must be positive");
        }
        if self.compression_reason.trim().is_empty() {
            anyhow::bail!("projection row compression reason must not be blank");
        }
        Ok(())
    }
}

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

    async fn get_latest_session_projection_row_envelope(
        &self,
        _session_id: &SessionId,
    ) -> Result<Option<SessionProjectionRowEnvelope>> {
        anyhow::bail!("projection row envelope unsupported")
    }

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
