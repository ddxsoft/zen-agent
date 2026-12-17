//! Team retrieval composition. Authority comes from the current actor and owned Session.
use anyhow::{ensure, Result};
use sha2::{Digest, Sha256};
use std::sync::Arc;
use zen_agent_domain::*;
use zen_agent_ports::{
    MemoryStorePort, RuntimeEventStorePort, SessionStorePort, TaskStorePort, TeamIdentityStorePort,
    WorkspaceStorePort,
};
pub struct TeamRetrievalService<S> {
    store: Arc<S>,
}
impl<S> TeamRetrievalService<S>
where
    S: MemoryStorePort
        + SessionStorePort
        + RuntimeEventStorePort
        + TaskStorePort
        + TeamIdentityStorePort
        + WorkspaceStorePort,
{
    pub fn new(store: Arc<S>) -> Self {
        Self { store }
    }
    pub async fn owner(
        &self,
        actor: &ActorContext,
        session: &SessionId,
        task: &str,
        turn: &str,
    ) -> Result<RetrievalOwner> {
        let resources = crate::team_resources::TeamResourceService::new(self.store.clone());
        let record = resources
            .get_session(actor, session)
            .await?
            .ok_or_else(|| anyhow::anyhow!("team.retrieval.denied"))?;
        ensure!(
            !task.trim().is_empty() && !turn.trim().is_empty(),
            "team.retrieval.denied"
        );
        let authorization_digest = format!(
            "{:x}",
            Sha256::digest(serde_json::to_vec(&(
                record.owner_id,
                record.project_id,
                &record.workspace_id,
                &record.session_id,
                &record.authorization_root
            ))?)
        );
        Ok(RetrievalOwner {
            user_id: actor.user_id(),
            project_id: record.project_id,
            workspace_id: record.workspace_id,
            session_id: session.clone(),
            task_id: task.into(),
            turn_id: turn.into(),
            authorization_digest,
        })
    }
    pub async fn create_memory(
        &self,
        actor: &ActorContext,
        session: &SessionId,
        memory: MemoryRecord,
    ) -> Result<MemoryRecord> {
        let owner = self.owner(actor, session, "memory", "memory").await?;
        ensure!(
            memory
                .workspace_id
                .as_ref()
                .is_none_or(|id| *id == owner.workspace_id)
                && memory
                    .session_id
                    .as_ref()
                    .is_none_or(|id| *id == owner.session_id),
            "team.retrieval.denied"
        );
        self.store
            .create_memory_for_owner(&owner.user_id, memory)
            .await
    }
    pub async fn get_memory(
        &self,
        actor: &ActorContext,
        session: &SessionId,
        id: &MemoryId,
    ) -> Result<Option<MemoryRecord>> {
        let owner = self.owner(actor, session, "memory", "memory").await?;
        let query = MemoryRecallQuery {
            owner_id: owner.user_id,
            workspace_id: owner.workspace_id,
            session_id: Some(session.clone()),
            scopes: vec![
                MemoryScope::User,
                MemoryScope::Workspace,
                MemoryScope::Session,
            ],
            external_scope: None,
            prompt: "reference".into(),
            limit: 1,
            char_budget: 8192,
            min_score: None,
            now: time::OffsetDateTime::now_utc(),
        };
        let memory = self.store.get_memory_for_owner(&query, id).await?;
        self.owner(actor, session, "memory", "memory").await?;
        Ok(memory)
    }
    pub async fn recall(
        &self,
        actor: &ActorContext,
        session: &SessionId,
        prompt: &str,
        limit: usize,
    ) -> Result<Vec<MemoryRecallResult>> {
        let owner = self.owner(actor, session, "memory", "memory").await?;
        let query = MemoryRecallQuery {
            owner_id: owner.user_id,
            workspace_id: owner.workspace_id,
            session_id: Some(session.clone()),
            scopes: vec![
                MemoryScope::User,
                MemoryScope::Workspace,
                MemoryScope::Session,
            ],
            external_scope: None,
            prompt: prompt.into(),
            limit: limit.clamp(1, 100),
            char_budget: 8192,
            min_score: None,
            now: time::OffsetDateTime::now_utc(),
        };
        let results = self.store.recall_memories_for_context(query).await?;
        self.owner(actor, session, "memory", "memory").await?;
        Ok(results)
    }
}
