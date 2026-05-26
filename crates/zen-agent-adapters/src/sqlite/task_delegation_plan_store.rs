use anyhow::Result;
use async_trait::async_trait;
use sqlx::Row;
use uuid::Uuid;
use zen_agent_domain::{
    DelegatedTaskPlanId, DelegatedTaskPlanRecord, DelegatedTaskPlanState, DelegatedTaskScope,
    TaskGraphPropagationPolicy, TaskId,
};
use zen_agent_ports::TaskDelegationPlanStorePort;

use super::session_store::{format_timestamp, parse_timestamp};
use super::SqliteRuntimeStateStore;

#[async_trait]
impl TaskDelegationPlanStorePort for SqliteRuntimeStateStore {
    async fn upsert_delegated_task_plan(
        &self,
        plan: DelegatedTaskPlanRecord,
    ) -> Result<DelegatedTaskPlanRecord> {
        sqlx::query(
            r#"
            INSERT INTO delegated_task_plans (
                plan_id,
                parent_task_id,
                scope_json,
                propagation_policy,
                state,
                review_reason,
                child_task_id,
                created_at,
                reviewed_at
            )
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
            ON CONFLICT(plan_id) DO UPDATE SET
                scope_json = excluded.scope_json,
                propagation_policy = excluded.propagation_policy,
                state = excluded.state,
                review_reason = excluded.review_reason,
                child_task_id = excluded.child_task_id,
                reviewed_at = excluded.reviewed_at
            "#,
        )
        .bind(plan.plan_id.0.to_string())
        .bind(plan.parent_task_id.0.to_string())
        .bind(serde_json::to_string(&plan.scope)?)
        .bind(plan.propagation_policy.as_str())
        .bind(plan.state.as_str())
        .bind(&plan.review_reason)
        .bind(plan.child_task_id.as_ref().map(|id| id.0.to_string()))
        .bind(format_timestamp(plan.created_at)?)
        .bind(plan.reviewed_at.map(format_timestamp).transpose()?)
        .execute(&self.pool)
        .await?;

        Ok(plan)
    }

    async fn get_delegated_task_plan(
        &self,
        plan_id: &DelegatedTaskPlanId,
    ) -> Result<Option<DelegatedTaskPlanRecord>> {
        let row = sqlx::query(
            r#"
            SELECT plan_id, parent_task_id, scope_json, propagation_policy,
                   state, review_reason, child_task_id, created_at, reviewed_at
            FROM delegated_task_plans
            WHERE plan_id = ?1
            "#,
        )
        .bind(plan_id.0.to_string())
        .fetch_optional(&self.pool)
        .await?;

        row.map(map_delegated_task_plan_row).transpose()
    }

    async fn list_delegated_task_plans_for_parent(
        &self,
        parent_task_id: &TaskId,
    ) -> Result<Vec<DelegatedTaskPlanRecord>> {
        let rows = sqlx::query(
            r#"
            SELECT plan_id, parent_task_id, scope_json, propagation_policy,
                   state, review_reason, child_task_id, created_at, reviewed_at
            FROM delegated_task_plans
            WHERE parent_task_id = ?1
            ORDER BY created_at ASC, plan_id ASC
            "#,
        )
        .bind(parent_task_id.0.to_string())
        .fetch_all(&self.pool)
        .await?;

        rows.into_iter().map(map_delegated_task_plan_row).collect()
    }
}

fn map_delegated_task_plan_row(row: sqlx::sqlite::SqliteRow) -> Result<DelegatedTaskPlanRecord> {
    let child_task_id = row
        .get::<Option<String>, _>("child_task_id")
        .map(|id| Uuid::parse_str(&id).map(TaskId))
        .transpose()?;
    let reviewed_at = row
        .get::<Option<String>, _>("reviewed_at")
        .map(|value| parse_timestamp(&value))
        .transpose()?;

    Ok(DelegatedTaskPlanRecord {
        plan_id: DelegatedTaskPlanId(Uuid::parse_str(row.get::<&str, _>("plan_id"))?),
        parent_task_id: TaskId(Uuid::parse_str(row.get::<&str, _>("parent_task_id"))?),
        scope: serde_json::from_str::<DelegatedTaskScope>(row.get::<&str, _>("scope_json"))?,
        propagation_policy: TaskGraphPropagationPolicy::parse(
            row.get::<&str, _>("propagation_policy"),
        )?,
        state: DelegatedTaskPlanState::parse(row.get::<&str, _>("state"))?,
        review_reason: row.get::<String, _>("review_reason"),
        child_task_id,
        created_at: parse_timestamp(row.get::<&str, _>("created_at"))?,
        reviewed_at,
    })
}
