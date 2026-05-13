use anyhow::{anyhow, Result};
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use uuid::Uuid;

use crate::{SessionId, TaskId};

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ExperienceRecordId(pub Uuid);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ExperienceOutcome {
    Succeeded,
    Failed,
    Blocked,
    Abandoned,
}

impl ExperienceOutcome {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Succeeded => "SUCCEEDED",
            Self::Failed => "FAILED",
            Self::Blocked => "BLOCKED",
            Self::Abandoned => "ABANDONED",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ExperienceExtractionStatus {
    Extracted,
    Degraded,
    Skipped,
}

impl ExperienceExtractionStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Extracted => "EXTRACTED",
            Self::Degraded => "DEGRADED",
            Self::Skipped => "SKIPPED",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum LearningSignalKind {
    TaskSucceeded,
    TaskFailed,
    ApprovalPending,
    ApprovalDenied,
    ApprovalRemembered,
    ToolFailed,
    ProviderFailed,
    SessionResumed,
    RecoveryDegraded,
    OperatorCorrection,
}

impl LearningSignalKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::TaskSucceeded => "task_succeeded",
            Self::TaskFailed => "task_failed",
            Self::ApprovalPending => "approval_pending",
            Self::ApprovalDenied => "approval_denied",
            Self::ApprovalRemembered => "approval_remembered",
            Self::ToolFailed => "tool_failed",
            Self::ProviderFailed => "provider_failed",
            Self::SessionResumed => "session_resumed",
            Self::RecoveryDegraded => "recovery_degraded",
            Self::OperatorCorrection => "operator_correction",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LearningSignal {
    pub kind: LearningSignalKind,
    pub detail: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExperienceRecord {
    pub experience_id: ExperienceRecordId,
    pub session_id: SessionId,
    pub task_id: TaskId,
    pub outcome: ExperienceOutcome,
    pub extraction_status: ExperienceExtractionStatus,
    pub source_first_sequence_no: i64,
    pub source_last_sequence_no: i64,
    pub summary: String,
    pub signals: Vec<LearningSignal>,
    pub confidence: u8,
    pub created_at: OffsetDateTime,
    pub updated_at: OffsetDateTime,
}

impl ExperienceRecord {
    pub fn validate(&self) -> Result<()> {
        if self.source_first_sequence_no < 1 {
            return Err(anyhow!("experience source_first_sequence_no must be >= 1"));
        }
        if self.source_last_sequence_no < self.source_first_sequence_no {
            return Err(anyhow!(
                "experience source_last_sequence_no must be >= source_first_sequence_no"
            ));
        }
        if self.summary.trim().is_empty() {
            return Err(anyhow!("experience summary must not be empty"));
        }
        if self.confidence > 100 {
            return Err(anyhow!("experience confidence must be <= 100"));
        }
        Ok(())
    }
}
