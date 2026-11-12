//! Trusted team request/continuation entry. Model input never supplies execution identity.
use anyhow::{ensure, Result};
use std::sync::Arc;
use zen_agent_domain::*;
use zen_agent_ports::*;
pub struct TeamExecutionService<S> {
    store: Arc<S>,
    authority: Arc<dyn ApprovalAuthorityStorePort>,
}
impl<S> TeamExecutionService<S>
where
    S: SessionStorePort + TaskStorePort,
{
    pub fn new(store: Arc<S>, authority: Arc<dyn ApprovalAuthorityStorePort>) -> Self {
        Self { store, authority }
    }
    pub async fn create_task(
        &self,
        actor: &ActorContext,
        session: &SessionId,
        input_text: String,
    ) -> Result<TaskRecord> {
        ensure!(
            actor.user_id() != UserId::local_single_user() && actor.on_behalf_of().is_none(),
            "team.execution.denied"
        );
        let session = self
            .store
            .get_session_for_owner(&actor.user_id(), session)
            .await?
            .ok_or_else(|| anyhow::anyhow!("team.execution.denied"))?;
        let now = time::OffsetDateTime::now_utc();
        let task = self
            .store
            .create_task(TaskRecord {
                task_id: TaskId(uuid::Uuid::new_v4()),
                session_id: session.session_id,
                turn_id: uuid::Uuid::new_v4().to_string(),
                workspace_id: session.workspace_id,
                input_text,
                lifecycle_state: TaskLifecycleState::Planned,
                created_at: now,
                updated_at: now,
            })
            .await?;
        self.authorize_tool(actor, &task).await?;
        Ok(task)
    }
    pub async fn authorize_tool(&self, actor: &ActorContext, task: &TaskRecord) -> Result<()> {
        self.store.authorize_execution(task, Some(actor)).await
    }
    pub async fn resume_actor(&self, task: &TaskId) -> Result<ActorContext> {
        let actor = self
            .store
            .restore_execution_actor(task)
            .await?
            .ok_or_else(|| anyhow::anyhow!("team.execution.denied"))?;
        let task = self
            .store
            .get_task(task)
            .await?
            .ok_or_else(|| anyhow::anyhow!("team.execution.denied"))?;
        self.authorize_tool(&actor, &task).await?;
        Ok(actor)
    }
    pub async fn decide(
        &self,
        actor: &ActorContext,
        mut command: DecideScopedApprovalCommand,
    ) -> Result<DecideScopedApprovalOutcome> {
        command.trusted_actor = Some(actor.clone());
        command.actor = actor.user_id().0.to_string();
        self.authority.decide_scoped_request(command).await
    }
    pub async fn consume(
        &self,
        actor: &ActorContext,
        mut command: ConsumePolicyToolCommand,
    ) -> Result<ConsumePolicyToolOutcome> {
        command.trusted_actor = Some(actor.clone());
        self.authority.consume_policy_tool_request(command).await
    }
}
