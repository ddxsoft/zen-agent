use std::marker::PhantomData;

use anyhow::{anyhow, Result};
use async_trait::async_trait;
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_domain::{TaskGraphPropagationPolicy, TaskId, TaskLifecycleState};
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
    app::composition::RuntimeArchitecture,
    session_runtime::SessionRuntimeAppService,
    task::{
        api::{ApprovalResponseResult, RespondApprovalOptions, SchedulerTickResult},
        graph_service::TaskGraphService,
        snapshot::{
            ApprovalRequestSnapshot, BackgroundJobSnapshot, DelegatedTaskPlanSnapshot,
            RememberedApprovalDecisionSnapshot, StaticTaskGraphSnapshot, TaskDiagnosticsSnapshot,
            TaskEventDeltaSnapshot, TaskGraphDiagnosticsSnapshot,
            TaskGraphResumeProjectionSnapshot, TaskRuntimeSnapshot, ToolCallSnapshot,
        },
    },
};

#[async_trait(?Send)]
pub(crate) trait TaskApprovalResponder {
    async fn respond_approval(
        &self,
        approval_request_id: String,
        decision: String,
        note: String,
    ) -> Result<ApprovalResponseResult>;

    async fn respond_approval_with_options(
        &self,
        approval_request_id: String,
        decision: String,
        note: String,
        options: RespondApprovalOptions,
    ) -> Result<ApprovalResponseResult>;
}

#[async_trait(?Send)]
pub(crate) trait TaskDiagnosticsReader {
    async fn inspect_task(
        &self,
        task_id: String,
        after_sequence_no: i64,
        limit: usize,
    ) -> Result<TaskDiagnosticsSnapshot>;
}

#[derive(Clone, Copy)]
pub struct TaskAppService<'a, S, E, T, TE, TC, AR, BJ, N, P, R, X, M, Y, Z, Q, K, H, I, J, L, G, U>
{
    architecture: &'a RuntimeArchitecture,
    task_store: &'a T,
    approval_responder: &'a dyn TaskApprovalResponder,
    diagnostics_reader: &'a dyn TaskDiagnosticsReader,
    _phantom: PhantomData<(
        S,
        E,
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
    )>,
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
    pub(crate) fn new(
        architecture: &'a RuntimeArchitecture,
        task_store: &'a T,
        approval_responder: &'a dyn TaskApprovalResponder,
        diagnostics_reader: &'a dyn TaskDiagnosticsReader,
    ) -> Self {
        Self {
            architecture,
            task_store,
            approval_responder,
            diagnostics_reader,
            _phantom: PhantomData,
        }
    }

    pub async fn get_task(&self, task_id: String) -> Result<Option<TaskRuntimeSnapshot>> {
        self.architecture.get_task(task_id).await
    }

    pub async fn list_tasks(&self) -> Result<Vec<TaskRuntimeSnapshot>> {
        self.architecture.list_tasks().await
    }

    pub async fn list_session_tasks(&self, session_id: String) -> Result<Vec<TaskRuntimeSnapshot>> {
        self.architecture.list_session_tasks(session_id).await
    }

    pub async fn list_task_events(&self, task_id: String) -> Result<Vec<TaskEventDeltaSnapshot>> {
        self.architecture.list_task_events(task_id).await
    }

    pub async fn list_task_events_after(
        &self,
        task_id: String,
        after_sequence_no: i64,
    ) -> Result<Vec<TaskEventDeltaSnapshot>> {
        self.architecture
            .list_task_events_after(task_id, after_sequence_no)
            .await
    }

    pub async fn inspect_task(
        &self,
        task_id: String,
        after_sequence_no: i64,
        limit: usize,
    ) -> Result<TaskDiagnosticsSnapshot> {
        self.diagnostics_reader
            .inspect_task(task_id, after_sequence_no, limit)
            .await
    }

    pub async fn list_task_tool_calls(&self, task_id: String) -> Result<Vec<ToolCallSnapshot>> {
        self.architecture.list_task_tool_calls(task_id).await
    }

    pub async fn get_background_job(
        &self,
        background_job_id: String,
    ) -> Result<Option<BackgroundJobSnapshot>> {
        self.architecture
            .get_background_job(background_job_id)
            .await
    }

    pub async fn list_task_background_jobs(
        &self,
        task_id: String,
    ) -> Result<Vec<BackgroundJobSnapshot>> {
        self.architecture.list_task_background_jobs(task_id).await
    }

    pub async fn run_due_background_jobs_once(
        &self,
        now: OffsetDateTime,
    ) -> Result<SchedulerTickResult> {
        self.architecture.run_due_background_jobs_once(now).await
    }

    pub async fn get_approval_request(
        &self,
        approval_request_id: String,
    ) -> Result<Option<ApprovalRequestSnapshot>> {
        self.architecture
            .get_approval_request(approval_request_id)
            .await
    }

    pub async fn remember_approval_decision_for_test(
        &self,
        pattern_key: String,
        note: String,
    ) -> Result<()> {
        self.architecture
            .remember_approval_decision_for_test(pattern_key, note)
            .await
    }

    pub async fn list_remembered_approvals(
        &self,
    ) -> Result<Vec<RememberedApprovalDecisionSnapshot>> {
        self.architecture.list_remembered_approvals().await
    }

    pub async fn revoke_remembered_approval(&self, remembered_approval_id: String) -> Result<bool> {
        self.architecture
            .revoke_remembered_approval(remembered_approval_id)
            .await
    }

    pub async fn cancel_task(&self, task_id: String, note: String) -> Result<TaskRuntimeSnapshot> {
        self.architecture.cancel_task(task_id, note).await
    }

    pub async fn respond_approval(
        &self,
        approval_request_id: String,
        decision: String,
        note: String,
    ) -> Result<ApprovalResponseResult> {
        self.approval_responder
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
        self.approval_responder
            .respond_approval_with_options(approval_request_id, decision, note, options)
            .await
    }
}

#[async_trait(?Send)]
impl<S, E, T, TE, TC, AR, BJ, N, P, R, X, M, Y, Z, Q, K, H, I, J, L, G, U> TaskApprovalResponder
    for SessionRuntimeAppService<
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
    >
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
    async fn respond_approval(
        &self,
        approval_request_id: String,
        decision: String,
        note: String,
    ) -> Result<ApprovalResponseResult> {
        SessionRuntimeAppService::respond_approval(self, approval_request_id, decision, note).await
    }

    async fn respond_approval_with_options(
        &self,
        approval_request_id: String,
        decision: String,
        note: String,
        options: RespondApprovalOptions,
    ) -> Result<ApprovalResponseResult> {
        SessionRuntimeAppService::respond_approval_with_options(
            self,
            approval_request_id,
            decision,
            note,
            options,
        )
        .await
    }
}

#[async_trait(?Send)]
impl<S, E, T, TE, TC, AR, BJ, N, P, R, X, M, Y, Z, Q, K, H, I, J, L, G, U> TaskDiagnosticsReader
    for SessionRuntimeAppService<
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
    >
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
    async fn inspect_task(
        &self,
        task_id: String,
        after_sequence_no: i64,
        limit: usize,
    ) -> Result<TaskDiagnosticsSnapshot> {
        SessionRuntimeAppService::inspect_task(self, task_id, after_sequence_no, limit).await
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
        TaskGraphService::new(self.task_store)
            .inspect_static_task_graph(task_id)
            .await
    }

    pub async fn inspect_task_graph_diagnostics(
        &self,
        task_id: String,
    ) -> Result<TaskGraphDiagnosticsSnapshot> {
        TaskGraphService::new(self.task_store)
            .inspect_task_graph_diagnostics(task_id)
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

    pub async fn resume_parent_from_task_graph_for_test(
        &self,
        parent_task_id: String,
        operator_reason: String,
    ) -> Result<TaskGraphResumeProjectionSnapshot> {
        TaskGraphService::new(self.task_store)
            .resume_parent_from_task_graph_for_test(parent_task_id, operator_reason)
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

    pub async fn record_task_graph_edge_with_policy_for_test(
        &self,
        parent_task_id: String,
        child_task_id: String,
        operator_reason: String,
        propagation_policy: TaskGraphPropagationPolicy,
    ) -> Result<()> {
        TaskGraphService::new(self.task_store)
            .record_task_graph_edge_with_policy_for_test(
                parent_task_id,
                child_task_id,
                operator_reason,
                propagation_policy,
            )
            .await
    }

    pub async fn cancel_child_task_for_test(
        &self,
        child_task_id: String,
        note: String,
    ) -> Result<TaskGraphDiagnosticsSnapshot> {
        let parsed_child_task_id = TaskId(Uuid::parse_str(&child_task_id)?);
        let task_store = self.task_store;
        let incoming_edge = task_store
            .get_task_graph_edge_by_child(&parsed_child_task_id)
            .await?
            .ok_or_else(|| anyhow!("child task graph edge not found: {}", child_task_id))?;
        self.architecture.cancel_task(child_task_id, note).await?;
        self.inspect_task_graph_diagnostics(incoming_edge.parent_task_id.0.to_string())
            .await
    }

    pub async fn cancel_task_graph_for_test(
        &self,
        root_task_id: String,
        note: String,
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
            self.architecture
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
        TaskGraphService::new(self.task_store)
            .set_task_lifecycle_for_test(task_id, lifecycle_state)
            .await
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
        TaskGraphService::new(self.task_store)
            .create_delegated_task_plan_for_test(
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

    pub async fn reject_delegated_task_plan_for_test(
        &self,
        plan_id: String,
        review_reason: String,
    ) -> Result<DelegatedTaskPlanSnapshot> {
        TaskGraphService::new(self.task_store)
            .reject_delegated_task_plan_for_test(plan_id, review_reason)
            .await
    }

    pub async fn approve_delegated_task_plan_for_test(
        &self,
        plan_id: String,
        review_reason: String,
    ) -> Result<DelegatedTaskPlanSnapshot> {
        TaskGraphService::new(self.task_store)
            .approve_delegated_task_plan_for_test(plan_id, review_reason)
            .await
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
        TaskAppService::new(
            self.runtime_architecture_ref(),
            self.task_store_ref(),
            self,
            self,
        )
    }
}
