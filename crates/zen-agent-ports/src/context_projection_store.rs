use anyhow::Result;
use async_trait::async_trait;
use time::OffsetDateTime;
use zen_agent_domain::{
    CompactionCheckpointId, CompactionCheckpointRecord, FrontierStoreBreakerRecord,
    FrontierStoreFailureEvidence, LlmCompactionAttemptRecord, LlmCompactionBreakerRecord,
    ProjectionRepairEvidenceId, ProjectionRepairEvidenceRecord, SemanticFoldBreakerRecord,
    SessionContextProjectionId, SessionContextProjectionRecord, SessionId,
    ToolOutputContextProjectionRecord,
};

/// The store returned a row, but its projection data could not be decoded.
/// Query failures must remain distinguishable from malformed stored data.
#[derive(Debug)]
pub struct UnreadableSessionProjection;

impl std::fmt::Display for UnreadableSessionProjection {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("unreadable session projection")
    }
}

impl std::error::Error for UnreadableSessionProjection {}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionProjectionRowToken {
    pub session_id: SessionId,
    pub workspace_id: String,
    pub projection_id: SessionContextProjectionId,
    pub through_sequence_no: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExpectedFrontier {
    Absent {
        session_id: SessionId,
        workspace_id: String,
    },
    Present {
        session_id: SessionId,
        workspace_id: String,
        projection_id: SessionContextProjectionId,
        through_sequence_no: i64,
    },
}

impl From<SessionProjectionRowToken> for ExpectedFrontier {
    fn from(token: SessionProjectionRowToken) -> Self {
        Self::Present {
            session_id: token.session_id,
            workspace_id: token.workspace_id,
            projection_id: token.projection_id,
            through_sequence_no: token.through_sequence_no,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FrontierCommitCommand {
    pub expected: ExpectedFrontier,
    pub candidate_projection: SessionContextProjectionRecord,
    pub candidate_checkpoint: CompactionCheckpointRecord,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FrontierCommitRejectionReason {
    CandidateNotMonotonic,
    IdentityMismatch,
    CoverageMismatch,
    CheckpointDeltaMismatch,
    ProjectionLinkageMismatch,
    InvalidCheckpointKind,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FrontierCommitOutcome {
    Advanced {
        projection_id: SessionContextProjectionId,
        through_sequence_no: i64,
        checkpoint_id: CompactionCheckpointId,
    },
    Conflict {
        current: Option<SessionProjectionRowToken>,
    },
    Rejected {
        reason: FrontierCommitRejectionReason,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectionRepairCommand {
    pub expected: ExpectedFrontier,
    pub repaired_projection: SessionContextProjectionRecord,
    pub repair_evidence: ProjectionRepairEvidenceRecord,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProjectionRepairRejectionReason {
    ExpectedPresentRequired,
    IdentityChanged,
    CoverageChanged,
    CreatedAtChanged,
    EvidenceMismatch,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProjectionRepairOutcome {
    Repaired {
        projection_id: SessionContextProjectionId,
        through_sequence_no: i64,
        repair_id: ProjectionRepairEvidenceId,
    },
    Conflict {
        current: Option<SessionProjectionRowToken>,
    },
    Rejected {
        reason: ProjectionRepairRejectionReason,
    },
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

impl From<SessionProjectionRowEnvelope> for SessionContextProjectionRecord {
    fn from(row: SessionProjectionRowEnvelope) -> Self {
        Self {
            projection_id: row.token.projection_id,
            session_id: row.token.session_id,
            workspace_id: row.token.workspace_id,
            through_sequence_no: row.token.through_sequence_no,
            source_first_sequence_no: row.source_first_sequence_no,
            source_last_sequence_no: row.source_last_sequence_no,
            source_event_count: row.source_event_count,
            compression_reason: row.compression_reason,
            compressed_transcript: row.encoded_payload,
            created_at: row.created_at,
            updated_at: row.updated_at,
        }
    }
}

#[async_trait]
pub trait ContextProjectionStorePort: Send + Sync {
    async fn compare_and_advance_session_frontier(
        &self,
        _command: FrontierCommitCommand,
    ) -> Result<FrontierCommitOutcome> {
        anyhow::bail!("atomic frontier compare-and-advance unsupported")
    }

    async fn get_frontier_checkpoint_by_projection_id(
        &self,
        _projection_id: &SessionContextProjectionId,
    ) -> Result<Option<CompactionCheckpointRecord>> {
        anyhow::bail!("frontier checkpoint lookup unsupported")
    }

    async fn compare_and_repair_session_projection(
        &self,
        _command: ProjectionRepairCommand,
    ) -> Result<ProjectionRepairOutcome> {
        anyhow::bail!("atomic frontier compare-and-repair unsupported")
    }

    async fn get_frontier_store_breaker(
        &self,
        _session_id: &SessionId,
    ) -> Result<Option<FrontierStoreBreakerRecord>> {
        anyhow::bail!("frontier store breaker unsupported")
    }

    async fn upsert_frontier_store_breaker(
        &self,
        record: FrontierStoreBreakerRecord,
    ) -> Result<FrontierStoreBreakerRecord> {
        record.validate()?;
        anyhow::bail!("frontier store breaker unsupported")
    }

    async fn insert_frontier_store_failure(
        &self,
        evidence: FrontierStoreFailureEvidence,
    ) -> Result<FrontierStoreFailureEvidence> {
        evidence.validate()?;
        anyhow::bail!("frontier store failure evidence unsupported")
    }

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

    #[allow(clippy::too_many_arguments)]
    async fn get_semantic_fold_breaker(
        &self,
        _workspace_id: &str,
        _route_id: &str,
        _provider_id: &str,
        _model_id: &str,
        _data_processing_policy_id: &str,
        _data_processing_policy_revision: u16,
    ) -> Result<Option<SemanticFoldBreakerRecord>> {
        anyhow::bail!("semantic fold breaker unsupported")
    }

    async fn upsert_semantic_fold_breaker(
        &self,
        record: SemanticFoldBreakerRecord,
    ) -> Result<SemanticFoldBreakerRecord> {
        record.validate()?;
        anyhow::bail!("semantic fold breaker unsupported")
    }
}
