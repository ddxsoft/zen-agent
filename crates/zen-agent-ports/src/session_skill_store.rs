use std::collections::BTreeSet;

use anyhow::Result;
use async_trait::async_trait;
use zen_agent_domain::{
    SessionId, SessionSkillState, SkillAttachmentProposal, SkillAttachmentProposalId,
    SkillAttachmentProposalStatus,
};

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
