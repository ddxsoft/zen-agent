use anyhow::Result;
use async_trait::async_trait;
use sqlx::Row;
use uuid::Uuid;
use zen_agent_domain::{
    DelegatedTaskPlanId, DelegatedTaskPlanRecord, DelegatedTaskPlanState, DelegatedTaskScope,
    TaskGraphPropagationPolicy, TaskId,
};
use zen_agent_ports::{
    CreateDelegatedPlan, DelegatedPlanReceipt, DelegationParent, ReviewDelegatedPlan,
    TaskDelegationPlanStorePort,
};

use super::session_store::{format_timestamp, parse_timestamp};
use super::SqliteRuntimeStateStore;

// The caller must hold the write transaction through the draft/approval write.
// Checking only incoming graph edges misses roots and resumed parent tasks.
async fn ensure_legacy_parent(db: &mut sqlx::SqliteConnection, parent: &TaskId) -> Result<()> {
    let allowed: bool = sqlx::query_scalar(
        "SELECT EXISTS (
            SELECT 1 FROM tasks t JOIN sessions s ON s.session_id=t.session_id
            WHERE t.task_id=? AND s.session_kind='user'
              AND t.subagent_preset IS NULL AND t.resumed_from_task_id IS NULL
              AND NOT EXISTS (SELECT 1 FROM delegation_roots WHERE root_task_id=t.task_id)
              AND NOT EXISTS (SELECT 1 FROM subagent_resume_requests WHERE resume_task_id=t.task_id)
              AND NOT EXISTS (SELECT 1 FROM subagent_runs WHERE child_task_id=t.task_id)
        )",
    )
    .bind(parent.0.to_string())
    .fetch_one(db)
    .await?;
    anyhow::ensure!(allowed, "subagent.not_found_or_forbidden");
    Ok(())
}

#[async_trait]
impl TaskDelegationPlanStorePort for SqliteRuntimeStateStore {
    async fn active_subagent_parent_preset(&self,parent:&DelegationParent,now:time::OffsetDateTime)
        ->Result<Option<zen_agent_domain::SubagentPreset>>{
        let mut db=self.read_pool.acquire().await?;
        let preset:Option<String>=sqlx::query_scalar("SELECT 'readonly' FROM active_subagent_parents
          WHERE task_id=?1 AND session_id=?2 AND turn_id=?3 AND owner_id=?4
          UNION ALL SELECT 'web_research' FROM authorized_research_roots r JOIN tasks t ON t.task_id=r.root_task_id
          WHERE t.task_id=?1 AND r.session_id=?2 AND t.turn_id=?3 AND r.owner_id=?4 AND r.deadline_us>?5
          AND t.lifecycle_state IN ('EXECUTING','WAITING_TOOL')
          AND (r.state IN ('OPEN','SEALED') OR r.merge_task_id=t.task_id)")
            .bind(parent.task_id.0.to_string()).bind(parent.session_id.0.to_string()).bind(parent.turn_id.to_string())
            .bind(parent.owner_id.to_string()).bind(super::subagent_plan_store::epoch_us(now))
            .fetch_optional(&mut *db).await?;
        Ok(preset.map(|p|if p=="web_research"{zen_agent_domain::SubagentPreset::WebResearch}else{zen_agent_domain::SubagentPreset::Readonly}))
    }
    async fn is_active_subagent_parent(&self, parent: &zen_agent_ports::DelegationParent) -> Result<bool> {
        let mut db = self.read_pool.acquire().await?;
        Ok(super::subagent_plan_store::active_parent(&mut db, parent).await?.is_some())
    }
    async fn fence_parent_delegation(&self, task: &TaskId, now: time::OffsetDateTime) -> Result<()> {
        super::subagent_run_store::fence_parent(self, task, now).await
    }

    async fn wait_delegated_plan_receipt(
        &self,
        parent: &DelegationParent,
        plan_id: &DelegatedTaskPlanId,
        wait: std::time::Duration,
    ) -> Result<Option<DelegatedPlanReceipt>> {
        let mut changes = self.subscribe_runtime_events();
        let deadline = tokio::time::Instant::now() + wait;
        loop {
            let receipt = self.get_delegated_plan_receipt(parent, plan_id).await?;
            if receipt.as_ref().is_none_or(|receipt| receipt.state != DelegatedTaskPlanState::Drafted) {
                return Ok(receipt);
            }
            match tokio::time::timeout_at(deadline, changes.recv()).await {
                Ok(Ok(_)) | Ok(Err(tokio::sync::broadcast::error::RecvError::Lagged(_))) => {}
                Ok(Err(tokio::sync::broadcast::error::RecvError::Closed)) => anyhow::bail!("subagent.unavailable"),
                Err(_) => return self.get_delegated_plan_receipt(parent, plan_id).await,
            }
        }
    }

    async fn create_delegated_plan_atomically(
        &self,
        request: CreateDelegatedPlan,
    ) -> Result<DelegatedPlanReceipt> {
        super::subagent_plan_store::create(self, request).await
    }

    async fn review_delegated_plan_atomically(
        &self,
        request: ReviewDelegatedPlan,
    ) -> Result<DelegatedPlanReceipt> {
        super::subagent_plan_store::review(self, request).await
    }

    async fn get_delegated_plan_receipt(
        &self,
        parent: &DelegationParent,
        plan_id: &DelegatedTaskPlanId,
    ) -> Result<Option<DelegatedPlanReceipt>> {
        super::subagent_plan_store::receipt_for_parent(self, parent, plan_id).await
    }

    async fn approve_legacy_plan_atomically(
        &self,
        id: &DelegatedTaskPlanId,
        reason: String,
        now: time::OffsetDateTime,
    ) -> Result<DelegatedTaskPlanRecord> {
        use zen_agent_domain::{SubagentPreset, TaskGraphEdge, TaskGraphEdgeId, TaskRelationshipKind};

        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let row = sqlx::query("SELECT * FROM delegated_task_plans
            WHERE plan_id=? AND request_key IS NULL")
            .bind(id.0.to_string()).fetch_optional(&mut *tx).await?
            .ok_or_else(|| anyhow::anyhow!("delegated task plan not found: {}", id.0))?;
        let mut plan = map_delegated_task_plan_row(row)?;
        anyhow::ensure!(plan.scope.preset == SubagentPreset::Legacy, "subagent.not_found_or_forbidden");
        let child = TaskId(Uuid::new_v4());
        plan.approve(child.clone(), reason, now)?;
        ensure_legacy_parent(&mut tx, &plan.parent_task_id).await?;
        let edge = TaskGraphEdge::new(
            TaskGraphEdgeId(Uuid::new_v4()), plan.parent_task_id.clone(), child.clone(),
            TaskRelationshipKind::DelegatedSubtask, plan.propagation_policy, plan.scope.clone(), now,
        )?;
        let at = format_timestamp(now)?;
        let inserted = sqlx::query(
            "INSERT INTO tasks(task_id,session_id,turn_id,workspace_id,input_text,lifecycle_state,created_at,updated_at)
             SELECT ?1,t.session_id,'',t.workspace_id,?2,'QUEUED',?3,?3 FROM tasks t
             JOIN sessions s ON s.session_id=t.session_id AND s.session_kind='user' AND s.governance_stop_required=0
             WHERE t.task_id=?4 AND t.session_id=?5 AND t.workspace_id=?6
               AND NOT EXISTS(SELECT 1 FROM interaction_session_reservations WHERE session_id=t.session_id)"
        ).bind(child.0.to_string()).bind(&plan.scope.goal).bind(&at)
            .bind(plan.parent_task_id.0.to_string()).bind(plan.scope.session_id.0.to_string())
            .bind(&plan.scope.workspace_id).execute(&mut *tx).await?;
        anyhow::ensure!(inserted.rows_affected() == 1, "turn.session_busy");
        let changed = sqlx::query("UPDATE delegated_task_plans SET state='approved',review_reason=?,child_task_id=?,reviewed_at=?
                     WHERE plan_id=? AND request_key IS NULL AND state='drafted'")
            .bind(&plan.review_reason).bind(child.0.to_string()).bind(&at).bind(id.0.to_string())
            .execute(&mut *tx).await?;
        anyhow::ensure!(changed.rows_affected() == 1, "delegated task plan is already reviewed");
        sqlx::query("INSERT INTO task_graph_edges
            (edge_id,parent_task_id,child_task_id,relationship_kind,propagation_policy,scope_json,created_at)
            VALUES(?,?,?,?,?,?,?)")
            .bind(edge.edge_id.0.to_string()).bind(edge.parent_task_id.0.to_string())
            .bind(child.0.to_string()).bind(edge.relationship_kind.as_str())
            .bind(edge.propagation_policy.as_str()).bind(serde_json::to_string(&edge.scope)?)
            .bind(at).execute(&mut *tx).await?;
        tx.commit().await?;
        Ok(plan)
    }

    async fn upsert_delegated_task_plan(
        &self,
        plan: DelegatedTaskPlanRecord,
    ) -> Result<DelegatedTaskPlanRecord> {
        anyhow::ensure!(
            plan.scope.preset == zen_agent_domain::SubagentPreset::Legacy
                && plan.state != DelegatedTaskPlanState::Approved,
            "subagent.not_found_or_forbidden"
        );
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        // Operators must still be able to reject drafts stranded by an upgrade.
        if plan.state == DelegatedTaskPlanState::Drafted {
            ensure_legacy_parent(&mut tx, &plan.parent_task_id).await?;
        }
        let result = sqlx::query(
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
            WHERE delegated_task_plans.request_key IS NULL AND delegated_task_plans.state = 'drafted'
              AND delegated_task_plans.parent_task_id = excluded.parent_task_id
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
        .execute(&mut *tx)
        .await?;
        anyhow::ensure!(result.rows_affected() == 1, "subagent.not_found_or_forbidden");
        tx.commit().await?;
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
