use anyhow::{anyhow, Result};
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use uuid::Uuid;

use crate::SessionId;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CompressionTriggerReason {
    ThresholdExceeded,
}

impl CompressionTriggerReason {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::ThresholdExceeded => "threshold_exceeded",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProjectionLifecycleSource {
    None,
    Rebuilt,
    Persisted,
    Degraded,
}

impl ProjectionLifecycleSource {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Rebuilt => "rebuilt",
            Self::Persisted => "persisted",
            Self::Degraded => "degraded",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct SessionContextProjectionId(pub Uuid);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionContextProjectionRecord {
    pub projection_id: SessionContextProjectionId,
    pub session_id: SessionId,
    pub workspace_id: String,
    pub through_sequence_no: i64,
    pub source_first_sequence_no: i64,
    pub source_last_sequence_no: i64,
    pub source_event_count: usize,
    pub compression_reason: String,
    pub compressed_transcript: String,
    pub created_at: OffsetDateTime,
    pub updated_at: OffsetDateTime,
}

impl SessionContextProjectionRecord {
    pub fn new_for_compression(
        session_id: SessionId,
        workspace_id: String,
        source_first_sequence_no: i64,
        source_last_sequence_no: i64,
        source_event_count: usize,
        compression_reason: String,
        compressed_transcript: String,
        now: OffsetDateTime,
    ) -> Self {
        Self {
            projection_id: SessionContextProjectionId(Uuid::new_v4()),
            session_id,
            workspace_id,
            through_sequence_no: source_last_sequence_no,
            source_first_sequence_no,
            source_last_sequence_no,
            source_event_count,
            compression_reason,
            compressed_transcript,
            created_at: now,
            updated_at: now,
        }
    }

    pub fn validate(&self) -> Result<()> {
        if self.through_sequence_no < 1 {
            return Err(anyhow!(
                "session context projection through_sequence_no must be >= 1"
            ));
        }

        if self.source_first_sequence_no < 1 {
            return Err(anyhow!(
                "session context projection source_first_sequence_no must be >= 1"
            ));
        }

        if self.source_last_sequence_no < self.source_first_sequence_no {
            return Err(anyhow!(
                "session context projection source_last_sequence_no must be >= source_first_sequence_no"
            ));
        }

        if self.through_sequence_no != self.source_last_sequence_no {
            return Err(anyhow!(
                "session context projection through_sequence_no must equal source_last_sequence_no"
            ));
        }

        if self.source_event_count == 0 {
            return Err(anyhow!(
                "session context projection source_event_count must be > 0"
            ));
        }

        if self.compression_reason.trim().is_empty() {
            return Err(anyhow!(
                "session context projection compression_reason must not be empty"
            ));
        }

        Ok(())
    }
}
