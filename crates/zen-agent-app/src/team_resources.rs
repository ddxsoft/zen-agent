//! User resource entry points. Admins have no exception to private ownership.
use anyhow::{ensure, Result};
use std::sync::Arc;
use zen_agent_domain::*;
use zen_agent_ports::{
    RuntimeEventStorePort, SessionListQuery, SessionStorePort, TaskStorePort,
    TeamIdentityStorePort, WorkspaceStorePort,
};

pub struct TeamResourceService<S> {
    store: Arc<S>,
}
impl<S> TeamResourceService<S>
where
    S: SessionStorePort
        + RuntimeEventStorePort
        + TaskStorePort
        + TeamIdentityStorePort
        + WorkspaceStorePort,
{
    pub fn new(store: Arc<S>) -> Self {
        Self { store }
    }
    pub async fn check_actor(&self, actor: &ActorContext) -> Result<TeamUser> {
        ensure!(
            actor.user_id() != UserId::local_single_user() && actor.on_behalf_of().is_none(),
            "team.resource.denied"
        );
        let user = self
            .store
            .get_user(&actor.user_id())
            .await?
            .filter(|u| u.enabled)
            .ok_or_else(|| anyhow::anyhow!("team.resource.denied"))?;
        Ok(user)
    }
    pub async fn require_admin(&self, actor: &ActorContext) -> Result<()> {
        ensure!(
            self.check_actor(actor).await?.org_role == OrgRole::Admin,
            "team.admin.required"
        );
        Ok(())
    }
    pub async fn get_session(
        &self,
        actor: &ActorContext,
        id: &SessionId,
    ) -> Result<Option<SessionRecord>> {
        self.check_actor(actor).await?;
        if self.store.is_internal_subagent_session(id).await? {
            return Ok(None);
        }
        self.store.get_session_for_owner(&actor.user_id(), id).await
    }
    pub async fn list_sessions(
        &self,
        actor: &ActorContext,
        query: SessionListQuery,
        after: Option<&SessionId>,
    ) -> Result<Vec<SessionRecord>> {
        self.check_actor(actor).await?;
        self.store
            .list_sessions_for_owner(&actor.user_id(), query, after)
            .await
    }
    pub async fn get_workspace(
        &self,
        actor: &ActorContext,
        id: &WorkspaceId,
    ) -> Result<Option<Workspace>> {
        self.check_actor(actor).await?;
        let workspace = self.store.get_workspace(&actor.user_id(), id).await?;
        if let Some(project) = workspace.as_ref().and_then(|w| w.project_id) {
            if !self
                .store
                .get_project(&project)
                .await?
                .is_some_and(|p| p.enabled)
                || self
                    .store
                    .project_role(&project, &actor.user_id())
                    .await?
                    .is_none()
            {
                return Ok(None);
            }
        }
        Ok(workspace)
    }
    pub async fn events(
        &self,
        actor: &ActorContext,
        id: &SessionId,
        after: i64,
        limit: usize,
    ) -> Result<Vec<RuntimeEventRecord>> {
        ensure!(
            self.get_session(actor, id).await?.is_some(),
            "team.resource.not_found"
        );
        let mut events = self
            .store
            .list_session_events_for_owner(&actor.user_id(), id, after, limit)
            .await?;
        for event in &mut events {
            crate::session::snapshot::strip_private_replay_data(
                &event.event_kind,
                &mut event.payload_json,
            )?;
        }
        Ok(events)
    }
    pub async fn get_task(&self, actor: &ActorContext, id: &TaskId) -> Result<Option<TaskRecord>> {
        self.check_actor(actor).await?;
        self.store.get_task_for_owner(&actor.user_id(), id).await
    }
    pub async fn list_tasks(&self, actor: &ActorContext, limit: usize) -> Result<Vec<TaskRecord>> {
        self.check_actor(actor).await?;
        self.store
            .list_tasks_for_owner(&actor.user_id(), limit)
            .await
    }
    pub async fn cancel_task(
        &self,
        actor: &ActorContext,
        app: &crate::ZenAgentApp,
        id: &TaskId,
        note: &str,
    ) -> Result<crate::TaskRuntimeSnapshot> {
        ensure!(
            self.get_task(actor, id).await?.is_some(),
            "team.resource.not_found"
        );
        // Task.session_id and Session.owner_id are immutable; the existing cancellation
        // workflow only touches descendants of this authorized task and its parent.
        app.task()
            .cancel_task_for_owner(actor.user_id(), id.0.to_string(), note.to_owned())
            .await
    }
    pub async fn stored_resource(
        &self,
        actor: &ActorContext,
        access: &dyn zen_agent_ports::mobile_access::TeamAccessStorePort,
        kind: zen_agent_ports::mobile_access::TeamStoredResourceKind,
        id: &str,
    ) -> Result<Option<serde_json::Value>> {
        self.check_actor(actor).await?;
        let Some(resource) = access.team_resource(&actor.user_id(), kind, id).await? else {
            return Ok(None);
        };
        if let Some(session) = resource.session_id {
            if self.get_session(actor, &session).await?.is_none() {
                return Ok(None);
            }
        }
        Ok(Some(resource.payload))
    }
    pub async fn document_blob(
        &self,
        actor: &ActorContext,
        access: &dyn zen_agent_ports::mobile_access::TeamAccessStorePort,
        id: &str,
        kind: zen_agent_domain::document_delivery::DocumentBlobKind,
        page: u16,
    ) -> Result<Vec<u8>> {
        ensure!(
            self.stored_resource(
                actor,
                access,
                zen_agent_ports::mobile_access::TeamStoredResourceKind::DocumentExport,
                id
            )
            .await?
            .is_some(),
            "team.resource.not_found"
        );
        Ok(access
            .team_document_blob(&actor.user_id(), id, kind, page)
            .await?)
    }
}
