use anyhow::{anyhow, Result};
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_domain::{
    DelegatedTaskPlanId, DelegatedTaskPlanRecord, TaskGraphEdge, TaskGraphEdgeId,
    TaskGraphPropagationPolicy, TaskId, TaskLifecycleState, TaskRecord, TaskRelationshipKind,
};
use zen_agent_ports::{
    ApprovalRequestStorePort, AutonomyStorePort, BackgroundJobStorePort, BudgetLedgerPort,
    ChannelStorePort, ChatModelPort, ContextProjectionStorePort, ExperienceRecordStorePort,
    ExtensionCatalogPort, GatewayBindingStorePort, LearningIntentStorePort,
    MemoryEvidenceStorePort, MemoryStorePort, PolicyEvaluatorPort, ProfileFactStorePort,
    RuntimeEventStorePort, SandboxProfileCatalogPort, SessionStorePort, SkillCandidateStorePort,
    SkillRegistryStorePort, StewardshipStorePort, TaskDelegationPlanStorePort, TaskEventStorePort,
    TaskGraphStorePort, TaskStorePort, ToolCallStorePort, ToolExecutorPort, ToolRegistryPort,
};

use crate::{
    session_runtime::SessionRuntimeAppService,
    task::{
        api::{ApprovalResponseResult, RespondApprovalOptions, SchedulerTickResult},
        snapshot::{
            ApprovalRequestSnapshot, BackgroundJobSnapshot, DelegatedTaskPlanSnapshot,
            RememberedApprovalDecisionSnapshot, StaticTaskGraphSnapshot, TaskDiagnosticsSnapshot,
            TaskEventDeltaSnapshot, TaskGraphDiagnosticsSnapshot,
            TaskGraphResumeProjectionSnapshot, TaskRuntimeSnapshot, ToolCallSnapshot,
        },
        workflow::graph::{
            build_delegated_scope_from_parent,
            build_parent_resume_projection_from_graph_diagnostics,
            build_static_task_graph_edge_for_test, build_static_task_graph_snapshot,
            build_task_graph_diagnostics_snapshot, DelegatedTaskPlanInput,
        },
    },
};

#[derive(Clone, Copy)]
pub struct TaskAppService<'a, S, E, T, TE, TC, AR, BJ, N, P, R, X, M, Y, Z, Q, K, H, I, J, L, G, U>
{
    runtime: &'a SessionRuntimeAppService<
        S,
        E,
        T,
        TE,
        TC,
        AR,
        BJ,
        N,
        P,
        R,
        X,
        M,
        Y,
        Z,
        Q,
        K,
        H,
        I,
        J,
        L,
        G,
        U,
    >,
}

impl<'a, S, E, T, TE, TC, AR, BJ, N, P, R, X, M, Y, Z, Q, K, H, I, J, L, G, U>
    TaskAppService<'a, S, E, T, TE, TC, AR, BJ, N, P, R, X, M, Y, Z, Q, K, H, I, J, L, G, U>
where
    S: SessionStorePort,
    E: RuntimeEventStorePort,
    T: TaskStorePort,
    TE: TaskEventStorePort,
    TC: ToolCallStorePort,
    AR: ApprovalRequestStorePort,
    BJ: BackgroundJobStorePort,
    N: MemoryStorePort + MemoryEvidenceStorePort,
    P: ContextProjectionStorePort,
    R: ToolRegistryPort,
    X: ToolExecutorPort,
    M: ChatModelPort,
    Y: PolicyEvaluatorPort,
    Z: BudgetLedgerPort,
    Q: SandboxProfileCatalogPort,
    K: ExtensionCatalogPort,
    H: ExperienceRecordStorePort + LearningIntentStorePort,
    I: ProfileFactStorePort,
    J: SkillCandidateStorePort,
    L: SkillRegistryStorePort,
    G: GatewayBindingStorePort + ChannelStorePort,
    U: StewardshipStorePort + AutonomyStorePort,
{
    pub fn new(
        runtime: &'a SessionRuntimeAppService<
            S,
            E,
            T,
            TE,
            TC,
            AR,
            BJ,
            N,
            P,
            R,
            X,
            M,
            Y,
            Z,
            Q,
            K,
            H,
            I,
            J,
            L,
            G,
            U,
        >,
    ) -> Self {
        Self { runtime }
    }

    pub async fn get_task(&self, task_id: String) -> Result<Option<TaskRuntimeSnapshot>> {
        self.runtime.get_task(task_id).await
    }

    pub async fn list_tasks(&self) -> Result<Vec<TaskRuntimeSnapshot>> {
        self.runtime.list_tasks().await
    }

    pub async fn list_session_tasks(&self, session_id: String) -> Result<Vec<TaskRuntimeSnapshot>> {
        self.runtime.list_session_tasks(session_id).await
    }

    pub async fn list_task_events(&self, task_id: String) -> Result<Vec<TaskEventDeltaSnapshot>> {
        self.runtime.list_task_events(task_id).await
    }

    pub async fn list_task_events_after(
        &self,
        task_id: String,
        after_sequence_no: i64,
    ) -> Result<Vec<TaskEventDeltaSnapshot>> {
        self.runtime
            .list_task_events_after(task_id, after_sequence_no)
            .await
    }

    pub async fn inspect_task(
        &self,
        task_id: String,
        after_sequence_no: i64,
        limit: usize,
    ) -> Result<TaskDiagnosticsSnapshot> {
        self.runtime
            .inspect_task(task_id, after_sequence_no, limit)
            .await
    }

    pub async fn list_task_tool_calls(&self, task_id: String) -> Result<Vec<ToolCallSnapshot>> {
        self.runtime.list_task_tool_calls(task_id).await
    }

    pub async fn get_background_job(
        &self,
        background_job_id: String,
    ) -> Result<Option<BackgroundJobSnapshot>> {
        self.runtime.get_background_job(background_job_id).await
    }

    pub async fn list_task_background_jobs(
        &self,
        task_id: String,
    ) -> Result<Vec<BackgroundJobSnapshot>> {
        self.runtime.list_task_background_jobs(task_id).await
    }

    pub async fn run_due_background_jobs_once(
        &self,
        now: OffsetDateTime,
    ) -> Result<SchedulerTickResult> {
        self.runtime.run_due_background_jobs_once(now).await
    }

    pub async fn get_approval_request(
        &self,
        approval_request_id: String,
    ) -> Result<Option<ApprovalRequestSnapshot>> {
        self.runtime.get_approval_request(approval_request_id).await
    }

    pub async fn remember_approval_decision_for_test(
        &self,
        pattern_key: String,
        note: String,
    ) -> Result<()> {
        self.runtime
            .remember_approval_decision_for_test(pattern_key, note)
            .await
    }

    pub async fn list_remembered_approvals(
        &self,
    ) -> Result<Vec<RememberedApprovalDecisionSnapshot>> {
        self.runtime.list_remembered_approvals().await
    }

    pub async fn revoke_remembered_approval(&self, remembered_approval_id: String) -> Result<bool> {
        self.runtime
            .revoke_remembered_approval(remembered_approval_id)
            .await
    }

    pub async fn cancel_task(&self, task_id: String, note: String) -> Result<TaskRuntimeSnapshot> {
        self.runtime.cancel_task(task_id, note).await
    }

    pub async fn respond_approval(
        &self,
        approval_request_id: String,
        decision: String,
        note: String,
    ) -> Result<ApprovalResponseResult> {
        self.runtime
            .respond_approval(approval_request_id, decision, note)
            .await
    }

    pub async fn respond_approval_with_options(
        &self,
        approval_request_id: String,
        decision: String,
        note: String,
        options: RespondApprovalOptions,
    ) -> Result<ApprovalResponseResult> {
        self.runtime
            .respond_approval_with_options(approval_request_id, decision, note, options)
            .await
    }
}

impl<'a, S, E, T, TE, TC, AR, BJ, N, P, R, X, M, Y, Z, Q, K, H, I, J, L, G, U>
    TaskAppService<'a, S, E, T, TE, TC, AR, BJ, N, P, R, X, M, Y, Z, Q, K, H, I, J, L, G, U>
where
    S: SessionStorePort,
    E: RuntimeEventStorePort,
    T: TaskStorePort + TaskGraphStorePort + TaskDelegationPlanStorePort,
    TE: TaskEventStorePort,
    TC: ToolCallStorePort,
    AR: ApprovalRequestStorePort,
    BJ: BackgroundJobStorePort,
    N: MemoryStorePort + MemoryEvidenceStorePort,
    P: ContextProjectionStorePort,
    R: ToolRegistryPort,
    X: ToolExecutorPort,
    M: ChatModelPort,
    Y: PolicyEvaluatorPort,
    Z: BudgetLedgerPort,
    Q: SandboxProfileCatalogPort,
    K: ExtensionCatalogPort,
    H: ExperienceRecordStorePort + LearningIntentStorePort,
    I: ProfileFactStorePort,
    J: SkillCandidateStorePort,
    L: SkillRegistryStorePort,
    G: GatewayBindingStorePort + ChannelStorePort,
    U: StewardshipStorePort + AutonomyStorePort,
{
    pub async fn inspect_static_task_graph(
        &self,
        task_id: String,
    ) -> Result<StaticTaskGraphSnapshot> {
        let task_id = TaskId(Uuid::parse_str(&task_id)?);
        let task_store = self.runtime.task_store_ref();
        let inspected = task_store
            .get_task(&task_id)
            .await?
            .ok_or_else(|| anyhow!("task not found: {}", task_id.0))?;
        let incoming_edge = task_store.get_task_graph_edge_by_child(&task_id).await?;
        let child_edges = task_store.list_child_task_graph_edges(&task_id).await?;
        let mut child_pairs = Vec::new();
        for edge in child_edges {
            if let Some(child) = task_store.get_task(&edge.child_task_id).await? {
                child_pairs.push((edge, child));
            }
        }
        build_static_task_graph_snapshot(&inspected, incoming_edge.as_ref(), child_pairs)
    }

    pub async fn inspect_task_graph_diagnostics(
        &self,
        task_id: String,
    ) -> Result<TaskGraphDiagnosticsSnapshot> {
        let task_id = TaskId(Uuid::parse_str(&task_id)?);
        let task_store = self.runtime.task_store_ref();
        let inspected = task_store
            .get_task(&task_id)
            .await?
            .ok_or_else(|| anyhow!("task not found: {}", task_id.0))?;
        let incoming_edge = task_store.get_task_graph_edge_by_child(&task_id).await?;
        let child_edges = task_store.list_child_task_graph_edges(&task_id).await?;
        let mut child_pairs = Vec::new();
        for edge in child_edges {
            if let Some(child) = task_store.get_task(&edge.child_task_id).await? {
                child_pairs.push((edge, child));
            }
        }
        build_task_graph_diagnostics_snapshot(&inspected, incoming_edge.as_ref(), child_pairs)
    }

    pub async fn list_task_graph_diagnostics(
        &self,
        limit: usize,
    ) -> Result<Vec<TaskGraphDiagnosticsSnapshot>> {
        let task_store = self.runtime.task_store_ref();
        let mut snapshots = Vec::new();
        for task in task_store.list_tasks().await? {
            if limit > 0 && snapshots.len() >= limit {
                break;
            }
            let incoming_edge = task_store
                .get_task_graph_edge_by_child(&task.task_id)
                .await?;
            let child_edges = task_store
                .list_child_task_graph_edges(&task.task_id)
                .await?;
            if incoming_edge.is_none() && child_edges.is_empty() {
                continue;
            }
            let mut child_pairs = Vec::new();
            for edge in child_edges {
                if let Some(child) = task_store.get_task(&edge.child_task_id).await? {
                    child_pairs.push((edge, child));
                }
            }
            snapshots.push(build_task_graph_diagnostics_snapshot(
                &task,
                incoming_edge.as_ref(),
                child_pairs,
            )?);
        }
        Ok(snapshots)
    }

    pub async fn build_parent_resume_projection_from_graph(
        &self,
        parent_task_id: String,
    ) -> Result<TaskGraphResumeProjectionSnapshot> {
        let diagnostics = self.inspect_task_graph_diagnostics(parent_task_id).await?;
        Ok(build_parent_resume_projection_from_graph_diagnostics(
            &diagnostics,
        ))
    }

    pub async fn resume_parent_from_task_graph_for_test(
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

    pub async fn record_static_task_graph_edge_for_test(
        &self,
        parent_task_id: String,
        child_task_id: String,
        operator_reason: String,
    ) -> Result<()> {
        let parent_task_id = TaskId(Uuid::parse_str(&parent_task_id)?);
        let child_task_id = TaskId(Uuid::parse_str(&child_task_id)?);
        let task_store = self.runtime.task_store_ref();
        let parent = task_store
            .get_task(&parent_task_id)
            .await?
            .ok_or_else(|| anyhow!("parent task not found: {}", parent_task_id.0))?;
        let child = task_store
            .get_task(&child_task_id)
            .await?
            .ok_or_else(|| anyhow!("child task not found: {}", child_task_id.0))?;
        let edge = build_static_task_graph_edge_for_test(
            TaskGraphEdgeId(Uuid::new_v4()),
            &parent,
            &child,
            operator_reason,
            OffsetDateTime::now_utc(),
        )?;
        task_store.upsert_task_graph_edge(edge).await?;
        Ok(())
    }

    pub async fn record_task_graph_edge_with_policy_for_test(
        &self,
        parent_task_id: String,
        child_task_id: String,
        operator_reason: String,
        propagation_policy: TaskGraphPropagationPolicy,
    ) -> Result<()> {
        let parent_task_id = TaskId(Uuid::parse_str(&parent_task_id)?);
        let child_task_id = TaskId(Uuid::parse_str(&child_task_id)?);
        let task_store = self.runtime.task_store_ref();
        let parent = task_store
            .get_task(&parent_task_id)
            .await?
            .ok_or_else(|| anyhow!("parent task not found: {}", parent_task_id.0))?;
        let child = task_store
            .get_task(&child_task_id)
            .await?
            .ok_or_else(|| anyhow!("child task not found: {}", child_task_id.0))?;
        let mut edge = build_static_task_graph_edge_for_test(
            TaskGraphEdgeId(Uuid::new_v4()),
            &parent,
            &child,
            operator_reason,
            OffsetDateTime::now_utc(),
        )?;
        edge.propagation_policy = propagation_policy;
        task_store.upsert_task_graph_edge(edge).await?;
        Ok(())
    }

    pub async fn cancel_child_task_for_test(
        &self,
        child_task_id: String,
        note: String,
    ) -> Result<TaskGraphDiagnosticsSnapshot> {
        let parsed_child_task_id = TaskId(Uuid::parse_str(&child_task_id)?);
        let task_store = self.runtime.task_store_ref();
        let incoming_edge = task_store
            .get_task_graph_edge_by_child(&parsed_child_task_id)
            .await?
            .ok_or_else(|| anyhow!("child task graph edge not found: {}", child_task_id))?;
        self.runtime.cancel_task(child_task_id, note).await?;
        self.inspect_task_graph_diagnostics(incoming_edge.parent_task_id.0.to_string())
            .await
    }

    pub async fn cancel_task_graph_for_test(
        &self,
        root_task_id: String,
        note: String,
    ) -> Result<TaskGraphDiagnosticsSnapshot> {
        let root_task_id = TaskId(Uuid::parse_str(&root_task_id)?);
        let task_store = self.runtime.task_store_ref();
        let child_edges = task_store
            .list_child_task_graph_edges(&root_task_id)
            .await?;
        for edge in child_edges {
            if edge.propagation_policy != TaskGraphPropagationPolicy::CancelChildrenOnParentCancel {
                continue;
            }
            let Some(child) = task_store.get_task(&edge.child_task_id).await? else {
                continue;
            };
            if matches!(
                child.lifecycle_state,
                TaskLifecycleState::Completed
                    | TaskLifecycleState::Failed
                    | TaskLifecycleState::Canceled
            ) {
                continue;
            }
            self.runtime
                .cancel_task(child.task_id.0.to_string(), format!("graph cancel: {note}"))
                .await?;
        }
        self.inspect_task_graph_diagnostics(root_task_id.0.to_string())
            .await
    }

    pub async fn set_task_lifecycle_for_test(
        &self,
        task_id: String,
        lifecycle_state: TaskLifecycleState,
    ) -> Result<TaskRuntimeSnapshot> {
        let task_id = TaskId(Uuid::parse_str(&task_id)?);
        let task_store = self.runtime.task_store_ref();
        let mut task = task_store
            .get_task(&task_id)
            .await?
            .ok_or_else(|| anyhow!("task not found: {}", task_id.0))?;
        task.lifecycle_state = lifecycle_state;
        task.updated_at = OffsetDateTime::now_utc();
        let task = task_store.update_task(task).await?;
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
    pub async fn create_delegated_task_plan_for_test(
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
        let task_store = self.runtime.task_store_ref();
        let parent = task_store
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
        let plan = task_store.upsert_delegated_task_plan(plan).await?;
        Ok(delegated_plan_snapshot(&plan))
    }

    pub async fn reject_delegated_task_plan_for_test(
        &self,
        plan_id: String,
        review_reason: String,
    ) -> Result<DelegatedTaskPlanSnapshot> {
        let plan_id = DelegatedTaskPlanId(Uuid::parse_str(&plan_id)?);
        let task_store = self.runtime.task_store_ref();
        let mut plan = task_store
            .get_delegated_task_plan(&plan_id)
            .await?
            .ok_or_else(|| anyhow!("delegated task plan not found: {}", plan_id.0))?;
        plan.reject(review_reason, OffsetDateTime::now_utc())?;
        let plan = task_store.upsert_delegated_task_plan(plan).await?;
        Ok(delegated_plan_snapshot(&plan))
    }

    pub async fn approve_delegated_task_plan_for_test(
        &self,
        plan_id: String,
        review_reason: String,
    ) -> Result<DelegatedTaskPlanSnapshot> {
        let plan_id = DelegatedTaskPlanId(Uuid::parse_str(&plan_id)?);
        let task_store = self.runtime.task_store_ref();
        let mut plan = task_store
            .get_delegated_task_plan(&plan_id)
            .await?
            .ok_or_else(|| anyhow!("delegated task plan not found: {}", plan_id.0))?;
        let parent = task_store
            .get_task(&plan.parent_task_id)
            .await?
            .ok_or_else(|| anyhow!("parent task not found: {}", plan.parent_task_id.0))?;
        let now = OffsetDateTime::now_utc();
        let child = task_store
            .create_task(TaskRecord {
                task_id: TaskId(Uuid::new_v4()),
                session_id: plan.scope.session_id.clone(),
                workspace_id: parent.workspace_id,
                input_text: plan.scope.goal.clone(),
                lifecycle_state: TaskLifecycleState::Queued,
                created_at: now,
                updated_at: now,
            })
            .await?;
        plan.approve(child.task_id.clone(), review_reason, now)?;
        let plan = task_store.upsert_delegated_task_plan(plan).await?;
        let edge = TaskGraphEdge::new(
            TaskGraphEdgeId(Uuid::new_v4()),
            plan.parent_task_id.clone(),
            child.task_id,
            TaskRelationshipKind::DelegatedSubtask,
            plan.propagation_policy,
            plan.scope.clone(),
            now,
        )?;
        task_store.upsert_task_graph_edge(edge).await?;
        Ok(delegated_plan_snapshot(&plan))
    }
}

fn delegated_plan_snapshot(plan: &DelegatedTaskPlanRecord) -> DelegatedTaskPlanSnapshot {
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

impl<S, E, T, TE, TC, AR, BJ, N, P, R, X, M, Y, Z, Q, K, H, I, J, L, G, U>
    SessionRuntimeAppService<S, E, T, TE, TC, AR, BJ, N, P, R, X, M, Y, Z, Q, K, H, I, J, L, G, U>
where
    S: SessionStorePort,
    E: RuntimeEventStorePort,
    T: TaskStorePort,
    TE: TaskEventStorePort,
    TC: ToolCallStorePort,
    AR: ApprovalRequestStorePort,
    BJ: BackgroundJobStorePort,
    N: MemoryStorePort + MemoryEvidenceStorePort,
    P: ContextProjectionStorePort,
    R: ToolRegistryPort,
    X: ToolExecutorPort,
    M: ChatModelPort,
    Y: PolicyEvaluatorPort,
    Z: BudgetLedgerPort,
    Q: SandboxProfileCatalogPort,
    K: ExtensionCatalogPort,
    H: ExperienceRecordStorePort + LearningIntentStorePort,
    I: ProfileFactStorePort,
    J: SkillCandidateStorePort,
    L: SkillRegistryStorePort,
    G: GatewayBindingStorePort + ChannelStorePort,
    U: StewardshipStorePort + AutonomyStorePort,
{
    pub fn task(
        &self,
    ) -> TaskAppService<'_, S, E, T, TE, TC, AR, BJ, N, P, R, X, M, Y, Z, Q, K, H, I, J, L, G, U>
    {
        TaskAppService::new(self)
    }
}
