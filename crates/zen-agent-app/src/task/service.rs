use std::sync::Arc;

use anyhow::{anyhow, Result};
use async_trait::async_trait;
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_domain::{
    TaskGraphPropagationPolicy, TaskId, TaskLifecycleState, ToolOutputContextProjectionRecord,
};
use zen_agent_ports::{TaskDelegationPlanStorePort, TaskGraphStorePort, TaskStorePort};

use crate::{
    app::{
        core_types::{ApprovalResponseResolution, ApprovalResponseResolutionInput},
        services::{
            task::{PreparedApproval, TaskService},
            tool::ToolService,
        },
    },
    session::api::TrustedIngressContext,
    task::{
        api::{
            ApprovalExpirySweepResult, ApprovalResponseResult, ExpirePendingApprovalsInput,
            RespondApprovalOptions, SchedulerTickResult,
        },
        graph_service::TaskGraphService,
        snapshot::{
            ApprovalRequestSnapshot, BackgroundJobSnapshot, DelegatedTaskPlanSnapshot,
            RememberedApprovalDecisionSnapshot, StaticTaskGraphSnapshot, TaskDiagnosticsSnapshot,
            TaskEventDeltaSnapshot, TaskGraphDiagnosticsSnapshot,
            TaskGraphResumeProjectionSnapshot, TaskRuntimeSnapshot, ToolCallSnapshot,
        },
    },
};

pub(crate) trait OwnedApprovalRunner {
    fn owned_runner(&self) -> Box<dyn ApprovedToolContinuationRunner>;
}

impl<R: ApprovedToolContinuationRunner + Clone + 'static> OwnedApprovalRunner for R {
    fn owned_runner(&self) -> Box<dyn ApprovedToolContinuationRunner> {
        Box::new(self.clone())
    }
}

pub(crate) trait OwnedTerminalObserver {
    fn owned_observer(&self) -> Box<dyn TaskTerminalObserver>;
}

impl<O: TaskTerminalObserver + Clone + 'static> OwnedTerminalObserver for O {
    fn owned_observer(&self) -> Box<dyn TaskTerminalObserver> {
        Box::new(self.clone())
    }
}

#[async_trait]
pub(crate) trait ApprovedToolContinuationRunner: Send + Sync + OwnedApprovalRunner {
    async fn continue_approved_tool_response(
        &self,
        resolution: ApprovalResponseResolution,
    ) -> Result<ApprovalResponseResult>;
}

#[async_trait]
pub(crate) trait TaskTerminalObserver: Send + Sync + OwnedTerminalObserver {
    async fn observe_terminal_approval_task(
        &self,
        task: zen_agent_domain::TaskRecord,
    ) -> Result<()>;
}

// Transfer the authorized policy response before the first durable decision.
// Dropping its waiter detaches this job, including the event append and
// consumption. Explicit turn cancellation still reaches the same context.
async fn run_policy_approval(
    completion: impl std::future::Future<Output = Result<ApprovalResponseResult>> + Send + 'static,
) -> Result<ApprovalResponseResult> {
    let route = zen_agent_ports::current_model_route_scope();
    let mcp = zen_agent_ports::current_mcp_session_scope();
    tokio::spawn(async move {
        let routed = async move {
            match route {
                Some(scope) => zen_agent_ports::with_model_route_scope(scope, completion).await,
                None => completion.await,
            }
        };
        match mcp {
            Some(scope) => zen_agent_ports::with_mcp_session_scope(scope, routed).await,
            None => routed.await,
        }
    })
    .await
    .map_err(|_| anyhow!("approval.completion_failed"))?
}

async fn complete_without_tool(
    service: &TaskService,
    observer: &dyn TaskTerminalObserver,
    resolution: ApprovalResponseResolution,
    decision_reply: Option<ApprovalResponseResult>,
) -> Result<ApprovalResponseResult> {
    let task = service
        .complete_resolved_approval_without_tool_continuation(resolution.clone())
        .await;
    if task.is_err() {
        if let Some(reply) = decision_reply {
            return Ok(reply);
        }
    }
    let task = task?;
    if is_terminal_task_state(&task.lifecycle_state) {
        observer
            .observe_terminal_approval_task(task.clone())
            .await?;
    }
    Ok(decision_reply.unwrap_or_else(|| approval_response_result(&resolution, &task)))
}

#[async_trait]
pub(crate) trait TaskAppRuntimePort: Sync {
    fn approval_turns(&self) -> &crate::session::cancellation::TurnCancellationRegistry;

    async fn cancel_local_graph_subagent(&self, parent: &TaskId, child: &TaskId) -> Result<()>;

    #[allow(clippy::too_many_arguments)]
    async fn create_legacy_delegated_task_plan(
        &self,
        parent_task_id: String,
        goal: String,
        requested_toolsets: Vec<String>,
        requested_sandbox_capabilities: Vec<String>,
        requested_budget_cap_units: u32,
        requested_approval_posture: String,
        operator_reason: String,
    ) -> Result<DelegatedTaskPlanSnapshot>;

    async fn inspect_task_graph_diagnostics(
        &self,
        task_id: String,
    ) -> Result<TaskGraphDiagnosticsSnapshot>;

    async fn record_task_graph_edge_with_policy_for_test(
        &self,
        parent_task_id: String,
        child_task_id: String,
        operator_reason: String,
        propagation_policy: TaskGraphPropagationPolicy,
    ) -> Result<()>;

    async fn set_task_lifecycle_for_test(
        &self,
        task_id: String,
        lifecycle_state: TaskLifecycleState,
    ) -> Result<TaskRuntimeSnapshot>;

    async fn inspect_task(
        &self,
        task_id: String,
        after_sequence_no: i64,
        limit: usize,
    ) -> Result<TaskDiagnosticsSnapshot>;

    async fn get_tool_output_projection(
        &self,
        tool_call_id: String,
    ) -> Result<Option<ToolOutputContextProjectionRecord>>;

    async fn resolve_approval_response(
        &self,
        input: ApprovalResponseResolutionInput,
    ) -> Result<PreparedApproval>;
}

#[async_trait]
pub(crate) trait TaskEventWatchPort: Send + Sync {
    async fn list_task_events_after(
        &self,
        task_id: String,
        after_sequence_no: i64,
    ) -> Result<Vec<TaskEventDeltaSnapshot>>;
}

#[async_trait]
impl TaskEventWatchPort for crate::app::services::task::TaskService {
    async fn list_task_events_after(
        &self,
        task_id: String,
        after_sequence_no: i64,
    ) -> Result<Vec<TaskEventDeltaSnapshot>> {
        crate::app::services::task::TaskService::list_task_events_after(
            self,
            task_id,
            after_sequence_no,
        )
        .await
    }
}

#[derive(Clone)]
pub struct TaskEventWatchRunner {
    reader: Arc<dyn TaskEventWatchPort>,
}

impl TaskEventWatchRunner {
    pub(crate) fn new(reader: Arc<dyn TaskEventWatchPort>) -> Self {
        Self { reader }
    }

    pub async fn list_task_events_after(
        &self,
        task_id: String,
        after_sequence_no: i64,
    ) -> Result<Vec<TaskEventDeltaSnapshot>> {
        self.reader
            .list_task_events_after(task_id, after_sequence_no)
            .await
    }
}

#[async_trait]
pub(crate) trait BackgroundSchedulerPort: Send + Sync {
    async fn run_due_background_jobs_once(
        &self,
        now: OffsetDateTime,
    ) -> Result<SchedulerTickResult>;
}

#[async_trait]
impl BackgroundSchedulerPort for crate::app::services::task::TaskService {
    async fn run_due_background_jobs_once(
        &self,
        now: OffsetDateTime,
    ) -> Result<SchedulerTickResult> {
        crate::app::services::task::TaskService::run_due_background_jobs_once(self, now).await
    }
}

#[derive(Clone)]
pub struct BackgroundSchedulerRunner {
    scheduler: Arc<dyn BackgroundSchedulerPort>,
}

impl BackgroundSchedulerRunner {
    pub(crate) fn new(scheduler: Arc<dyn BackgroundSchedulerPort>) -> Self {
        Self { scheduler }
    }

    pub async fn run_due_background_jobs_once(
        &self,
        now: OffsetDateTime,
    ) -> Result<SchedulerTickResult> {
        self.scheduler.run_due_background_jobs_once(now).await
    }
}

#[derive(Clone, Copy)]
pub struct TaskAppService<'a, T: ?Sized> {
    runtime: &'a dyn TaskAppRuntimePort,
    task: &'a TaskService,
    tools: &'a ToolService,
    task_store: &'a T,
    approved_tool_continuation_runner: &'a dyn ApprovedToolContinuationRunner,
    terminal_observer: &'a dyn TaskTerminalObserver,
}

impl<'a, T: ?Sized> TaskAppService<'a, T>
where
    T: TaskStorePort,
{
    pub(crate) fn new(
        runtime: &'a dyn TaskAppRuntimePort,
        task: &'a TaskService,
        tools: &'a ToolService,
        task_store: &'a T,
        approved_tool_continuation_runner: &'a dyn ApprovedToolContinuationRunner,
        terminal_observer: &'a dyn TaskTerminalObserver,
    ) -> Self {
        Self {
            runtime,
            task,
            tools,
            task_store,
            approved_tool_continuation_runner,
            terminal_observer,
        }
    }

    pub async fn get_task(&self, task_id: String) -> Result<Option<TaskRuntimeSnapshot>> {
        let id = TaskId(Uuid::parse_str(&task_id)?);
        if self.task.is_internal_subagent_task(&id).await? {
            return Ok(None);
        }
        self.task.queries().get_task(task_id).await
    }

    pub async fn list_tasks(&self) -> Result<Vec<TaskRuntimeSnapshot>> {
        self.task.queries().list_tasks().await
    }

    #[allow(clippy::too_many_arguments)]
    /// Compatibility entry point for legacy graph tasks. Managed subagents
    /// require the authenticated, atomic spawn and review protocol.
    pub async fn create_delegated_task_plan(
        &self,
        parent_task_id: String,
        goal: String,
        requested_toolsets: Vec<String>,
        requested_sandbox_capabilities: Vec<String>,
        requested_budget_cap_units: u32,
        requested_approval_posture: String,
        operator_reason: String,
    ) -> Result<DelegatedTaskPlanSnapshot> {
        self.runtime
            .create_legacy_delegated_task_plan(
                parent_task_id,
                goal,
                requested_toolsets,
                requested_sandbox_capabilities,
                requested_budget_cap_units,
                requested_approval_posture,
                operator_reason,
            )
            .await
    }

    #[allow(clippy::too_many_arguments)]
    #[cfg(any(test, feature = "test-support"))]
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
        self.create_delegated_task_plan(
            parent_task_id,
            goal,
            requested_toolsets,
            requested_sandbox_capabilities,
            requested_budget_cap_units,
            requested_approval_posture,
            operator_reason,
        )
        .await
    }

    pub async fn inspect_task_graph_diagnostics(
        &self,
        task_id: String,
    ) -> Result<TaskGraphDiagnosticsSnapshot> {
        self.runtime.inspect_task_graph_diagnostics(task_id).await
    }

    pub async fn record_task_graph_edge_with_policy_for_test(
        &self,
        parent_task_id: String,
        child_task_id: String,
        operator_reason: String,
        propagation_policy: TaskGraphPropagationPolicy,
    ) -> Result<()> {
        self.runtime
            .record_task_graph_edge_with_policy_for_test(
                parent_task_id,
                child_task_id,
                operator_reason,
                propagation_policy,
            )
            .await
    }

    pub async fn set_task_lifecycle_for_test(
        &self,
        task_id: String,
        lifecycle_state: TaskLifecycleState,
    ) -> Result<TaskRuntimeSnapshot> {
        self.runtime
            .set_task_lifecycle_for_test(task_id, lifecycle_state)
            .await
    }

    pub async fn list_session_tasks(&self, session_id: String) -> Result<Vec<TaskRuntimeSnapshot>> {
        self.task.queries().list_session_tasks(session_id).await
    }

    pub async fn list_task_events(&self, task_id: String) -> Result<Vec<TaskEventDeltaSnapshot>> {
        self.task.list_task_events(task_id).await
    }

    pub async fn list_task_events_after(
        &self,
        task_id: String,
        after_sequence_no: i64,
    ) -> Result<Vec<TaskEventDeltaSnapshot>> {
        self.task
            .list_task_events_after(task_id, after_sequence_no)
            .await
    }

    pub async fn inspect_task(
        &self,
        task_id: String,
        after_sequence_no: i64,
        limit: usize,
    ) -> Result<TaskDiagnosticsSnapshot> {
        // The runtime checks ownership and session kind before loading any task data.
        self.runtime
            .inspect_task(task_id, after_sequence_no, limit)
            .await
    }

    pub async fn list_task_tool_calls(&self, task_id: String) -> Result<Vec<ToolCallSnapshot>> {
        self.tools.list_task_tool_calls(task_id).await
    }

    pub async fn get_tool_output_projection(
        &self,
        tool_call_id: String,
    ) -> Result<Option<ToolOutputContextProjectionRecord>> {
        self.runtime.get_tool_output_projection(tool_call_id).await
    }

    pub async fn get_background_job(
        &self,
        background_job_id: String,
    ) -> Result<Option<BackgroundJobSnapshot>> {
        self.task.get_background_job(background_job_id).await
    }

    pub async fn list_task_background_jobs(
        &self,
        task_id: String,
    ) -> Result<Vec<BackgroundJobSnapshot>> {
        self.task.list_task_background_jobs(task_id).await
    }

    pub async fn run_due_background_jobs_once(
        &self,
        now: OffsetDateTime,
    ) -> Result<SchedulerTickResult> {
        self.task.run_due_background_jobs_once(now).await
    }

    pub async fn enqueue_memory_archivist_for_test(
        &self,
        session_id: String,
        workspace_id: String,
    ) -> Result<BackgroundJobSnapshot> {
        self.task
            .enqueue_memory_archivist_for_test(session_id, workspace_id)
            .await
    }

    pub async fn list_session_approvals(
        &self,
        session_id: String,
        pending_only: bool,
    ) -> Result<Vec<ApprovalRequestSnapshot>> {
        self.task
            .list_session_approvals(session_id, pending_only)
            .await
    }

    pub async fn get_approval_request(
        &self,
        approval_request_id: String,
    ) -> Result<Option<ApprovalRequestSnapshot>> {
        self.task.get_approval_request(approval_request_id).await
    }

    pub async fn get_approval_decision_summary(
        &self,
        approval_request_id: String,
        actor: zen_agent_domain::ActorContext,
    ) -> Result<crate::ApprovalDecisionSummary> {
        self.task
            .get_approval_decision_summary(approval_request_id, actor)
            .await
    }

    pub async fn list_remembered_approvals(
        &self,
    ) -> Result<Vec<RememberedApprovalDecisionSnapshot>> {
        self.task.list_remembered_approvals().await
    }

    pub async fn revoke_remembered_approval(&self, remembered_approval_id: String) -> Result<bool> {
        self.task
            .revoke_remembered_approval(remembered_approval_id)
            .await
    }

    pub async fn cancel_task_for_owner(
        &self,
        owner: zen_agent_domain::UserId,
        task_id: String,
        note: String,
    ) -> Result<TaskRuntimeSnapshot> {
        self.task
            .cancel_task_scoped(self.runtime.approval_turns(), Some(owner), task_id, note)
            .await
    }
    pub async fn cancel_task(&self, task_id: String, note: String) -> Result<TaskRuntimeSnapshot> {
        self.task
            .cancel_task_scoped(self.runtime.approval_turns(), None, task_id, note)
            .await
    }

    pub async fn respond_approval(
        &self,
        approval_request_id: String,
        decision: String,
        note: String,
    ) -> Result<ApprovalResponseResult> {
        self.respond_approval_with_options(
            approval_request_id,
            decision,
            note,
            RespondApprovalOptions::default(),
        )
        .await
    }

    pub async fn respond_approval_with_options(
        &self,
        approval_request_id: String,
        decision: String,
        note: String,
        options: RespondApprovalOptions,
    ) -> Result<ApprovalResponseResult> {
        self.respond_approval_from_ingress(
            approval_request_id,
            decision,
            note,
            options,
            crate::TrustedIngressContext::unclassified_control_plane(),
        )
        .await
    }

    pub async fn respond_approval_from_ingress(
        &self,
        approval_request_id: String,
        decision: String,
        note: String,
        options: RespondApprovalOptions,
        ingress: crate::TrustedIngressContext,
    ) -> Result<ApprovalResponseResult> {
        let prepared = self
            .runtime
            .resolve_approval_response(ApprovalResponseResolutionInput {
                expected_updated_at: options.expected_updated_at,
                approval_request_id,
                decision,
                note,
                remember_for_profile: options.remember_for_profile,
                requested_scope: options.requested_scope,
                session_id: options.session_id,
                turn_id: options.turn_id,
                tool_call_id: options.tool_call_id,
                request_id: options.request_id,
                ingress,
            })
            .await?;

        if prepared.is_policy_tool() {
            let task = self.task.clone();
            let runner = self.approved_tool_continuation_runner.owned_runner();
            let observer = self.terminal_observer.owned_observer();
            return run_policy_approval(async move {
                Self::complete_approval(&task, runner.as_ref(), observer.as_ref(), prepared).await
            })
            .await;
        }
        Self::complete_approval(
            self.task,
            self.approved_tool_continuation_runner,
            self.terminal_observer,
            prepared,
        )
        .await
    }

    async fn complete_approval(
        task: &TaskService,
        runner: &dyn ApprovedToolContinuationRunner,
        observer: &dyn TaskTerminalObserver,
        prepared: PreparedApproval,
    ) -> Result<ApprovalResponseResult> {
        let resolution = task.commit_approval_response(prepared).await?;
        let decision_reply = resolution.decision_only.then(|| ApprovalResponseResult {
            approval_request_id: resolution.approval_request_id.clone(),
            approval_state: resolution.approval_state.clone(),
            effective_scope: resolution.effective_scope,
            task_id: String::new(),
            task_lifecycle_state: String::new(),
            session_id: String::new(),
            turn_id: String::new(),
            tool_call_id: String::new(),
            request_id: resolution.request_id.clone(),
        });
        if resolution.document_export {
            return Ok(approval_response_result(&resolution, &resolution.task));
        }
        if resolution.approval_state == "APPROVED"
            && (resolution.policy_tool_action.is_some()
                || resolution.scoped_process_continuation.is_some()
                || resolution.scoped_output_request_id.is_some())
        {
            let result = runner.continue_approved_tool_response(resolution).await;
            if let Some(reply) = decision_reply {
                if let Err(error) = result {
                    tracing::warn!(approval_request_id=%reply.approval_request_id, %error,
                        "approved owner continuation failed");
                }
                return Ok(reply);
            }
            return result;
        }

        complete_without_tool(task, observer, resolution, decision_reply).await
    }

    pub async fn expire_pending_approvals(
        &self,
        input: ExpirePendingApprovalsInput,
    ) -> Result<ApprovalExpirySweepResult> {
        self.task.expire_pending_approvals(input).await
    }

    pub async fn reconcile_fail_closed_approvals(
        &self,
        input: ExpirePendingApprovalsInput,
    ) -> Result<ApprovalExpirySweepResult> {
        self.task.reconcile_fail_closed_approvals(input).await
    }
}

fn approval_response_result(
    resolution: &ApprovalResponseResolution,
    task: &zen_agent_domain::TaskRecord,
) -> ApprovalResponseResult {
    ApprovalResponseResult {
        approval_request_id: resolution.approval_request_id.clone(),
        approval_state: resolution.approval_state.clone(),
        task_id: task.task_id.0.to_string(),
        task_lifecycle_state: task.lifecycle_state.as_str().to_owned(),
        session_id: resolution.session_id.0.to_string(),
        turn_id: resolution.task.turn_id.clone(),
        tool_call_id: resolution.tool_call_id.clone(),
        request_id: resolution.request_id.clone(),
        effective_scope: resolution.effective_scope,
    }
}

pub(crate) fn is_terminal_task_state(state: &TaskLifecycleState) -> bool {
    matches!(
        state,
        TaskLifecycleState::Completed | TaskLifecycleState::Failed | TaskLifecycleState::Canceled
    )
}

impl<'a, T: ?Sized> TaskAppService<'a, T>
where
    T: TaskStorePort + TaskGraphStorePort + TaskDelegationPlanStorePort,
{
    pub async fn inspect_static_task_graph(
        &self,
        task_id: String,
    ) -> Result<StaticTaskGraphSnapshot> {
        TaskGraphService::new(self.task_store)
            .inspect_static_task_graph(task_id)
            .await
    }

    pub async fn list_task_graph_diagnostics(
        &self,
        limit: usize,
    ) -> Result<Vec<TaskGraphDiagnosticsSnapshot>> {
        TaskGraphService::new(self.task_store)
            .list_task_graph_diagnostics(limit)
            .await
    }

    pub async fn build_parent_resume_projection_from_graph(
        &self,
        parent_task_id: String,
    ) -> Result<TaskGraphResumeProjectionSnapshot> {
        TaskGraphService::new(self.task_store)
            .build_parent_resume_projection_from_graph(parent_task_id)
            .await
    }

    pub async fn resume_parent_from_task_graph(
        &self,
        parent_task_id: String,
        operator_reason: String,
    ) -> Result<TaskGraphResumeProjectionSnapshot> {
        TaskGraphService::new(self.task_store)
            .resume_parent_from_task_graph(parent_task_id, operator_reason)
            .await
    }

    #[cfg(any(test, feature = "test-support"))]
    pub async fn resume_parent_from_task_graph_for_test(
        &self,
        parent_task_id: String,
        operator_reason: String,
    ) -> Result<TaskGraphResumeProjectionSnapshot> {
        self.resume_parent_from_task_graph(parent_task_id, operator_reason)
            .await
    }

    pub async fn record_static_task_graph_edge_for_test(
        &self,
        parent_task_id: String,
        child_task_id: String,
        operator_reason: String,
    ) -> Result<()> {
        TaskGraphService::new(self.task_store)
            .record_static_task_graph_edge_for_test(parent_task_id, child_task_id, operator_reason)
            .await
    }

    pub async fn cancel_child_task_for_test(
        &self,
        child_task_id: String,
        note: String,
    ) -> Result<TaskGraphDiagnosticsSnapshot> {
        self.cancel_child_task_with_local_operator(child_task_id, note, None)
            .await
    }

    pub async fn cancel_child_task_with_local_operator(
        &self,
        child_task_id: String,
        note: String,
        ingress: Option<&TrustedIngressContext>,
    ) -> Result<TaskGraphDiagnosticsSnapshot> {
        let parsed_child_task_id = TaskId(Uuid::parse_str(&child_task_id)?);
        let task_store = self.task_store;
        let incoming_edge = task_store
            .get_task_graph_edge_by_child(&parsed_child_task_id)
            .await?
            .ok_or_else(|| anyhow!("child task graph edge not found: {}", child_task_id))?;
        self.cancel_graph_child(
            &incoming_edge.parent_task_id,
            &parsed_child_task_id,
            note,
            ingress,
        )
        .await?;
        self.inspect_task_graph_diagnostics(incoming_edge.parent_task_id.0.to_string())
            .await
    }

    pub async fn cancel_child_task(
        &self,
        child_task_id: String,
        note: String,
    ) -> Result<TaskGraphDiagnosticsSnapshot> {
        self.cancel_child_task_with_local_operator(child_task_id, note, None)
            .await
    }

    pub async fn cancel_task_graph_for_test(
        &self,
        root_task_id: String,
        note: String,
    ) -> Result<TaskGraphDiagnosticsSnapshot> {
        self.cancel_task_graph_with_local_operator(root_task_id, note, None)
            .await
    }

    pub async fn cancel_task_graph_with_local_operator(
        &self,
        root_task_id: String,
        note: String,
        ingress: Option<&TrustedIngressContext>,
    ) -> Result<TaskGraphDiagnosticsSnapshot> {
        let root_task_id = TaskId(Uuid::parse_str(&root_task_id)?);
        let task_store = self.task_store;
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
            self.cancel_graph_child(
                &root_task_id,
                &child.task_id,
                format!("graph cancel: {note}"),
                ingress,
            )
            .await?;
        }
        self.inspect_task_graph_diagnostics(root_task_id.0.to_string())
            .await
    }

    async fn cancel_graph_child(
        &self,
        parent: &TaskId,
        child: &TaskId,
        note: String,
        ingress: Option<&TrustedIngressContext>,
    ) -> Result<()> {
        if self.task.is_internal_subagent_task(child).await? {
            anyhow::ensure!(
                ingress.is_some_and(TrustedIngressContext::allows_history),
                "subagent.not_found_or_forbidden"
            );
            self.runtime
                .cancel_local_graph_subagent(parent, child)
                .await?;
        } else {
            self.cancel_task(child.0.to_string(), note).await?;
        }
        Ok(())
    }

    pub async fn cancel_task_graph(
        &self,
        root_task_id: String,
        note: String,
    ) -> Result<TaskGraphDiagnosticsSnapshot> {
        self.cancel_task_graph_with_local_operator(root_task_id, note, None)
            .await
    }

    pub async fn reject_delegated_task_plan(
        &self,
        plan_id: String,
        review_reason: String,
    ) -> Result<DelegatedTaskPlanSnapshot> {
        TaskGraphService::new(self.task_store)
            .reject_legacy_delegated_task_plan(plan_id, review_reason)
            .await
    }

    #[cfg(any(test, feature = "test-support"))]
    pub async fn reject_delegated_task_plan_for_test(
        &self,
        plan_id: String,
        review_reason: String,
    ) -> Result<DelegatedTaskPlanSnapshot> {
        self.reject_delegated_task_plan(plan_id, review_reason)
            .await
    }

    pub async fn approve_delegated_task_plan(
        &self,
        plan_id: String,
        review_reason: String,
    ) -> Result<DelegatedTaskPlanSnapshot> {
        TaskGraphService::new(self.task_store)
            .approve_legacy_delegated_task_plan(plan_id, review_reason)
            .await
    }

    #[cfg(any(test, feature = "test-support"))]
    pub async fn approve_delegated_task_plan_for_test(
        &self,
        plan_id: String,
        review_reason: String,
    ) -> Result<DelegatedTaskPlanSnapshot> {
        self.approve_delegated_task_plan(plan_id, review_reason)
            .await
    }

    pub async fn consume_queued_delegated_subtask<F, Fut>(
        &self,
        child_task_id: String,
        executor: F,
    ) -> Result<zen_agent_domain::TaskRecord>
    where
        F: FnOnce(zen_agent_domain::TaskRecord, zen_agent_domain::TaskGraphEdge) -> Fut,
        Fut: std::future::Future<Output = Result<()>>,
    {
        TaskGraphService::new(self.task_store)
            .consume_queued_delegated_subtask(child_task_id, executor)
            .await
    }

    pub async fn consume_next_queued_delegated_subtask<F, Fut>(
        &self,
        executor: F,
    ) -> Result<Option<zen_agent_domain::TaskRecord>>
    where
        F: FnOnce(zen_agent_domain::TaskRecord, zen_agent_domain::TaskGraphEdge) -> Fut,
        Fut: std::future::Future<Output = Result<()>>,
    {
        TaskGraphService::new(self.task_store)
            .consume_next_queued_delegated_subtask(executor)
            .await
    }
}
