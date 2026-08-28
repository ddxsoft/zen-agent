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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ReplayLoadTarget {
    Empty,
    Through(i64),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReplayLoadBudget {
    max_events: usize,
    max_pages: usize,
    max_payload_bytes: usize,
    max_estimated_units: u32,
}

impl ReplayLoadBudget {
    pub fn new(
        max_events: usize,
        max_pages: usize,
        max_payload_bytes: usize,
        max_estimated_units: u32,
    ) -> Result<Self> {
        if max_events == 0 || max_pages == 0 || max_payload_bytes == 0 || max_estimated_units == 0 {
            return Err(anyhow!("replay load budget limits must be positive"));
        }
        Ok(Self {
            max_events,
            max_pages,
            max_payload_bytes,
            max_estimated_units,
        })
    }

    pub fn max_events(self) -> usize {
        self.max_events
    }

    pub fn max_pages(self) -> usize {
        self.max_pages
    }

    pub fn max_payload_bytes(self) -> usize {
        self.max_payload_bytes
    }

    pub fn max_estimated_units(self) -> u32 {
        self.max_estimated_units
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReplayLoadSnapshot {
    initial_base_frontier: Option<i64>,
    target: ReplayLoadTarget,
    budget: ReplayLoadBudget,
}

impl ReplayLoadSnapshot {
    pub fn new(
        initial_base_frontier: Option<i64>,
        target: ReplayLoadTarget,
        budget: ReplayLoadBudget,
    ) -> Result<Self> {
        if initial_base_frontier.is_some_and(|frontier| frontier < 1) {
            return Err(anyhow!("initial replay frontier must be positive"));
        }
        match target {
            ReplayLoadTarget::Empty if initial_base_frontier.is_some() => {
                return Err(anyhow!("empty replay target cannot have a base frontier"));
            }
            ReplayLoadTarget::Through(target) if target < 1 => {
                return Err(anyhow!("replay load target must be positive"));
            }
            ReplayLoadTarget::Through(target)
                if initial_base_frontier.is_some_and(|frontier| target < frontier) =>
            {
                return Err(anyhow!("replay load target precedes base frontier"));
            }
            _ => {}
        }
        Ok(Self {
            initial_base_frontier,
            target,
            budget,
        })
    }

    pub fn initial_base_frontier(self) -> Option<i64> {
        self.initial_base_frontier
    }

    pub fn target(self) -> ReplayLoadTarget {
        self.target
    }

    pub fn budget(self) -> ReplayLoadBudget {
        self.budget
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ReplayLoadState {
    CaughtUp,
    Deferred,
    Quarantined,
    UnrepairableGap,
    BlockedByProtectedFloor,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ReplayLoadChargeError {
    EventLimit,
    PageLimit,
    PayloadByteLimit,
    EstimatedUnitLimit,
    ArithmeticOverflow,
}

impl std::fmt::Display for ReplayLoadChargeError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(match self {
            Self::EventLimit => "replay event limit exceeded",
            Self::PageLimit => "replay metadata page limit exceeded",
            Self::PayloadByteLimit => "replay payload byte limit exceeded",
            Self::EstimatedUnitLimit => "replay estimated unit limit exceeded",
            Self::ArithmeticOverflow => "replay load charge arithmetic overflow",
        })
    }
}

impl std::error::Error for ReplayLoadChargeError {}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReplayLoadLedger {
    budget: ReplayLoadBudget,
    consumed_events: usize,
    consumed_pages: usize,
    consumed_payload_bytes: usize,
    consumed_estimated_units: u32,
}

impl ReplayLoadLedger {
    pub fn new(budget: ReplayLoadBudget) -> Self {
        Self {
            budget,
            consumed_events: 0,
            consumed_pages: 0,
            consumed_payload_bytes: 0,
            consumed_estimated_units: 0,
        }
    }

    pub fn charge_metadata_page(&mut self) -> std::result::Result<(), ReplayLoadChargeError> {
        let candidate = self
            .consumed_pages
            .checked_add(1)
            .ok_or(ReplayLoadChargeError::ArithmeticOverflow)?;
        if candidate > self.budget.max_pages {
            return Err(ReplayLoadChargeError::PageLimit);
        }
        self.consumed_pages = candidate;
        Ok(())
    }

    pub fn charge_event(
        &mut self,
        payload_utf8_bytes: usize,
        estimated_units: u32,
    ) -> std::result::Result<(), ReplayLoadChargeError> {
        let candidate_events = self
            .consumed_events
            .checked_add(1)
            .ok_or(ReplayLoadChargeError::ArithmeticOverflow)?;
        let candidate_bytes = self
            .consumed_payload_bytes
            .checked_add(payload_utf8_bytes)
            .ok_or(ReplayLoadChargeError::ArithmeticOverflow)?;
        let candidate_units = self
            .consumed_estimated_units
            .checked_add(estimated_units)
            .ok_or(ReplayLoadChargeError::ArithmeticOverflow)?;

        if candidate_events > self.budget.max_events {
            return Err(ReplayLoadChargeError::EventLimit);
        }
        if candidate_bytes > self.budget.max_payload_bytes {
            return Err(ReplayLoadChargeError::PayloadByteLimit);
        }
        if candidate_units > self.budget.max_estimated_units {
            return Err(ReplayLoadChargeError::EstimatedUnitLimit);
        }

        self.consumed_events = candidate_events;
        self.consumed_payload_bytes = candidate_bytes;
        self.consumed_estimated_units = candidate_units;
        Ok(())
    }

    pub fn budget(&self) -> ReplayLoadBudget {
        self.budget
    }

    pub fn consumed_events(&self) -> usize {
        self.consumed_events
    }

    pub fn consumed_pages(&self) -> usize {
        self.consumed_pages
    }

    pub fn consumed_payload_bytes(&self) -> usize {
        self.consumed_payload_bytes
    }

    pub fn consumed_estimated_units(&self) -> u32 {
        self.consumed_estimated_units
    }

    pub fn remaining_events(&self) -> usize {
        self.budget.max_events.saturating_sub(self.consumed_events)
    }

    pub fn remaining_pages(&self) -> usize {
        self.budget.max_pages.saturating_sub(self.consumed_pages)
    }

    pub fn remaining_payload_bytes(&self) -> usize {
        self.budget
            .max_payload_bytes
            .saturating_sub(self.consumed_payload_bytes)
    }

    pub fn remaining_estimated_units(&self) -> u32 {
        self.budget
            .max_estimated_units
            .saturating_sub(self.consumed_estimated_units)
    }
}

/// Invocation-owned replay loading state cannot be copied or reconstructed with
/// an independently reset ledger.
///
/// ```compile_fail
/// use zen_agent_domain::{
///     ReplayInvocationLoadContext, ReplayLoadBudget, ReplayLoadSnapshot, ReplayLoadTarget,
/// };
/// let snapshot = ReplayLoadSnapshot::new(
///     None,
///     ReplayLoadTarget::Through(1),
///     ReplayLoadBudget::new(1, 1, 1, 1).unwrap(),
/// ).unwrap();
/// let context = ReplayInvocationLoadContext::new(snapshot);
/// let _reset_copy = context.clone();
/// ```
///
/// ```compile_fail
/// use zen_agent_domain::ReplayInvocationLoadContext;
/// let _: ReplayInvocationLoadContext = serde_json::from_str("{}").unwrap();
/// ```
///
/// ```compile_fail
/// use zen_agent_domain::{
///     ReplayInvocationLoadContext, ReplayLoadBudget, ReplayLoadLedger, ReplayLoadSnapshot,
///     ReplayLoadTarget,
/// };
/// let budget = ReplayLoadBudget::new(1, 1, 1, 1).unwrap();
/// let snapshot = ReplayLoadSnapshot::new(None, ReplayLoadTarget::Through(1), budget).unwrap();
/// let mut context = ReplayInvocationLoadContext::new(snapshot);
/// *context.ledger_mut() = ReplayLoadLedger::new(budget);
/// ```
#[derive(Debug, PartialEq, Eq)]
pub struct ReplayInvocationLoadContext {
    snapshot: ReplayLoadSnapshot,
    ledger: ReplayLoadLedger,
}

impl ReplayInvocationLoadContext {
    pub fn new(snapshot: ReplayLoadSnapshot) -> Self {
        Self {
            ledger: ReplayLoadLedger::new(snapshot.budget()),
            snapshot,
        }
    }

    pub fn snapshot(&self) -> ReplayLoadSnapshot {
        self.snapshot
    }

    pub fn ledger(&self) -> &ReplayLoadLedger {
        &self.ledger
    }

    pub fn charge_metadata_page(&mut self) -> std::result::Result<(), ReplayLoadChargeError> {
        self.ledger.charge_metadata_page()
    }

    pub fn charge_event(
        &mut self,
        payload_utf8_bytes: usize,
        estimated_units: u32,
    ) -> std::result::Result<(), ReplayLoadChargeError> {
        self.ledger
            .charge_event(payload_utf8_bytes, estimated_units)
    }
}
