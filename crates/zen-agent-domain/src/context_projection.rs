use anyhow::{anyhow, Result};
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use uuid::Uuid;

use crate::{SessionId, ToolOutputCompactionEvidence};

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

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ToolOutputContextProjectionId(pub Uuid);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolOutputContextProjectionRecord {
    pub projection_id: ToolOutputContextProjectionId,
    pub session_id: SessionId,
    pub task_id: String,
    pub tool_call_id: String,
    pub tool_name: String,
    pub original_output_json: String,
    pub compacted_output_json: String,
    pub evidence: ToolOutputCompactionEvidence,
    pub created_at: OffsetDateTime,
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

impl ToolOutputContextProjectionRecord {
    pub fn new(
        session_id: SessionId,
        task_id: impl Into<String>,
        tool_call_id: impl Into<String>,
        tool_name: impl Into<String>,
        original_output_json: impl Into<String>,
        compacted_output_json: impl Into<String>,
        evidence: ToolOutputCompactionEvidence,
    ) -> Result<Self> {
        let task_id = task_id.into();
        if task_id.trim().is_empty() {
            return Err(anyhow!(
                "tool output context projection task_id must not be empty"
            ));
        }

        let tool_call_id = tool_call_id.into();
        if tool_call_id.trim().is_empty() {
            return Err(anyhow!(
                "tool output context projection tool_call_id must not be empty"
            ));
        }

        let tool_name = tool_name.into();
        if tool_name.trim().is_empty() {
            return Err(anyhow!(
                "tool output context projection tool_name must not be empty"
            ));
        }

        let original_output_json = original_output_json.into();
        let compacted_output_json = compacted_output_json.into();
        if original_output_json.trim().is_empty() {
            return Err(anyhow!(
                "tool output context projection original_output_json must not be empty"
            ));
        }
        if compacted_output_json.trim().is_empty() {
            return Err(anyhow!(
                "tool output context projection compacted_output_json must not be empty"
            ));
        }
        if evidence.tool_call_id != tool_call_id {
            return Err(anyhow!(
                "tool output context projection evidence tool_call_id must match record tool_call_id"
            ));
        }
        if evidence.tool_name != tool_name {
            return Err(anyhow!(
                "tool output context projection evidence tool_name must match record tool_name"
            ));
        }

        Ok(Self {
            projection_id: ToolOutputContextProjectionId(Uuid::new_v4()),
            session_id,
            task_id,
            tool_call_id,
            tool_name,
            original_output_json,
            compacted_output_json,
            evidence,
            created_at: OffsetDateTime::now_utc(),
        })
    }
}
