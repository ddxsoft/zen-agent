use std::collections::BTreeSet;

use anyhow::{ensure, Result};
use async_trait::async_trait;
use time::OffsetDateTime;
use zen_agent_domain::{
    SessionId, SessionSkillAttachment, SessionSkillState, SkillAttachmentProposal,
    SkillAttachmentProposalId, SkillAttachmentProposalStatus,
};

pub const MAX_SESSION_SKILL_METRIC_EVENTS: u32 = 4_096;
pub const MAX_SESSION_SKILL_REASON_BUCKETS: usize = 32;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionSkillStoreCounts {
    pub proposal_count: u32,
    pub pending_count: u32,
    pub expired_pending_count: u32,
    pub accepted_count: u32,
    pub rejected_count: u32,
    pub expired_count: u32,
    pub stale_count: u32,
    pub superseded_count: u32,
    pub session_state_count: u32,
    pub active_attachment_count: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CleanupSessionSkillProposalsRequest {
    pub now: OffsetDateTime,
    pub terminal_retention_cutoff: OffsetDateTime,
    pub limit: u32,
}

impl CleanupSessionSkillProposalsRequest {
    pub fn new(
        now: OffsetDateTime,
        terminal_retention_cutoff: OffsetDateTime,
        limit: u32,
    ) -> Result<Self> {
        ensure!(
            (1..=100).contains(&limit),
            "session skill cleanup limit is out of bounds"
        );
        ensure!(
            terminal_retention_cutoff <= now,
            "session skill retention cutoff is in the future"
        );
        Ok(Self {
            now,
            terminal_retention_cutoff,
            limit,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CleanupSessionSkillProposalEvent {
    pub session_id: SessionId,
    pub proposal_id: SkillAttachmentProposalId,
    pub status: SkillAttachmentProposalStatus,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CleanupSessionSkillProposalsOutcome {
    pub expired: Vec<CleanupSessionSkillProposalEvent>,
    pub deleted_terminal_count: u32,
    pub skipped_referenced_count: u32,
    pub has_more: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionSkillMetricReasonCount {
    pub reason_code: String,
    pub count: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionSkillMetricsQuery {
    pub window_started_at: OffsetDateTime,
    pub generated_at: OffsetDateTime,
    pub event_limit: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionSkillMetricsRollup {
    pub window_started_at: OffsetDateTime,
    pub generated_at: OffsetDateTime,
    pub recommendation_viewed_count: u32,
    pub previewed_count: u32,
    pub proposed_count: u32,
    pub confirmed_count: u32,
    pub rejected_count: u32,
    pub expired_count: u32,
    pub stale_count: u32,
    pub direct_attach_count: u32,
    pub proposal_attach_count: u32,
    pub detach_count: u32,
    pub restored_active_session_count: u32,
    pub legacy_override_count: u32,
    pub stale_attachment_skip_count: u32,
    pub preview_output_bytes: u64,
    pub prompt_index_bytes: u64,
    pub reason_histogram: Vec<SessionSkillMetricReasonCount>,
    pub inspected_event_count: u32,
    pub decode_failure_count: u32,
    pub truncated: bool,
}

#[async_trait]
pub trait SessionSkillOperationsStorePort: Send + Sync {
    async fn inspect_session_skill_store(
        &self,
        now: OffsetDateTime,
    ) -> Result<SessionSkillStoreCounts>;

    async fn cleanup_session_skill_proposals(
        &self,
        request: CleanupSessionSkillProposalsRequest,
    ) -> Result<CleanupSessionSkillProposalsOutcome>;

    async fn load_session_skill_metrics(
        &self,
        query: SessionSkillMetricsQuery,
    ) -> Result<SessionSkillMetricsRollup>;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InsertPendingSkillProposalRequest {
    pub proposal: SkillAttachmentProposal,
    pub expected_pending_ids: BTreeSet<SkillAttachmentProposalId>,
    pub supersede_pending_ids: BTreeSet<SkillAttachmentProposalId>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InsertPendingSkillProposalOutcome {
    Created(SkillAttachmentProposal),
    Reused(SkillAttachmentProposal),
    Conflict {
        current_pending: Vec<SkillAttachmentProposal>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolveSkillProposalRequest {
    pub proposal_id: SkillAttachmentProposalId,
    pub session_id: SessionId,
    pub expected_status: SkillAttachmentProposalStatus,
    pub replacement: SkillAttachmentProposal,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ResolveSkillProposalOutcome {
    Resolved(SkillAttachmentProposal),
    Idempotent(SkillAttachmentProposal),
    NotFound,
    Conflict { current: SkillAttachmentProposal },
}

#[async_trait]
pub trait SkillAttachmentProposalStorePort: Send + Sync {
    async fn get_proposal(
        &self,
        session_id: &SessionId,
        proposal_id: &SkillAttachmentProposalId,
    ) -> Result<Option<SkillAttachmentProposal>>;

    async fn list_pending_proposals(
        &self,
        session_id: &SessionId,
    ) -> Result<Vec<SkillAttachmentProposal>>;

    async fn insert_pending_proposal(
        &self,
        request: InsertPendingSkillProposalRequest,
    ) -> Result<InsertPendingSkillProposalOutcome>;

    async fn resolve_proposal(
        &self,
        request: ResolveSkillProposalRequest,
    ) -> Result<ResolveSkillProposalOutcome>;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompareAndSwapSessionSkillStateRequest {
    pub session_id: SessionId,
    pub expected_revision: u64,
    pub replacement: SessionSkillState,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CompareAndSwapSessionSkillStateOutcome {
    Applied(SessionSkillState),
    Conflict { current: Option<SessionSkillState> },
}

#[async_trait]
pub trait SessionSkillStateStorePort: Send + Sync {
    async fn get_session_skill_state(
        &self,
        session_id: &SessionId,
    ) -> Result<Option<SessionSkillState>>;

    async fn compare_and_swap_session_skill_state(
        &self,
        request: CompareAndSwapSessionSkillStateRequest,
    ) -> Result<CompareAndSwapSessionSkillStateOutcome>;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfirmSessionSkillAttachmentRequest {
    pub session_id: SessionId,
    pub proposal_id: SkillAttachmentProposalId,
    pub expected_proposal_status: SkillAttachmentProposalStatus,
    pub accepted_proposal: SkillAttachmentProposal,
    pub expected_state_revision: u64,
    pub attachment: SessionSkillAttachment,
    pub replacement_state: SessionSkillState,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConfirmSessionSkillAttachmentOutcome {
    Applied {
        proposal: SkillAttachmentProposal,
        state: SessionSkillState,
    },
    Idempotent {
        proposal: SkillAttachmentProposal,
        state: SessionSkillState,
    },
    ProposalNotFound,
    ProposalConflict {
        current: SkillAttachmentProposal,
    },
    StateConflict {
        current: Option<SessionSkillState>,
    },
}

#[async_trait]
pub trait SessionSkillConfirmationStorePort: Send + Sync {
    async fn confirm_session_skill_attachment(
        &self,
        request: ConfirmSessionSkillAttachmentRequest,
    ) -> Result<ConfirmSessionSkillAttachmentOutcome>;
}

/// Store capability used by the session skill workflow. Confirmation updates
/// the proposal and the attached state in the store's atomic operation.
pub trait SessionSkillStorePort:
    SkillAttachmentProposalStorePort + SessionSkillStateStorePort + SessionSkillConfirmationStorePort
{
}

impl<T> SessionSkillStorePort for T where
    T: SkillAttachmentProposalStorePort
        + SessionSkillStateStorePort
        + SessionSkillConfirmationStorePort
{
}
