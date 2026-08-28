use anyhow::{anyhow, Result};
use serde::{Deserialize, Serialize};

use crate::SessionContextProjectionId;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct SourceSequenceRange {
    pub start: i64,
    pub end: i64,
}

impl SourceSequenceRange {
    pub fn new(start: i64, end: i64) -> Result<Self> {
        if start < 1 || end < start {
            return Err(anyhow!("invalid source sequence range"));
        }
        Ok(Self { start, end })
    }

    pub fn is_immediately_before(self, other: Self) -> bool {
        self.end.checked_add(1) == Some(other.start)
    }

    pub fn validate(self) -> Result<()> {
        Self::new(self.start, self.end).map(|_| ())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct InvocationMessageSpan {
    pub start: usize,
    pub end_exclusive: usize,
}

impl InvocationMessageSpan {
    pub fn new(start: usize, end_exclusive: usize) -> Result<Self> {
        if end_exclusive <= start {
            return Err(anyhow!("invocation span must be non-empty"));
        }
        Ok(Self {
            start,
            end_exclusive,
        })
    }

    pub fn validate(self) -> Result<()> {
        Self::new(self.start, self.end_exclusive).map(|_| ())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct MessageIndexSpan {
    pub start: usize,
    pub end_exclusive: usize,
}

impl MessageIndexSpan {
    pub fn new(start: usize, end_exclusive: usize) -> Result<Self> {
        if end_exclusive <= start {
            return Err(anyhow!("message span must be non-empty"));
        }
        Ok(Self {
            start,
            end_exclusive,
        })
    }

    pub fn validate(self) -> Result<()> {
        Self::new(self.start, self.end_exclusive).map(|_| ())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum MessageOrigin {
    Projection {
        projection_id: SessionContextProjectionId,
        through_sequence_no: i64,
    },
    RuntimeEvents {
        source_start: i64,
        source_end: i64,
    },
    CurrentLoop {
        task_id: String,
        tool_call_id: Option<String>,
    },
    CurrentUser,
    SyntheticRequired,
}

impl MessageOrigin {
    pub fn validate(&self) -> Result<()> {
        match self {
            Self::Projection {
                through_sequence_no,
                ..
            } if *through_sequence_no < 1 => {
                Err(anyhow!("projection origin frontier must be positive"))
            }
            Self::RuntimeEvents {
                source_start,
                source_end,
            } => SourceSequenceRange::new(*source_start, *source_end).map(|_| ()),
            Self::CurrentLoop {
                task_id,
                tool_call_id,
            } => {
                if task_id.trim().is_empty() {
                    return Err(anyhow!("current-loop task id must not be blank"));
                }
                if tool_call_id
                    .as_deref()
                    .is_some_and(|tool_call_id| tool_call_id.trim().is_empty())
                {
                    return Err(anyhow!("current-loop tool-call id must not be blank"));
                }
                Ok(())
            }
            _ => Ok(()),
        }
    }

    pub fn durable_range(&self) -> Option<SourceSequenceRange> {
        match self {
            Self::RuntimeEvents {
                source_start,
                source_end,
            } => SourceSequenceRange::new(*source_start, *source_end).ok(),
            _ => None,
        }
    }

    pub fn is_invocation_local(&self) -> bool {
        matches!(
            self,
            Self::CurrentLoop { .. } | Self::CurrentUser | Self::SyntheticRequired
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReplayFrameCoverage {
    pub durable_range: Option<SourceSequenceRange>,
    pub invocation_span: Option<InvocationMessageSpan>,
}

impl ReplayFrameCoverage {
    pub fn new(
        durable_range: Option<SourceSequenceRange>,
        invocation_span: Option<InvocationMessageSpan>,
    ) -> Result<Self> {
        if durable_range.is_none() && invocation_span.is_none() {
            return Err(anyhow!("replay coverage must not be empty"));
        }
        Ok(Self {
            durable_range,
            invocation_span,
        })
    }

    pub fn durable_only(range: SourceSequenceRange) -> Self {
        Self {
            durable_range: Some(range),
            invocation_span: None,
        }
    }

    pub fn invocation_only(span: InvocationMessageSpan) -> Self {
        Self {
            durable_range: None,
            invocation_span: Some(span),
        }
    }

    pub fn is_invocation_local(self) -> bool {
        self.invocation_span.is_some()
    }

    pub fn validate(self) -> Result<()> {
        if self.durable_range.is_none() && self.invocation_span.is_none() {
            return Err(anyhow!("replay coverage must not be empty"));
        }
        if let Some(range) = self.durable_range {
            range.validate()?;
        }
        if let Some(span) = self.invocation_span {
            span.validate()?;
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ReplayFrameKind {
    ProjectionBaseline,
    CompletedTurn,
    CompletedToolExchange,
    ActiveToolChain,
    ApprovalRecoveryDependency,
    CurrentInput,
    SyntheticRequired,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ReplayProtectionReason {
    CurrentUser,
    ActiveToolChain,
    RecentCompleteExchange,
    ApprovalRecoveryDependency,
    InvocationLocal,
    UnmappedOrigin,
    SequenceGap,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ReplayProtection {
    Foldable,
    Protected(ReplayProtectionReason),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ReplayFrameRejectionReason {
    EmptyCoverage,
    InvalidDurableRange,
    InvalidInvocationSpan,
    InvalidMessageSpan,
    InvalidOrigin,
    OriginCoverageMismatch,
    AtomicGroupNonAdjacent,
    DurableRangeOverlap,
    FrontierPrefixIneligible,
}

impl ReplayFrameRejectionReason {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::EmptyCoverage => "empty_coverage",
            Self::InvalidDurableRange => "invalid_durable_range",
            Self::InvalidInvocationSpan => "invalid_invocation_span",
            Self::InvalidMessageSpan => "invalid_message_span",
            Self::InvalidOrigin => "invalid_origin",
            Self::OriginCoverageMismatch => "origin_coverage_mismatch",
            Self::AtomicGroupNonAdjacent => "atomic_group_non_adjacent",
            Self::DurableRangeOverlap => "durable_range_overlap",
            Self::FrontierPrefixIneligible => "frontier_prefix_ineligible",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReplayFrame {
    pub coverage: ReplayFrameCoverage,
    pub kind: ReplayFrameKind,
    pub estimated_units: u32,
    pub protection: ReplayProtection,
    pub message_span: Option<MessageIndexSpan>,
}

impl ReplayFrame {
    pub fn validate(&self) -> Result<()> {
        self.coverage.validate()?;
        if let Some(message_span) = self.message_span {
            message_span.validate()?;
        }
        if self.coverage.is_invocation_local() && self.protection == ReplayProtection::Foldable {
            return Err(anyhow!("invocation-local replay frame must be protected"));
        }
        if matches!(
            self.kind,
            ReplayFrameKind::ProjectionBaseline
                | ReplayFrameKind::ActiveToolChain
                | ReplayFrameKind::ApprovalRecoveryDependency
                | ReplayFrameKind::CurrentInput
                | ReplayFrameKind::SyntheticRequired
                | ReplayFrameKind::Unknown
        ) && self.protection == ReplayProtection::Foldable
        {
            return Err(anyhow!("replay frame kind must be protected"));
        }
        Ok(())
    }

    pub fn is_frontier_eligible(&self) -> bool {
        self.coverage.durable_range.is_some()
            && self.coverage.invocation_span.is_none()
            && self.protection == ReplayProtection::Foldable
            && self.validate().is_ok()
    }
}
