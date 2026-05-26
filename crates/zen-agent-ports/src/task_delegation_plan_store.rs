use anyhow::Result;
use async_trait::async_trait;
use zen_agent_domain::{DelegatedTaskPlanId, DelegatedTaskPlanRecord, TaskId};

#[async_trait]
pub trait TaskDelegationPlanStorePort: Send + Sync {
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
