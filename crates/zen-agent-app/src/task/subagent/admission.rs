use anyhow::Result;
use uuid::Uuid;
use zen_agent_domain::{SessionRecord, TaskId};
use zen_agent_ports::DelegationParent;

use crate::{
    app::composition::RuntimeArchitecture,
    session::cancellation::TurnExecutionContext,
};

impl RuntimeArchitecture {
    pub(crate) async fn active_subagent_parent(
        &self,
        session: &SessionRecord,
        turn: &TurnExecutionContext,
    ) -> Result<Option<DelegationParent>> {
        if !self.options().subagents.enabled
            || self.options().subagent_runs.is_none()
            || self.plan_mode(&session.session_id).await?
        {
            return Ok(None);
        }
        turn.checkpoint()?;
        let parent = DelegationParent {
            task_id: TaskId(Uuid::parse_str(turn.task_id())?),
            session_id: session.session_id.clone(),
            turn_id: Uuid::parse_str(turn.turn_id())?,
            owner_id: session.owner_id.0,
        };
        Ok(self.task_graph_store().is_active_subagent_parent(&parent).await?.then_some(parent))
    }
}
