use std::{path::PathBuf, sync::Arc};

use anyhow::anyhow;
use async_trait::async_trait;
use uuid::Uuid;
use zen_agent_domain::{
    HookDryRunMode, HookLifecycleEvent, LlmCompactionBreakerPolicy, LlmCompactionPolicy,
    PersonalBudgetLimit, SessionId, TaskEventRecord, TaskId,
};
use zen_agent_ports::{
    ApprovalRequestStorePort, AutonomyStorePort, BackgroundJobStorePort, BudgetLedgerPort,
    ChannelStorePort, ChatModelPort, ContextProjectionStorePort, CredentialPoolPort,
    ExecutableSourceLifecycleStorePort, ExperienceRecordStorePort, ExtensionCatalogPort,
    ExternalSourceTrustPolicyStorePort, GatewayBindingStorePort, HookLifecycleObserverPort,
    HookLifecycleObservationRequest, HookRegistryPort, LearningIntentStorePort, McpClientPort,
    McpOperatorStorePort,
    MemoryEvidenceStorePort, MemoryStorePort, PolicyEvaluatorPort, ProfileFactStorePort,
    PromptGuardPort, RemoteRegistryCatalogPort, RemoteRegistryEvidenceStorePort,
    RemoteRegistryReviewStorePort, RuntimeEventStorePort, SandboxProfileCatalogPort,
    SessionStorePort, SkillCandidateStorePort, SkillPackageStateStorePort, SkillRegistryStorePort,
    StewardshipStorePort, TaskEventStorePort, TaskStorePort, ToolCallStorePort, ToolExecutorPort,
    ToolOutputCompactorPort, ToolRegistryConflict, ToolRegistryPort, ToolSpecQuery,
};

use crate::{
    app::{
        contracts::{PromptSubmitExecutor, RuntimeEventJournal, RuntimeSideEffects},
        coordinator::RuntimeCoordinator,
        core_types::{
            ApprovalResponseResolution, ApprovalResponseResolutionInput, PromptContextSourceData,
            PromptContextSourceRequest, ProviderCostEstimator, RuntimeTaskTransitionOutcome,
            TaskExecutionState, TaskTransitionRecommendation, ToolTaskTransitionIntent,
        },
        services::{
            autonomy::{AutonomyService, AutonomyServiceDeps},
            channel::{ChannelService, ChannelServiceDeps},
            diagnostics::{DiagnosticsService, DiagnosticsServiceDeps},
            extensions::{ExtensionService, ExtensionServiceDeps},
            learning::{LearningService, LearningServiceDeps},
            memory::{MemoryService, MemoryServiceDeps},
            prompt_context::{PromptContextService, PromptContextServiceDeps},
            prompt_execution::{PromptExecutionEngine, PromptExecutionEngineDeps},
            readiness::{ReadinessService, ReadinessServiceDeps},
            session::{SessionService, SessionServiceDeps},
            stewardship::{StewardshipService, StewardshipServiceDeps},
            task::{TaskService, TaskServiceDeps},
            tool::{ToolService, ToolServiceDeps},
            turn::{TurnService, TurnServiceDeps},
        },
    },
    mcp::operator::McpOperatorConfigCatalogInput,
    session::{
        api::{InterruptSessionResult, ResumeSessionResult, SubmitPromptResult},
        snapshot::{RuntimeEventDeltaSnapshot, SessionRuntimeSnapshot, SessionTranscriptSnapshot},
    },
    task::api::SchedulerTickResult,
    task::diagnostics::build_task_diagnostics_snapshot,
    task::service::TaskAppRuntimePort,
    task::snapshot::{
        ApprovalRequestSnapshot, BackgroundJobSnapshot, RememberedApprovalDecisionSnapshot,
        TaskDiagnosticsSnapshot, TaskEventDeltaSnapshot, TaskRuntimeSnapshot, ToolCallSnapshot,
    },
};
use zen_agent_domain::{SessionRecord, TaskRecord};

#[derive(Clone, Default)]
pub(crate) struct RuntimeOptions {
    pub credential_pool: Option<Arc<dyn CredentialPoolPort>>,
    pub mcp_client: Option<Arc<dyn McpClientPort>>,
    pub mcp_operator_store: Option<Arc<dyn McpOperatorStorePort>>,
    pub mcp_operator_config_catalog: McpOperatorConfigCatalogInput,
    pub executable_source_lifecycle_store: Option<Arc<dyn ExecutableSourceLifecycleStorePort>>,
    pub external_source_trust_policy_store: Option<Arc<dyn ExternalSourceTrustPolicyStorePort>>,
    pub hook_registry: Option<Arc<dyn HookRegistryPort>>,
    pub hook_lifecycle_observer: Option<Arc<dyn HookLifecycleObserverPort>>,
    pub remote_registry_catalog: Option<Arc<dyn RemoteRegistryCatalogPort>>,
    pub remote_registry_evidence_store: Option<Arc<dyn RemoteRegistryEvidenceStorePort>>,
    pub remote_registry_review_store: Option<Arc<dyn RemoteRegistryReviewStorePort>>,
    pub provider_cost_estimator: Option<ProviderCostEstimator>,
    pub llm_compaction_policy: LlmCompactionPolicy,
    pub llm_compaction_breaker_policy: LlmCompactionBreakerPolicy,
}

impl std::fmt::Debug for RuntimeOptions {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("RuntimeOptions")
            .field("snapshot", &self.snapshot())
            .finish()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuntimeOptionsSnapshot {
    pub credential_pool_configured: bool,
    pub mcp_client_configured: bool,
    pub mcp_operator_store_configured: bool,
    pub hook_registry_configured: bool,
    pub remote_registry_catalog_configured: bool,
    pub llm_compaction_enabled: bool,
}

impl RuntimeOptions {
    pub(crate) fn snapshot(&self) -> RuntimeOptionsSnapshot {
        RuntimeOptionsSnapshot {
            credential_pool_configured: self.credential_pool.is_some(),
            mcp_client_configured: self.mcp_client.is_some(),
            mcp_operator_store_configured: self.mcp_operator_store.is_some(),
            hook_registry_configured: self.hook_registry.is_some(),
            remote_registry_catalog_configured: self.remote_registry_catalog.is_some(),
            llm_compaction_enabled: self.llm_compaction_policy.enabled,
        }
    }
}

#[derive(Clone)]
pub(crate) struct RuntimeDependencyHandles {
    pub sessions: Arc<dyn SessionStorePort>,
    pub runtime_events: Arc<dyn RuntimeEventStorePort>,
    pub tasks: Arc<dyn TaskStorePort>,
    pub task_events: Arc<dyn TaskEventStorePort>,
    pub tool_calls: Arc<dyn ToolCallStorePort>,
    pub approvals: Arc<dyn ApprovalRequestStorePort>,
    pub background_jobs: Arc<dyn BackgroundJobStorePort>,
    pub memories: Arc<dyn MemoryStorePort>,
    pub memory_evidence: Arc<dyn MemoryEvidenceStorePort>,
    pub context_projections: Arc<dyn ContextProjectionStorePort>,
    pub tool_registry: Arc<dyn ToolRegistryPort>,
    pub tool_executor: Arc<dyn ToolExecutorPort>,
    pub prompt_guard: Arc<dyn PromptGuardPort>,
    pub tool_output_compactor: Arc<dyn ToolOutputCompactorPort>,
    pub chat_model: Arc<dyn ChatModelPort>,
    pub policy: Arc<dyn PolicyEvaluatorPort>,
    pub budget: Arc<dyn BudgetLedgerPort>,
    pub sandbox_profiles: Arc<dyn SandboxProfileCatalogPort>,
    pub extensions: Arc<dyn ExtensionCatalogPort>,
    pub experiences: Arc<dyn ExperienceRecordStorePort + Send + Sync>,
    pub learning_intents: Arc<dyn LearningIntentStorePort + Send + Sync>,
    pub profiles: Arc<dyn ProfileFactStorePort>,
    pub skill_candidates: Arc<dyn SkillCandidateStorePort>,
    pub skill_registry: Arc<dyn SkillRegistryStorePort>,
    pub skill_package_state: Arc<dyn SkillPackageStateStorePort>,
    pub gateway_bindings: Arc<dyn GatewayBindingStorePort>,
    pub channels: Arc<dyn ChannelStorePort>,
    pub stewardship: Arc<dyn StewardshipStorePort>,
    pub autonomy: Arc<dyn AutonomyStorePort>,
}

#[derive(Clone)]
pub(crate) struct RuntimeServices {
    pub session: Arc<SessionService>,
    pub turn: Arc<TurnService>,
    pub task: Arc<TaskService>,
    pub tool: Arc<ToolService>,
    pub prompt_execution: Arc<PromptExecutionEngine>,
    pub memory: Arc<MemoryService>,
    pub prompt_context: Arc<PromptContextService>,
    pub learning: Arc<LearningService>,
    pub channel: Arc<ChannelService>,
    pub stewardship: Arc<StewardshipService>,
    pub autonomy: Arc<AutonomyService>,
    pub extensions: Arc<ExtensionService>,
    pub readiness: Arc<ReadinessService>,
    pub diagnostics: Arc<DiagnosticsService>,
}

#[derive(Clone)]
struct RuntimeSideEffectBridgeDeps {
    hook_lifecycle_observer: Option<Arc<dyn HookLifecycleObserverPort>>,
}

#[derive(Clone)]
struct RuntimeSideEffectBridge {
    deps: RuntimeSideEffectBridgeDeps,
}

impl RuntimeSideEffectBridge {
    fn new(deps: RuntimeSideEffectBridgeDeps) -> Self {
        Self { deps }
    }

    async fn observe_hook_lifecycle_best_effort(&self, event: HookLifecycleEvent) {
        if let Some(observer) = self.deps.hook_lifecycle_observer.as_ref() {
            let _ = observer
                .observe_lifecycle_event(HookLifecycleObservationRequest {
                    lifecycle_event: event,
                    dry_run_mode: HookDryRunMode::InspectOnly,
                })
                .await;
        }
    }

}

#[async_trait]
impl RuntimeSideEffects for RuntimeSideEffectBridge {
    async fn on_user_prompt_submitted(&self) {
        self.observe_hook_lifecycle_best_effort(HookLifecycleEvent::UserPromptSubmitted)
            .await;
    }

    async fn on_compaction_checkpoint(&self) {
        self.observe_hook_lifecycle_best_effort(HookLifecycleEvent::CompactionCheckpoint)
            .await;
    }

    async fn on_pre_tool_use(&self) {
        self.observe_hook_lifecycle_best_effort(HookLifecycleEvent::PreToolUse)
            .await;
    }

    async fn on_post_tool_use(&self) {
        self.observe_hook_lifecycle_best_effort(HookLifecycleEvent::PostToolUse)
            .await;
    }

    async fn on_assistant_turn_completed(&self) {
        self.observe_hook_lifecycle_best_effort(HookLifecycleEvent::AssistantTurnCompleted)
            .await;
    }

    async fn on_prompt_completed(&self) {}
}

impl RuntimeServices {
    pub(crate) fn build(
        handles: &RuntimeDependencyHandles,
        options: &RuntimeOptions,
        workspace_root: PathBuf,
        session_tool_budget_limit: PersonalBudgetLimit,
    ) -> Self {
        let memory = Arc::new(MemoryService::new(MemoryServiceDeps {
            memories: handles.memories.clone(),
            evidence: handles.memory_evidence.clone(),
        }));
        let prompt_context = Arc::new(PromptContextService::new(PromptContextServiceDeps {
            memories: handles.memories.clone(),
            evidence: handles.memory_evidence.clone(),
            profiles: handles.profiles.clone(),
            skill_registry: handles.skill_registry.clone(),
        }));
        let learning = Arc::new(LearningService::new(LearningServiceDeps {
            experiences: handles.experiences.clone(),
            learning_intents: handles.learning_intents.clone(),
            profiles: handles.profiles.clone(),
            skill_candidates: handles.skill_candidates.clone(),
            skill_registry: handles.skill_registry.clone(),
        }));
        let channel = Arc::new(ChannelService::new(ChannelServiceDeps {
            gateway_bindings: handles.gateway_bindings.clone(),
            channels: handles.channels.clone(),
        }));
        let stewardship = Arc::new(StewardshipService::new(StewardshipServiceDeps {
            stewardship: handles.stewardship.clone(),
        }));
        let autonomy = Arc::new(AutonomyService::new(AutonomyServiceDeps {
            autonomy: handles.autonomy.clone(),
        }));
        let extensions = Arc::new(ExtensionService::new(ExtensionServiceDeps {
            catalog: handles.extensions.clone(),
            package_state: handles.skill_package_state.clone(),
            mcp_client: options.mcp_client.clone(),
            mcp_operator_store: options.mcp_operator_store.clone(),
            remote_registry_catalog: options.remote_registry_catalog.clone(),
            remote_registry_evidence: options.remote_registry_evidence_store.clone(),
            remote_registry_review: options.remote_registry_review_store.clone(),
        }));
        let readiness = Arc::new(ReadinessService::new(ReadinessServiceDeps {
            options: options.clone(),
            workspace_root: workspace_root.clone(),
            session_tool_budget_limit: session_tool_budget_limit.clone(),
        }));
        let diagnostics = Arc::new(DiagnosticsService::new(DiagnosticsServiceDeps));
        let session = Arc::new(SessionService::new(SessionServiceDeps {
            sessions: handles.sessions.clone(),
            runtime_events: handles.runtime_events.clone(),
            context_projections: handles.context_projections.clone(),
            tasks: handles.tasks.clone(),
            approvals: handles.approvals.clone(),
            background_jobs: handles.background_jobs.clone(),
        }));
        let task = Arc::new(TaskService::new(TaskServiceDeps {
            tasks: handles.tasks.clone(),
            task_events: handles.task_events.clone(),
            approvals: handles.approvals.clone(),
            background_jobs: handles.background_jobs.clone(),
            journal: session.clone(),
            workspace_root: workspace_root.clone(),
            local_approval_profile_id: "local".to_owned(),
        }));
        let side_effects = Arc::new(RuntimeSideEffectBridge::new(RuntimeSideEffectBridgeDeps {
            hook_lifecycle_observer: options.hook_lifecycle_observer.clone(),
        }));
        let tool = Arc::new(ToolService::new(ToolServiceDeps {
            registry: handles.tool_registry.clone(),
            executor: handles.tool_executor.clone(),
            tool_calls: handles.tool_calls.clone(),
            policy: handles.policy.clone(),
            sandbox_profiles: handles.sandbox_profiles.clone(),
            budget: handles.budget.clone(),
            output_compactor: handles.tool_output_compactor.clone(),
            workspace_root,
            local_approval_profile_id: "local".to_owned(),
            session_tool_budget_limit,
            model_supports_tools: handles.chat_model.supports_tools(),
            journal: session.clone(),
            approvals: task.clone(),
            side_effects: Some(side_effects.clone()),
        }));
        let turn = Arc::new(TurnService::new(TurnServiceDeps {
            chat_model: handles.chat_model.clone(),
            prompt_guard: handles.prompt_guard.clone(),
            context_projections: handles.context_projections.clone(),
            runtime_events: handles.runtime_events.clone(),
            context_sources: Some(prompt_context.clone()),
            provider_cost_estimator: options.provider_cost_estimator.clone(),
            llm_compaction_policy: options.llm_compaction_policy.clone(),
            llm_compaction_breaker_policy: options.llm_compaction_breaker_policy.clone(),
            side_effects: Some(side_effects.clone()),
        }));
        let prompt_execution = Arc::new(PromptExecutionEngine::new(PromptExecutionEngineDeps));

        Self {
            session,
            turn,
            task,
            tool,
            prompt_execution,
            memory,
            prompt_context,
            learning,
            channel,
            stewardship,
            autonomy,
            extensions,
            readiness,
            diagnostics,
        }
    }

    pub(crate) fn service_names(&self) -> Vec<&'static str> {
        let _ = (
            self.prompt_execution.dependency_count(),
            self.extensions.dependency_count(),
            self.readiness.dependency_count(),
            self.diagnostics.dependency_count(),
        );
        vec![
            self.session.service_name(),
            self.turn.service_name(),
            self.task.service_name(),
            self.tool.service_name(),
            self.prompt_execution.service_name(),
            self.memory.service_name(),
            self.prompt_context.service_name(),
            self.learning.service_name(),
            self.channel.service_name(),
            self.stewardship.service_name(),
            self.autonomy.service_name(),
            self.extensions.service_name(),
            self.readiness.service_name(),
            self.diagnostics.service_name(),
        ]
    }

    pub(crate) fn dependency_counts(&self) -> Vec<(String, usize)> {
        vec![
            ("session".to_owned(), self.session.dependency_count()),
            ("turn".to_owned(), self.turn.dependency_count()),
            ("task".to_owned(), self.task.dependency_count()),
            ("tool".to_owned(), self.tool.dependency_count()),
            (
                "prompt_execution".to_owned(),
                self.prompt_execution.dependency_count(),
            ),
            ("memory".to_owned(), self.memory.dependency_count()),
            (
                "prompt_context".to_owned(),
                self.prompt_context.dependency_count(),
            ),
            ("learning".to_owned(), self.learning.dependency_count()),
            ("channel".to_owned(), self.channel.dependency_count()),
            (
                "stewardship".to_owned(),
                self.stewardship.dependency_count(),
            ),
            ("autonomy".to_owned(), self.autonomy.dependency_count()),
        ]
    }
}

impl std::fmt::Debug for RuntimeServices {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("RuntimeServices")
            .field("service_names", &self.service_names())
            .finish()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuntimeArchitectureSnapshot {
    pub service_count: usize,
    pub service_names: Vec<String>,
    pub dependency_counts: Vec<(String, usize)>,
    pub dependency_identity: String,
    pub topology_identity: String,
    pub coordinator_initialized: bool,
    pub business_command_count: usize,
}

#[derive(Clone)]
pub(crate) struct RuntimeArchitecture {
    composition_id: Uuid,
    topology_id: Uuid,
    handles: RuntimeDependencyHandles,
    services: Arc<RuntimeServices>,
    coordinator: RuntimeCoordinator,
    options: RuntimeOptions,
    workspace_root: PathBuf,
    session_tool_budget_limit: PersonalBudgetLimit,
}

impl RuntimeArchitecture {
    pub(crate) fn new(
        handles: RuntimeDependencyHandles,
        options: RuntimeOptions,
        workspace_root: PathBuf,
        session_tool_budget_limit: PersonalBudgetLimit,
    ) -> Self {
        let services = Arc::new(RuntimeServices::build(
            &handles,
            &options,
            workspace_root.clone(),
            session_tool_budget_limit.clone(),
        ));
        let coordinator = RuntimeCoordinator::new(services.clone());
        Self {
            composition_id: Uuid::new_v4(),
            topology_id: Uuid::new_v4(),
            handles,
            services,
            coordinator,
            options,
            workspace_root,
            session_tool_budget_limit,
        }
    }

    pub(crate) fn options(&self) -> &RuntimeOptions {
        let _ = &self.options.llm_compaction_breaker_policy;
        &self.options
    }

    pub(crate) fn service_names(&self) -> Vec<&'static str> {
        self.coordinator.service_names()
    }

    pub(crate) async fn start_session(&self) -> anyhow::Result<SessionRuntimeSnapshot> {
        self.coordinator.start_session().await
    }

    pub(crate) async fn create_session_record(&self) -> anyhow::Result<SessionRecord> {
        self.services.session.create_record().await
    }

    pub(crate) async fn get_session_record(
        &self,
        session_id: &SessionId,
    ) -> anyhow::Result<Option<SessionRecord>> {
        self.services.session.get_record(session_id).await
    }

    pub(crate) async fn get_session(
        &self,
        session_id: String,
    ) -> anyhow::Result<Option<SessionRuntimeSnapshot>> {
        self.services.session.get_session(session_id).await
    }

    pub(crate) async fn interrupt_session(
        &self,
        session_id: String,
    ) -> anyhow::Result<InterruptSessionResult> {
        self.coordinator.interrupt_session(session_id).await
    }

    pub(crate) async fn resume_session(
        &self,
        session_id: String,
    ) -> anyhow::Result<ResumeSessionResult> {
        self.coordinator.resume_session(session_id).await
    }

    pub(crate) async fn submit_prompt(
        &self,
        executor: &dyn PromptSubmitExecutor,
        session_id: String,
        prompt_text: String,
    ) -> anyhow::Result<SubmitPromptResult> {
        self.coordinator
            .submit_prompt(executor, session_id, prompt_text)
            .await
    }

    pub(crate) async fn submit_prompt_with_skills(
        &self,
        executor: &dyn PromptSubmitExecutor,
        session_id: String,
        prompt_text: String,
        skill_names: Vec<String>,
    ) -> anyhow::Result<SubmitPromptResult> {
        self.coordinator
            .submit_prompt_with_skills(executor, session_id, prompt_text, skill_names)
            .await
    }

    pub(crate) async fn get_session_transcript(
        &self,
        session_id: String,
    ) -> anyhow::Result<SessionTranscriptSnapshot> {
        self.coordinator.get_session_transcript(session_id).await
    }

    pub(crate) async fn list_runtime_events_after(
        &self,
        session_id: String,
        after_sequence_no: i64,
    ) -> anyhow::Result<Vec<RuntimeEventDeltaSnapshot>> {
        self.coordinator
            .list_runtime_events_after(session_id, after_sequence_no)
            .await
    }

    pub(crate) async fn list_runtime_events_after_bounded(
        &self,
        session_id: String,
        after_sequence_no: i64,
        limit: usize,
    ) -> anyhow::Result<Vec<RuntimeEventDeltaSnapshot>> {
        self.coordinator
            .list_runtime_events_after_bounded(session_id, after_sequence_no, limit)
            .await
    }

    pub(crate) async fn get_task(
        &self,
        task_id: String,
    ) -> anyhow::Result<Option<TaskRuntimeSnapshot>> {
        self.services.task.get_task(task_id).await
    }

    pub(crate) async fn get_task_record(
        &self,
        task_id: &TaskId,
    ) -> anyhow::Result<Option<TaskRecord>> {
        self.services.task.get_task_record(task_id).await
    }

    pub(crate) async fn list_tasks(&self) -> anyhow::Result<Vec<TaskRuntimeSnapshot>> {
        self.services.task.list_tasks().await
    }

    pub(crate) async fn list_session_tasks(
        &self,
        session_id: String,
    ) -> anyhow::Result<Vec<TaskRuntimeSnapshot>> {
        self.services.task.list_session_tasks(session_id).await
    }

    pub(crate) async fn list_task_events(
        &self,
        task_id: String,
    ) -> anyhow::Result<Vec<TaskEventDeltaSnapshot>> {
        self.services.task.list_task_events(task_id).await
    }

    pub(crate) async fn list_task_event_records(
        &self,
        task_id: &TaskId,
    ) -> anyhow::Result<Vec<TaskEventRecord>> {
        self.services.task.list_task_event_records(task_id).await
    }

    pub(crate) async fn list_task_events_after(
        &self,
        task_id: String,
        after_sequence_no: i64,
    ) -> anyhow::Result<Vec<TaskEventDeltaSnapshot>> {
        self.services
            .task
            .list_task_events_after(task_id, after_sequence_no)
            .await
    }

    pub(crate) async fn inspect_task(
        &self,
        task_id: String,
        after_sequence_no: i64,
        limit: usize,
    ) -> anyhow::Result<TaskDiagnosticsSnapshot> {
        let task = self
            .get_task(task_id.clone())
            .await?
            .ok_or_else(|| anyhow!("task not found"))?;
        let session_id = SessionId(Uuid::parse_str(&task.session_id)?);
        let latest_approval = match task.latest_approval_request_id.clone() {
            Some(approval_id) => self.get_approval_request(approval_id).await?,
            None => None,
        };
        let background_jobs = self.list_task_background_jobs(task_id.clone()).await?;
        let tool_calls = self.list_task_tool_calls(task_id.clone()).await?;
        let task_events = self
            .list_task_events_after(task_id, after_sequence_no)
            .await?
            .into_iter()
            .take(limit)
            .collect();
        let session_runtime_events =
            RuntimeEventJournal::list(&*self.services.session, &session_id).await?;

        Ok(build_task_diagnostics_snapshot(
            task,
            latest_approval,
            background_jobs,
            tool_calls,
            task_events,
            &session_runtime_events,
        ))
    }

    pub(crate) async fn transition_task_record(
        &self,
        task: TaskRecord,
        next: zen_agent_domain::TaskLifecycleState,
        reason: &str,
    ) -> anyhow::Result<TaskRecord> {
        self.services
            .task
            .transition_record(task, next, reason)
            .await
    }

    pub(crate) async fn apply_recommended_task_transition(
        &self,
        session_id: &zen_agent_domain::SessionId,
        task: TaskRecord,
        recommendation: TaskTransitionRecommendation,
        next_sequence_no: i64,
    ) -> anyhow::Result<RuntimeTaskTransitionOutcome> {
        crate::app::contracts::TaskCommands::apply_runtime_transition(
            &*self.services.task,
            session_id,
            task,
            recommendation.next,
            recommendation.reason,
            next_sequence_no,
        )
        .await
    }

    pub(crate) async fn apply_tool_transition_intent(
        &self,
        intent: ToolTaskTransitionIntent,
    ) -> anyhow::Result<TaskExecutionState> {
        let task = match intent {
            ToolTaskTransitionIntent::MarkToolRequested {
                session_id,
                task,
                next_sequence_no,
            } => {
                crate::app::contracts::TaskCommands::mark_tool_requested_with_runtime_event(
                    &*self.services.task,
                    &session_id,
                    task,
                    next_sequence_no,
                )
                .await?
                .task
            }
            ToolTaskTransitionIntent::MarkToolRequestedWithoutRuntimeEvent { task } => {
                crate::app::contracts::TaskCommands::mark_tool_requested(
                    &*self.services.task,
                    task,
                )
                .await?
                .task
            }
            ToolTaskTransitionIntent::MarkToolFailed {
                session_id,
                task,
                reason,
                next_sequence_no,
            } => crate::app::contracts::TaskCommands::mark_tool_failed(
                &*self.services.task,
                &session_id,
                task,
                reason,
                next_sequence_no,
            )
            .await?
            .task,
            ToolTaskTransitionIntent::MarkTaskFailed { task, reason } => {
                crate::app::contracts::TaskCommands::mark_task_failed(
                    &*self.services.task,
                    task,
                    reason,
                )
                .await?
                .task
            }
        };
        Ok(TaskExecutionState { task })
    }

    pub(crate) async fn create_prompt_task(
        &self,
        session: &SessionRecord,
        prompt_text: String,
    ) -> anyhow::Result<TaskRecord> {
        Ok(crate::app::contracts::TaskCommands::create_prompt_task(
            &*self.services.task,
            session,
            prompt_text,
        )
        .await?
        .task)
    }

    pub(crate) async fn get_approval_request(
        &self,
        approval_request_id: String,
    ) -> anyhow::Result<Option<ApprovalRequestSnapshot>> {
        self.services
            .task
            .get_approval_request(approval_request_id)
            .await
    }

    pub(crate) async fn remember_approval_decision_for_test(
        &self,
        pattern_key: String,
        note: String,
    ) -> anyhow::Result<()> {
        self.services
            .task
            .remember_approval_decision_for_test(pattern_key, note)
            .await
    }

    pub(crate) async fn list_remembered_approvals(
        &self,
    ) -> anyhow::Result<Vec<RememberedApprovalDecisionSnapshot>> {
        self.services.task.list_remembered_approvals().await
    }

    pub(crate) async fn revoke_remembered_approval(
        &self,
        remembered_approval_id: String,
    ) -> anyhow::Result<bool> {
        self.services
            .task
            .revoke_remembered_approval(remembered_approval_id)
            .await
    }

    pub(crate) async fn get_background_job(
        &self,
        background_job_id: String,
    ) -> anyhow::Result<Option<BackgroundJobSnapshot>> {
        self.services
            .task
            .get_background_job(background_job_id)
            .await
    }

    pub(crate) async fn list_task_background_jobs(
        &self,
        task_id: String,
    ) -> anyhow::Result<Vec<BackgroundJobSnapshot>> {
        self.services.task.list_task_background_jobs(task_id).await
    }

    pub(crate) async fn run_due_background_jobs_once(
        &self,
        now: time::OffsetDateTime,
    ) -> anyhow::Result<SchedulerTickResult> {
        self.services.task.run_due_background_jobs_once(now).await
    }

    pub(crate) async fn cancel_task(
        &self,
        task_id: String,
        note: String,
    ) -> anyhow::Result<TaskRuntimeSnapshot> {
        self.services.task.cancel_task(task_id, note).await
    }

    pub(crate) async fn resolve_approval_response(
        &self,
        input: crate::app::core_types::ApprovalResponseResolutionInput,
    ) -> anyhow::Result<crate::app::core_types::ApprovalResponseResolution> {
        self.services.task.resolve_approval_response(input).await
    }

    pub(crate) async fn complete_resolved_approval_without_tool_continuation(
        &self,
        resolution: crate::app::core_types::ApprovalResponseResolution,
    ) -> anyhow::Result<TaskRecord> {
        self.services
            .task
            .complete_resolved_approval_without_tool_continuation(resolution)
            .await
    }

    pub(crate) async fn prepare_approved_tool_continuation(
        &self,
        resolution: crate::app::core_types::ApprovalResponseResolution,
    ) -> anyhow::Result<crate::app::core_types::ApprovedToolContinuationPreparation> {
        self.services
            .task
            .prepare_approved_tool_continuation(resolution)
            .await
    }

    pub(crate) async fn register_background_prompt(
        &self,
        session: SessionRecord,
        planned_task: TaskRecord,
        job_type: String,
        payload_json: String,
        sequence_start: i64,
    ) -> anyhow::Result<SubmitPromptResult> {
        self.services
            .task
            .register_background_prompt(
                session,
                planned_task,
                job_type,
                payload_json,
                sequence_start,
            )
            .await
    }

    pub(crate) async fn list_registered_tools(
        &self,
        query: ToolSpecQuery,
    ) -> anyhow::Result<Vec<zen_agent_domain::ToolSpec>> {
        self.services.tool.list_registered_tools(query).await
    }

    pub(crate) async fn list_visible_tools_for_model(
        &self,
    ) -> anyhow::Result<Vec<zen_agent_domain::ToolSpec>> {
        self.services.tool.list_visible_tools_for_model().await
    }

    pub(crate) async fn resolve_visible_tools_for_prompt_mode(
        &self,
        prompt_mode: crate::app::core_types::PromptExecutionMode,
    ) -> anyhow::Result<crate::task::workflow::visible_tools::VisibleToolResolution> {
        self.services.tool.resolve_visible_tools(prompt_mode).await
    }

    #[allow(dead_code)]
    pub(crate) async fn load_prompt_context(
        &self,
        input: PromptContextSourceRequest,
    ) -> anyhow::Result<PromptContextSourceData> {
        self.services.turn.load_prompt_context(input).await
    }

    pub(crate) async fn list_tool_registry_conflicts(
        &self,
    ) -> anyhow::Result<Vec<ToolRegistryConflict>> {
        self.services.tool.list_registry_conflicts().await
    }

    pub(crate) async fn list_task_tool_calls(
        &self,
        task_id: String,
    ) -> anyhow::Result<Vec<ToolCallSnapshot>> {
        self.services.tool.list_task_tool_calls(task_id).await
    }

    pub(crate) async fn execute_tool_runtime_call(
        &self,
        input: crate::app::core_types::ExecuteToolCallInput,
    ) -> anyhow::Result<crate::app::core_types::ToolCallExecutionOutcome> {
        crate::app::contracts::ToolRuntime::execute(&*self.services.tool, input).await
    }

    pub(crate) async fn execute_prepared_submit_for_session(
        &self,
        executor: &dyn crate::app::contracts::PromptSubmitExecutor,
        input: crate::app::core_types::PreparedSubmitForSessionInput,
    ) -> anyhow::Result<SubmitPromptResult> {
        self.services
            .prompt_execution
            .execute_prepared_submit_for_session(executor, input)
            .await
    }

    pub(crate) async fn execute_approved_tool_runtime_call(
        &self,
        input: crate::app::core_types::ApprovedToolContinuationInput,
    ) -> anyhow::Result<crate::app::core_types::RegisteredToolExecutionResult> {
        crate::app::contracts::ToolRuntime::execute_approved(&*self.services.tool, input).await
    }

    pub(crate) async fn execute_tool_call(
        &self,
        executor: &dyn crate::app::contracts::PromptSubmitExecutor,
        input: crate::app::core_types::ExecuteToolCallInput,
    ) -> anyhow::Result<crate::app::core_types::RegisteredToolCallAppOutcome> {
        self.services
            .prompt_execution
            .execute_tool_call(executor, input)
            .await
    }

    pub(crate) async fn execute_approved_tool_call(
        &self,
        executor: &dyn crate::app::contracts::PromptSubmitExecutor,
        input: crate::app::core_types::ApprovedToolContinuationInput,
    ) -> anyhow::Result<crate::app::core_types::RegisteredToolExecutionOutcome> {
        self.services
            .prompt_execution
            .execute_approved_tool_call(executor, input)
            .await
    }

    pub(crate) async fn apply_recommended_tool_transition(
        &self,
        executor: &dyn crate::app::contracts::PromptSubmitExecutor,
        session_id: &zen_agent_domain::SessionId,
        outcome: &mut crate::app::core_types::RegisteredToolExecutionOutcome,
    ) -> anyhow::Result<()> {
        self.services
            .prompt_execution
            .apply_recommended_tool_transition(executor, session_id, outcome)
            .await
    }

    pub(crate) fn snapshot(&self) -> RuntimeArchitectureSnapshot {
        RuntimeArchitectureSnapshot {
            service_count: self.services.service_names().len(),
            service_names: self
                .services
                .service_names()
                .into_iter()
                .map(str::to_owned)
                .collect(),
            dependency_counts: self.services.dependency_counts(),
            dependency_identity: self.composition_id.to_string(),
            topology_identity: self.topology_id.to_string(),
            coordinator_initialized: true,
            business_command_count: self.coordinator.business_command_count(),
        }
    }

    pub(crate) fn rebuild_with_options(&mut self, options: RuntimeOptions) {
        let services = Arc::new(RuntimeServices::build(
            &self.handles,
            &options,
            self.workspace_root.clone(),
            self.session_tool_budget_limit.clone(),
        ));
        self.coordinator = RuntimeCoordinator::new(services.clone());
        self.services = services;
        self.options = options;
        self.topology_id = Uuid::new_v4();
    }

    pub(crate) fn update_options(&mut self, update: impl FnOnce(&mut RuntimeOptions)) {
        let mut options = self.options.clone();
        update(&mut options);
        self.rebuild_with_options(options);
    }
}

impl std::fmt::Debug for RuntimeArchitecture {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("RuntimeArchitecture")
            .field("snapshot", &self.snapshot())
            .finish()
    }
}

#[async_trait(?Send)]
impl TaskAppRuntimePort for RuntimeArchitecture {
    async fn get_task(&self, task_id: String) -> anyhow::Result<Option<TaskRuntimeSnapshot>> {
        RuntimeArchitecture::get_task(self, task_id).await
    }

    async fn list_tasks(&self) -> anyhow::Result<Vec<TaskRuntimeSnapshot>> {
        RuntimeArchitecture::list_tasks(self).await
    }

    async fn list_session_tasks(
        &self,
        session_id: String,
    ) -> anyhow::Result<Vec<TaskRuntimeSnapshot>> {
        RuntimeArchitecture::list_session_tasks(self, session_id).await
    }

    async fn list_task_events(
        &self,
        task_id: String,
    ) -> anyhow::Result<Vec<TaskEventDeltaSnapshot>> {
        RuntimeArchitecture::list_task_events(self, task_id).await
    }

    async fn list_task_events_after(
        &self,
        task_id: String,
        after_sequence_no: i64,
    ) -> anyhow::Result<Vec<TaskEventDeltaSnapshot>> {
        RuntimeArchitecture::list_task_events_after(self, task_id, after_sequence_no).await
    }

    async fn inspect_task(
        &self,
        task_id: String,
        after_sequence_no: i64,
        limit: usize,
    ) -> anyhow::Result<TaskDiagnosticsSnapshot> {
        RuntimeArchitecture::inspect_task(self, task_id, after_sequence_no, limit).await
    }

    async fn list_task_tool_calls(
        &self,
        task_id: String,
    ) -> anyhow::Result<Vec<ToolCallSnapshot>> {
        RuntimeArchitecture::list_task_tool_calls(self, task_id).await
    }

    async fn get_background_job(
        &self,
        background_job_id: String,
    ) -> anyhow::Result<Option<BackgroundJobSnapshot>> {
        RuntimeArchitecture::get_background_job(self, background_job_id).await
    }

    async fn list_task_background_jobs(
        &self,
        task_id: String,
    ) -> anyhow::Result<Vec<BackgroundJobSnapshot>> {
        RuntimeArchitecture::list_task_background_jobs(self, task_id).await
    }

    async fn run_due_background_jobs_once(
        &self,
        now: time::OffsetDateTime,
    ) -> anyhow::Result<SchedulerTickResult> {
        RuntimeArchitecture::run_due_background_jobs_once(self, now).await
    }

    async fn get_approval_request(
        &self,
        approval_request_id: String,
    ) -> anyhow::Result<Option<ApprovalRequestSnapshot>> {
        RuntimeArchitecture::get_approval_request(self, approval_request_id).await
    }

    async fn remember_approval_decision_for_test(
        &self,
        pattern_key: String,
        note: String,
    ) -> anyhow::Result<()> {
        RuntimeArchitecture::remember_approval_decision_for_test(self, pattern_key, note).await
    }

    async fn list_remembered_approvals(
        &self,
    ) -> anyhow::Result<Vec<RememberedApprovalDecisionSnapshot>> {
        RuntimeArchitecture::list_remembered_approvals(self).await
    }

    async fn revoke_remembered_approval(
        &self,
        remembered_approval_id: String,
    ) -> anyhow::Result<bool> {
        RuntimeArchitecture::revoke_remembered_approval(self, remembered_approval_id).await
    }

    async fn cancel_task(
        &self,
        task_id: String,
        note: String,
    ) -> anyhow::Result<TaskRuntimeSnapshot> {
        RuntimeArchitecture::cancel_task(self, task_id, note).await
    }

    async fn resolve_approval_response(
        &self,
        input: ApprovalResponseResolutionInput,
    ) -> anyhow::Result<ApprovalResponseResolution> {
        RuntimeArchitecture::resolve_approval_response(self, input).await
    }

    async fn complete_resolved_approval_without_tool_continuation(
        &self,
        resolution: ApprovalResponseResolution,
    ) -> anyhow::Result<TaskRecord> {
        RuntimeArchitecture::complete_resolved_approval_without_tool_continuation(self, resolution)
            .await
    }
}
