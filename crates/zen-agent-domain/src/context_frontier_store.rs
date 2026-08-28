use anyhow::Result;
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use uuid::Uuid;

use crate::{SessionContextProjectionId, SessionId};

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ProjectionRepairEvidenceId(pub Uuid);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProjectionRepairReason {
    MalformedDeterministicPayload,
    InvalidPayloadSchema,
}

impl ProjectionRepairReason {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::MalformedDeterministicPayload => "malformed_deterministic_payload",
            Self::InvalidPayloadSchema => "invalid_payload_schema",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectionRepairEvidenceRecord {
    pub repair_id: ProjectionRepairEvidenceId,
    pub session_id: SessionId,
    pub workspace_id: String,
    pub projection_id: SessionContextProjectionId,
    pub through_sequence_no: i64,
    pub source_first_sequence_no: i64,
    pub source_last_sequence_no: i64,
    pub source_event_count: usize,
    pub reason: ProjectionRepairReason,
    pub created_at: OffsetDateTime,
}

impl ProjectionRepairEvidenceRecord {
    pub fn validate(&self) -> Result<()> {
        if self.workspace_id.trim().is_empty()
            || self.through_sequence_no < 1
            || self.source_first_sequence_no < 1
            || self.source_last_sequence_no != self.through_sequence_no
            || self.source_event_count == 0
        {
            anyhow::bail!("projection repair evidence identity or coverage is invalid");
        }
        let count = self
            .source_last_sequence_no
            .checked_sub(self.source_first_sequence_no)
            .and_then(|distance| distance.checked_add(1))
            .and_then(|count| usize::try_from(count).ok());
        if count != Some(self.source_event_count) {
            anyhow::bail!("projection repair evidence count is inconsistent");
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FrontierStoreBreakerState {
    Closed,
    Open,
    HalfOpen,
    OperatorDisabled,
}

impl FrontierStoreBreakerState {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Closed => "closed",
            Self::Open => "open",
            Self::HalfOpen => "half_open",
            Self::OperatorDisabled => "operator_disabled",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FrontierStoreFailureKind {
    ProjectionReadFailed,
    CheckpointLookupFailed,
    TransactionFailed,
    CommitFailed,
    RepairFailed,
}

impl FrontierStoreFailureKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ProjectionReadFailed => "projection_read_failed",
            Self::CheckpointLookupFailed => "checkpoint_lookup_failed",
            Self::TransactionFailed => "transaction_failed",
            Self::CommitFailed => "commit_failed",
            Self::RepairFailed => "repair_failed",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FrontierStoreBreakerPolicy {
    pub failure_threshold: u32,
    pub open_cooldown_seconds: u64,
}

impl Default for FrontierStoreBreakerPolicy {
    fn default() -> Self {
        Self {
            failure_threshold: 3,
            open_cooldown_seconds: 60,
        }
    }
}

impl FrontierStoreBreakerPolicy {
    pub fn validate(&self) -> Result<()> {
        if self.failure_threshold == 0 || self.open_cooldown_seconds == 0 {
            anyhow::bail!("frontier store breaker policy values must be positive");
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FrontierStoreBreakerRecord {
    pub session_id: SessionId,
    pub state: FrontierStoreBreakerState,
    pub reason: Option<FrontierStoreFailureKind>,
    pub consecutive_failures: u32,
    pub opened_at: Option<OffsetDateTime>,
    pub half_open_probe_started_at: Option<OffsetDateTime>,
    pub updated_at: OffsetDateTime,
}

impl FrontierStoreBreakerRecord {
    pub fn new(session_id: SessionId, enabled: bool, now: OffsetDateTime) -> Self {
        Self {
            session_id,
            state: if enabled {
                FrontierStoreBreakerState::Closed
            } else {
                FrontierStoreBreakerState::OperatorDisabled
            },
            reason: None,
            consecutive_failures: 0,
            opened_at: None,
            half_open_probe_started_at: None,
            updated_at: now,
        }
    }

    pub fn validate(&self) -> Result<()> {
        match self.state {
            FrontierStoreBreakerState::Closed => {
                if self.reason.is_some()
                    || self.opened_at.is_some()
                    || self.half_open_probe_started_at.is_some()
                {
                    anyhow::bail!("closed frontier store breaker state is invalid");
                }
            }
            FrontierStoreBreakerState::Open => {
                if self.reason.is_none()
                    || self.consecutive_failures == 0
                    || self.opened_at.is_none()
                    || self.half_open_probe_started_at.is_some()
                    || self
                        .opened_at
                        .is_some_and(|opened_at| opened_at > self.updated_at)
                {
                    anyhow::bail!("open frontier store breaker state is invalid");
                }
            }
            FrontierStoreBreakerState::HalfOpen => {
                if self.reason.is_none()
                    || self.consecutive_failures == 0
                    || self.opened_at.is_none()
                    || self.half_open_probe_started_at.is_none()
                    || self
                        .opened_at
                        .zip(self.half_open_probe_started_at)
                        .is_some_and(|(opened_at, probe_at)| {
                            opened_at > probe_at || probe_at > self.updated_at
                        })
                {
                    anyhow::bail!("half-open frontier store breaker state is invalid");
                }
            }
            FrontierStoreBreakerState::OperatorDisabled => {
                if self.reason.is_some()
                    || self.consecutive_failures != 0
                    || self.opened_at.is_some()
                    || self.half_open_probe_started_at.is_some()
                {
                    anyhow::bail!("operator-disabled frontier store breaker state is invalid");
                }
            }
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct FrontierStoreAttemptId(pub Uuid);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FrontierStoreOperation {
    ReadProjection,
    CompareAndAdvance,
    LookupCheckpoint,
    CompareAndRepair,
}

impl FrontierStoreOperation {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ReadProjection => "read_projection",
            Self::CompareAndAdvance => "compare_and_advance",
            Self::LookupCheckpoint => "lookup_checkpoint",
            Self::CompareAndRepair => "compare_and_repair",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FrontierStoreFailureEvidence {
    pub attempt_id: FrontierStoreAttemptId,
    pub session_id: SessionId,
    pub projection_id: Option<SessionContextProjectionId>,
    pub operation: FrontierStoreOperation,
    pub failure_kind: FrontierStoreFailureKind,
    pub expected_frontier: Option<i64>,
    pub candidate_frontier: Option<i64>,
    pub created_at: OffsetDateTime,
}

impl FrontierStoreFailureEvidence {
    pub fn validate(&self) -> Result<()> {
        if self.expected_frontier.is_some_and(|value| value < 1)
            || self.candidate_frontier.is_some_and(|value| value < 1)
        {
            anyhow::bail!("frontier store failure evidence frontier is invalid");
        }
        Ok(())
    }
}
