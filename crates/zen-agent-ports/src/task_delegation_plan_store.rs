use anyhow::Result;
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_domain::{
    DelegatedTaskPlanDecision, DelegatedTaskPlanId, DelegatedTaskPlanRecord,
    DelegatedTaskPlanState, DelegatedResearchScope, SessionId, SubagentResourceLimit, TaskId,
};

/// The authenticated principal and original turn of a foreground parent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DelegationParent {
    pub task_id: TaskId,
    pub session_id: SessionId,
    pub turn_id: Uuid,
    pub owner_id: Uuid,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DelegatedExecutionLimits {
    pub model_route_json: String,
    pub policy_digest: String,
    pub parent_deadline_us: i64,
    pub parent_limit: SubagentResourceLimit,
    pub child_limit: SubagentResourceLimit,
    /// The existing effective root limit, if applied by the parent policy.
    pub root_limit: Option<SubagentResourceLimit>,
    pub child_wall_clock_secs: u32,
}

#[derive(Debug, Clone)]
pub struct CreateDelegatedPlan {
    pub parent: DelegationParent,
    pub tool_call_id: String,
    pub title: String,
    pub task: String,
    pub context: String,
    pub allowed_tools: Vec<String>,
    pub execution: DelegatedExecutionLimits,
    pub now: OffsetDateTime,
    pub expires_at_us: i64,
    pub max_children: u32,
    pub research: Option<DelegatedResearchScope>,
}

#[derive(Debug, Clone)]
pub struct ReviewDelegatedPlan {
    pub plan_id: DelegatedTaskPlanId,
    pub session_id: SessionId,
    pub owner_id: Uuid,
    pub decision: DelegatedTaskPlanDecision,
    pub review_reason: String,
    pub now: OffsetDateTime,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DelegatedPlanReceipt {
    pub plan_id: DelegatedTaskPlanId,
    pub state: DelegatedTaskPlanState,
    pub reason_code: Option<String>,
    pub child_id: Option<TaskId>,
    pub expires_at_us: i64,
    pub next_cursor: i64,
    /// Internal transaction receipt; the credential is not a model-facing token.
    #[serde(default, skip_serializing)]
    pub credential_id: Option<Uuid>,
}

#[async_trait]
pub trait TaskDelegationPlanStorePort: Send + Sync {
    async fn active_subagent_parent_preset(&self,parent:&DelegationParent,_now:time::OffsetDateTime)
        -> Result<Option<zen_agent_domain::SubagentPreset>> {
        Ok(self.is_active_subagent_parent(parent).await?.then_some(zen_agent_domain::SubagentPreset::Readonly))
    }
    async fn is_active_subagent_parent(&self, _parent: &DelegationParent) -> Result<bool> {
        Ok(false)
    }
    async fn fence_parent_delegation(&self, _task: &TaskId, _now: OffsetDateTime) -> Result<()> {
        Ok(())
    }

    async fn wait_delegated_plan_receipt(
        &self,
        _parent: &DelegationParent,
        _plan_id: &DelegatedTaskPlanId,
        _wait: std::time::Duration,
    ) -> Result<Option<DelegatedPlanReceipt>> {
        anyhow::bail!("subagent.unavailable")
    }

    async fn create_delegated_plan_atomically(
        &self,
        _request: CreateDelegatedPlan,
    ) -> Result<DelegatedPlanReceipt> {
        anyhow::bail!("subagent.unavailable");
    }

    async fn review_delegated_plan_atomically(
        &self,
        _request: ReviewDelegatedPlan,
    ) -> Result<DelegatedPlanReceipt> {
        anyhow::bail!("subagent.unavailable");
    }

    async fn get_delegated_plan_receipt(
        &self,
        _parent: &DelegationParent,
        _plan_id: &DelegatedTaskPlanId,
    ) -> Result<Option<DelegatedPlanReceipt>> {
        Ok(None)
    }

    /// Commit a legacy decision, its queued child and the graph edge together.
    async fn approve_legacy_plan_atomically(
        &self,
        _id: &DelegatedTaskPlanId,
        _reason: String,
        _now: OffsetDateTime,
    ) -> Result<DelegatedTaskPlanRecord> {
        anyhow::bail!("delegated.legacy_approval_unavailable")
    }

    async fn upsert_delegated_task_plan(
        &self,
        plan: DelegatedTaskPlanRecord,
    ) -> Result<DelegatedTaskPlanRecord>;

    async fn get_delegated_task_plan(
        &self,
        plan_id: &DelegatedTaskPlanId,
    ) -> Result<Option<DelegatedTaskPlanRecord>>;

    async fn list_delegated_task_plans_for_parent(
        &self,
        parent_task_id: &TaskId,
    ) -> Result<Vec<DelegatedTaskPlanRecord>>;
}
