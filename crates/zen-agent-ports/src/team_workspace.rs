use anyhow::Result;
use async_trait::async_trait;
use std::sync::Arc;
use time::OffsetDateTime;
use zen_agent_domain::{
    ApprovalCardRecord, KnowledgeBackendId, KnowledgeSourceId, ProjectId,
    ScopedApprovalRequestId, UserId,
};

use crate::{
    ChannelStorePort, RepositoryStorePort, RuntimeEventStorePort, SessionStorePort,
    SessionWorkspaceStorePort, TeamAuditPort, TeamIdentityStorePort, WorkspaceFileStorePort,
    WorkspaceStorePort,
};

/// Bounded maintenance reconciler for persisted team token reservations/usage.
#[async_trait]
pub trait TeamTokenStorePort: Send + Sync {
    async fn reconcile_team_token_usage(&self, limit: usize) -> Result<usize>;
}

/// Persistence port for Feishu IM approval card correlation records.
#[async_trait]
pub trait TeamApprovalCardStorePort: Send + Sync {
    async fn recover_uncertain_approval_cards(&self) -> Result<()>;

    async fn approval_card_candidates(
        &self,
        limit: usize,
        now: OffsetDateTime,
    ) -> Result<Vec<(ScopedApprovalRequestId, UserId)>>;

    async fn reserve_approval_card(&self, card: &ApprovalCardRecord) -> Result<bool>;

    async fn save_approval_card_delivery(
        &self,
        card: &ApprovalCardRecord,
        provider_message_id: Option<&str>,
        delivered_updated_at: Option<OffsetDateTime>,
        delivery_status: &str,
        last_error_code: Option<&str>,
        updated_at: OffsetDateTime,
    ) -> Result<()>;

    async fn approval_cards_needing_update(&self, limit: usize) -> Result<Vec<ApprovalCardRecord>>;

    async fn get_approval_card(
        &self,
        request_id: &ScopedApprovalRequestId,
        approver_user_id: &UserId,
    ) -> Result<Option<ApprovalCardRecord>>;
}

/// Composite port trait for `TeamApprovalCards` storage needs.
pub trait TeamApprovalCardRuntimeStorePort:
    TeamApprovalCardStorePort + TeamIdentityStorePort + ChannelStorePort + Send + Sync
{
}

impl<T> TeamApprovalCardRuntimeStorePort for T where
    T: TeamApprovalCardStorePort + TeamIdentityStorePort + ChannelStorePort + Send + Sync
{
}

/// Project-scoped team knowledge source lookup port.
#[async_trait]
pub trait TeamKnowledgeSourceBindingPort: Send + Sync {
    async fn list_project_knowledge_sources(
        &self,
        project_id: &ProjectId,
        user_id: &UserId,
        backend_id: &KnowledgeBackendId,
    ) -> Result<Vec<KnowledgeSourceId>>;
}

/// Composite port trait for `TeamKnowledgeRegistry` storage needs.
pub trait TeamKnowledgeStorePort:
    SessionStorePort + TeamKnowledgeSourceBindingPort + Send + Sync
{
}

impl<T> TeamKnowledgeStorePort for T where
    T: SessionStorePort + TeamKnowledgeSourceBindingPort + Send + Sync
{
}

/// Trait-object store bundle used by non-generic `WorkspaceService` and team services.
#[derive(Clone)]
pub struct TeamWorkspaceStoreBundle {
    pub audit: Arc<dyn TeamAuditPort>,
    pub identities: Arc<dyn TeamIdentityStorePort>,
    pub workspaces: Arc<dyn WorkspaceStorePort>,
    pub sessions: Arc<dyn SessionStorePort>,
    pub runtime_events: Arc<dyn RuntimeEventStorePort>,
    pub workspace_files: Arc<dyn WorkspaceFileStorePort>,
    pub session_workspaces: Arc<dyn SessionWorkspaceStorePort>,
    pub repositories: Arc<dyn RepositoryStorePort>,
    pub tokens: Arc<dyn TeamTokenStorePort>,
}

impl TeamWorkspaceStoreBundle {
    /// Builds a bundle from any single store implementing all required team workspace ports.
    pub fn from_store<S>(store: Arc<S>) -> Self
    where
        S: TeamAuditPort
            + TeamIdentityStorePort
            + WorkspaceStorePort
            + SessionStorePort
            + RuntimeEventStorePort
            + WorkspaceFileStorePort
            + SessionWorkspaceStorePort
            + RepositoryStorePort
            + TeamTokenStorePort
            + 'static,
    {
        Self {
            audit: store.clone(),
            identities: store.clone(),
            workspaces: store.clone(),
            sessions: store.clone(),
            runtime_events: store.clone(),
            workspace_files: store.clone(),
            session_workspaces: store.clone(),
            repositories: store.clone(),
            tokens: store,
        }
    }
}

impl<S> From<Arc<S>> for TeamWorkspaceStoreBundle
where
    S: TeamAuditPort
        + TeamIdentityStorePort
        + WorkspaceStorePort
        + SessionStorePort
        + RuntimeEventStorePort
        + WorkspaceFileStorePort
        + SessionWorkspaceStorePort
        + RepositoryStorePort
        + TeamTokenStorePort
        + 'static,
{
    fn from(store: Arc<S>) -> Self {
        Self::from_store(store)
    }
}
