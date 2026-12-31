use anyhow::Result;
use async_trait::async_trait;
use zen_agent_domain::{
    ExecutionOrigin, SessionAuthorityRestriction, SessionId, SessionLifecycleState, SessionRecord,
};

pub const SESSION_LIST_LIMIT_MAX: usize = 100;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionListQuery {
    pub limit: usize,
    pub status_filter: Option<SessionLifecycleState>,
}

impl SessionListQuery {
    pub fn bounded_limit(&self) -> usize {
        self.limit.clamp(1, SESSION_LIST_LIMIT_MAX)
    }
}

#[async_trait]
pub trait SessionStorePort: Send + Sync {
    async fn is_internal_subagent_session(&self, _id: &SessionId) -> Result<bool> {
        Ok(false)
    }

    async fn authorize_execution(
        &self,
        task: &zen_agent_domain::TaskRecord,
        actor: Option<&zen_agent_domain::ActorContext>,
    ) -> Result<()> {
        let session = self
            .get_session(&task.session_id)
            .await?
            .ok_or_else(|| anyhow::anyhow!("team.execution.denied"))?;
        anyhow::ensure!(
            actor.is_none()
                && session.owner_id == zen_agent_domain::UserId::local_single_user()
                && session.workspace_id == task.workspace_id,
            "team.execution.denied"
        );
        Ok(())
    }
    async fn restore_execution_actor(
        &self,
        _task: &zen_agent_domain::TaskId,
    ) -> Result<Option<zen_agent_domain::ActorContext>> {
        anyhow::bail!("team.execution.unavailable")
    }

    async fn get_session_for_owner(
        &self,
        _owner: &zen_agent_domain::UserId,
        _id: &SessionId,
    ) -> Result<Option<SessionRecord>> {
        anyhow::bail!("team.scope.unavailable")
    }
    async fn list_sessions_for_owner(
        &self,
        _owner: &zen_agent_domain::UserId,
        _query: SessionListQuery,
        _after: Option<&SessionId>,
    ) -> Result<Vec<SessionRecord>> {
        anyhow::bail!("team.scope.unavailable")
    }
    async fn list_sessions_for_owner_in_workspace(
        &self,
        _owner: &zen_agent_domain::UserId,
        _workspace_id: Option<&str>,
        _query: SessionListQuery,
        _after: Option<&SessionId>,
    ) -> Result<Vec<SessionRecord>> {
        anyhow::bail!("team.scope.unavailable")
    }

    /// Stable keyset pagination for trusted history authorization. This is not
    /// the operator-facing latest-100 list. Unsupported stores fail closed.
    async fn list_history_session_candidates_for_owner(
        &self,
        _owner: &zen_agent_domain::UserId,
        _workspace: &str,
        _project: Option<&zen_agent_domain::ProjectId>,
        _after: Option<&SessionId>,
        _limit: u16,
    ) -> Result<Vec<SessionRecord>> {
        anyhow::bail!("history.scope_discovery_unavailable")
    }
    async fn list_history_session_candidates(
        &self,
        _workspace_id: &str,
        _after: Option<&SessionId>,
        _limit: u16,
    ) -> Result<Vec<SessionRecord>> {
        anyhow::bail!("history.scope_discovery_unavailable")
    }

    async fn create_session(&self, session: SessionRecord) -> Result<SessionRecord>;

    async fn get_session(&self, session_id: &SessionId) -> Result<Option<SessionRecord>>;

    /// Operator readiness has no actor. Only return a local, non-project user
    /// session, filtering the storage row before decoding any private fields.
    /// An unscoped lookup can leak a malformed tenant record through errors.
    async fn get_local_session_for_readiness(
        &self,
        _session_id: &SessionId,
    ) -> Result<Option<SessionRecord>> {
        Ok(None)
    }

    /// First repository snapshot only, while initial preparation is incomplete.
    /// Ordinary update_session cannot change these fields.
    async fn freeze_session_repository(
        &self,
        _owner: &zen_agent_domain::UserId,
        _session: &SessionId,
        _snapshot: &zen_agent_domain::SessionRepositorySnapshot,
    ) -> Result<()> {
        anyhow::bail!("repository.snapshot_unavailable")
    }

    /// Update lifecycle/paths only; reject attempts to change the persisted ownership snapshot.
    async fn update_session(&self, session: SessionRecord) -> Result<SessionRecord>;

    async fn list_sessions(&self, query: SessionListQuery) -> Result<Vec<SessionRecord>>;

    /// Lists user sessions for one optional workspace bounded by `limit`.
    ///
    /// The default implementation filters the ordinary session listing; stores
    /// that can query by workspace override it to avoid a global pre-limit.
    async fn list_user_sessions_for_workspace(
        &self,
        workspace_id: Option<&str>,
        limit: usize,
    ) -> Result<Vec<SessionRecord>> {
        let sessions = self
            .list_sessions(SessionListQuery {
                limit,
                status_filter: None,
            })
            .await?;
        Ok(sessions
            .into_iter()
            .filter(|session| {
                workspace_id.is_none_or(|workspace| session.workspace_id == workspace)
            })
            .take(limit.clamp(1, SESSION_LIST_LIMIT_MAX))
            .collect())
    }

    async fn session_authority_restriction(
        &self,
        session_id: &SessionId,
    ) -> Result<SessionAuthorityRestriction>;

    /// Atomic first restrictive ingress wins; no API to promote back to local.
    async fn restrict_session_ingress(
        &self,
        session_id: &SessionId,
        origin: Option<ExecutionOrigin>,
    ) -> Result<SessionAuthorityRestriction>;

    /// Rolls back a freshly created, unprepared session (zero containers, zero tasks)
    /// when initial container admission fails (e.g., 429 capacity rejection).
    async fn rollback_unprepared_session(
        &self,
        _owner: &zen_agent_domain::UserId,
        _session_id: &SessionId,
    ) -> Result<()> {
        Ok(())
    }
}
