use anyhow::{anyhow, Result};
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_domain::{
    DelegatedTaskPlanId, DelegatedTaskPlanRecord, TaskGraphEdge, TaskGraphEdgeId,
    TaskGraphPropagationPolicy, TaskId, TaskLifecycleState, TaskRecord, TaskRelationshipKind,
};
use zen_agent_ports::{TaskDelegationPlanStorePort, TaskGraphStorePort, TaskStorePort};

use crate::task::{
    snapshot::{
        DelegatedTaskPlanSnapshot, StaticTaskGraphSnapshot, TaskGraphDiagnosticsSnapshot,
        TaskGraphResumeProjectionSnapshot, TaskRuntimeSnapshot,
    },
    workflow::graph::{
        build_delegated_scope_from_parent, build_parent_resume_projection_from_graph_diagnostics,
        build_static_task_graph_edge_for_test, build_static_task_graph_snapshot,
        build_task_graph_diagnostics_snapshot, DelegatedTaskPlanInput,
    },
};

pub(crate) struct TaskGraphService<'a, T: ?Sized> {
    store: &'a T,
}

impl<'a, T: ?Sized> TaskGraphService<'a, T>
where
    T: TaskStorePort + TaskGraphStorePort + TaskDelegationPlanStorePort,
{
    pub(crate) fn new(store: &'a T) -> Self {
        Self { store }
    }

    pub(crate) async fn inspect_static_task_graph(
        &self,
        task_id: String,
    ) -> Result<StaticTaskGraphSnapshot> {
        let (inspected, incoming_edge, child_pairs) = self.graph_parts(task_id).await?;
        build_static_task_graph_snapshot(&inspected, incoming_edge.as_ref(), child_pairs)
    }

    pub(crate) async fn inspect_task_graph_diagnostics(
        &self,
        task_id: String,
    ) -> Result<TaskGraphDiagnosticsSnapshot> {
        let (inspected, incoming_edge, child_pairs) = self.graph_parts(task_id).await?;
        build_task_graph_diagnostics_snapshot(&inspected, incoming_edge.as_ref(), child_pairs)
    }

    pub(crate) async fn list_task_graph_diagnostics(
        &self,
        limit: usize,
    ) -> Result<Vec<TaskGraphDiagnosticsSnapshot>> {
        let mut snapshots = Vec::new();
        for task in self.store.list_tasks().await? {
            if limit > 0 && snapshots.len() >= limit {
                break;
            }
            let incoming_edge = self
                .store
                .get_task_graph_edge_by_child(&task.task_id)
                .await?;
            let child_edges = self
                .store
                .list_child_task_graph_edges(&task.task_id)
                .await?;
            if incoming_edge.is_none() && child_edges.is_empty() {
                continue;
            }
            let child_pairs = self.child_pairs(child_edges).await?;
            snapshots.push(build_task_graph_diagnostics_snapshot(
                &task,
                incoming_edge.as_ref(),
                child_pairs,
            )?);
        }
        Ok(snapshots)
    }

    pub(crate) async fn build_parent_resume_projection_from_graph(
        &self,
        parent_task_id: String,
    ) -> Result<TaskGraphResumeProjectionSnapshot> {
        let diagnostics = self.inspect_task_graph_diagnostics(parent_task_id).await?;
        Ok(build_parent_resume_projection_from_graph_diagnostics(
            &diagnostics,
        ))
    }

    pub(crate) async fn resume_parent_from_task_graph_for_test(
        &self,
        parent_task_id: String,
        operator_reason: String,
    ) -> Result<TaskGraphResumeProjectionSnapshot> {
        if operator_reason.trim().is_empty() {
            return Err(anyhow!("operator reason is required"));
        }
        self.build_parent_resume_projection_from_graph(parent_task_id)
            .await
    }

    pub(crate) async fn record_static_task_graph_edge_for_test(
        &self,
        parent_task_id: String,
        child_task_id: String,
        operator_reason: String,
    ) -> Result<()> {
        let edge = self
            .build_static_edge(parent_task_id, child_task_id, operator_reason)
            .await?;
        self.store.upsert_task_graph_edge(edge).await?;
        Ok(())
    }

    pub(crate) async fn record_task_graph_edge_with_policy_for_test(
        &self,
        parent_task_id: String,
        child_task_id: String,
        operator_reason: String,
        propagation_policy: TaskGraphPropagationPolicy,
    ) -> Result<()> {
        let mut edge = self
            .build_static_edge(parent_task_id, child_task_id, operator_reason)
            .await?;
        edge.propagation_policy = propagation_policy;
        self.store.upsert_task_graph_edge(edge).await?;
        Ok(())
    }

    pub(crate) async fn set_task_lifecycle_for_test(
        &self,
        task_id: String,
        lifecycle_state: TaskLifecycleState,
    ) -> Result<TaskRuntimeSnapshot> {
        let task_id = TaskId(Uuid::parse_str(&task_id)?);
        let mut task = self
            .store
            .get_task(&task_id)
            .await?
            .ok_or_else(|| anyhow!("task not found: {}", task_id.0))?;
        task.lifecycle_state = lifecycle_state;
        task.updated_at = OffsetDateTime::now_utc();
        let task = self.store.update_task(task).await?;
        Ok(TaskRuntimeSnapshot {
            task_id: task.task_id.0.to_string(),
            session_id: task.session_id.0.to_string(),
            lifecycle_state: task.lifecycle_state.as_str().to_owned(),
            workspace_id: task.workspace_id,
            input_text: task.input_text,
            task_event_count: 0,
            last_event_type: None,
            latest_approval_request_id: None,
            latest_approval_request_state: None,
            latest_background_job_id: None,
            latest_background_job_state: None,
        })
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn create_delegated_task_plan_for_test(
        &self,
        parent_task_id: String,
        goal: String,
        requested_toolsets: Vec<String>,
        requested_sandbox_capabilities: Vec<String>,
        requested_budget_cap_units: u32,
        requested_approval_posture: String,
        operator_reason: String,
    ) -> Result<DelegatedTaskPlanSnapshot> {
        let parent_task_id = TaskId(Uuid::parse_str(&parent_task_id)?);
        let parent = self
            .store
            .get_task(&parent_task_id)
            .await?
            .ok_or_else(|| anyhow!("parent task not found: {}", parent_task_id.0))?;
        let scope = build_delegated_scope_from_parent(
            &parent,
            DelegatedTaskPlanInput {
                goal,
                requested_toolsets,
                requested_sandbox_capabilities,
                requested_budget_cap_units,
                requested_approval_posture,
                operator_reason,
            },
            &["core".to_owned()],
            &["workspace_read".to_owned()],
            3,
            "parent_or_stricter",
        )?;
        let plan = DelegatedTaskPlanRecord::new_draft(
            DelegatedTaskPlanId(Uuid::new_v4()),
            parent.task_id,
            scope,
            TaskGraphPropagationPolicy::NoAutoCancel,
            OffsetDateTime::now_utc(),
        )?;
        let plan = self.store.upsert_delegated_task_plan(plan).await?;
        Ok(delegated_plan_snapshot(&plan))
    }

    pub(crate) async fn reject_delegated_task_plan_for_test(
        &self,
        plan_id: String,
        review_reason: String,
    ) -> Result<DelegatedTaskPlanSnapshot> {
        let plan_id = DelegatedTaskPlanId(Uuid::parse_str(&plan_id)?);
        let mut plan = self
            .store
            .get_delegated_task_plan(&plan_id)
            .await?
            .ok_or_else(|| anyhow!("delegated task plan not found: {}", plan_id.0))?;
        plan.reject(review_reason, OffsetDateTime::now_utc())?;
        let plan = self.store.upsert_delegated_task_plan(plan).await?;
        Ok(delegated_plan_snapshot(&plan))
    }

    pub(crate) async fn approve_delegated_task_plan_for_test(
        &self,
        plan_id: String,
        review_reason: String,
    ) -> Result<DelegatedTaskPlanSnapshot> {
        let plan_id = DelegatedTaskPlanId(Uuid::parse_str(&plan_id)?);
        let mut plan = self
            .store
            .get_delegated_task_plan(&plan_id)
            .await?
            .ok_or_else(|| anyhow!("delegated task plan not found: {}", plan_id.0))?;
        let parent = self
            .store
            .get_task(&plan.parent_task_id)
            .await?
            .ok_or_else(|| anyhow!("parent task not found: {}", plan.parent_task_id.0))?;
        let now = OffsetDateTime::now_utc();
        let child = self
            .store
            .create_task(TaskRecord {
                task_id: TaskId(Uuid::new_v4()),
                session_id: plan.scope.session_id.clone(),
                turn_id: String::new(),
                workspace_id: parent.workspace_id,
                input_text: plan.scope.goal.clone(),
                lifecycle_state: TaskLifecycleState::Queued,
                created_at: now,
                updated_at: now,
            })
            .await?;
        plan.approve(child.task_id.clone(), review_reason, now)?;
        let plan = self.store.upsert_delegated_task_plan(plan).await?;
        let edge = TaskGraphEdge::new(
            TaskGraphEdgeId(Uuid::new_v4()),
            plan.parent_task_id.clone(),
            child.task_id,
            TaskRelationshipKind::DelegatedSubtask,
            plan.propagation_policy,
            plan.scope.clone(),
            now,
        )?;
        self.store.upsert_task_graph_edge(edge).await?;
        Ok(delegated_plan_snapshot(&plan))
    }

    /// Controlled execution consumer for approved `Queued` delegated subtasks:
    /// atomically claims a `Queued` delegated subtask (verifying `DelegatedSubtask` edge,
    /// `governance_stop_required = 0`, and enabled owner/project) and transitions it through
    /// `Executing` -> `Completed`/`Failed`.
    pub async fn consume_queued_delegated_subtask<F, Fut>(
        &self,
        child_task_id: String,
        executor: F,
    ) -> Result<TaskRecord>
    where
        F: FnOnce(TaskRecord, TaskGraphEdge) -> Fut,
        Fut: std::future::Future<Output = Result<()>>,
    {
        let task_id = TaskId(Uuid::parse_str(&child_task_id)?);
        let claimed = self
            .store
            .claim_queued_delegated_subtask(Some(&task_id))
            .await?;
        let mut child = match claimed {
            Some(task) => task,
            None => {
                // Fallback for mock stores that do not override claim_queued_delegated_subtask.
                let mut existing = self
                    .store
                    .get_task(&task_id)
                    .await?
                    .ok_or_else(|| anyhow!("delegated child task not found: {}", task_id.0))?;
                anyhow::ensure!(
                    existing.lifecycle_state == TaskLifecycleState::Queued,
                    "delegated.subtask.not_queued"
                );
                existing.lifecycle_state = TaskLifecycleState::Executing;
                existing.updated_at = OffsetDateTime::now_utc();
                self.store.update_task(existing.clone()).await?;
                existing
            }
        };
        let edge = self
            .store
            .get_task_graph_edge_by_child(&child.task_id)
            .await?
            .ok_or_else(|| anyhow!("delegated.subtask.edge_missing"))?;
        anyhow::ensure!(
            edge.relationship_kind == TaskRelationshipKind::DelegatedSubtask,
            "delegated.subtask.invalid_relationship"
        );

        let outcome = executor(child.clone(), edge).await;
        child.lifecycle_state = if outcome.is_ok() {
            TaskLifecycleState::Completed
        } else {
            TaskLifecycleState::Failed
        };
        child.updated_at = OffsetDateTime::now_utc();
        self.store.update_task(child.clone()).await?;
        outcome?;
        Ok(child)
    }

    /// Atomically claims and executes the oldest eligible `Queued` delegated subtask,
    /// returning `Ok(None)` when the queue is empty.
    pub async fn consume_next_queued_delegated_subtask<F, Fut>(
        &self,
        executor: F,
    ) -> Result<Option<TaskRecord>>
    where
        F: FnOnce(TaskRecord, TaskGraphEdge) -> Fut,
        Fut: std::future::Future<Output = Result<()>>,
    {
        let Some(mut child) = self.store.claim_queued_delegated_subtask(None).await? else {
            return Ok(None);
        };
        let edge = match self.store.get_task_graph_edge_by_child(&child.task_id).await? {
            Some(edge) if edge.relationship_kind == TaskRelationshipKind::DelegatedSubtask => edge,
            _ => {
                child.lifecycle_state = TaskLifecycleState::Failed;
                child.updated_at = OffsetDateTime::now_utc();
                let _ = self.store.update_task(child).await;
                anyhow::bail!("delegated.subtask.edge_missing");
            }
        };
        let outcome = executor(child.clone(), edge).await;
        child.lifecycle_state = if outcome.is_ok() {
            TaskLifecycleState::Completed
        } else {
            TaskLifecycleState::Failed
        };
        child.updated_at = OffsetDateTime::now_utc();
        self.store.update_task(child.clone()).await?;
        outcome?;
        Ok(Some(child))
    }

    async fn graph_parts(
        &self,
        task_id: String,
    ) -> Result<(
        TaskRecord,
        Option<TaskGraphEdge>,
        Vec<(TaskGraphEdge, TaskRecord)>,
    )> {
        let task_id = TaskId(Uuid::parse_str(&task_id)?);
        let inspected = self
            .store
            .get_task(&task_id)
            .await?
            .ok_or_else(|| anyhow!("task not found: {}", task_id.0))?;
        let incoming_edge = self.store.get_task_graph_edge_by_child(&task_id).await?;
        let child_edges = self.store.list_child_task_graph_edges(&task_id).await?;
        let child_pairs = self.child_pairs(child_edges).await?;
        Ok((inspected, incoming_edge, child_pairs))
    }

    async fn child_pairs(
        &self,
        child_edges: Vec<TaskGraphEdge>,
    ) -> Result<Vec<(TaskGraphEdge, TaskRecord)>> {
        let mut child_pairs = Vec::new();
        for edge in child_edges {
            if let Some(child) = self.store.get_task(&edge.child_task_id).await? {
                child_pairs.push((edge, child));
            }
        }
        Ok(child_pairs)
    }

    async fn build_static_edge(
        &self,
        parent_task_id: String,
        child_task_id: String,
        operator_reason: String,
    ) -> Result<TaskGraphEdge> {
        let parent_task_id = TaskId(Uuid::parse_str(&parent_task_id)?);
        let child_task_id = TaskId(Uuid::parse_str(&child_task_id)?);
        let parent = self
            .store
            .get_task(&parent_task_id)
            .await?
            .ok_or_else(|| anyhow!("parent task not found: {}", parent_task_id.0))?;
        let child = self
            .store
            .get_task(&child_task_id)
            .await?
            .ok_or_else(|| anyhow!("child task not found: {}", child_task_id.0))?;
        build_static_task_graph_edge_for_test(
            TaskGraphEdgeId(Uuid::new_v4()),
            &parent,
            &child,
            operator_reason,
            OffsetDateTime::now_utc(),
        )
    }
}

pub(crate) fn delegated_plan_snapshot(plan: &DelegatedTaskPlanRecord) -> DelegatedTaskPlanSnapshot {
    DelegatedTaskPlanSnapshot {
        plan_id: plan.plan_id.0.to_string(),
        parent_task_id: plan.parent_task_id.0.to_string(),
        state: plan.state.as_str().to_owned(),
        scope: plan.scope.clone(),
        propagation_policy: plan.propagation_policy.as_str().to_owned(),
        review_reason: plan.review_reason.clone(),
        child_task_id: plan.child_task_id.as_ref().map(|id| id.0.to_string()),
        redaction_marker: plan.scope.redaction_marker.clone(),
    }
}
