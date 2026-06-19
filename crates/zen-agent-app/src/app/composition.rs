use std::{path::PathBuf, sync::Arc};

use anyhow::anyhow;
use async_trait::async_trait;
use uuid::Uuid;
use zen_agent_core::ContextCompressionPolicy;
use zen_agent_domain::{
    ApprovalRequestId, ApprovalRequestRecord, ApprovalRequestState, ApprovalSafetyContext,
    AssistantTurnCompletedPayload, ChatCompletionRequest, ChatCompletionResult,
    CompactionCheckpointRecord, CompressionLayer, ExecutableSourceLifecycleEvidence,
    ExecutableSourceLifecycleSnapshot, ExperienceRecord, FeishuChannelConfig, FollowUpTask,
    GoalMemoryLinkKind, HookDryRunMode, HookLifecycleEvent, LlmCompactionBreakerPolicy,
    LlmCompactionPolicy, McpServerCheckEvidence, McpServerOperatorSnapshot,
    MemoryEvidenceRetrievalScope, MemoryEvidenceSourceKind, MemoryFailureCategory, MemoryRecord,
    MemoryRuntimeState, ModelMessage, ModelToolCall, NormalizedProviderError, PersonalBudgetLimit,
    ProfileFact, ProviderErrorClassifiedPayload, ProviderUsageRecordedPayload,
    ReactiveRetryAttemptRecordedPayload, RuntimeEventId, RuntimeEventKind, RuntimeEventRecord,
    ScheduleIntent, ScheduledAutomationRun, ScheduledAutomationRunKind,
    ScheduledAutomationRunState, SessionId, SessionLifecycleState, SkillContextAttachedPayload,
    SkillContextBlock, SkillVersionId, StewardshipGoal, StewardshipGoalId, TaskEventRecord, TaskId,
    TaskLifecycleState, ToolCallCompletedPayload, ToolCallRecord, ToolOutputCompactionEvidence,
    ToolOutputCompactionRule, ToolOutputContextProjectionRecord, WatchTrigger,
};
use zen_agent_ports::{
    ApprovalRequestStorePort, AutonomyStorePort, BackgroundJobStorePort, BudgetLedgerPort,
    ChannelStorePort, ChatModelCapabilityMetadata, ChatModelPort, ChatModelStream,
    ContextProjectionStorePort, CredentialPoolPort, ExecutableSourceLifecycleStorePort,
    ExperienceRecordStorePort, ExtensionCatalogPort, ExternalSourceTrustPolicyStorePort,
    FeishuCallbackVerifierPort, FeishuOutboundTransportPort, GatewayBindingStorePort,
    HookLifecycleObservationRequest, HookLifecycleObserverPort, HookRegistryPort,
    LearningIntentStorePort, McpClientPort, McpOperatorStorePort, MemoryEvidenceStorePort,
    MemoryStorePort, PolicyEvaluatorPort, ProfileFactStorePort, PromptGuardPort,
    PromptGuardRequest, RemoteRegistryCatalogPort, RemoteRegistryEvidenceStorePort,
    RemoteRegistryReviewStorePort, RuntimeEventStorePort, SandboxProfileCatalogPort,
    SessionStorePort, SkillCandidateStorePort, SkillPackageStateStorePort, SkillRegistryStorePort,
    StewardshipStorePort, TaskEventStorePort, TaskStorePort, ToolCallStorePort, ToolExecutorPort,
    ToolOutputCompactionRequest, ToolOutputCompactorPort, ToolRegistryConflict, ToolRegistryPort,
    ToolSpecQuery,
};

use crate::{
    app::{
        contracts::{
            AggregatedDiagnosticsReader, PromptSubmitExecutor, ReadinessSessionReader,
            ReadinessSessionResolution, ReadinessSkillReader, RuntimeEventJournal,
            RuntimeSideEffects, SessionDiagnosticsReader,
        },
        coordinator::RuntimeCoordinator,
        core_types::{
            ApprovalResponseResolution, ApprovalResponseResolutionInput,
            ApprovedToolContinuationInput, ExecuteToolCallInput, PreparedBackgroundPromptSubmit,
            PreparedInlinePromptSubmit, PreparedModelCallStart, PreparedModelCompletionAttempt,
            PreparedModelCompletionAttemptResult, PreparedModelCompletionContinuation,
            PreparedModelPromptContext, PreparedModelPromptSubmit, PreparedPromptGuardInput,
            PreparedPromptGuardOutcome, PreparedSubmitEvidenceInput, PreparedSubmitEvidenceOutcome,
            PreparedSubmitForSessionInput, PreparedSubmitPromptContextInput,
            PreparedSubmitPromptContextOutcome, PreparedSubmitSessionInput,
            PreparedSubmitSessionOutcome, PreparedSubmitSkillContextInput,
            PreparedSubmitUserPromptInput, PromptContextSourceData, PromptContextSourceRequest,
            PromptExecutionMode, ProviderCostEstimate, ProviderCostEstimateRequest,
            ProviderCostEstimator, RegisteredToolCallAppOutcome, RegisteredToolExecutionOutcome,
            RegisteredToolExecutionResult, RuntimeTaskTransitionOutcome, TaskExecutionState,
            TaskTransitionInput, TaskTransitionRecommendation, ToolCallExecutionOutcome,
            ToolExecutionAppOutcome, ToolTaskTransitionIntent,
        },
        services::{
            approved_tool_continuation::{
                ApprovedToolContinuationRuntimePort, ApprovedToolContinuationTaskOutcome,
                ApprovedToolMemoryContext, ApprovedToolModelLoopReplay, ApprovedToolProfileContext,
            },
            autonomy::{AutonomyService, AutonomyServiceDeps},
            channel::{
                ChannelIngressPromptSubmit, ChannelIngressWorkflowStep, ChannelService,
                ChannelServiceDeps, ChannelTransportPollWorkflow,
                FeishuCallbackIngressWorkflowStep,
            },
            diagnostics::{DiagnosticsService, DiagnosticsServiceDeps},
            extensions::{ExtensionService, ExtensionServiceDeps},
            learning::{LearningService, LearningServiceDeps},
            memory::{MemoryService, MemoryServiceDeps},
            model_assistant_completion::{
                FinalAssistantCompletionInput, ModelAssistantCompletionRuntimePort,
                ModelAssistantCompletionService,
            },
            model_call_start::{
                ModelCallStartInput, ModelCallStartRuntimePort, ModelCallStartService,
            },
            model_chat_request::{
                ModelChatRequestInput, ModelChatRequestRuntimePort, ModelChatRequestService,
            },
            model_completion_retry::{
                ModelCompletionRetryInput, ModelCompletionRetryRuntimePort,
                ModelCompletionRetryService,
            },
            model_loop_context::{
                ModelLoopContextRuntimePort, ModelLoopContextService, ModelLoopContextSignalInput,
            },
            model_loop_control::{
                ModelLoopControlRuntimePort, ModelLoopControlService, ModelLoopExhaustedInput,
            },
            model_tool_call::{
                LegacyModelToolCallsOutcome, ModelToolCallOutcomeService, ModelToolCallRuntimePort,
                ModelToolCallsOutcomeInput,
            },
            model_turn_loop::{
                ModelTurnLoopInitialCompletion, ModelTurnLoopInput, ModelTurnLoopRuntimePort,
                ModelTurnLoopService,
            },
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
    autonomy::{
        api::{AutonomyDecisionRequest, GrantDelegationScopeRequest},
        snapshot::{
            AutonomyAuditEventSnapshot, AutonomyDecisionSnapshot, AutonomyLevelSnapshot,
            DelegationScopeSnapshot,
        },
    },
    channel::{
        api::ChannelIngressResult,
        service::{ChannelIngressPromptSubmitRunner, ChannelRuntimeBoundary},
        snapshot::{
            ChannelBindingDecisionSnapshot, ChannelDeliveryAttemptSnapshot,
            ChannelDeliveryTickResult, ChannelIdentityBindingSnapshot,
            ChannelIngressDiagnosticSnapshot, ChannelPromptEvidenceSnapshot, ChannelSnapshot,
            ChannelThreadBindingSnapshot, ChannelTransportTestSnapshot,
            FeishuTransportCheckSnapshot, QueuedChannelDeliverySnapshot,
        },
    },
    extensions::snapshot::{
        ExtensionsCatalogSnapshot, RemoteCatalogEntryOperatorSnapshot,
        RemoteRegistryInstallReviewSnapshot, RemoteRegistryRefreshSnapshot,
        RemoteRegistrySourceOperatorSnapshot, RemoteRegistryStagedProposalSnapshot,
        SkillPackageExplanationSnapshot, SkillPackageFileViewSnapshot, SkillPackageInspectSnapshot,
        SkillPackageReadinessSnapshot, SkillPackageStateSnapshot, SkillPackageSummarySnapshot,
    },
    extensions::{
        lifecycle::ExecutableSourceRollbackEvidenceRequest, service::ExtensionsRuntimeBoundary,
    },
    learning::workflow::{
        experience::{
            build_experience_record_from_terminal_task, extract_learning_intents_from_terminal_task,
        },
        profile_projection::derive_profile_fact_update,
        skill_candidate::{derive_skill_candidate_dedupe_key, derive_skill_candidate_update},
    },
    mcp::{
        diagnostics::McpRuntimeDiagnosticsInput, operator::McpOperatorConfigCatalogInput,
        resource_read::ReadMcpResourceRequest, snapshot::McpResourceReadSnapshot,
    },
    memory::snapshot::{MemoryEvidenceSnapshot, MemorySnapshot},
    readiness::snapshot::{ReadinessCheckSnapshot, ReadinessRequest, ReadinessSnapshot},
    session::{
        api::{InterruptSessionResult, ResumeSessionResult, SubmitPromptResult},
        service::SessionAppRuntimeBoundary,
        snapshot::{RuntimeEventDeltaSnapshot, SessionRuntimeSnapshot, SessionTranscriptSnapshot},
        workflow::{
            compression::{prepare_reactive_retry_compaction, PreparedReactiveRetryCompaction},
            llm_compaction_integration::{
                apply_llm_compaction_summary, ApplyLlmCompactionInput, StubLlmCompactionSummarizer,
            },
            prompt_execution::PromptExecutionWorkflow,
            replay::{load_or_rebuild_session_prompt_context, SessionPromptContext},
            skill_attachment::{
                build_skill_runtime_environment_from_tools,
                resolve_skill_attachments_with_environment, SkillAttachmentPolicySource,
                SkillAttachmentResolution,
            },
            submit_prompt::{PromptAssemblyTrace, PromptPressureInput},
        },
    },
    stewardship::service::StewardshipRuntimeBoundary,
    stewardship::snapshot::{
        AggregatedDiagnosticsSnapshot, FollowUpTaskSnapshot, GoalMemoryLinkSnapshot,
        ScheduleIntentSnapshot, ScheduleRunPreviewSnapshot, StewardshipGoalSnapshot,
        WatchTriggerSnapshot,
    },
    stewardship::workflow::schedules::build_scheduled_automation_run,
    task::api::SchedulerTickResult,
    task::diagnostics::build_task_diagnostics_snapshot,
    task::service::TaskAppRuntimePort,
    task::snapshot::{
        ApprovalRequestSnapshot, BackgroundJobSnapshot, RememberedApprovalDecisionSnapshot,
        TaskDiagnosticsSnapshot, TaskEventDeltaSnapshot, TaskRuntimeSnapshot, ToolCallSnapshot,
        ToolDiagnosticsSnapshot,
    },
    task::workflow::tool_calls::{latest_tool_outcome_projection, ParsedToolPrompt},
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

#[derive(Clone)]
struct RuntimeReadinessSessionReader {
    session: Arc<SessionService>,
}

#[async_trait]
impl ReadinessSessionReader for RuntimeReadinessSessionReader {
    async fn resolve_readiness_session(
        &self,
        session_id: Option<&str>,
    ) -> anyhow::Result<ReadinessSessionResolution> {
        let session = match session_id {
            Some(raw_session_id) => {
                let session_id = SessionId(Uuid::parse_str(raw_session_id)?);
                self.session.get_record(&session_id).await?
            }
            None => None,
        };
        let session_found = session_id.map(|_| session.is_some());
        let workspace_id = session
            .as_ref()
            .map(|session| session.workspace_id.clone())
            .unwrap_or_else(|| crate::build_bootstrap_workspace().0);

        Ok(ReadinessSessionResolution {
            session,
            workspace_id,
            session_found,
        })
    }
}

#[derive(Clone)]
struct RuntimeReadinessSkillReader {
    extensions: Arc<ExtensionService>,
    tool: Arc<ToolService>,
    skill_attachment_policy_source: SkillAttachmentPolicySource,
}

#[async_trait]
impl ReadinessSkillReader for RuntimeReadinessSkillReader {
    async fn inspect_skill_readiness_with_resolution(
        &self,
        workspace_id: &str,
        skill_names: &[String],
    ) -> anyhow::Result<(ReadinessCheckSnapshot, SkillAttachmentResolution)> {
        let visible_tools = self.tool.list_visible_tools_for_model().await?;
        self.extensions
            .inspect_skill_readiness_with_resolution(
                workspace_id,
                skill_names,
                visible_tools,
                self.skill_attachment_policy_source.snapshot(),
            )
            .await
    }
}

impl RuntimeServices {
    pub(crate) fn build(
        handles: &RuntimeDependencyHandles,
        options: &RuntimeOptions,
        skill_attachment_policy_source: SkillAttachmentPolicySource,
        workspace_root: PathBuf,
        session_tool_budget_limit: PersonalBudgetLimit,
    ) -> Self {
        let session = Arc::new(SessionService::new(SessionServiceDeps {
            sessions: handles.sessions.clone(),
            runtime_events: handles.runtime_events.clone(),
            context_projections: handles.context_projections.clone(),
            tasks: handles.tasks.clone(),
            approvals: handles.approvals.clone(),
            background_jobs: handles.background_jobs.clone(),
        }));
        let prompt_context = Arc::new(PromptContextService::new(PromptContextServiceDeps {
            memories: handles.memories.clone(),
            evidence: handles.memory_evidence.clone(),
            profiles: handles.profiles.clone(),
            skill_registry: handles.skill_registry.clone(),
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
        let channel = Arc::new(ChannelService::new(ChannelServiceDeps {
            gateway_bindings: handles.gateway_bindings.clone(),
            channels: handles.channels.clone(),
            sessions: session.clone(),
            tasks: task.clone(),
        }));
        let autonomy = Arc::new(AutonomyService::new(AutonomyServiceDeps {
            autonomy: handles.autonomy.clone(),
            policy: handles.policy.clone(),
        }));
        let stewardship = Arc::new(StewardshipService::new(StewardshipServiceDeps {
            stewardship: handles.stewardship.clone(),
            sessions: session.clone(),
            channels: channel.clone(),
            autonomy: autonomy.clone(),
            prompt_guard: handles.prompt_guard.clone(),
        }));
        let memory = Arc::new(MemoryService::new(MemoryServiceDeps {
            memories: handles.memories.clone(),
            evidence: handles.memory_evidence.clone(),
            sessions: session.clone(),
            goals: stewardship.clone(),
            goal_links: stewardship.clone(),
            journal: session.clone(),
            background_jobs: handles.background_jobs.clone(),
        }));
        let extensions = Arc::new(ExtensionService::new(ExtensionServiceDeps {
            catalog: handles.extensions.clone(),
            package_state: handles.skill_package_state.clone(),
            skill_registry: handles.skill_registry.clone(),
            tools: handles.tool_registry.clone(),
            workspace_root: workspace_root.clone(),
            mcp_client: options.mcp_client.clone(),
            mcp_operator_store: options.mcp_operator_store.clone(),
            mcp_operator_config_catalog: options.mcp_operator_config_catalog.clone(),
            external_source_trust_policy: options.external_source_trust_policy_store.clone(),
            remote_registry_catalog: options.remote_registry_catalog.clone(),
            remote_registry_evidence: options.remote_registry_evidence_store.clone(),
            remote_registry_review: options.remote_registry_review_store.clone(),
            executable_source_lifecycle: options.executable_source_lifecycle_store.clone(),
        }));
        let learning = Arc::new(LearningService::new(LearningServiceDeps {
            experiences: handles.experiences.clone(),
            learning_intents: handles.learning_intents.clone(),
            profiles: handles.profiles.clone(),
            skill_candidates: handles.skill_candidates.clone(),
            skill_registry: handles.skill_registry.clone(),
            tasks: task.clone(),
            memory_evidence: memory.clone(),
            goal_links: stewardship.clone(),
            extension_catalog: handles.extensions.clone(),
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
            workspace_root: workspace_root.clone(),
            local_approval_profile_id: "local".to_owned(),
            session_tool_budget_limit: session_tool_budget_limit.clone(),
            model_supports_tools: handles.chat_model.supports_tools(),
            journal: session.clone(),
            approvals: task.clone(),
            diagnostics_evidence: extensions.clone(),
            side_effects: Some(side_effects.clone()),
        }));
        let turn = Arc::new(TurnService::new(TurnServiceDeps {
            chat_model: handles.chat_model.clone(),
            prompt_guard: handles.prompt_guard.clone(),
            context_projections: handles.context_projections.clone(),
            runtime_events: handles.runtime_events.clone(),
            memories: handles.memories.clone(),
            memory_evidence: handles.memory_evidence.clone(),
            profiles: handles.profiles.clone(),
            extension_catalog: handles.extensions.clone(),
            stewardship: handles.stewardship.clone(),
            context_sources: Some(prompt_context.clone()),
            provider_cost_estimator: options.provider_cost_estimator.clone(),
            llm_compaction_policy: options.llm_compaction_policy.clone(),
            llm_compaction_breaker_policy: options.llm_compaction_breaker_policy.clone(),
            side_effects: Some(side_effects.clone()),
        }));
        let prompt_execution = Arc::new(PromptExecutionEngine::new(PromptExecutionEngineDeps));
        let readiness_skill_reader = Arc::new(RuntimeReadinessSkillReader {
            extensions: extensions.clone(),
            tool: tool.clone(),
            skill_attachment_policy_source,
        });
        let readiness_session_reader = Arc::new(RuntimeReadinessSessionReader {
            session: session.clone(),
        });
        let readiness = Arc::new(ReadinessService::new(ReadinessServiceDeps {
            session_reader: readiness_session_reader,
            provider_reader: turn.clone(),
            tool_reader: tool.clone(),
            extension_reader: extensions.clone(),
            skill_reader: readiness_skill_reader.clone(),
            learning_reader: learning.clone(),
            prompt_context_reader: turn.clone(),
            options: options.clone(),
            workspace_root: workspace_root.clone(),
            session_tool_budget_limit: session_tool_budget_limit.clone(),
        }));
        let diagnostics = Arc::new(DiagnosticsService::new(DiagnosticsServiceDeps {
            session_reader: session.clone(),
            task_reader: task.clone(),
            tool_reader: tool.clone(),
            memory_reader: memory.clone(),
            learning_reader: learning.clone(),
            channel_reader: channel.clone(),
            extension_reader: extensions.clone(),
            prompt_context_reader: turn.clone(),
            stewardship_reader: stewardship.clone(),
            autonomy_reader: autonomy.clone(),
        }));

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
    skill_attachment_policy_source: SkillAttachmentPolicySource,
    workspace_root: PathBuf,
    session_tool_budget_limit: PersonalBudgetLimit,
}

#[allow(dead_code)]
impl RuntimeArchitecture {
    pub(crate) fn new(
        handles: RuntimeDependencyHandles,
        options: RuntimeOptions,
        skill_attachment_policy_source: SkillAttachmentPolicySource,
        workspace_root: PathBuf,
        session_tool_budget_limit: PersonalBudgetLimit,
    ) -> Self {
        let services = Arc::new(RuntimeServices::build(
            &handles,
            &options,
            skill_attachment_policy_source.clone(),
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
            skill_attachment_policy_source,
            workspace_root,
            session_tool_budget_limit,
        }
    }

    pub(crate) fn options(&self) -> &RuntimeOptions {
        let _ = &self.options.llm_compaction_breaker_policy;
        &self.options
    }

    pub(crate) fn memory_service(&self) -> &MemoryService {
        self.services.memory.as_ref()
    }

    pub(crate) fn learning_service(&self) -> &LearningService {
        self.services.learning.as_ref()
    }

    pub(crate) fn autonomy_service(&self) -> &AutonomyService {
        self.services.autonomy.as_ref()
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

    pub(crate) async fn submit_prompt_and_capture_messages<F, M>(
        &self,
        submit: F,
        chat_model: &M,
    ) -> anyhow::Result<Vec<zen_agent_domain::ModelMessage>>
    where
        F: std::future::Future<Output = anyhow::Result<SubmitPromptResult>>,
        M: crate::memory::workflow::retrieval::CapturedMessagesPort + ?Sized,
    {
        self.services
            .session
            .submit_prompt_and_capture_messages(submit, chat_model)
            .await
    }

    pub(crate) fn captured_messages_for_test<M>(
        &self,
        chat_model: &M,
    ) -> Vec<zen_agent_domain::ModelMessage>
    where
        M: crate::memory::workflow::retrieval::CapturedMessagesPort + ?Sized,
    {
        self.services.session.captured_messages_for_test(chat_model)
    }

    pub(crate) fn captured_requests_for_test<M>(
        &self,
        chat_model: &M,
    ) -> Vec<zen_agent_domain::ChatCompletionRequest>
    where
        M: crate::memory::workflow::retrieval::CapturedMessagesPort + ?Sized,
    {
        self.services.session.captured_requests_for_test(chat_model)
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

    pub(crate) async fn ensure_builtin_channel_seeds(
        &self,
    ) -> anyhow::Result<Vec<ChannelSnapshot>> {
        self.services.channel.ensure_builtin_channel_seeds().await
    }

    pub(crate) async fn list_channels(&self) -> anyhow::Result<Vec<ChannelSnapshot>> {
        self.services.channel.list_channels().await
    }

    pub(crate) async fn enable_channel_by_adapter_id(
        &self,
        adapter_id: &str,
    ) -> anyhow::Result<ChannelSnapshot> {
        self.services
            .channel
            .enable_channel_by_adapter_id(adapter_id)
            .await
    }

    pub(crate) async fn disable_channel_by_adapter_id(
        &self,
        adapter_id: &str,
    ) -> anyhow::Result<ChannelSnapshot> {
        self.services
            .channel
            .disable_channel_by_adapter_id(adapter_id)
            .await
    }

    pub(crate) async fn test_channel_transport(
        &self,
        adapter_id: &str,
    ) -> anyhow::Result<ChannelTransportTestSnapshot> {
        self.services
            .channel
            .test_channel_transport(adapter_id)
            .await
    }

    pub(crate) async fn submit_channel_ingress(
        &self,
        request: crate::channel::api::ChannelIngressRequest,
    ) -> anyhow::Result<ChannelIngressWorkflowStep> {
        self.services.channel.submit_channel_ingress(request).await
    }

    pub(crate) async fn poll_channel_transport(
        &self,
        adapter_id: &str,
        cursor: Option<String>,
        limit: usize,
    ) -> anyhow::Result<ChannelTransportPollWorkflow> {
        self.services
            .channel
            .poll_channel_transport(adapter_id, cursor, limit)
            .await
    }

    pub(crate) async fn submit_feishu_callback_ingress<V>(
        &self,
        request: crate::channel::api::FeishuCallbackIngressRequest,
        verifier: &V,
    ) -> anyhow::Result<FeishuCallbackIngressWorkflowStep>
    where
        V: FeishuCallbackVerifierPort + ?Sized,
    {
        self.services
            .channel
            .submit_feishu_callback_ingress(request, verifier)
            .await
    }

    pub(crate) async fn upsert_feishu_channel_config(
        &self,
        config: FeishuChannelConfig,
    ) -> anyhow::Result<FeishuChannelConfig> {
        self.services
            .channel
            .upsert_feishu_channel_config(config)
            .await
    }

    pub(crate) async fn run_feishu_transport_check<F>(
        &self,
        request: crate::channel::api::FeishuTransportCheckRequest,
        transport: &F,
    ) -> anyhow::Result<FeishuTransportCheckSnapshot>
    where
        F: FeishuOutboundTransportPort + ?Sized,
    {
        self.services
            .channel
            .run_feishu_transport_check(request, transport)
            .await
    }

    pub(crate) async fn list_channel_identity_bindings(
        &self,
        adapter_id: Option<&str>,
    ) -> anyhow::Result<Vec<ChannelIdentityBindingSnapshot>> {
        self.services
            .channel
            .list_channel_identity_bindings(adapter_id)
            .await
    }

    pub(crate) async fn reject_channel_binding(
        &self,
        request: crate::channel::api::ChannelBindingReviewRequest,
    ) -> anyhow::Result<ChannelBindingDecisionSnapshot> {
        self.services.channel.reject_channel_binding(request).await
    }

    pub(crate) async fn approve_channel_binding(
        &self,
        request: crate::channel::api::ChannelBindingReviewRequest,
    ) -> anyhow::Result<ChannelBindingDecisionSnapshot> {
        self.services.channel.approve_channel_binding(request).await
    }

    pub(crate) async fn reset_channel_identity_binding(
        &self,
        binding_id: &str,
        reason: String,
        operator_id: String,
    ) -> anyhow::Result<Option<ChannelIdentityBindingSnapshot>> {
        self.services
            .channel
            .reset_channel_identity_binding(binding_id, reason, operator_id)
            .await
    }

    pub(crate) async fn reset_channel_thread_binding(
        &self,
        binding_id: &str,
        reason: String,
        operator_id: String,
    ) -> anyhow::Result<Option<ChannelThreadBindingSnapshot>> {
        self.services
            .channel
            .reset_channel_thread_binding(binding_id, reason, operator_id)
            .await
    }

    pub(crate) async fn get_readiness(
        &self,
        request: ReadinessRequest,
    ) -> anyhow::Result<ReadinessSnapshot> {
        self.services.readiness.get_readiness(request).await
    }

    pub(crate) async fn inspect_session_diagnostics(
        &self,
        session_id: &str,
    ) -> anyhow::Result<crate::session::snapshot::SessionDiagnosticsSnapshot> {
        self.services
            .diagnostics
            .inspect_session_diagnostics(session_id)
            .await
    }

    pub(crate) async fn inspect_session(
        &self,
        session_id: &str,
        after_sequence_no: i64,
        limit: usize,
    ) -> anyhow::Result<crate::session::snapshot::SessionDiagnosticsSnapshot> {
        self.services
            .diagnostics
            .inspect_session(session_id, after_sequence_no, limit)
            .await
    }

    pub(crate) async fn inspect_aggregated_diagnostics<R>(
        &self,
        reader: &R,
        request: crate::stewardship::api::AggregatedDiagnosticsRequest,
    ) -> anyhow::Result<crate::stewardship::snapshot::AggregatedDiagnosticsSnapshot>
    where
        R: AggregatedDiagnosticsReader + SessionDiagnosticsReader + ?Sized,
    {
        self.services
            .diagnostics
            .inspect_aggregated_diagnostics(reader, request)
            .await
    }

    pub(crate) async fn read_session_diagnostics_base(
        &self,
        session_id: &str,
        after_sequence_no: i64,
        limit: usize,
    ) -> anyhow::Result<crate::app::contracts::SessionDiagnosticsBaseInput> {
        self.services
            .diagnostics
            .read_session_diagnostics_base(session_id, after_sequence_no, limit)
            .await
    }

    pub(crate) async fn read_session_task_diagnostics(
        &self,
        latest_task_id: Option<&str>,
        latest_approval_request_id: Option<&str>,
        latest_background_job_id: Option<&str>,
    ) -> anyhow::Result<crate::app::contracts::SessionTaskDiagnosticsInput> {
        self.services
            .diagnostics
            .read_session_task_diagnostics(
                latest_task_id,
                latest_approval_request_id,
                latest_background_job_id,
            )
            .await
    }

    pub(crate) async fn read_session_budget_usage(
        &self,
        session_id: &str,
    ) -> anyhow::Result<crate::session::snapshot::BudgetUsageAppSnapshot> {
        self.services
            .diagnostics
            .read_session_budget_usage(session_id)
            .await
    }

    pub(crate) async fn inspect_memory_evidence_diagnostics(
        &self,
        workspace_id: String,
        scope: MemoryEvidenceRetrievalScope,
        goal_id: Option<String>,
        session_id: Option<SessionId>,
    ) -> anyhow::Result<crate::app::contracts::MemoryEvidenceDiagnosticsProjection> {
        self.services
            .diagnostics
            .inspect_memory_evidence_diagnostics(workspace_id, scope, goal_id, session_id)
            .await
    }

    pub(crate) async fn inspect_session_memory_prompt_diagnostics(
        &self,
        session: &SessionRecord,
        active_goal_id: Option<StewardshipGoalId>,
        limit: usize,
    ) -> anyhow::Result<crate::app::contracts::SessionMemoryPromptDiagnosticsInput> {
        self.services
            .diagnostics
            .inspect_session_memory_prompt_diagnostics(session, active_goal_id, limit)
            .await
    }

    pub(crate) async fn inspect_session_memory_source_ordering(
        &self,
        session_id: &SessionId,
    ) -> anyhow::Result<crate::app::contracts::SessionMemorySourceOrderingDiagnosticsInput> {
        self.services
            .diagnostics
            .inspect_session_memory_source_ordering(session_id)
            .await
    }

    pub(crate) async fn inspect_session_learning_diagnostics(
        &self,
        session_id: &SessionId,
        workspace_id: &str,
        limit: usize,
    ) -> anyhow::Result<crate::app::contracts::SessionLearningDiagnosticsInput> {
        self.services
            .diagnostics
            .inspect_session_learning_diagnostics(session_id, workspace_id, limit)
            .await
    }

    pub(crate) async fn inspect_session_channel_diagnostics(
        &self,
        session_id: &SessionId,
    ) -> anyhow::Result<crate::app::contracts::SessionChannelDiagnosticsInput> {
        self.services
            .diagnostics
            .inspect_session_channel_diagnostics(session_id)
            .await
    }

    pub(crate) async fn inspect_session_active_skill_diagnostics(
        &self,
    ) -> anyhow::Result<crate::app::contracts::SessionActiveSkillDiagnosticsInput> {
        self.services
            .diagnostics
            .inspect_session_active_skill_diagnostics()
            .await
    }

    pub(crate) async fn inspect_session_projection_diagnostics(
        &self,
        session_id: &SessionId,
        latest_runtime_sequence_no: Option<i64>,
        events: &[RuntimeEventRecord],
    ) -> anyhow::Result<crate::app::contracts::SessionProjectionDiagnosticsInput> {
        self.services
            .diagnostics
            .inspect_session_projection_diagnostics(session_id, latest_runtime_sequence_no, events)
            .await
    }

    pub(crate) fn inspect_session_runtime_event_diagnostics(
        &self,
        events: &[RuntimeEventRecord],
    ) -> crate::app::contracts::SessionRuntimeEventDiagnosticsInput {
        self.services
            .diagnostics
            .inspect_session_runtime_event_diagnostics(events)
    }

    pub(crate) fn inspect_session_provider_tool_diagnostics(
        &self,
        events: &[RuntimeEventRecord],
        recovery_projection_state: Option<&str>,
        memory_recall_state: Option<&str>,
        memory_write_state: Option<&str>,
    ) -> crate::app::contracts::SessionProviderToolDiagnosticsInput {
        self.services
            .diagnostics
            .inspect_session_provider_tool_diagnostics(
                events,
                recovery_projection_state,
                memory_recall_state,
                memory_write_state,
            )
    }

    pub(crate) fn inspect_session_skill_context_event_diagnostics(
        &self,
        events: &[RuntimeEventRecord],
        active_skill_version_count: u32,
    ) -> crate::app::contracts::SessionSkillContextEventDiagnosticsInput {
        self.services
            .diagnostics
            .inspect_session_skill_context_event_diagnostics(events, active_skill_version_count)
    }

    pub(crate) async fn inspect_tool_compaction_diagnostics(
        &self,
        events: &[RuntimeEventRecord],
    ) -> anyhow::Result<crate::app::contracts::ToolCompactionDiagnostics> {
        self.services
            .diagnostics
            .inspect_tool_compaction_diagnostics(events)
            .await
    }

    pub(crate) async fn rebind_channel_thread(
        &self,
        binding_id: &str,
        session_id: &str,
        workspace_id: String,
        reason: String,
        operator_id: String,
    ) -> anyhow::Result<Option<ChannelThreadBindingSnapshot>> {
        self.services
            .channel
            .rebind_channel_thread(binding_id, session_id, workspace_id, reason, operator_id)
            .await
    }

    pub(crate) async fn list_channel_thread_bindings(
        &self,
        adapter_id: Option<&str>,
    ) -> anyhow::Result<Vec<ChannelThreadBindingSnapshot>> {
        self.services
            .channel
            .list_channel_thread_bindings(adapter_id)
            .await
    }

    pub(crate) async fn list_channel_binding_decisions(
        &self,
        adapter_id: Option<&str>,
        limit: usize,
    ) -> anyhow::Result<Vec<ChannelBindingDecisionSnapshot>> {
        self.services
            .channel
            .list_channel_binding_decisions(adapter_id, limit)
            .await
    }

    pub(crate) async fn list_channel_ingress_diagnostics(
        &self,
        adapter_id: Option<&str>,
        limit: usize,
    ) -> anyhow::Result<Vec<ChannelIngressDiagnosticSnapshot>> {
        self.services
            .channel
            .list_channel_ingress_diagnostics(adapter_id, limit)
            .await
    }

    pub(crate) async fn queue_channel_assistant_response(
        &self,
        session_id: &str,
        body_text: String,
    ) -> anyhow::Result<QueuedChannelDeliverySnapshot> {
        self.services
            .channel
            .queue_channel_assistant_response(session_id, body_text)
            .await
    }

    pub(crate) async fn list_channel_delivery_attempts(
        &self,
        limit: usize,
    ) -> anyhow::Result<Vec<ChannelDeliveryAttemptSnapshot>> {
        self.services
            .channel
            .list_channel_delivery_attempts(limit)
            .await
    }

    pub(crate) async fn tick_channel_delivery(
        &self,
        limit: usize,
    ) -> anyhow::Result<ChannelDeliveryTickResult> {
        self.services.channel.tick_channel_delivery(limit).await
    }

    pub(crate) async fn tick_channel_transport_delivery(
        &self,
        adapter_id: &str,
        limit: usize,
    ) -> anyhow::Result<ChannelDeliveryTickResult> {
        self.services
            .channel
            .tick_channel_transport_delivery(adapter_id, limit)
            .await
    }

    pub(crate) async fn tick_feishu_delivery<F>(
        &self,
        adapter_id: &str,
        limit: usize,
        transport: &F,
    ) -> anyhow::Result<ChannelDeliveryTickResult>
    where
        F: FeishuOutboundTransportPort + ?Sized,
    {
        self.services
            .channel
            .tick_feishu_delivery(adapter_id, limit, transport)
            .await
    }

    pub(crate) async fn create_stewardship_goal(
        &self,
        request: crate::stewardship::api::CreateStewardshipGoalRequest,
    ) -> anyhow::Result<StewardshipGoalSnapshot> {
        self.services
            .stewardship
            .create_stewardship_goal(request)
            .await
    }

    pub(crate) async fn list_stewardship_goals(
        &self,
        state: Option<String>,
        limit: usize,
    ) -> anyhow::Result<Vec<StewardshipGoalSnapshot>> {
        self.services
            .stewardship
            .list_stewardship_goals(state, limit)
            .await
    }

    pub(crate) async fn get_stewardship_goal(
        &self,
        goal_id: &str,
    ) -> anyhow::Result<Option<StewardshipGoalSnapshot>> {
        self.services
            .stewardship
            .get_stewardship_goal(goal_id)
            .await
    }

    pub(crate) async fn list_goal_memory_links(
        &self,
        goal_id: &str,
        limit: usize,
    ) -> anyhow::Result<Vec<GoalMemoryLinkSnapshot>> {
        self.services
            .stewardship
            .list_goal_memory_links(goal_id, limit)
            .await
    }

    pub(crate) async fn close_stewardship_goal(
        &self,
        goal_id: &str,
        reason: String,
    ) -> anyhow::Result<Option<StewardshipGoalSnapshot>> {
        self.services
            .stewardship
            .close_stewardship_goal(goal_id, reason)
            .await
    }

    pub(crate) async fn create_follow_up(
        &self,
        request: crate::stewardship::api::CreateFollowUpRequest,
    ) -> anyhow::Result<FollowUpTaskSnapshot> {
        self.services.stewardship.create_follow_up(request).await
    }

    pub(crate) async fn list_follow_ups_for_goal(
        &self,
        goal_id: &str,
        limit: usize,
    ) -> anyhow::Result<Vec<FollowUpTaskSnapshot>> {
        self.services
            .stewardship
            .list_follow_ups_for_goal(goal_id, limit)
            .await
    }

    pub(crate) async fn get_follow_up(
        &self,
        follow_up_task_id: &str,
    ) -> anyhow::Result<Option<FollowUpTaskSnapshot>> {
        self.services
            .stewardship
            .get_follow_up(follow_up_task_id)
            .await
    }

    pub(crate) async fn cancel_follow_up(
        &self,
        follow_up_task_id: &str,
        reason: String,
    ) -> anyhow::Result<FollowUpTaskSnapshot> {
        self.services
            .stewardship
            .cancel_follow_up(follow_up_task_id, reason)
            .await
    }

    pub(crate) async fn explain_follow_up(
        &self,
        follow_up_task_id: &str,
    ) -> anyhow::Result<String> {
        self.services
            .stewardship
            .explain_follow_up(follow_up_task_id)
            .await
    }

    pub(crate) async fn list_ready_follow_ups(
        &self,
        limit: usize,
    ) -> anyhow::Result<Vec<FollowUpTaskSnapshot>> {
        self.services.stewardship.list_ready_follow_ups(limit).await
    }

    pub(crate) async fn create_watch_trigger(
        &self,
        request: crate::stewardship::api::CreateWatchTriggerRequest,
    ) -> anyhow::Result<WatchTriggerSnapshot> {
        self.services
            .stewardship
            .create_watch_trigger(request)
            .await
    }

    pub(crate) async fn list_watch_triggers_for_goal(
        &self,
        goal_id: &str,
        limit: usize,
    ) -> anyhow::Result<Vec<WatchTriggerSnapshot>> {
        self.services
            .stewardship
            .list_watch_triggers_for_goal(goal_id, limit)
            .await
    }

    pub(crate) async fn get_watch_trigger(
        &self,
        watch_trigger_id: &str,
    ) -> anyhow::Result<Option<WatchTriggerSnapshot>> {
        self.services
            .stewardship
            .get_watch_trigger(watch_trigger_id)
            .await
    }

    pub(crate) async fn list_schedule_intents(
        &self,
        workspace_id: &str,
        state: Option<String>,
        limit: usize,
    ) -> anyhow::Result<Vec<ScheduleIntentSnapshot>> {
        self.services
            .stewardship
            .list_schedule_intents(workspace_id, state, limit)
            .await
    }

    pub(crate) async fn create_schedule_intent(
        &self,
        request: crate::stewardship::api::CreateScheduleIntentRequest,
    ) -> anyhow::Result<ScheduleIntentSnapshot> {
        self.services
            .stewardship
            .create_schedule_intent(request)
            .await
    }

    pub(crate) async fn get_schedule_intent(
        &self,
        schedule_intent_id: &str,
    ) -> anyhow::Result<Option<ScheduleIntentSnapshot>> {
        self.services
            .stewardship
            .get_schedule_intent(schedule_intent_id)
            .await
    }

    pub(crate) async fn preview_schedule(
        &self,
        request: crate::stewardship::api::PreviewScheduleRequest,
    ) -> anyhow::Result<Option<ScheduleRunPreviewSnapshot>> {
        self.services.stewardship.preview_schedule(request).await
    }

    pub(crate) async fn list_upcoming_schedules(
        &self,
        request: crate::stewardship::api::ListUpcomingSchedulesRequest,
    ) -> anyhow::Result<Vec<ScheduleRunPreviewSnapshot>> {
        self.services
            .stewardship
            .list_upcoming_schedules(request)
            .await
    }

    pub(crate) async fn cancel_schedule_intent(
        &self,
        schedule_intent_id: &str,
        reason: String,
    ) -> anyhow::Result<Option<ScheduleIntentSnapshot>> {
        self.services
            .stewardship
            .cancel_schedule_intent(schedule_intent_id, reason)
            .await
    }

    pub(crate) async fn approve_schedule_intent(
        &self,
        schedule_intent_id: &str,
        note: String,
    ) -> anyhow::Result<Option<ScheduleIntentSnapshot>> {
        self.services
            .stewardship
            .approve_schedule_intent(schedule_intent_id, note)
            .await
    }

    pub(crate) async fn reject_schedule_intent(
        &self,
        request: crate::stewardship::api::RejectScheduleIntentRequest,
    ) -> anyhow::Result<Option<ScheduleIntentSnapshot>> {
        self.services
            .stewardship
            .reject_schedule_intent(request)
            .await
    }

    pub(crate) async fn activate_schedule_intent(
        &self,
        request: crate::stewardship::api::ActivateScheduleIntentRequest,
    ) -> anyhow::Result<crate::stewardship::api::ActivateScheduleIntentResult> {
        self.services
            .stewardship
            .activate_schedule_intent(request)
            .await
    }

    pub(crate) async fn set_workspace_autonomy_level(
        &self,
        workspace_id: &str,
        level: &str,
    ) -> anyhow::Result<AutonomyLevelSnapshot> {
        self.services
            .autonomy
            .set_workspace_autonomy_level(workspace_id, level)
            .await
    }

    pub(crate) async fn get_workspace_autonomy_level(
        &self,
        workspace_id: &str,
    ) -> anyhow::Result<AutonomyLevelSnapshot> {
        self.services
            .autonomy
            .get_workspace_autonomy_level(workspace_id)
            .await
    }

    pub(crate) async fn grant_delegation_scope(
        &self,
        request: GrantDelegationScopeRequest,
    ) -> anyhow::Result<DelegationScopeSnapshot> {
        self.services.autonomy.grant_delegation_scope(request).await
    }

    pub(crate) async fn revoke_delegation_scope(
        &self,
        scope_id: &str,
        reason: String,
    ) -> anyhow::Result<Option<DelegationScopeSnapshot>> {
        self.services
            .autonomy
            .revoke_delegation_scope(scope_id, reason)
            .await
    }

    pub(crate) async fn list_delegation_scopes(
        &self,
        workspace_id: &str,
        state: Option<String>,
        limit: usize,
    ) -> anyhow::Result<Vec<DelegationScopeSnapshot>> {
        self.services
            .autonomy
            .list_delegation_scopes(workspace_id, state, limit)
            .await
    }

    pub(crate) async fn decide_autonomy(
        &self,
        request: AutonomyDecisionRequest,
    ) -> anyhow::Result<AutonomyDecisionSnapshot> {
        self.services.autonomy.decide_autonomy(request).await
    }

    pub(crate) async fn list_autonomy_audit_events(
        &self,
        workspace_id: &str,
        limit: usize,
    ) -> anyhow::Result<Vec<AutonomyAuditEventSnapshot>> {
        self.services
            .autonomy
            .list_autonomy_audit_events(workspace_id, limit)
            .await
    }

    pub(crate) async fn pause_recurring_trigger(
        &self,
        request: crate::stewardship::api::PauseRecurringTriggerRequest,
    ) -> anyhow::Result<Option<WatchTriggerSnapshot>> {
        self.services
            .stewardship
            .pause_recurring_trigger(request)
            .await
    }

    pub(crate) async fn resume_recurring_trigger(
        &self,
        request: crate::stewardship::api::ResumeRecurringTriggerRequest,
    ) -> anyhow::Result<Option<WatchTriggerSnapshot>> {
        self.services
            .stewardship
            .resume_recurring_trigger(request)
            .await
    }

    pub(crate) async fn cancel_recurring_trigger(
        &self,
        request: crate::stewardship::api::CancelRecurringTriggerRequest,
    ) -> anyhow::Result<Option<WatchTriggerSnapshot>> {
        self.services
            .stewardship
            .cancel_recurring_trigger(request)
            .await
    }

    pub(crate) async fn execute_scheduled_automation_runs(
        &self,
        handoff: &dyn crate::stewardship::workflow::schedules::ScheduledAutomationHandoff,
        request: crate::stewardship::api::ExecuteScheduledAutomationRunsRequest,
    ) -> anyhow::Result<crate::stewardship::snapshot::ScheduledAutomationTickResult> {
        self.coordinator
            .execute_scheduled_automation_runs(handoff, request)
            .await
    }

    pub(crate) async fn execute_scoped_scheduled_channel_send(
        &self,
        goal: &StewardshipGoal,
        follow_up: &FollowUpTask,
        trigger: &WatchTrigger,
        schedule_intent: &ScheduleIntent,
        dedupe_key: &str,
        now: time::OffsetDateTime,
    ) -> anyhow::Result<ScheduledAutomationRun> {
        let target_channel = schedule_intent
            .target_channel_id
            .as_deref()
            .unwrap_or_default();
        if schedule_intent.prompt_guard_verdict != "ALLOW" {
            return Ok(build_scheduled_automation_run(
                goal,
                follow_up,
                trigger,
                Some(schedule_intent),
                ScheduledAutomationRunKind::ScopedChannelSend,
                ScheduledAutomationRunState::Blocked,
                dedupe_key,
                "BLOCKED",
                None,
                None,
                None,
                None,
                None,
                format!(
                    "prompt guard {} blocks scoped scheduled automation",
                    schedule_intent.prompt_guard_verdict
                ),
                String::new(),
                now,
            ));
        }
        let prompt = build_scheduled_automation_prompt(goal, follow_up, trigger, schedule_intent);
        let guard_verdict = self
            .handles
            .prompt_guard
            .evaluate_prompt(PromptGuardRequest {
                workspace_id: schedule_intent.workspace_id.clone(),
                session_id: Some(follow_up.session_id.0.to_string()),
                task_id: None,
                source_kind: zen_agent_domain::PromptGuardSourceKind::ScheduledAutomationPrompt,
                source_text: prompt,
            })
            .await?;
        if guard_verdict.outcome != zen_agent_domain::PromptGuardVerdictOutcome::Allow {
            return Ok(build_scheduled_automation_run(
                goal,
                follow_up,
                trigger,
                Some(schedule_intent),
                ScheduledAutomationRunKind::ScopedChannelSend,
                ScheduledAutomationRunState::Blocked,
                dedupe_key,
                "BLOCKED",
                None,
                None,
                None,
                None,
                None,
                format!(
                    "prompt guard {} blocks scoped scheduled automation: {}",
                    guard_verdict.outcome.as_str(),
                    guard_verdict.detail
                ),
                String::new(),
                now,
            ));
        }
        let decision = self
            .services
            .autonomy
            .decide_autonomy(AutonomyDecisionRequest {
                workspace_id: schedule_intent.workspace_id.clone(),
                goal_id: Some(goal.goal_id.0.to_string()),
                session_id: Some(follow_up.session_id.0.to_string()),
                action_kind: "CHANNEL_SEND".to_owned(),
                channel_adapter_id: Some(target_channel.to_owned()),
                tool_name: None,
                reason: format!(
                    "scheduled automation channel send trigger={} run={}",
                    trigger.watch_trigger_id.0, trigger.run_count
                ),
            })
            .await?;
        if decision.decision_kind != "ALLOWED" {
            return Ok(build_scheduled_automation_run(
                goal,
                follow_up,
                trigger,
                Some(schedule_intent),
                ScheduledAutomationRunKind::ScopedChannelSend,
                ScheduledAutomationRunState::Blocked,
                dedupe_key,
                &decision.decision_kind,
                None,
                None,
                None,
                None,
                None,
                format!(
                    "delegation/autonomy blocked scheduled channel send: {}",
                    decision.reason
                ),
                String::new(),
                now,
            ));
        }
        let queued = self
            .services
            .channel
            .queue_channel_assistant_response(
                &follow_up.session_id.0.to_string(),
                format!(
                    "scheduled automation update\n\ngoal: {}\nfollow_up: {}\naction: {}",
                    goal.title, follow_up.follow_up_task_id.0, schedule_intent.action_summary
                ),
            )
            .await?;
        Ok(build_scheduled_automation_run(
            goal,
            follow_up,
            trigger,
            Some(schedule_intent),
            ScheduledAutomationRunKind::ScopedChannelSend,
            ScheduledAutomationRunState::DeliveryQueued,
            dedupe_key,
            &decision.decision_kind,
            None,
            Some(queued.delivery_attempt_id),
            None,
            None,
            None,
            String::new(),
            String::new(),
            now,
        ))
    }

    pub(crate) async fn create_scheduled_automation_approval_request(
        &self,
        goal: &StewardshipGoal,
        follow_up: &FollowUpTask,
        trigger: &WatchTrigger,
        schedule_intent: Option<&ScheduleIntent>,
        dedupe_key: &str,
        now: time::OffsetDateTime,
    ) -> anyhow::Result<String> {
        let task = self
            .handles
            .tasks
            .create_task(TaskRecord {
                task_id: TaskId(Uuid::new_v4()),
                session_id: follow_up.session_id.clone(),
                workspace_id: schedule_intent
                    .map(|intent| intent.workspace_id.clone())
                    .unwrap_or_else(|| crate::build_bootstrap_workspace().0),
                input_text: format!(
                    "scheduled automation approval: goal={} follow_up={} trigger={} run={}",
                    goal.goal_id.0,
                    follow_up.follow_up_task_id.0,
                    trigger.watch_trigger_id.0,
                    trigger.run_count
                ),
                lifecycle_state: TaskLifecycleState::WaitingApproval,
                created_at: now,
                updated_at: now,
            })
            .await?;
        let requested_action = serde_json::json!({
            "kind": "scheduled_automation",
            "dedupe_key": dedupe_key,
            "goal_id": goal.goal_id.0.to_string(),
            "follow_up_task_id": follow_up.follow_up_task_id.0.to_string(),
            "watch_trigger_id": trigger.watch_trigger_id.0.to_string(),
            "trigger_run_count": trigger.run_count,
            "schedule_intent_id": schedule_intent
                .map(|intent| intent.schedule_intent_id.0.to_string())
                .unwrap_or_default(),
            "target_action": schedule_intent
                .map(|intent| intent.target_action.as_str())
                .unwrap_or("OBSERVE_ONLY"),
            "target_channel_id": schedule_intent
                .and_then(|intent| intent.target_channel_id.clone())
                .unwrap_or_default(),
            "allowed_tools": schedule_intent
                .map(|intent| intent.allowed_tools.clone())
                .unwrap_or_default(),
        })
        .to_string();
        let approval = self
            .handles
            .approvals
            .create_approval_request(ApprovalRequestRecord {
                approval_request_id: ApprovalRequestId(Uuid::new_v4()),
                task_id: task.task_id,
                session_id: follow_up.session_id.clone(),
                requested_action,
                reason: "scheduled automation requires operator approval".to_owned(),
                safety_context: Some(ApprovalSafetyContext {
                    command: None,
                    path: None,
                    workspace_root: Some(self.workspace_root.to_string_lossy().to_string()),
                    sandbox_profile_name: "scheduled-automation-approval".to_owned(),
                    estimated_tool_units: 0,
                    risk_reason: format!(
                        "kind=scheduled_automation schedule_intent={} scheduler_gate={} prompt_guard={}",
                        schedule_intent
                            .map(|intent| intent.schedule_intent_id.0.to_string())
                            .unwrap_or_default(),
                        trigger.scheduler_gate_policy.as_str(),
                        schedule_intent
                            .map(|intent| intent.prompt_guard_verdict.as_str())
                            .unwrap_or("ALLOW")
                    ),
                    pattern_key: format!("scheduled_automation:{dedupe_key}"),
                    operator_explanation: format!(
                        "Scheduled automation for goal {} requires approval before action.",
                        goal.goal_id.0
                    ),
                }),
                approval_pattern_key: Some(format!("scheduled_automation:{dedupe_key}")),
                operator_explanation: Some(
                    "Review the scheduled automation run before any external action.".to_owned(),
                ),
                approval_state: ApprovalRequestState::Pending,
                resolution_note: None,
                created_at: now,
                updated_at: now,
                resolved_at: None,
            })
            .await?;
        Ok(approval.approval_request_id.0.to_string())
    }

    pub(crate) async fn execute_scoped_scheduled_tool_execution(
        &self,
        executor: &dyn PromptSubmitExecutor,
        handoff: &dyn crate::stewardship::workflow::schedules::ScheduledAutomationHandoff,
        goal: &StewardshipGoal,
        follow_up: &FollowUpTask,
        trigger: &WatchTrigger,
        schedule_intent: &ScheduleIntent,
        dedupe_key: &str,
        now: time::OffsetDateTime,
    ) -> anyhow::Result<ScheduledAutomationRun> {
        let Some(tool_name) = schedule_intent.allowed_tools.first() else {
            return Ok(build_scheduled_automation_run(
                goal,
                follow_up,
                trigger,
                Some(schedule_intent),
                ScheduledAutomationRunKind::ScopedToolExecution,
                ScheduledAutomationRunState::Blocked,
                dedupe_key,
                "BLOCKED",
                None,
                None,
                None,
                None,
                None,
                "scheduled tool execution requires allowed tool evidence".to_owned(),
                String::new(),
                now,
            ));
        };
        let decision = self
            .services
            .autonomy
            .decide_autonomy(AutonomyDecisionRequest {
                workspace_id: schedule_intent.workspace_id.clone(),
                goal_id: Some(goal.goal_id.0.to_string()),
                session_id: Some(follow_up.session_id.0.to_string()),
                action_kind: "TOOL_EXECUTION".to_owned(),
                channel_adapter_id: None,
                tool_name: Some(tool_name.clone()),
                reason: format!(
                    "scheduled automation tool execution trigger={} run={}",
                    trigger.watch_trigger_id.0, trigger.run_count
                ),
            })
            .await?;
        let audit_event_id = self
            .services
            .autonomy
            .list_autonomy_audit_events(&schedule_intent.workspace_id, 1)
            .await?
            .first()
            .map(|event| event.autonomy_audit_event_id.clone());
        match decision.decision_kind.as_str() {
            "ALLOWED" => {
                let result = match self
                    .coordinator
                    .submit_prompt(
                        executor,
                        follow_up.session_id.0.to_string(),
                        scheduled_tool_prompt(tool_name),
                    )
                    .await
                {
                    Ok(result) => result,
                    Err(error) => {
                        return Ok(build_scheduled_automation_run(
                            goal,
                            follow_up,
                            trigger,
                            Some(schedule_intent),
                            ScheduledAutomationRunKind::ScopedToolExecution,
                            ScheduledAutomationRunState::Blocked,
                            dedupe_key,
                            &decision.decision_kind,
                            None,
                            None,
                            None,
                            None,
                            audit_event_id,
                            format!("policy/tool execution blocked scheduled tool: {error}"),
                            String::new(),
                            now,
                        ));
                    }
                };
                let tool_call_id = self
                    .list_task_tool_calls(result.task_id.clone())
                    .await?
                    .first()
                    .map(|tool_call| tool_call.tool_call_id.clone());
                if let Some(tool_call_id) = tool_call_id {
                    Ok(build_scheduled_automation_run(
                        goal,
                        follow_up,
                        trigger,
                        Some(schedule_intent),
                        ScheduledAutomationRunKind::ScopedToolExecution,
                        ScheduledAutomationRunState::ToolExecuted,
                        dedupe_key,
                        &decision.decision_kind,
                        None,
                        None,
                        Some(tool_call_id),
                        None,
                        audit_event_id,
                        String::new(),
                        String::new(),
                        now,
                    ))
                } else {
                    Ok(build_scheduled_automation_run(
                        goal,
                        follow_up,
                        trigger,
                        Some(schedule_intent),
                        ScheduledAutomationRunKind::ScopedToolExecution,
                        ScheduledAutomationRunState::Blocked,
                        dedupe_key,
                        &decision.decision_kind,
                        None,
                        None,
                        None,
                        None,
                        audit_event_id,
                        "scheduled tool execution produced no tool call evidence".to_owned(),
                        String::new(),
                        now,
                    ))
                }
            }
            "REQUIRES_APPROVAL" => {
                let approval_request_id = handoff
                    .create_scheduled_automation_approval_request(
                        goal,
                        follow_up,
                        trigger,
                        Some(schedule_intent),
                        dedupe_key,
                        now,
                    )
                    .await?;
                Ok(build_scheduled_automation_run(
                    goal,
                    follow_up,
                    trigger,
                    Some(schedule_intent),
                    ScheduledAutomationRunKind::ScopedToolExecution,
                    ScheduledAutomationRunState::ApprovalPending,
                    dedupe_key,
                    &decision.decision_kind,
                    Some(approval_request_id),
                    None,
                    None,
                    None,
                    audit_event_id,
                    String::new(),
                    String::new(),
                    now,
                ))
            }
            _ => Ok(build_scheduled_automation_run(
                goal,
                follow_up,
                trigger,
                Some(schedule_intent),
                ScheduledAutomationRunKind::ScopedToolExecution,
                ScheduledAutomationRunState::Blocked,
                dedupe_key,
                &decision.decision_kind,
                None,
                None,
                None,
                None,
                audit_event_id,
                format!(
                    "policy/autonomy blocked scheduled tool execution: {}",
                    decision.reason
                ),
                String::new(),
                now,
            )),
        }
    }

    pub(crate) async fn manual_resume_follow_up(
        &self,
        follow_up_task_id: &str,
        reason: String,
    ) -> anyhow::Result<FollowUpTaskSnapshot> {
        self.coordinator
            .manual_resume_follow_up(follow_up_task_id, reason)
            .await
    }

    pub(crate) async fn draft_resume_follow_up(
        &self,
        handoff: &dyn crate::stewardship::workflow::schedules::DraftFollowUpResumeHandoff,
        request: crate::stewardship::api::DraftFollowUpResumeRequest,
    ) -> anyhow::Result<crate::stewardship::snapshot::DraftFollowUpResumeSnapshot> {
        self.coordinator
            .draft_resume_follow_up(handoff, request)
            .await
    }

    pub(crate) async fn evaluate_follow_up_triggers(
        &self,
        now: time::OffsetDateTime,
        limit: usize,
    ) -> anyhow::Result<crate::stewardship::snapshot::FollowUpSchedulerTickResult> {
        self.coordinator
            .evaluate_follow_up_triggers(now, limit)
            .await
    }

    pub(crate) async fn fire_channel_message_watch_triggers(
        &self,
        channel_adapter_id: &str,
        external_thread_id: &str,
        external_message_id: &str,
        now: time::OffsetDateTime,
    ) -> anyhow::Result<crate::stewardship::api::NonTimeTriggerFireResult> {
        self.coordinator
            .fire_channel_message_watch_triggers(
                channel_adapter_id,
                external_thread_id,
                external_message_id,
                now,
            )
            .await
    }

    pub(crate) async fn fire_task_outcome_watch_triggers(
        &self,
        task_id: &TaskId,
        task_state: &zen_agent_domain::TaskLifecycleState,
        now: time::OffsetDateTime,
    ) -> anyhow::Result<crate::stewardship::api::NonTimeTriggerFireResult> {
        self.coordinator
            .fire_task_outcome_watch_triggers(task_id, task_state, now)
            .await
    }

    pub(crate) async fn list_extensions(&self) -> anyhow::Result<ExtensionsCatalogSnapshot> {
        self.services.extensions.list_extensions().await
    }

    pub(crate) async fn list_skill_packages(
        &self,
    ) -> anyhow::Result<Vec<SkillPackageSummarySnapshot>> {
        self.services.extensions.list_skill_packages().await
    }

    pub(crate) async fn list_mcp_servers_for_operator(
        &self,
    ) -> anyhow::Result<Vec<McpServerOperatorSnapshot>> {
        self.services
            .extensions
            .list_mcp_servers_for_operator()
            .await
    }

    pub(crate) async fn inspect_mcp_server_for_operator(
        &self,
        server_id: &str,
    ) -> anyhow::Result<McpServerOperatorSnapshot> {
        self.services
            .extensions
            .inspect_mcp_server_for_operator(server_id)
            .await
    }

    pub(crate) async fn enable_mcp_server_for_operator(
        &self,
        server_id: &str,
    ) -> anyhow::Result<McpServerOperatorSnapshot> {
        self.services
            .extensions
            .enable_mcp_server_for_operator(server_id)
            .await
    }

    pub(crate) async fn disable_mcp_server_for_operator(
        &self,
        server_id: &str,
        disabled_reason: Option<String>,
    ) -> anyhow::Result<McpServerOperatorSnapshot> {
        self.services
            .extensions
            .disable_mcp_server_for_operator(server_id, disabled_reason)
            .await
    }

    pub(crate) async fn check_mcp_server_for_operator(
        &self,
        server_id: &str,
    ) -> anyhow::Result<McpServerCheckEvidence> {
        self.services
            .extensions
            .check_mcp_server_for_operator(server_id)
            .await
    }

    pub(crate) async fn read_mcp_resource_for_test(
        &self,
        request: ReadMcpResourceRequest,
    ) -> anyhow::Result<McpResourceReadSnapshot> {
        self.services.extensions.read_mcp_resource(request).await
    }

    pub(crate) async fn refresh_remote_registry(
        &self,
        registry_id: String,
    ) -> anyhow::Result<RemoteRegistryRefreshSnapshot> {
        self.services
            .extensions
            .refresh_remote_registry(registry_id)
            .await
    }

    pub(crate) async fn list_remote_registries(
        &self,
    ) -> anyhow::Result<Vec<RemoteRegistrySourceOperatorSnapshot>> {
        self.services.extensions.list_remote_registries().await
    }

    pub(crate) async fn inspect_remote_registry(
        &self,
        registry_id: String,
    ) -> anyhow::Result<Option<RemoteRegistrySourceOperatorSnapshot>> {
        self.services
            .extensions
            .inspect_remote_registry(registry_id)
            .await
    }

    pub(crate) async fn list_remote_catalog_entries(
        &self,
        registry_id: String,
    ) -> anyhow::Result<Vec<RemoteCatalogEntryOperatorSnapshot>> {
        self.services
            .extensions
            .list_remote_catalog_entries(registry_id)
            .await
    }

    pub(crate) async fn inspect_remote_catalog_entry(
        &self,
        registry_id: String,
        entry_id: String,
    ) -> anyhow::Result<Option<RemoteCatalogEntryOperatorSnapshot>> {
        self.services
            .extensions
            .inspect_remote_catalog_entry(registry_id, entry_id)
            .await
    }

    pub(crate) async fn open_remote_registry_install_review(
        &self,
        registry_id: String,
        entry_id: String,
    ) -> anyhow::Result<RemoteRegistryInstallReviewSnapshot> {
        self.services
            .extensions
            .open_remote_registry_install_review(registry_id, entry_id)
            .await
    }

    pub(crate) async fn approve_remote_registry_install_review(
        &self,
        review_id: String,
        reviewed_by: String,
        review_note: String,
    ) -> anyhow::Result<RemoteRegistryInstallReviewSnapshot> {
        self.services
            .extensions
            .approve_remote_registry_install_review(review_id, reviewed_by, review_note)
            .await
    }

    pub(crate) async fn reject_remote_registry_install_review(
        &self,
        review_id: String,
        reviewed_by: String,
        review_note: String,
    ) -> anyhow::Result<RemoteRegistryInstallReviewSnapshot> {
        self.services
            .extensions
            .reject_remote_registry_install_review(review_id, reviewed_by, review_note)
            .await
    }

    pub(crate) async fn list_remote_registry_staged_proposals(
        &self,
    ) -> anyhow::Result<Vec<RemoteRegistryStagedProposalSnapshot>> {
        self.services
            .extensions
            .list_remote_registry_staged_proposals()
            .await
    }

    pub(crate) async fn inspect_skill_package(
        &self,
        skill_name: String,
    ) -> anyhow::Result<SkillPackageInspectSnapshot> {
        self.services
            .extensions
            .inspect_skill_package(skill_name)
            .await
    }

    pub(crate) async fn view_skill_package_file(
        &self,
        skill_name: String,
        relative_path: String,
    ) -> anyhow::Result<SkillPackageFileViewSnapshot> {
        self.services
            .extensions
            .view_skill_package_file(skill_name, relative_path)
            .await
    }

    pub(crate) async fn disable_skill_package(
        &self,
        skill_name: String,
        reason: Option<String>,
    ) -> anyhow::Result<SkillPackageStateSnapshot> {
        self.services
            .extensions
            .disable_skill_package(skill_name, reason)
            .await
    }

    pub(crate) async fn enable_skill_package(
        &self,
        skill_name: String,
    ) -> anyhow::Result<SkillPackageStateSnapshot> {
        self.services
            .extensions
            .enable_skill_package(skill_name)
            .await
    }

    pub(crate) async fn explain_skill_package(
        &self,
        skill_name: String,
    ) -> anyhow::Result<SkillPackageExplanationSnapshot> {
        self.services
            .extensions
            .explain_skill_package(skill_name)
            .await
    }

    pub(crate) async fn inspect_skill_package_readiness(
        &self,
    ) -> anyhow::Result<SkillPackageReadinessSnapshot> {
        self.services
            .extensions
            .inspect_skill_package_readiness()
            .await
    }

    pub(crate) async fn inspect_local_executable_source_readiness_checks(
        &self,
    ) -> anyhow::Result<Vec<ReadinessCheckSnapshot>> {
        self.services
            .extensions
            .inspect_local_executable_source_readiness_checks()
            .await
    }

    pub(crate) async fn list_executable_source_lifecycles(
        &self,
    ) -> anyhow::Result<Vec<ExecutableSourceLifecycleSnapshot>> {
        self.services
            .extensions
            .list_executable_source_lifecycles()
            .await
    }

    pub(crate) async fn inspect_executable_source_lifecycle(
        &self,
        source_kind: String,
        source_id: String,
    ) -> anyhow::Result<ExecutableSourceLifecycleSnapshot> {
        self.services
            .extensions
            .inspect_executable_source_lifecycle(source_kind, source_id)
            .await
    }

    pub(crate) async fn enable_executable_source(
        &self,
        source_kind: String,
        source_id: String,
    ) -> anyhow::Result<ExecutableSourceLifecycleEvidence> {
        self.services
            .extensions
            .enable_executable_source(source_kind, source_id)
            .await
    }

    pub(crate) async fn disable_executable_source(
        &self,
        source_kind: String,
        source_id: String,
        reason: Option<String>,
    ) -> anyhow::Result<ExecutableSourceLifecycleEvidence> {
        self.services
            .extensions
            .disable_executable_source(source_kind, source_id, reason)
            .await
    }

    pub(crate) async fn degrade_executable_source(
        &self,
        source_kind: String,
        source_id: String,
        reason: String,
    ) -> anyhow::Result<ExecutableSourceLifecycleEvidence> {
        self.services
            .extensions
            .degrade_executable_source(source_kind, source_id, reason)
            .await
    }

    pub(crate) async fn recover_executable_source(
        &self,
        source_kind: String,
        source_id: String,
    ) -> anyhow::Result<ExecutableSourceLifecycleEvidence> {
        self.services
            .extensions
            .recover_executable_source(source_kind, source_id)
            .await
    }

    pub(crate) async fn record_executable_source_rollback_evidence(
        &self,
        request: ExecutableSourceRollbackEvidenceRequest,
    ) -> anyhow::Result<ExecutableSourceLifecycleEvidence> {
        self.services
            .extensions
            .record_executable_source_rollback_evidence(request)
            .await
    }

    pub(crate) async fn remember_user_memory(
        &self,
        title: String,
        content: String,
    ) -> anyhow::Result<MemorySnapshot> {
        self.services
            .memory
            .remember_user_memory(title, content)
            .await
    }

    pub(crate) async fn remember_workspace_memory(
        &self,
        workspace_id: String,
        title: String,
        content: String,
    ) -> anyhow::Result<MemorySnapshot> {
        self.services
            .memory
            .remember_workspace_memory(workspace_id, title, content)
            .await
    }

    pub(crate) async fn remember_session_memory(
        &self,
        session_id: String,
        source_task_id: Option<String>,
        title: String,
        content: String,
    ) -> anyhow::Result<MemorySnapshot> {
        self.services
            .memory
            .remember_session_memory(session_id, source_task_id, title, content)
            .await
    }

    pub(crate) async fn list_memory_evidence_for_session(
        &self,
        session_id: String,
        limit: usize,
    ) -> anyhow::Result<Vec<MemoryEvidenceSnapshot>> {
        self.services
            .memory
            .list_memory_evidence_for_session(session_id, limit)
            .await
    }

    pub(crate) async fn list_memory_evidence_for_goal(
        &self,
        goal_id: String,
        limit: usize,
    ) -> anyhow::Result<Vec<MemoryEvidenceSnapshot>> {
        self.services
            .memory
            .list_memory_evidence_for_goal(goal_id, limit)
            .await
    }

    pub(crate) async fn list_memory_evidence_for_workspace(
        &self,
        workspace_id: String,
        limit: usize,
    ) -> anyhow::Result<Vec<MemoryEvidenceSnapshot>> {
        self.services
            .memory
            .list_memory_evidence_for_workspace(workspace_id, limit)
            .await
    }

    pub(crate) async fn ingest_memory_evidence_for_test(
        &self,
        session_id: String,
        goal_id: Option<String>,
        source_text: String,
    ) -> anyhow::Result<MemoryEvidenceSnapshot> {
        self.services
            .memory
            .ingest_memory_evidence_for_test(session_id, goal_id, source_text)
            .await
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn ingest_memory_evidence_from_source(
        &self,
        workspace_id: &str,
        source_text: &str,
        source_kind: MemoryEvidenceSourceKind,
        source_identity: String,
        source_session_id: Option<SessionId>,
        source_task_id: Option<TaskId>,
        source_goal_id: Option<String>,
        source_tool_call_id: Option<String>,
        source_channel_id: Option<String>,
        source_runtime_event_id: Option<String>,
        score: u8,
    ) -> anyhow::Result<zen_agent_domain::MemoryEvidenceIngestReceipt> {
        self.services
            .memory
            .ingest_memory_evidence_from_source(
                workspace_id,
                source_text,
                source_kind,
                source_identity,
                source_session_id,
                source_task_id,
                source_goal_id,
                source_tool_call_id,
                source_channel_id,
                source_runtime_event_id,
                score,
            )
            .await
    }

    pub(crate) async fn link_memory_evidence_chunk_to_goal_memory(
        &self,
        goal_id: &str,
        chunk_id: &str,
    ) -> anyhow::Result<GoalMemoryLinkSnapshot> {
        self.services
            .memory
            .link_memory_evidence_chunk_to_goal_memory(goal_id, chunk_id)
            .await
    }

    pub(crate) async fn attempt_session_memory_write_for_test(
        &self,
        session_id: String,
        task_id: String,
        title: String,
        content: String,
    ) -> anyhow::Result<()> {
        self.services
            .memory
            .attempt_session_memory_write_for_test(session_id, task_id, title, content)
            .await
    }

    pub(crate) async fn active_goal_for_session(
        &self,
        session_id: &SessionId,
    ) -> anyhow::Result<Option<StewardshipGoal>> {
        self.services
            .stewardship
            .active_goal_for_session(session_id)
            .await
    }

    pub(crate) async fn record_goal_memory_link(
        &self,
        goal_id: StewardshipGoalId,
        kind: GoalMemoryLinkKind,
        source_id: String,
        source_description: String,
        dedupe_key: String,
        confidence: u8,
    ) -> anyhow::Result<GoalMemoryLinkSnapshot> {
        self.services
            .stewardship
            .record_goal_memory_link(
                goal_id,
                kind,
                source_id,
                source_description,
                dedupe_key,
                confidence,
            )
            .await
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
                crate::app::contracts::TaskCommands::mark_tool_requested(&*self.services.task, task)
                    .await?
                    .task
            }
            ToolTaskTransitionIntent::MarkToolFailed {
                session_id,
                task,
                reason,
                next_sequence_no,
            } => {
                crate::app::contracts::TaskCommands::mark_tool_failed(
                    &*self.services.task,
                    &session_id,
                    task,
                    reason,
                    next_sequence_no,
                )
                .await?
                .task
            }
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

    pub(crate) async fn inspect_tool_diagnostics(&self) -> anyhow::Result<ToolDiagnosticsSnapshot> {
        self.services.diagnostics.inspect_tool_diagnostics().await
    }

    pub(crate) async fn inspect_tool_diagnostics_with_mcp_evidence(
        &self,
        mcp_evidence: McpRuntimeDiagnosticsInput,
    ) -> anyhow::Result<ToolDiagnosticsSnapshot> {
        self.services
            .diagnostics
            .inspect_tool_diagnostics_with_mcp_evidence(mcp_evidence)
            .await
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
            self.skill_attachment_policy_source.clone(),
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

fn build_scheduled_automation_prompt(
    goal: &StewardshipGoal,
    follow_up: &FollowUpTask,
    trigger: &WatchTrigger,
    schedule_intent: &ScheduleIntent,
) -> String {
    format!(
        concat!(
            "SCHEDULED AUTOMATION\n",
            "goal_id: {}\n",
            "goal_title: {}\n",
            "follow_up_task_id: {}\n",
            "action_summary: {}\n",
            "watch_trigger_id: {}\n",
            "trigger_run_count: {}\n",
            "target_action: {}\n",
            "target_channel_id: {}\n",
            "allowed_tools: {}\n",
            "Use only delivery, tool, approval, autonomy, audit, sandbox, and budget gates."
        ),
        goal.goal_id.0,
        goal.title,
        follow_up.follow_up_task_id.0,
        schedule_intent.action_summary,
        trigger.watch_trigger_id.0,
        trigger.run_count,
        schedule_intent.target_action.as_str(),
        schedule_intent
            .target_channel_id
            .as_deref()
            .unwrap_or_default(),
        schedule_intent.allowed_tools.join(","),
    )
}

fn scheduled_tool_prompt(tool_name: &str) -> String {
    let input = match tool_name {
        "native.echo" => serde_json::json!({"text": "scheduled automation audit"}),
        "native.fs.read" => serde_json::json!({"path": "scheduled-automation.txt"}),
        "native.fs.write" => {
            serde_json::json!({"path": "scheduled-automation.txt", "content": "scheduled"})
        }
        "native.shell.run" => serde_json::json!({"command": "echo scheduled"}),
        "legacy.echo" => serde_json::json!({"text": "scheduled automation audit"}),
        _ => serde_json::json!({}),
    };
    format!("tool:{tool_name} {input}")
}

#[async_trait]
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

    async fn list_task_tool_calls(&self, task_id: String) -> anyhow::Result<Vec<ToolCallSnapshot>> {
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

impl RuntimeArchitecture {
    async fn observe_hook_lifecycle_best_effort(&self, event: HookLifecycleEvent) {
        if let Some(observer) = self.options.hook_lifecycle_observer.as_ref() {
            let _ = observer
                .observe_lifecycle_event(HookLifecycleObservationRequest {
                    lifecycle_event: event,
                    dry_run_mode: HookDryRunMode::InspectOnly,
                })
                .await;
        }
    }

    async fn append_runtime_event(
        &self,
        session_id: &SessionId,
        next_sequence_no: &mut i64,
        event_kind: RuntimeEventKind,
        payload_json: String,
    ) -> anyhow::Result<RuntimeEventRecord> {
        self.services
            .session
            .append(session_id, next_sequence_no, event_kind, payload_json)
            .await
    }

    async fn append_task_state_changed_event(
        &self,
        session_id: &SessionId,
        next_sequence_no: &mut i64,
        task_id: &TaskId,
        from_state: &str,
        to_state: &str,
        reason: &str,
    ) -> anyhow::Result<RuntimeEventRecord> {
        self.append_runtime_event(
            session_id,
            next_sequence_no,
            RuntimeEventKind::TaskStateChanged,
            serde_json::to_string(&PromptExecutionWorkflow::task_state_changed_payload(
                task_id.0.to_string(),
                from_state,
                to_state,
                reason,
            ))?,
        )
        .await
    }

    async fn transition_task_record_with_runtime_effects(
        &self,
        task: TaskRecord,
        next: TaskLifecycleState,
        reason: &str,
        task_events: &mut Vec<TaskEventRecord>,
    ) -> anyhow::Result<TaskRecord> {
        let updated = self.transition_task_record(task, next, reason).await?;
        *task_events = self
            .handles
            .task_events
            .list_task_events(&updated.task_id)
            .await?;
        if is_terminal_task_state(&updated.lifecycle_state) {
            let _ = self.project_terminal_experience_for_task(&updated).await;
        }
        Ok(updated)
    }

    async fn project_terminal_experience_for_task(&self, task: &TaskRecord) -> anyhow::Result<()> {
        if self
            .handles
            .experiences
            .get_experience_record_for_task(&task.task_id)
            .await?
            .is_some()
        {
            return Ok(());
        }

        let runtime_events = self
            .handles
            .runtime_events
            .list_session_events(&task.session_id)
            .await?;
        let latest_tool_outcome_projection = latest_tool_outcome_projection(&runtime_events);
        let latest_tool_outcome = latest_tool_outcome_projection
            .as_ref()
            .map(|item| item.outcome.as_str());
        let latest_provider_error = latest_provider_error_payload(&runtime_events);
        let latest_provider_error_category = latest_provider_error
            .as_ref()
            .map(|item| item.category.as_str());
        let experience = build_experience_record_from_terminal_task(
            task.session_id.clone(),
            task,
            &runtime_events,
            latest_tool_outcome,
            latest_provider_error_category,
            time::OffsetDateTime::now_utc(),
        )?;
        let experience = self
            .handles
            .experiences
            .create_experience_record(experience)
            .await?;
        let active_goal = self.active_goal_for_session(&task.session_id).await?;
        let assistant_text = latest_assistant_text(&runtime_events).unwrap_or_default();
        for intent in extract_learning_intents_from_terminal_task(
            &task.workspace_id,
            &experience,
            task,
            &assistant_text,
            &runtime_events,
            active_goal.as_ref().map(|goal| goal.goal_id.0.to_string()),
            time::OffsetDateTime::now_utc(),
        ) {
            self.handles
                .learning_intents
                .upsert_learning_intent(intent)
                .await?;
        }
        if let Some(goal) = active_goal {
            self.record_goal_memory_link(
                goal.goal_id.clone(),
                GoalMemoryLinkKind::Task,
                task.task_id.0.to_string(),
                format!(
                    "Task {} terminal outcome {} for session {}",
                    task.task_id.0,
                    task.lifecycle_state.as_str(),
                    task.session_id.0
                ),
                format!("TASK:{}", task.task_id.0),
                90,
            )
            .await?;
            self.record_goal_memory_link(
                goal.goal_id,
                GoalMemoryLinkKind::ExperienceRecord,
                experience.experience_id.0.to_string(),
                format!(
                    "Experience {} derived from task {}",
                    experience.experience_id.0, task.task_id.0
                ),
                format!("EXPERIENCE_RECORD:{}", experience.experience_id.0),
                experience.confidence,
            )
            .await?;
        }
        self.project_profile_for_experience(task, &experience)
            .await?;
        self.project_skill_candidate_for_experience(task, &experience)
            .await?;
        let _ = self
            .update_skill_effectiveness_for_terminal_task(task)
            .await;
        Ok(())
    }

    async fn project_profile_for_experience(
        &self,
        task: &TaskRecord,
        experience: &ExperienceRecord,
    ) -> anyhow::Result<()> {
        let profile_key = derive_terminal_profile_key(experience, &task.input_text);
        let existing = match profile_key.as_deref() {
            Some(profile_key) => {
                self.handles
                    .profiles
                    .get_profile_fact_by_key(profile_key)
                    .await?
            }
            None => None,
        };
        let Some(update) = derive_profile_fact_update(
            &task.workspace_id,
            existing,
            experience,
            &task.input_text,
            time::OffsetDateTime::now_utc(),
        ) else {
            return Ok(());
        };
        let profile_fact = self.handles.profiles.upsert_profile_fact(update).await?;
        if let Some(goal) = self.active_goal_for_session(&task.session_id).await? {
            self.record_goal_memory_link(
                goal.goal_id,
                GoalMemoryLinkKind::ProfileFact,
                profile_fact.profile_fact_id.0.to_string(),
                format!(
                    "Profile fact {} used or updated from experience {}",
                    profile_fact.profile_key, experience.experience_id.0
                ),
                format!("PROFILE_FACT:{}", profile_fact.profile_fact_id.0),
                profile_fact.confidence,
            )
            .await?;
        }
        Ok(())
    }

    async fn project_skill_candidate_for_experience(
        &self,
        task: &TaskRecord,
        experience: &ExperienceRecord,
    ) -> anyhow::Result<()> {
        let Some(dedupe_key) = derive_skill_candidate_dedupe_key(experience, &task.input_text)
        else {
            return Ok(());
        };
        let existing = self
            .handles
            .skill_candidates
            .get_skill_candidate_by_dedupe_key(&dedupe_key)
            .await?;
        let active_profile_facts = self
            .handles
            .profiles
            .list_active_profile_facts_for_context(&task.workspace_id, 16)
            .await
            .unwrap_or_default();
        let Some(candidate) = derive_skill_candidate_update(
            existing,
            experience,
            &active_profile_facts,
            &task.input_text,
            time::OffsetDateTime::now_utc(),
        ) else {
            return Ok(());
        };
        self.handles
            .skill_candidates
            .upsert_skill_candidate(candidate)
            .await?;
        Ok(())
    }

    async fn update_skill_effectiveness_for_terminal_task(
        &self,
        task: &TaskRecord,
    ) -> anyhow::Result<()> {
        let runtime_events = self
            .handles
            .runtime_events
            .list_session_events(&task.session_id)
            .await?;
        let version_ids = runtime_events
            .into_iter()
            .filter(|event| event.event_kind == RuntimeEventKind::SkillContextAttached)
            .filter_map(|event| {
                serde_json::from_str::<SkillContextAttachedPayload>(&event.payload_json).ok()
            })
            .filter(|payload| payload.task_id == task.task_id.0.to_string())
            .filter(|payload| payload.source.as_deref() == Some("lifecycle"))
            .filter_map(|payload| payload.skill_version_id)
            .fold(Vec::<String>::new(), |mut acc, version_id| {
                if !acc.iter().any(|existing| existing == &version_id) {
                    acc.push(version_id);
                }
                acc
            });

        for version_id in version_ids {
            let version_id = SkillVersionId(Uuid::parse_str(&version_id)?);
            let Some(mut version) = self
                .handles
                .skill_registry
                .get_skill_version(&version_id)
                .await?
            else {
                continue;
            };
            version.effectiveness.usage_count += 1;
            match task.lifecycle_state {
                TaskLifecycleState::Completed => {
                    version.effectiveness.successful_usage_count += 1;
                }
                TaskLifecycleState::Failed | TaskLifecycleState::Canceled => {
                    version.effectiveness.failed_usage_count += 1;
                }
                _ => {}
            }
            version.effectiveness.latest_outcome = Some(task.lifecycle_state.as_str().to_owned());
            version.updated_at = time::OffsetDateTime::now_utc();
            let _ = self
                .handles
                .skill_registry
                .update_skill_version_effectiveness(version)
                .await;
        }

        Ok(())
    }

    async fn apply_model_tool_transition_intent(
        &self,
        intent: ToolTaskTransitionIntent,
    ) -> anyhow::Result<TaskRecord> {
        let task = self.apply_tool_transition_intent(intent).await?.task;
        if is_terminal_task_state(&task.lifecycle_state) {
            self.fire_task_outcome_watch_triggers(
                &task.task_id,
                &task.lifecycle_state,
                time::OffsetDateTime::now_utc(),
            )
            .await?;
            let _ = self.project_terminal_experience_for_task(&task).await;
        }
        Ok(task)
    }

    async fn apply_pending_model_tool_transitions(
        &self,
        outcome: &mut RegisteredToolExecutionOutcome,
    ) -> anyhow::Result<()> {
        let transitions = std::mem::take(&mut outcome.pending_task_transitions);
        for intent in transitions {
            outcome.task = self.apply_model_tool_transition_intent(intent).await?;
        }
        Ok(())
    }

    async fn apply_recommended_tool_transition_for_model(
        &self,
        session_id: &SessionId,
        outcome: &mut RegisteredToolExecutionOutcome,
    ) -> anyhow::Result<()> {
        let Some(recommendation) = outcome.recommended_task_transition.take() else {
            return Ok(());
        };
        let transition = self
            .apply_recommended_task_transition(
                session_id,
                outcome.task.clone(),
                recommendation,
                outcome.next_sequence_no,
            )
            .await?;
        outcome.task = transition.task;
        outcome.next_sequence_no = transition.next_sequence_no;
        Ok(())
    }

    async fn apply_model_tool_failure<T>(
        &self,
        failure: crate::app::core_types::ToolCallFailureOutcome,
    ) -> anyhow::Result<T> {
        for intent in failure.pending_task_transitions {
            self.apply_model_tool_transition_intent(intent).await?;
        }
        Err(anyhow!(failure.message))
    }

    async fn compact_tool_output_for_replay(
        &self,
        session: &SessionRecord,
        task_id: &TaskId,
        tool_call: &ToolCallRecord,
        original_output_json: &str,
    ) -> anyhow::Result<String> {
        let request = ToolOutputCompactionRequest {
            workspace_id: session.workspace_id.clone(),
            session_id: session.session_id.0.to_string(),
            task_id: task_id.0.to_string(),
            tool_call_id: tool_call.tool_call_id.0.to_string(),
            tool_name: tool_call.tool_name.clone(),
            original_output_json: original_output_json.to_owned(),
        };

        match self
            .handles
            .tool_output_compactor
            .compact_tool_output(request)
            .await
        {
            Ok(compacted) => {
                let projection = ToolOutputContextProjectionRecord::new(
                    session.session_id.clone(),
                    task_id.0.to_string(),
                    tool_call.tool_call_id.0.to_string(),
                    tool_call.tool_name.clone(),
                    original_output_json.to_owned(),
                    compacted.compacted_output_json.clone(),
                    compacted.evidence,
                )?;
                self.handles
                    .context_projections
                    .insert_tool_output_projection(projection)
                    .await?;
                let source_goal_id = self
                    .active_goal_for_session(&session.session_id)
                    .await?
                    .map(|goal| goal.goal_id.0.to_string());
                let _ = self
                    .ingest_memory_evidence_from_source(
                        &session.workspace_id,
                        &compacted.compacted_output_json,
                        MemoryEvidenceSourceKind::ToolOutputProjection,
                        format!("tool-output:{}", tool_call.tool_call_id.0),
                        Some(session.session_id.clone()),
                        Some(task_id.clone()),
                        source_goal_id,
                        Some(tool_call.tool_call_id.0.to_string()),
                        None,
                        None,
                        80,
                    )
                    .await;
                Ok(compacted.compacted_output_json)
            }
            Err(error) => {
                let evidence = ToolOutputCompactionEvidence::new(
                    tool_call.tool_call_id.0.to_string(),
                    tool_call.tool_name.clone(),
                    ToolOutputCompactionRule::None,
                    original_output_json.len(),
                    original_output_json.len(),
                    Some(format!("compaction_failed: {error}")),
                )?;
                let projection = ToolOutputContextProjectionRecord::new(
                    session.session_id.clone(),
                    task_id.0.to_string(),
                    tool_call.tool_call_id.0.to_string(),
                    tool_call.tool_name.clone(),
                    original_output_json.to_owned(),
                    original_output_json.to_owned(),
                    evidence,
                )?;
                self.handles
                    .context_projections
                    .insert_tool_output_projection(projection)
                    .await?;
                let source_goal_id = self
                    .active_goal_for_session(&session.session_id)
                    .await?
                    .map(|goal| goal.goal_id.0.to_string());
                let _ = self
                    .ingest_memory_evidence_from_source(
                        &session.workspace_id,
                        original_output_json,
                        MemoryEvidenceSourceKind::ToolOutputProjection,
                        format!("tool-output:{}", tool_call.tool_call_id.0),
                        Some(session.session_id.clone()),
                        Some(task_id.clone()),
                        source_goal_id,
                        Some(tool_call.tool_call_id.0.to_string()),
                        None,
                        None,
                        40,
                    )
                    .await;
                Ok(original_output_json.to_owned())
            }
        }
    }

    async fn compact_executed_tool_outcome_for_replay(
        &self,
        session: &SessionRecord,
        outcome: &mut RegisteredToolExecutionOutcome,
    ) -> anyhow::Result<()> {
        let tool_call = self
            .handles
            .tool_calls
            .list_task_tool_calls(&outcome.task.task_id)
            .await?
            .into_iter()
            .rev()
            .find(|tool_call| tool_call.output_json.is_some())
            .ok_or_else(|| anyhow!("executed tool call not found"))?;
        let original_output_json = tool_call
            .output_json
            .clone()
            .unwrap_or_else(|| outcome.tool_result_message.content.clone());
        let compacted_output_json = self
            .compact_tool_output_for_replay(
                session,
                &outcome.task.task_id,
                &tool_call,
                &original_output_json,
            )
            .await?;
        outcome.tool_result_message.content = compacted_output_json;
        Ok(())
    }

    async fn build_replay_events_with_compacted_tool_outputs(
        &self,
        replay_events: &[RuntimeEventRecord],
    ) -> anyhow::Result<Vec<RuntimeEventRecord>> {
        let mut effective_events = Vec::with_capacity(replay_events.len());
        for event in replay_events {
            if event.event_kind != RuntimeEventKind::ToolCallCompleted {
                effective_events.push(event.clone());
                continue;
            }

            let mut payload: ToolCallCompletedPayload = serde_json::from_str(&event.payload_json)?;
            let Some(projection) = self
                .handles
                .context_projections
                .get_tool_output_projection(&payload.tool_call_id)
                .await?
            else {
                effective_events.push(event.clone());
                continue;
            };

            payload.output_json = projection.compacted_output_json;
            effective_events.push(RuntimeEventRecord {
                event_id: event.event_id.clone(),
                session_id: event.session_id.clone(),
                sequence_no: event.sequence_no,
                event_kind: event.event_kind.clone(),
                payload_json: serde_json::to_string(&payload)?,
                recorded_at: event.recorded_at,
            });
        }

        Ok(effective_events)
    }

    async fn resolve_skill_attachments(
        &self,
        workspace_id: &str,
        skill_names: &[String],
    ) -> anyhow::Result<SkillAttachmentResolution> {
        let mut policy = self.skill_attachment_policy_source.snapshot();
        for disabled in self
            .handles
            .skill_package_state
            .list_disabled_skill_names(&zen_agent_domain::WorkspaceId(workspace_id.to_owned()))
            .await?
        {
            if !policy
                .disabled_skill_names
                .iter()
                .any(|existing| existing == &disabled)
            {
                policy.disabled_skill_names.push(disabled);
            }
        }
        let visible_tools = self.list_visible_tools_for_model().await?;
        let env =
            build_skill_runtime_environment_from_tools(visible_tools, &*self.handles.extensions)
                .await?;
        resolve_skill_attachments_with_environment(
            skill_names,
            &*self.handles.extensions,
            &*self.handles.skill_registry,
            policy,
            env,
        )
        .await
    }

    async fn apply_optional_llm_compaction_to_prompt_context(
        &self,
        session: &SessionRecord,
        prompt_context: &mut SessionPromptContext,
    ) -> anyhow::Result<()> {
        if !self.options.llm_compaction_policy.enabled {
            return Ok(());
        }
        let Some(deterministic_summary) = prompt_context.checkpoint_block.clone() else {
            return Ok(());
        };
        let Some((source_sequence_start, source_sequence_end)) =
            prompt_context.checkpoint_source_range
        else {
            return Ok(());
        };
        let layer = prompt_context
            .checkpoint_layer
            .as_deref()
            .and_then(compression_layer_from_str)
            .unwrap_or(CompressionLayer::SessionMemoryCheckpoint);
        let latest_checkpoint = self
            .handles
            .context_projections
            .get_latest_compaction_checkpoint(&session.session_id)
            .await?;
        let request = crate::session::workflow::compression::CompactionSummarizerRequest {
            layer,
            source_sequence_start,
            source_sequence_end,
            source_summaries: vec![deterministic_summary.clone()],
            retention_policy: "retain_prompt_checkpoint_evidence".to_owned(),
            dropped_policy: "drop_redundant_prompt_context".to_owned(),
            max_input_units: self.options.llm_compaction_policy.max_input_units,
            max_output_units: self.options.llm_compaction_policy.max_output_units,
            provider_label: Some(self.handles.chat_model.provider_label()),
            model_label: Some(self.handles.chat_model.model_label()),
        };
        let summarizer = StubLlmCompactionSummarizer::new(format!(
            "LLM COMPACTION CHECKPOINT\n- layer={}\n- source_range={}..{}\n- source=stub",
            layer.as_str(),
            source_sequence_start,
            source_sequence_end
        ));
        let output = apply_llm_compaction_summary(
            &*self.handles.context_projections,
            &summarizer,
            ApplyLlmCompactionInput {
                session_id: session.session_id.clone(),
                decision_layer: layer,
                checkpoint_id: latest_checkpoint
                    .as_ref()
                    .map(|checkpoint| checkpoint.evidence.checkpoint_id.clone()),
                deterministic_summary_text: deterministic_summary,
                summarizer_request: request,
                policy: &self.options.llm_compaction_policy,
                breaker_policy: &self.options.llm_compaction_breaker_policy,
                provider_label: Some(self.handles.chat_model.provider_label()),
                model_label: Some(self.handles.chat_model.model_label()),
                now: time::OffsetDateTime::now_utc(),
            },
        )
        .await?;
        prompt_context.checkpoint_block = Some(output.summary_text);
        Ok(())
    }

    async fn evaluate_prompt_guard_for_task(
        &self,
        session: &SessionRecord,
        task_id: &TaskId,
        prompt_text: &str,
        source_kind: zen_agent_domain::PromptGuardSourceKind,
        next_sequence_no: &mut i64,
    ) -> anyhow::Result<zen_agent_domain::PromptGuardVerdict> {
        let verdict = self
            .handles
            .prompt_guard
            .evaluate_prompt(PromptGuardRequest {
                workspace_id: session.workspace_id.clone(),
                session_id: Some(session.session_id.0.to_string()),
                task_id: Some(task_id.0.to_string()),
                source_kind,
                source_text: prompt_text.to_owned(),
            })
            .await?;

        self.append_runtime_event(
            &session.session_id,
            next_sequence_no,
            RuntimeEventKind::PromptGuardVerdictRecorded,
            serde_json::to_string(
                &PromptExecutionWorkflow::prompt_guard_verdict_recorded_payload(
                    task_id.0.to_string(),
                    &verdict,
                ),
            )?,
        )
        .await?;

        Ok(verdict)
    }

    async fn record_submit_evidence(
        &self,
        session: &SessionRecord,
        planned_task: &TaskRecord,
        gateway_ingress: Option<&crate::app::core_types::GatewayIngressContext>,
        channel_evidence: Option<&crate::app::core_types::ChannelPromptEvidenceInput>,
        next_sequence_no: &mut i64,
        recorded_at: time::OffsetDateTime,
    ) -> anyhow::Result<Option<ChannelPromptEvidenceSnapshot>> {
        if let Some(gateway_ingress) = gateway_ingress {
            self.handles
                .runtime_events
                .append_event(RuntimeEventRecord {
                    event_id: RuntimeEventId(Uuid::new_v4()),
                    session_id: session.session_id.clone(),
                    sequence_no: *next_sequence_no,
                    event_kind: RuntimeEventKind::GatewayIngressReceived,
                    payload_json: serde_json::to_string(
                        &PromptExecutionWorkflow::gateway_ingress_received_payload(
                            session.session_id.0.to_string(),
                            planned_task.task_id.0.to_string(),
                            gateway_ingress,
                        ),
                    )?,
                    recorded_at,
                })
                .await?;
            *next_sequence_no += 1;
        }

        let channel_evidence_snapshot = channel_evidence.map(|input| {
            PromptExecutionWorkflow::channel_prompt_evidence_snapshot(
                planned_task.task_id.0.to_string(),
                input,
            )
        });
        if let Some(channel_evidence) = channel_evidence_snapshot.as_ref() {
            self.handles
                .runtime_events
                .append_event(RuntimeEventRecord {
                    event_id: RuntimeEventId(Uuid::new_v4()),
                    session_id: session.session_id.clone(),
                    sequence_no: *next_sequence_no,
                    event_kind: RuntimeEventKind::ChannelPromptEvidenceRecorded,
                    payload_json: serde_json::to_string(
                        &PromptExecutionWorkflow::channel_prompt_evidence_recorded_payload(
                            channel_evidence,
                        ),
                    )?,
                    recorded_at,
                })
                .await?;
            if let Some(goal) = self.active_goal_for_session(&session.session_id).await? {
                let source_id = channel_evidence
                    .source_ingress_event_id
                    .as_deref()
                    .map(Uuid::parse_str)
                    .transpose()?
                    .unwrap_or(planned_task.task_id.0);
                self.record_goal_memory_link(
                    goal.goal_id,
                    GoalMemoryLinkKind::ChannelEvidence,
                    source_id.to_string(),
                    format!(
                        "Channel evidence from {} external message {} on thread {}",
                        channel_evidence.adapter_id,
                        channel_evidence.external_message_id,
                        channel_evidence.external_thread_id
                    ),
                    format!(
                        "CHANNEL_EVIDENCE:{}:{}",
                        channel_evidence.adapter_id, channel_evidence.external_message_id
                    ),
                    80,
                )
                .await?;
            }
            *next_sequence_no += 1;
        }

        Ok(channel_evidence_snapshot)
    }

    async fn record_submit_user_prompt(
        &self,
        session: &SessionRecord,
        prompt_text: &str,
        next_sequence_no: &mut i64,
        recorded_at: time::OffsetDateTime,
    ) -> anyhow::Result<()> {
        self.handles
            .runtime_events
            .append_event(RuntimeEventRecord {
                event_id: RuntimeEventId(Uuid::new_v4()),
                session_id: session.session_id.clone(),
                sequence_no: *next_sequence_no,
                event_kind: RuntimeEventKind::UserPromptSubmitted,
                payload_json: serde_json::to_string(
                    &PromptExecutionWorkflow::user_prompt_submitted_payload(prompt_text.to_owned()),
                )?,
                recorded_at,
            })
            .await?;
        *next_sequence_no += 1;
        self.observe_hook_lifecycle_best_effort(HookLifecycleEvent::UserPromptSubmitted)
            .await;
        Ok(())
    }

    async fn record_submit_skill_context(
        &self,
        session: &SessionRecord,
        planned_task: &TaskRecord,
        skill_resolution: &SkillAttachmentResolution,
        next_sequence_no: &mut i64,
    ) -> anyhow::Result<()> {
        for skipped in &skill_resolution.skipped {
            self.handles
                .runtime_events
                .append_event(RuntimeEventRecord {
                    event_id: RuntimeEventId(Uuid::new_v4()),
                    session_id: session.session_id.clone(),
                    sequence_no: *next_sequence_no,
                    event_kind: RuntimeEventKind::SkillContextSkipped,
                    payload_json: serde_json::to_string(
                        &PromptExecutionWorkflow::skill_context_skipped_payload(
                            planned_task.task_id.0.to_string(),
                            skipped,
                        ),
                    )?,
                    recorded_at: time::OffsetDateTime::now_utc(),
                })
                .await?;
            *next_sequence_no += 1;
        }

        for attachment in &skill_resolution.attached {
            self.handles
                .runtime_events
                .append_event(RuntimeEventRecord {
                    event_id: RuntimeEventId(Uuid::new_v4()),
                    session_id: session.session_id.clone(),
                    sequence_no: *next_sequence_no,
                    event_kind: RuntimeEventKind::SkillContextAttached,
                    payload_json: serde_json::to_string(
                        &PromptExecutionWorkflow::skill_context_attached_payload(
                            planned_task.task_id.0.to_string(),
                            attachment,
                        ),
                    )?,
                    recorded_at: time::OffsetDateTime::now_utc(),
                })
                .await?;
            if attachment.source == "lifecycle" {
                if let (Some(goal), Some(skill_version_id)) = (
                    self.active_goal_for_session(&session.session_id).await?,
                    attachment.skill_version_id.as_ref(),
                ) {
                    let skill_version_uuid = Uuid::parse_str(skill_version_id)?;
                    self.record_goal_memory_link(
                        goal.goal_id,
                        GoalMemoryLinkKind::SkillVersion,
                        skill_version_uuid.to_string(),
                        format!(
                            "Skill version {skill_version_id} attached to session {}",
                            session.session_id.0
                        ),
                        format!("SKILL_VERSION:{skill_version_id}"),
                        80,
                    )
                    .await?;
                }
            }
            *next_sequence_no += 1;
        }

        Ok(())
    }

    async fn build_prompt_context_snapshot_from_loaded_context(
        &self,
        session: &SessionRecord,
        prompt_context: SessionPromptContext,
        prompt_text: &str,
        skill_resolution: &SkillAttachmentResolution,
        channel_evidence: Option<ChannelPromptEvidenceSnapshot>,
        pressure_input: PromptPressureInput,
    ) -> anyhow::Result<crate::session::context_service::PromptContextSnapshot> {
        let skill_blocks = skill_resolution
            .attached
            .iter()
            .flat_map(|attachment| attachment.blocks.clone())
            .collect();
        self.build_prompt_context_snapshot_from_parts(
            session,
            prompt_context,
            prompt_text,
            skill_blocks,
            channel_evidence,
            pressure_input,
        )
        .await
    }

    async fn build_prompt_context_snapshot_from_parts(
        &self,
        session: &SessionRecord,
        prompt_context: SessionPromptContext,
        prompt_text: &str,
        skill_blocks: Vec<SkillContextBlock>,
        channel_evidence: Option<ChannelPromptEvidenceSnapshot>,
        pressure_input: PromptPressureInput,
    ) -> anyhow::Result<crate::session::context_service::PromptContextSnapshot> {
        let active_goal_id = self
            .active_goal_for_session(&session.session_id)
            .await?
            .map(|goal| goal.goal_id.0.to_string());
        let prompt_context_source_result = self
            .load_prompt_context(PromptContextSourceRequest {
                workspace_id: session.workspace_id.clone(),
                session_id: session.session_id.0.to_string(),
                active_goal_id,
                prompt_text: prompt_text.to_owned(),
            })
            .await;
        let (prompt_context_sources, profile_context_state, profile_context_note) =
            match prompt_context_source_result {
                Ok(prompt_context_sources) if prompt_context_sources.profile_facts.is_empty() => (
                    prompt_context_sources,
                    "skipped".to_owned(),
                    "no_profile_facts".to_owned(),
                ),
                Ok(prompt_context_sources) => {
                    (prompt_context_sources, "ok".to_owned(), "used".to_owned())
                }
                Err(_) => (
                    Default::default(),
                    "degraded".to_owned(),
                    "fallback_without_profile".to_owned(),
                ),
            };
        let memories = prompt_context_sources.memories;
        let memory_recall_state = prompt_context_sources.memory_recall_state;
        let memory_recall_error = prompt_context_sources.memory_recall_error;
        let memory_recall_note = prompt_context_sources.memory_recall_note;
        let memory_recall_summary = prompt_context_sources.memory_recall_summary;
        let memory_recall_citations = prompt_context_sources.memory_recall_citations;
        let profile_facts = prompt_context_sources.profile_facts;
        let skill_blocks = if skill_blocks.is_empty() {
            prompt_context_sources.skill_blocks
        } else {
            skill_blocks
        };
        let skill_index = crate::session::workflow::skill_context::load_skill_index_entries(
            &*self.handles.extensions,
        )
        .await;
        let mut recovery_note = build_recovery_note(
            &prompt_context,
            &memory_recall_state,
            memories.len(),
            &memory_recall_note,
            memory_recall_error,
        );
        if let Some(summary) = memory_recall_summary.as_deref() {
            recovery_note.push_str(" memory_recall_summary=");
            recovery_note.push_str(summary);
        }
        recovery_note.push_str(" profile_context=");
        recovery_note.push_str(&profile_context_state);
        recovery_note.push_str(" profile_facts=");
        recovery_note.push_str(&profile_facts.len().to_string());
        recovery_note.push_str(" profile_context_note=");
        recovery_note.push_str(&profile_context_note);
        let replay_events = self
            .build_replay_events_with_compacted_tool_outputs(&prompt_context.replay_events)
            .await?;
        let memory_evidence_chunks = prompt_context_sources.memory_evidence;
        crate::session::context_service::build_prompt_context_snapshot(
            crate::session::context_service::PromptContextBuildInput {
                workspace_id: &session.workspace_id,
                prompt_context,
                memories,
                memory_evidence_chunks,
                memory_recall_state,
                memory_recall_error,
                memory_recall_note,
                memory_recall_summary,
                memory_recall_citations,
                profile_facts,
                profile_context_state,
                profile_context_note,
                skill_blocks,
                skill_index,
                channel_evidence,
                replay_events,
                prompt_text,
                recovery_note,
                pressure_input,
            },
        )
    }

    async fn transition_task_and_record_runtime_event(
        &self,
        session_id: &SessionId,
        task: TaskRecord,
        next: TaskLifecycleState,
        reason: &str,
        task_events: &mut Vec<TaskEventRecord>,
        next_sequence_no: &mut i64,
    ) -> anyhow::Result<TaskRecord> {
        let previous = task.lifecycle_state.as_str().to_owned();
        let updated = self
            .transition_task_record_with_runtime_effects(task, next, reason, task_events)
            .await?;
        self.append_task_state_changed_event(
            session_id,
            next_sequence_no,
            &updated.task_id,
            &previous,
            updated.lifecycle_state.as_str(),
            reason,
        )
        .await?;
        if is_terminal_task_state(&updated.lifecycle_state) {
            self.fire_task_outcome_watch_triggers(
                &updated.task_id,
                &updated.lifecycle_state,
                time::OffsetDateTime::now_utc(),
            )
            .await?;
        }
        Ok(updated)
    }

    async fn create_prompt_approval_request(
        &self,
        session: SessionRecord,
        sequence_start: i64,
        prompt_text: String,
        executing_task: TaskRecord,
        mut task_events: Vec<TaskEventRecord>,
        requested_action: String,
    ) -> anyhow::Result<SubmitPromptResult> {
        let mut next_sequence_no = sequence_start;
        let now = time::OffsetDateTime::now_utc();
        let approval = self
            .handles
            .approvals
            .create_approval_request(ApprovalRequestRecord {
                approval_request_id: ApprovalRequestId(Uuid::new_v4()),
                task_id: executing_task.task_id.clone(),
                session_id: session.session_id.clone(),
                requested_action: requested_action.clone(),
                reason: format!("approval required for prompt: {prompt_text}"),
                safety_context: None,
                approval_pattern_key: None,
                operator_explanation: None,
                approval_state: ApprovalRequestState::Pending,
                resolution_note: None,
                created_at: now,
                updated_at: now,
                resolved_at: None,
            })
            .await?;
        let waiting_task = self
            .transition_task_and_record_runtime_event(
                &session.session_id,
                executing_task,
                TaskLifecycleState::WaitingApproval,
                "approval requested",
                &mut task_events,
                &mut next_sequence_no,
            )
            .await?;
        let approval_event = self
            .append_runtime_event(
                &session.session_id,
                &mut next_sequence_no,
                RuntimeEventKind::ApprovalRequired,
                serde_json::to_string(&PromptExecutionWorkflow::approval_required_payload(
                    approval.approval_request_id.0.to_string(),
                    waiting_task.task_id.0.to_string(),
                    approval.requested_action.clone(),
                    approval.reason.clone(),
                ))?,
            )
            .await?;
        Ok(SubmitPromptResult {
            session_id: session.session_id.0.to_string(),
            lifecycle_state: session.lifecycle_state.as_str().to_owned(),
            workspace_id: session.workspace_id,
            assistant_text: String::new(),
            runtime_event_count: (next_sequence_no - 1) as usize,
            last_event_type: Some(approval_event.event_kind.as_str().to_owned()),
            task_id: waiting_task.task_id.0.to_string(),
            task_lifecycle_state: waiting_task.lifecycle_state.as_str().to_owned(),
            approval_request_id: Some(approval.approval_request_id.0.to_string()),
            approval_request_state: Some(approval.approval_state.as_str().to_owned()),
            background_job_id: None,
            background_job_state: None,
        })
    }

    async fn execute_tool_prompt(
        &self,
        session: SessionRecord,
        sequence_start: i64,
        executing_task: TaskRecord,
        mut task_events: Vec<TaskEventRecord>,
        tool_prompt: ParsedToolPrompt,
    ) -> anyhow::Result<SubmitPromptResult> {
        let mut outcome = self
            .execute_tool_call(
                self,
                ExecuteToolCallInput {
                    session: session.clone(),
                    task: executing_task,
                    tool_call: ModelToolCall {
                        tool_call_id: Uuid::new_v4().to_string(),
                        tool_name: tool_prompt.requested_tool_name,
                        arguments_json: tool_prompt.input_json,
                    },
                    sequence_start,
                    completion_mode: "tool_prompt".to_owned(),
                },
            )
            .await?;
        if let RegisteredToolCallAppOutcome::Executed(executed) = &mut outcome {
            self.compact_executed_tool_outcome_for_replay(&session, executed)
                .await?;
            self.apply_recommended_tool_transition_for_model(&session.session_id, executed)
                .await?;
        }
        match &outcome {
            RegisteredToolCallAppOutcome::Executed(executed) => {
                task_events = self.list_task_event_records(&executed.task.task_id).await?;
            }
            RegisteredToolCallAppOutcome::WaitingApproval(_) => {}
        }
        match outcome {
            RegisteredToolCallAppOutcome::WaitingApproval(approval) => Ok(SubmitPromptResult {
                session_id: session.session_id.0.to_string(),
                lifecycle_state: session.lifecycle_state.as_str().to_owned(),
                workspace_id: session.workspace_id,
                assistant_text: String::new(),
                runtime_event_count: (sequence_start + 1) as usize,
                last_event_type: Some("ApprovalRequired".to_owned()),
                task_id: approval.task_id,
                task_lifecycle_state: "WAITING_APPROVAL".to_owned(),
                approval_request_id: Some(approval.approval_request_id),
                approval_request_state: Some(approval.approval_state),
                background_job_id: None,
                background_job_state: None,
            }),
            RegisteredToolCallAppOutcome::Executed(outcome) => {
                let mut next_sequence_no = outcome.next_sequence_no;
                let completed =
                    ModelAssistantCompletionService::complete_final_assistant_model_turn(
                        self,
                        FinalAssistantCompletionInput::stub_tool_completion(
                            session.clone(),
                            outcome.task,
                            format!("stub-tool: {}", outcome.tool_result_message.content),
                        ),
                        &mut task_events,
                        &mut next_sequence_no,
                    )
                    .await?;

                Ok(SubmitPromptResult {
                    session_id: session.session_id.0.to_string(),
                    lifecycle_state: session.lifecycle_state.as_str().to_owned(),
                    workspace_id: session.workspace_id,
                    assistant_text: completed.assistant_text,
                    runtime_event_count: completed.runtime_event_count,
                    last_event_type: completed.last_event_type,
                    task_id: completed.task_id,
                    task_lifecycle_state: completed.task_lifecycle_state,
                    approval_request_id: None,
                    approval_request_state: None,
                    background_job_id: None,
                    background_job_state: None,
                })
            }
        }
    }

    fn prompt_pressure_input(&self, events: &[RuntimeEventRecord]) -> PromptPressureInput {
        let metadata = self.handles.chat_model.capability_metadata();
        let latest_usage = latest_provider_usage_payload(events);
        PromptPressureInput {
            provider_max_context_units: metadata.max_context_units,
            latest_usage_total_tokens: latest_usage.as_ref().and_then(|payload| {
                payload.total_tokens.or_else(|| {
                    match (payload.input_tokens, payload.output_tokens) {
                        (Some(input), Some(output)) => Some(input.saturating_add(output)),
                        _ => None,
                    }
                })
            }),
            latest_usage_summary: latest_usage.as_ref().map(format_provider_usage_calibration),
        }
    }

    async fn emit_context_signal(
        &self,
        session_id: &SessionId,
        next_sequence_no: &mut i64,
        task_id: &TaskId,
        trace: &PromptAssemblyTrace,
    ) -> anyhow::Result<()> {
        self.append_runtime_event(
            session_id,
            next_sequence_no,
            RuntimeEventKind::ContextSignalEmitted,
            serde_json::to_string(&PromptExecutionWorkflow::context_signal_emitted_payload(
                task_id.0.to_string(),
                trace,
            ))?,
        )
        .await?;
        Ok(())
    }

    async fn record_provider_usage_and_cost(
        &self,
        session_id: &SessionId,
        task_id: &str,
        next_sequence_no: &mut i64,
        metadata: &ChatModelCapabilityMetadata,
        input_tokens: Option<u32>,
        output_tokens: Option<u32>,
        total_tokens: Option<u32>,
    ) -> anyhow::Result<()> {
        self.append_runtime_event(
            session_id,
            next_sequence_no,
            RuntimeEventKind::ProviderUsageRecorded,
            serde_json::to_string(&PromptExecutionWorkflow::provider_usage_recorded_payload(
                task_id.to_owned(),
                metadata,
                input_tokens,
                output_tokens,
                total_tokens,
            ))?,
        )
        .await?;

        let cost = self
            .options
            .provider_cost_estimator
            .as_ref()
            .map(|estimator| {
                estimator(ProviderCostEstimateRequest {
                    provider: metadata.provider.clone(),
                    model: metadata.model.clone(),
                    input_tokens,
                    output_tokens,
                    total_tokens,
                })
            })
            .unwrap_or_else(|| ProviderCostEstimate {
                currency: String::new(),
                input_microunits: None,
                output_microunits: None,
                total_microunits: None,
                state: "cost_unknown".to_owned(),
                reason: "provider_cost_catalog_unavailable".to_owned(),
            });

        self.append_runtime_event(
            session_id,
            next_sequence_no,
            RuntimeEventKind::ProviderCostEstimated,
            serde_json::to_string(&PromptExecutionWorkflow::provider_cost_estimated_payload(
                task_id.to_owned(),
                metadata,
                &cost,
            ))?,
        )
        .await?;

        Ok(())
    }
}

fn latest_provider_usage_payload(
    events: &[RuntimeEventRecord],
) -> Option<ProviderUsageRecordedPayload> {
    events.iter().rev().find_map(|event| {
        if event.event_kind != RuntimeEventKind::ProviderUsageRecorded {
            return None;
        }
        serde_json::from_str::<ProviderUsageRecordedPayload>(&event.payload_json).ok()
    })
}

fn latest_provider_error_payload(
    events: &[RuntimeEventRecord],
) -> Option<ProviderErrorClassifiedPayload> {
    events
        .iter()
        .rev()
        .find(|event| event.event_kind == RuntimeEventKind::ProviderErrorClassified)
        .and_then(|event| {
            serde_json::from_str::<ProviderErrorClassifiedPayload>(&event.payload_json).ok()
        })
}

fn latest_assistant_text(runtime_events: &[RuntimeEventRecord]) -> Option<String> {
    runtime_events.iter().rev().find_map(|event| {
        if event.event_kind != RuntimeEventKind::AssistantTurnCompleted {
            return None;
        }
        serde_json::from_str::<AssistantTurnCompletedPayload>(&event.payload_json)
            .ok()
            .map(|payload| payload.assistant_text)
    })
}

fn derive_terminal_profile_key(
    experience: &ExperienceRecord,
    task_input_text: &str,
) -> Option<String> {
    let lower = task_input_text.to_ascii_lowercase();
    if lower.contains("concise") && lower.contains("plan") {
        Some("preference.output.concise_plans".to_owned())
    } else if experience
        .signals
        .iter()
        .any(|signal| signal.kind.as_str() == "approval_denied")
    {
        Some("risk.approval.denied_actions".to_owned())
    } else if lower.contains("cargo test")
        || lower.contains("pytest")
        || lower.contains("workspace")
    {
        Some("workspace.default.validation_commands".to_owned())
    } else {
        None
    }
}

fn classify_memory_error_category(message: &str) -> MemoryFailureCategory {
    let lower = message.to_ascii_lowercase();
    if lower.contains("sqlite") || lower.contains("database") || lower.contains("sql") {
        MemoryFailureCategory::Store
    } else if lower.contains("validation") || lower.contains("invalid") || lower.contains("must ") {
        MemoryFailureCategory::Validation
    } else if lower.contains("io") || lower.contains("path") || lower.contains("file") {
        MemoryFailureCategory::Io
    } else {
        MemoryFailureCategory::Unknown
    }
}

fn compression_layer_from_str(value: &str) -> Option<CompressionLayer> {
    match value {
        "session_memory_checkpoint" => Some(CompressionLayer::SessionMemoryCheckpoint),
        "reactive_retry_compaction" => Some(CompressionLayer::ReactiveRetryCompaction),
        _ => None,
    }
}

fn build_recovery_note(
    prompt_context: &SessionPromptContext,
    memory_recall_state: &str,
    memory_recall_count: usize,
    memory_recall_note: &str,
    memory_recall_error: Option<MemoryFailureCategory>,
) -> String {
    let mut note = match prompt_context.through_sequence_no {
        Some(through_sequence_no) => format!(
            "projection={} through={} memory_recall={}",
            prompt_context.projection_source, through_sequence_no, memory_recall_state
        ),
        None => format!(
            "projection={} memory_recall={}",
            prompt_context.projection_source, memory_recall_state
        ),
    };
    if let Some(layer) = prompt_context.checkpoint_layer.as_deref() {
        note.push_str(" checkpoint=");
        note.push_str(layer);
        if let Some((first, last)) = prompt_context.checkpoint_source_range {
            note.push_str(" source_range=");
            note.push_str(&first.to_string());
            note.push_str("..");
            note.push_str(&last.to_string());
        }
    }
    note.push_str(" memory_recall_count=");
    note.push_str(&memory_recall_count.to_string());
    note.push_str(" memory_recall_note=");
    note.push_str(memory_recall_note);
    if let Some(error_category) = memory_recall_error {
        note.push_str(" memory_recall_error=");
        note.push_str(error_category.as_str());
    }
    note
}

fn is_terminal_task_state(state: &TaskLifecycleState) -> bool {
    matches!(
        state,
        TaskLifecycleState::Completed | TaskLifecycleState::Failed | TaskLifecycleState::Canceled
    )
}

fn format_provider_usage_calibration(payload: &ProviderUsageRecordedPayload) -> String {
    format!(
        "provider={} model={} total={}",
        payload.provider,
        payload.model,
        option_u32_label(payload.total_tokens)
    )
}

fn option_u32_label(value: Option<u32>) -> String {
    value
        .map(|value| value.to_string())
        .unwrap_or_else(|| "unknown".to_owned())
}

#[async_trait]
impl ModelChatRequestRuntimePort for RuntimeArchitecture {
    fn model_supports_streaming(&self) -> bool {
        self.handles.chat_model.supports_streaming()
    }

    async fn complete_model_request(
        &self,
        request: ChatCompletionRequest,
    ) -> anyhow::Result<ChatCompletionResult> {
        self.handles.chat_model.complete(request).await
    }

    async fn stream_model_request(
        &self,
        request: ChatCompletionRequest,
    ) -> anyhow::Result<ChatModelStream> {
        self.handles.chat_model.stream(request).await
    }

    async fn record_stream_assistant_delta(
        &self,
        session_id: &SessionId,
        task_id: &str,
        next_sequence_no: &mut i64,
        delta: String,
        delta_index: u32,
    ) -> anyhow::Result<()> {
        self.append_runtime_event(
            session_id,
            next_sequence_no,
            RuntimeEventKind::AssistantDelta,
            serde_json::to_string(&PromptExecutionWorkflow::assistant_delta_payload(
                task_id.to_owned(),
                delta,
                delta_index,
                false,
            ))?,
        )
        .await?;
        Ok(())
    }

    async fn record_stream_assistant_thinking_delta(
        &self,
        session_id: &SessionId,
        task_id: &str,
        next_sequence_no: &mut i64,
        delta: String,
        delta_index: u32,
    ) -> anyhow::Result<()> {
        self.append_runtime_event(
            session_id,
            next_sequence_no,
            RuntimeEventKind::AssistantThinkingDelta,
            serde_json::to_string(&PromptExecutionWorkflow::assistant_thinking_delta_payload(
                task_id.to_owned(),
                delta,
                delta_index,
            ))?,
        )
        .await?;
        Ok(())
    }

    async fn record_stream_provider_usage(
        &self,
        session_id: &SessionId,
        task_id: &str,
        next_sequence_no: &mut i64,
        metadata: &ChatModelCapabilityMetadata,
        input_tokens: Option<u32>,
        output_tokens: Option<u32>,
        total_tokens: Option<u32>,
    ) -> anyhow::Result<()> {
        self.record_provider_usage_and_cost(
            session_id,
            task_id,
            next_sequence_no,
            metadata,
            input_tokens,
            output_tokens,
            total_tokens,
        )
        .await
    }
}

#[async_trait]
impl ModelCompletionRetryRuntimePort for RuntimeArchitecture {
    async fn execute_model_completion_request(
        &self,
        session: &SessionRecord,
        executing_task: &TaskRecord,
        next_sequence_no: &mut i64,
        metadata: &ChatModelCapabilityMetadata,
        request: ChatCompletionRequest,
    ) -> anyhow::Result<ChatCompletionResult> {
        ModelChatRequestService::execute_chat_model_request(
            self,
            ModelChatRequestInput {
                session_id: session.session_id.clone(),
                task_id: executing_task.task_id.0.to_string(),
                metadata: metadata.clone(),
                request,
            },
            next_sequence_no,
        )
        .await
    }

    async fn record_provider_error_classified(
        &self,
        session: &SessionRecord,
        executing_task: &TaskRecord,
        next_sequence_no: &mut i64,
        metadata: &ChatModelCapabilityMetadata,
        normalized: &NormalizedProviderError,
    ) -> anyhow::Result<()> {
        self.append_runtime_event(
            &session.session_id,
            next_sequence_no,
            RuntimeEventKind::ProviderErrorClassified,
            serde_json::to_string(&PromptExecutionWorkflow::provider_error_classified_payload(
                executing_task.task_id.0.to_string(),
                metadata.provider.clone(),
                metadata.model.clone(),
                normalized,
            ))?,
        )
        .await?;
        Ok(())
    }

    async fn fail_model_completion_task(
        &self,
        executing_task: TaskRecord,
        task_events: &mut Vec<TaskEventRecord>,
    ) {
        if let Ok(updated) = self
            .transition_task_record(
                executing_task,
                TaskLifecycleState::Failed,
                "model completion failed",
            )
            .await
        {
            if let Ok(updated_events) = self
                .handles
                .task_events
                .list_task_events(&updated.task_id)
                .await
            {
                *task_events = updated_events;
            }
        }
    }

    async fn latest_reactive_retry_checkpoint(
        &self,
        session: &SessionRecord,
    ) -> Option<CompactionCheckpointRecord> {
        self.handles
            .context_projections
            .get_latest_compaction_checkpoint(&session.session_id)
            .await
            .ok()
            .flatten()
    }

    fn prepare_reactive_retry_compaction(
        &self,
        session: &SessionRecord,
        executing_task: &TaskRecord,
        normalized: &NormalizedProviderError,
        latest_checkpoint: Option<&CompactionCheckpointRecord>,
        messages: &[ModelMessage],
    ) -> anyhow::Result<PreparedReactiveRetryCompaction> {
        prepare_reactive_retry_compaction(
            session.session_id.clone(),
            &executing_task.task_id.0.to_string(),
            &normalized.message,
            latest_checkpoint,
            messages,
        )
    }

    async fn apply_reactive_retry_compaction(
        &self,
        session: &SessionRecord,
        prepared_retry: &mut PreparedReactiveRetryCompaction,
    ) -> anyhow::Result<()> {
        if !self.options.llm_compaction_policy.enabled {
            return Ok(());
        }
        let deterministic_summary = prepared_retry
            .retry_messages
            .first()
            .and_then(|message| {
                message
                    .content
                    .split("REACTIVE RETRY COMPACTION")
                    .nth(1)
                    .map(|suffix| format!("REACTIVE RETRY COMPACTION{suffix}"))
            })
            .unwrap_or_else(|| "REACTIVE RETRY COMPACTION".to_owned());
        let source_sequence_start = prepared_retry.checkpoint.evidence.source_sequence_start;
        let source_sequence_end = prepared_retry.checkpoint.evidence.source_sequence_end;
        let request = crate::session::workflow::compression::CompactionSummarizerRequest {
            layer: CompressionLayer::ReactiveRetryCompaction,
            source_sequence_start,
            source_sequence_end,
            source_summaries: vec![deterministic_summary.clone()],
            retention_policy: "retain_checkpoint_context_for_single_retry".to_owned(),
            dropped_policy: "drop_redundant_prompt_context_for_retry".to_owned(),
            max_input_units: self.options.llm_compaction_policy.max_input_units,
            max_output_units: self.options.llm_compaction_policy.max_output_units,
            provider_label: Some(self.handles.chat_model.provider_label()),
            model_label: Some(self.handles.chat_model.model_label()),
        };
        let summarizer = StubLlmCompactionSummarizer::new(format!(
            "LLM COMPACTION CHECKPOINT\n- layer=reactive_retry_compaction\n- source_range={}..{}\n- source=stub",
            source_sequence_start, source_sequence_end
        ));
        let output = apply_llm_compaction_summary(
            &*self.handles.context_projections,
            &summarizer,
            ApplyLlmCompactionInput {
                session_id: session.session_id.clone(),
                decision_layer: CompressionLayer::ReactiveRetryCompaction,
                checkpoint_id: Some(prepared_retry.checkpoint.evidence.checkpoint_id.clone()),
                deterministic_summary_text: deterministic_summary.clone(),
                summarizer_request: request,
                policy: &self.options.llm_compaction_policy,
                breaker_policy: &self.options.llm_compaction_breaker_policy,
                provider_label: Some(self.handles.chat_model.provider_label()),
                model_label: Some(self.handles.chat_model.model_label()),
                now: time::OffsetDateTime::now_utc(),
            },
        )
        .await?;
        prepared_retry.replace_summary_text(&deterministic_summary, &output.summary_text);
        Ok(())
    }

    async fn store_reactive_retry_checkpoint(
        &self,
        prepared_retry: &PreparedReactiveRetryCompaction,
    ) {
        let _ = self
            .handles
            .context_projections
            .insert_compaction_checkpoint(prepared_retry.checkpoint.clone())
            .await;
        self.observe_hook_lifecycle_best_effort(HookLifecycleEvent::CompactionCheckpoint)
            .await;
    }

    async fn record_reactive_retry_attempt(
        &self,
        session: &SessionRecord,
        next_sequence_no: &mut i64,
        payload: ReactiveRetryAttemptRecordedPayload,
    ) -> anyhow::Result<()> {
        self.append_runtime_event(
            &session.session_id,
            next_sequence_no,
            RuntimeEventKind::ReactiveRetryAttemptRecorded,
            serde_json::to_string(&payload)?,
        )
        .await?;
        Ok(())
    }

    async fn record_retry_model_call_started(
        &self,
        session: &SessionRecord,
        executing_task: &TaskRecord,
        next_sequence_no: &mut i64,
        metadata: &ChatModelCapabilityMetadata,
    ) -> anyhow::Result<()> {
        self.append_runtime_event(
            &session.session_id,
            next_sequence_no,
            RuntimeEventKind::ModelCallStarted,
            serde_json::to_string(&PromptExecutionWorkflow::model_call_started_payload(
                executing_task.task_id.0.to_string(),
                metadata,
            ))?,
        )
        .await?;
        Ok(())
    }
}

#[async_trait]
impl ModelAssistantCompletionRuntimePort for RuntimeArchitecture {
    async fn persist_final_assistant_turn(
        &self,
        session: &SessionRecord,
        executing_task: TaskRecord,
        task_events: &mut Vec<TaskEventRecord>,
        next_sequence_no: &mut i64,
        assistant_text: String,
        completion_reason: &'static str,
        write_assistant_delta: Option<bool>,
    ) -> anyhow::Result<ToolExecutionAppOutcome> {
        let previous_state = executing_task.lifecycle_state.as_str().to_owned();
        let write_assistant_delta =
            write_assistant_delta.unwrap_or_else(|| !self.handles.chat_model.supports_streaming());
        if write_assistant_delta {
            self.append_runtime_event(
                &session.session_id,
                next_sequence_no,
                RuntimeEventKind::AssistantDelta,
                serde_json::to_string(&PromptExecutionWorkflow::assistant_delta_payload(
                    executing_task.task_id.0.to_string(),
                    assistant_text.clone(),
                    0,
                    true,
                ))?,
            )
            .await?;
        }
        self.append_runtime_event(
            &session.session_id,
            next_sequence_no,
            RuntimeEventKind::ModelCallCompleted,
            serde_json::to_string(&PromptExecutionWorkflow::model_call_completed_payload(
                executing_task.task_id.0.to_string(),
                "SUCCEEDED",
                assistant_text.len(),
            ))?,
        )
        .await?;
        self.append_runtime_event(
            &session.session_id,
            next_sequence_no,
            RuntimeEventKind::AssistantTurnCompleted,
            serde_json::to_string(&PromptExecutionWorkflow::assistant_turn_completed_payload(
                assistant_text.clone(),
            ))?,
        )
        .await?;
        self.observe_hook_lifecycle_best_effort(HookLifecycleEvent::AssistantTurnCompleted)
            .await;
        let completed_task = self
            .transition_task_record_with_runtime_effects(
                executing_task,
                TaskLifecycleState::Completed,
                completion_reason,
                task_events,
            )
            .await?;
        self.append_task_state_changed_event(
            &session.session_id,
            next_sequence_no,
            &completed_task.task_id,
            &previous_state,
            completed_task.lifecycle_state.as_str(),
            completion_reason,
        )
        .await?;
        self.fire_task_outcome_watch_triggers(
            &completed_task.task_id,
            &completed_task.lifecycle_state,
            time::OffsetDateTime::now_utc(),
        )
        .await?;
        Ok(ToolExecutionAppOutcome {
            task: completed_task,
            assistant_text,
            runtime_event_count: (*next_sequence_no - 1) as usize,
            last_event_type: RuntimeEventKind::TaskStateChanged.as_str().to_owned(),
        })
    }
}

#[async_trait]
impl ModelToolCallRuntimePort for RuntimeArchitecture {
    async fn fail_model_tool_calls_task(
        &self,
        executing_task: TaskRecord,
        reason: &'static str,
        task_events: &mut Vec<TaskEventRecord>,
    ) {
        let _ = self
            .transition_task_record_with_runtime_effects(
                executing_task,
                TaskLifecycleState::Failed,
                reason,
                task_events,
            )
            .await;
    }

    async fn record_model_tool_calls_completed(
        &self,
        session: &SessionRecord,
        executing_task: &TaskRecord,
        next_sequence_no: &mut i64,
    ) -> anyhow::Result<()> {
        self.append_runtime_event(
            &session.session_id,
            next_sequence_no,
            RuntimeEventKind::ModelCallCompleted,
            serde_json::to_string(&PromptExecutionWorkflow::model_call_completed_payload(
                executing_task.task_id.0.to_string(),
                "TOOL_CALLS",
                0,
            ))?,
        )
        .await?;
        Ok(())
    }

    async fn execute_model_requested_tool_call(
        &self,
        session: SessionRecord,
        executing_task: TaskRecord,
        task_events: &mut Vec<TaskEventRecord>,
        tool_call: ModelToolCall,
        next_sequence_no: i64,
    ) -> anyhow::Result<RegisteredToolCallAppOutcome> {
        let mut outcome = match self
            .execute_tool_runtime_call(ExecuteToolCallInput {
                session: session.clone(),
                task: executing_task,
                tool_call,
                sequence_start: next_sequence_no,
                completion_mode: "model_turn_loop".to_owned(),
            })
            .await?
        {
            ToolCallExecutionOutcome::Completed(outcome) => outcome,
            ToolCallExecutionOutcome::Failed(failure) => {
                return self.apply_model_tool_failure(failure).await;
            }
        };
        if let RegisteredToolCallAppOutcome::Executed(executed) = &mut outcome {
            self.apply_pending_model_tool_transitions(executed).await?;
            self.compact_executed_tool_outcome_for_replay(&session, executed)
                .await?;
            self.apply_recommended_tool_transition_for_model(&session.session_id, executed)
                .await?;
        }
        match &outcome {
            RegisteredToolCallAppOutcome::Executed(executed) => {
                *task_events = self.list_task_event_records(&executed.task.task_id).await?;
            }
            RegisteredToolCallAppOutcome::WaitingApproval(approval) => {
                let task_id = TaskId(Uuid::parse_str(&approval.task_id)?);
                *task_events = self.list_task_event_records(&task_id).await?;
            }
        }
        Ok(outcome)
    }
}

#[async_trait]
impl ModelTurnLoopRuntimePort for RuntimeArchitecture {
    async fn emit_repeated_model_loop_context_signal(
        &self,
        session: &SessionRecord,
        executing_task: &TaskRecord,
        messages: &[ModelMessage],
        next_sequence_no: &mut i64,
    ) -> anyhow::Result<()> {
        ModelLoopContextService::emit_repeated_model_loop_context_signal(
            self,
            ModelLoopContextSignalInput {
                session: session.clone(),
                executing_task: executing_task.clone(),
                messages: messages.to_vec(),
            },
            next_sequence_no,
        )
        .await
    }

    async fn prepare_model_call_start(
        &self,
        session: &SessionRecord,
        executing_task: &TaskRecord,
        task_events: &mut Vec<TaskEventRecord>,
        next_sequence_no: &mut i64,
        prompt_mode: crate::app::core_types::PromptExecutionMode,
    ) -> anyhow::Result<(ChatModelCapabilityMetadata, Vec<zen_agent_domain::ToolSpec>)> {
        let outcome = ModelCallStartService::prepare_model_call_start(
            self,
            ModelCallStartInput {
                session: session.clone(),
                executing_task: executing_task.clone(),
                prompt_mode,
            },
            task_events,
            next_sequence_no,
        )
        .await?;
        Ok((outcome.metadata, outcome.tools))
    }

    async fn execute_model_completion_with_reactive_retry(
        &self,
        session: &SessionRecord,
        executing_task: &TaskRecord,
        task_events: &mut Vec<TaskEventRecord>,
        messages: &[ModelMessage],
        next_sequence_no: &mut i64,
        metadata: &ChatModelCapabilityMetadata,
        tools: Vec<zen_agent_domain::ToolSpec>,
    ) -> anyhow::Result<ChatCompletionResult> {
        ModelCompletionRetryService::execute_model_completion_with_reactive_retry(
            self,
            ModelCompletionRetryInput {
                session: session.clone(),
                executing_task: executing_task.clone(),
                messages: messages.to_vec(),
                metadata: metadata.clone(),
                tools,
            },
            task_events,
            next_sequence_no,
        )
        .await
    }

    async fn complete_final_assistant_model_turn(
        &self,
        session: &SessionRecord,
        executing_task: TaskRecord,
        task_events: &mut Vec<TaskEventRecord>,
        next_sequence_no: &mut i64,
        assistant_text: String,
    ) -> anyhow::Result<SubmitPromptResult> {
        ModelAssistantCompletionService::complete_final_assistant_model_turn(
            self,
            FinalAssistantCompletionInput::model_assistant(
                session.clone(),
                executing_task,
                assistant_text,
            ),
            task_events,
            next_sequence_no,
        )
        .await
    }

    async fn handle_model_tool_calls_outcome(
        &self,
        input: ModelToolCallsOutcomeInput,
        task_events: &mut Vec<TaskEventRecord>,
        messages: &mut Vec<ModelMessage>,
        next_sequence_no: &mut i64,
    ) -> anyhow::Result<LegacyModelToolCallsOutcome> {
        ModelToolCallOutcomeService::handle_model_tool_calls_outcome(
            self,
            input,
            task_events,
            messages,
            next_sequence_no,
        )
        .await
    }

    async fn fail_exhausted_model_tool_loop(
        &self,
        executing_task: TaskRecord,
        task_events: &mut Vec<TaskEventRecord>,
    ) -> anyhow::Result<SubmitPromptResult> {
        ModelLoopControlService::fail_exhausted_model_tool_loop(
            self,
            ModelLoopExhaustedInput { executing_task },
            task_events,
        )
        .await?;
        unreachable!("model loop exhaustion service always returns an error")
    }
}

#[async_trait]
impl ApprovedToolContinuationRuntimePort for RuntimeArchitecture {
    async fn prepare_approved_tool_continuation(
        &self,
        resolution: ApprovalResponseResolution,
    ) -> anyhow::Result<crate::app::core_types::ApprovedToolContinuationPreparation> {
        self.prepare_approved_tool_continuation(resolution).await
    }

    async fn load_approved_tool_session(
        &self,
        session_id: &SessionId,
    ) -> anyhow::Result<SessionRecord> {
        self.handles
            .sessions
            .get_session(session_id)
            .await?
            .ok_or_else(|| anyhow!("session not found"))
    }

    async fn execute_approved_tool_call(
        &self,
        input: ApprovedToolContinuationInput,
    ) -> anyhow::Result<RegisteredToolExecutionOutcome> {
        let mut outcome = match self.execute_approved_tool_runtime_call(input).await? {
            RegisteredToolExecutionResult::Executed(outcome) => outcome,
            RegisteredToolExecutionResult::Failed(failure) => {
                return self.apply_model_tool_failure(failure).await;
            }
        };
        self.apply_pending_model_tool_transitions(&mut outcome)
            .await?;
        Ok(outcome)
    }

    async fn compact_approved_tool_outcome_for_replay(
        &self,
        session: &SessionRecord,
        outcome: &mut RegisteredToolExecutionOutcome,
    ) -> anyhow::Result<()> {
        self.compact_executed_tool_outcome_for_replay(session, outcome)
            .await
    }

    async fn apply_approved_tool_transition(
        &self,
        session_id: &SessionId,
        outcome: &mut RegisteredToolExecutionOutcome,
    ) -> anyhow::Result<()> {
        self.apply_recommended_tool_transition_for_model(session_id, outcome)
            .await
    }

    async fn list_approved_tool_task_events(
        &self,
        task: &TaskRecord,
    ) -> anyhow::Result<Vec<TaskEventRecord>> {
        self.list_task_event_records(&task.task_id).await
    }

    async fn continue_approved_tool_model_loop(
        &self,
        replay: ApprovedToolModelLoopReplay,
        next_sequence_no: i64,
        task_events: &mut Vec<TaskEventRecord>,
    ) -> anyhow::Result<TaskRecord> {
        let continued = ModelTurnLoopService::execute_model_turn_loop(
            self,
            ModelTurnLoopInput {
                session: replay.session,
                executing_task: replay.executing_task,
                messages: replay.messages,
                next_sequence_no,
                prompt_mode: crate::app::core_types::PromptExecutionMode::Normal,
                initial_completion: None,
            },
            task_events,
        )
        .await?;
        let continued_task_id = TaskId(
            Uuid::parse_str(&continued.task_id)
                .map_err(|error| anyhow!("invalid continued task id: {error}"))?,
        );
        self.get_task_record(&continued_task_id)
            .await?
            .ok_or_else(|| anyhow!("continued task not found"))
    }

    async fn complete_stub_tool_result(
        &self,
        session: SessionRecord,
        outcome: RegisteredToolExecutionOutcome,
        task_events: &mut Vec<TaskEventRecord>,
    ) -> anyhow::Result<ApprovedToolContinuationTaskOutcome> {
        let mut next_sequence_no = outcome.next_sequence_no;
        let completed = ModelAssistantCompletionService::complete_final_assistant_model_turn(
            self,
            FinalAssistantCompletionInput::stub_tool_completion(
                session,
                outcome.task,
                format!("stub-tool: {}", outcome.tool_result_message.content),
            ),
            task_events,
            &mut next_sequence_no,
        )
        .await?;
        Ok(ApprovedToolContinuationTaskOutcome {
            task_id: completed.task_id,
            task_lifecycle_state: completed.task_lifecycle_state,
        })
    }

    async fn load_approved_tool_prompt_context(
        &self,
        session: &SessionRecord,
    ) -> anyhow::Result<SessionPromptContext> {
        load_or_rebuild_session_prompt_context(
            &session.session_id,
            &session.workspace_id,
            &*self.handles.runtime_events,
            &*self.handles.context_projections,
            &ContextCompressionPolicy::for_p4_m2(),
        )
        .await
    }

    async fn load_approved_tool_memory_context(
        &self,
        session: &SessionRecord,
    ) -> ApprovedToolMemoryContext {
        match self
            .handles
            .memories
            .list_memories_for_context(&session.workspace_id, Some(&session.session_id))
            .await
        {
            Ok(memories) if memories.is_empty() => ApprovedToolMemoryContext {
                memories,
                recall_state: MemoryRuntimeState::Skipped.as_note_str().to_owned(),
                recall_error: None,
                recall_note: "no_memory_blocks".to_owned(),
            },
            Ok(memories) => ApprovedToolMemoryContext {
                memories,
                recall_state: MemoryRuntimeState::Ok.as_note_str().to_owned(),
                recall_error: None,
                recall_note: "used".to_owned(),
            },
            Err(error) => ApprovedToolMemoryContext {
                memories: Vec::<MemoryRecord>::new(),
                recall_state: MemoryRuntimeState::Degraded.as_note_str().to_owned(),
                recall_error: Some(classify_memory_error_category(&error.to_string())),
                recall_note: "fallback_without_memory".to_owned(),
            },
        }
    }

    async fn load_approved_tool_profile_context(
        &self,
        session: &SessionRecord,
    ) -> ApprovedToolProfileContext {
        match self
            .handles
            .profiles
            .list_active_profile_facts_for_context(&session.workspace_id, 16)
            .await
        {
            Ok(profile_facts) if profile_facts.is_empty() => ApprovedToolProfileContext {
                profile_facts,
                context_state: "skipped".to_owned(),
                context_note: "no_profile_facts".to_owned(),
            },
            Ok(profile_facts) => ApprovedToolProfileContext {
                profile_facts,
                context_state: "ok".to_owned(),
                context_note: "used".to_owned(),
            },
            Err(_) => ApprovedToolProfileContext {
                profile_facts: Vec::<ProfileFact>::new(),
                context_state: "degraded".to_owned(),
                context_note: "fallback_without_profile".to_owned(),
            },
        }
    }

    async fn build_approved_tool_replay_events(
        &self,
        prompt_context: &SessionPromptContext,
    ) -> anyhow::Result<Vec<RuntimeEventRecord>> {
        self.build_replay_events_with_compacted_tool_outputs(&prompt_context.replay_events)
            .await
    }

    async fn emit_approved_tool_context_signal(
        &self,
        session: &SessionRecord,
        executing_task: &TaskRecord,
        next_sequence_no: &mut i64,
        trace: &PromptAssemblyTrace,
    ) -> anyhow::Result<()> {
        self.emit_context_signal(
            &session.session_id,
            next_sequence_no,
            &executing_task.task_id,
            trace,
        )
        .await
    }
}

#[async_trait]
impl ModelCallStartRuntimePort for RuntimeArchitecture {
    fn model_call_capabilities(&self) -> (ChatModelCapabilityMetadata, bool) {
        (
            self.handles.chat_model.capability_metadata(),
            self.handles.chat_model.supports_tools(),
        )
    }

    async fn record_model_call_started(
        &self,
        session: &SessionRecord,
        executing_task: &TaskRecord,
        metadata: &ChatModelCapabilityMetadata,
        next_sequence_no: &mut i64,
    ) -> anyhow::Result<()> {
        self.append_runtime_event(
            &session.session_id,
            next_sequence_no,
            RuntimeEventKind::ModelCallStarted,
            serde_json::to_string(&PromptExecutionWorkflow::model_call_started_payload(
                executing_task.task_id.0.to_string(),
                metadata,
            ))?,
        )
        .await?;
        Ok(())
    }

    async fn resolve_model_call_visible_tools(
        &self,
        prompt_mode: crate::app::core_types::PromptExecutionMode,
    ) -> anyhow::Result<crate::task::workflow::visible_tools::VisibleToolResolution> {
        self.resolve_visible_tools_for_prompt_mode(prompt_mode)
            .await
    }

    async fn fail_unsupported_model_call_tools(
        &self,
        session: &SessionRecord,
        executing_task: TaskRecord,
        task_events: &mut Vec<TaskEventRecord>,
        next_sequence_no: &mut i64,
        normalized: &NormalizedProviderError,
        metadata: &ChatModelCapabilityMetadata,
    ) -> anyhow::Result<()> {
        self.append_runtime_event(
            &session.session_id,
            next_sequence_no,
            RuntimeEventKind::ProviderErrorClassified,
            serde_json::to_string(&PromptExecutionWorkflow::provider_error_classified_payload(
                executing_task.task_id.0.to_string(),
                metadata.provider.clone(),
                metadata.model.clone(),
                normalized,
            ))?,
        )
        .await?;

        if let Ok(updated) = self
            .transition_task_record(
                executing_task,
                TaskLifecycleState::Failed,
                &normalized.message,
            )
            .await
        {
            if let Ok(updated_events) = self
                .handles
                .task_events
                .list_task_events(&updated.task_id)
                .await
            {
                *task_events = updated_events;
            }
        }
        Ok(())
    }
}

#[async_trait]
impl ModelLoopContextRuntimePort for RuntimeArchitecture {
    async fn load_model_loop_events(
        &self,
        session: &SessionRecord,
    ) -> anyhow::Result<Vec<RuntimeEventRecord>> {
        self.handles
            .runtime_events
            .list_session_events(&session.session_id)
            .await
    }

    fn model_loop_pressure_input(&self, events: &[RuntimeEventRecord]) -> PromptPressureInput {
        self.prompt_pressure_input(events)
    }

    async fn emit_model_loop_context_signal(
        &self,
        session: &SessionRecord,
        executing_task: &TaskRecord,
        next_sequence_no: &mut i64,
        trace: &PromptAssemblyTrace,
    ) -> anyhow::Result<()> {
        self.emit_context_signal(
            &session.session_id,
            next_sequence_no,
            &executing_task.task_id,
            trace,
        )
        .await
    }
}

#[async_trait]
impl PromptSubmitExecutor for RuntimeArchitecture {
    async fn prepare_submit_session(
        &self,
        input: PreparedSubmitSessionInput,
    ) -> anyhow::Result<PreparedSubmitSessionOutcome> {
        let PreparedSubmitSessionInput { session_id } = input;
        let session_id = SessionId(Uuid::parse_str(&session_id)?);
        let Some(session) = self.get_session_record(&session_id).await? else {
            return Err(anyhow!("session not found"));
        };
        if session.lifecycle_state == SessionLifecycleState::Interrupted {
            return Err(anyhow!("session interrupted"));
        }
        Ok(PreparedSubmitSessionOutcome { session })
    }

    async fn resolve_submit_skill_attachments(
        &self,
        session: &SessionRecord,
        skill_names: &[String],
    ) -> anyhow::Result<SkillAttachmentResolution> {
        self.resolve_skill_attachments(&session.workspace_id, skill_names)
            .await
    }

    async fn load_submit_prompt_context(
        &self,
        input: PreparedSubmitPromptContextInput,
    ) -> anyhow::Result<PreparedSubmitPromptContextOutcome> {
        let PreparedSubmitPromptContextInput { session } = input;
        let mut prompt_context = load_or_rebuild_session_prompt_context(
            &session.session_id,
            &session.workspace_id,
            &*self.handles.runtime_events,
            &*self.handles.context_projections,
            &ContextCompressionPolicy::for_p4_m2(),
        )
        .await?;
        self.apply_optional_llm_compaction_to_prompt_context(&session, &mut prompt_context)
            .await?;
        Ok(PreparedSubmitPromptContextOutcome { prompt_context })
    }

    async fn create_submit_prompt_task(
        &self,
        session: &SessionRecord,
        prompt_text: String,
    ) -> anyhow::Result<TaskRecord> {
        self.create_prompt_task(session, prompt_text).await
    }

    async fn evaluate_prepared_submit_guard(
        &self,
        input: PreparedPromptGuardInput,
    ) -> anyhow::Result<PreparedPromptGuardOutcome> {
        let PreparedPromptGuardInput {
            session,
            prompt_text,
            planned_task,
            mut next_sequence_no,
            source_kind,
        } = input;
        let mut task_events = self.list_task_event_records(&planned_task.task_id).await?;
        let guard_verdict = self
            .evaluate_prompt_guard_for_task(
                &session,
                &planned_task.task_id,
                &prompt_text,
                source_kind,
                &mut next_sequence_no,
            )
            .await?;
        if guard_verdict.outcome != zen_agent_domain::PromptGuardVerdictOutcome::Allow {
            let reason = match guard_verdict.outcome {
                zen_agent_domain::PromptGuardVerdictOutcome::Review => {
                    format!("prompt guard review required: {}", guard_verdict.detail)
                }
                zen_agent_domain::PromptGuardVerdictOutcome::Block => {
                    format!("prompt guard blocked: {}", guard_verdict.detail)
                }
                zen_agent_domain::PromptGuardVerdictOutcome::Allow => unreachable!(),
            };
            let _ = self
                .transition_task_and_record_runtime_event(
                    &session.session_id,
                    planned_task,
                    TaskLifecycleState::Failed,
                    &reason,
                    &mut task_events,
                    &mut next_sequence_no,
                )
                .await;
            return Err(anyhow!(reason));
        }
        Ok(PreparedPromptGuardOutcome {
            planned_task,
            next_sequence_no,
        })
    }

    async fn record_submit_user_prompt(
        &self,
        input: PreparedSubmitUserPromptInput,
    ) -> anyhow::Result<i64> {
        let PreparedSubmitUserPromptInput {
            session,
            prompt_text,
            mut next_sequence_no,
        } = input;
        self.record_submit_user_prompt(
            &session,
            &prompt_text,
            &mut next_sequence_no,
            time::OffsetDateTime::now_utc(),
        )
        .await?;
        Ok(next_sequence_no)
    }

    async fn record_submit_evidence(
        &self,
        input: PreparedSubmitEvidenceInput,
    ) -> anyhow::Result<PreparedSubmitEvidenceOutcome> {
        let PreparedSubmitEvidenceInput {
            session,
            planned_task,
            gateway_ingress,
            channel_evidence,
            mut next_sequence_no,
        } = input;
        let channel_evidence_snapshot = self
            .record_submit_evidence(
                &session,
                &planned_task,
                gateway_ingress.as_ref(),
                channel_evidence.as_ref(),
                &mut next_sequence_no,
                time::OffsetDateTime::now_utc(),
            )
            .await?;
        Ok(PreparedSubmitEvidenceOutcome {
            channel_evidence_snapshot,
            next_sequence_no,
        })
    }

    async fn record_submit_skill_context(
        &self,
        input: PreparedSubmitSkillContextInput,
    ) -> anyhow::Result<i64> {
        let PreparedSubmitSkillContextInput {
            session,
            planned_task,
            skill_resolution,
            mut next_sequence_no,
        } = input;
        self.record_submit_skill_context(
            &session,
            &planned_task,
            &skill_resolution,
            &mut next_sequence_no,
        )
        .await?;
        Ok(next_sequence_no)
    }

    async fn prepare_inline_submit_task(
        &self,
        input: TaskTransitionInput,
    ) -> anyhow::Result<TaskExecutionState> {
        let task = self
            .transition_task_record(input.task, input.next, &input.reason)
            .await?;
        Ok(TaskExecutionState { task })
    }

    async fn register_background_prompt(
        &self,
        input: PreparedBackgroundPromptSubmit,
    ) -> anyhow::Result<SubmitPromptResult> {
        RuntimeArchitecture::register_background_prompt(
            self,
            input.session,
            input.planned_task,
            input.job_type,
            input.payload_json,
            input.next_sequence_no,
        )
        .await
    }

    async fn execute_tool_prompt(
        &self,
        input: PreparedInlinePromptSubmit,
        tool_prompt: ParsedToolPrompt,
    ) -> anyhow::Result<SubmitPromptResult> {
        let task_events = self
            .list_task_event_records(&input.executing_task.task_id)
            .await?;
        RuntimeArchitecture::execute_tool_prompt(
            self,
            input.session,
            input.next_sequence_no,
            input.executing_task,
            task_events,
            tool_prompt,
        )
        .await
    }

    async fn reject_retired_tool_alias(
        &self,
        input: PreparedInlinePromptSubmit,
    ) -> anyhow::Result<SubmitPromptResult> {
        let _ = self
            .prepare_inline_submit_task(TaskTransitionInput {
                task: input.executing_task,
                next: TaskLifecycleState::Failed,
                reason: "retired tool alias".to_owned(),
            })
            .await;
        Err(anyhow!(
            "tool alias `echo` retired in p5-m4; use `tool:native.echo {{\"text\":\"...\"}}` or `tool:legacy.echo ...`"
        ))
    }

    async fn request_prompt_approval(
        &self,
        input: PreparedInlinePromptSubmit,
        requested_action: String,
    ) -> anyhow::Result<SubmitPromptResult> {
        let task_events = self
            .list_task_event_records(&input.executing_task.task_id)
            .await?;
        self.create_prompt_approval_request(
            input.session,
            input.next_sequence_no,
            input.prompt_text,
            input.executing_task,
            task_events,
            requested_action,
        )
        .await
    }

    async fn prepare_model_prompt(
        &self,
        input: PreparedInlinePromptSubmit,
    ) -> anyhow::Result<PreparedModelPromptContext> {
        let pressure_input = self.prompt_pressure_input(&input.prompt_context.replay_events);
        let prompt_context_snapshot = self
            .build_prompt_context_snapshot_from_loaded_context(
                &input.session,
                input.prompt_context.clone(),
                &input.prompt_text,
                &input.skill_resolution,
                input.channel_evidence_snapshot.clone(),
                pressure_input,
            )
            .await?;
        let crate::session::context_service::PromptContextSnapshot {
            messages,
            prompt_trace,
            ..
        } = prompt_context_snapshot;
        Ok(PreparedModelPromptContext {
            inline: input,
            messages,
            prompt_trace,
        })
    }

    async fn emit_model_context_signal(
        &self,
        input: &PreparedModelPromptContext,
        next_sequence_no: &mut i64,
    ) -> anyhow::Result<()> {
        self.emit_context_signal(
            &input.inline.session.session_id,
            next_sequence_no,
            &input.inline.executing_task.task_id,
            &input.prompt_trace,
        )
        .await
    }

    async fn append_inline_execution_started(
        &self,
        input: &PreparedModelPromptContext,
        next_sequence_no: &mut i64,
    ) -> anyhow::Result<()> {
        self.append_task_state_changed_event(
            &input.inline.session.session_id,
            next_sequence_no,
            &input.inline.executing_task.task_id,
            TaskLifecycleState::Planned.as_str(),
            input.inline.executing_task.lifecycle_state.as_str(),
            "starting inline execution",
        )
        .await?;
        Ok(())
    }

    async fn prepare_model_call_start(
        &self,
        input: PreparedModelPromptSubmit,
    ) -> anyhow::Result<PreparedModelCallStart> {
        Ok(PreparedModelCallStart {
            input,
            metadata: self.handles.chat_model.capability_metadata(),
            model_supports_tools: self.handles.chat_model.supports_tools(),
        })
    }

    async fn record_model_call_started(
        &self,
        input: &PreparedModelCallStart,
        mut next_sequence_no: i64,
    ) -> anyhow::Result<i64> {
        self.append_runtime_event(
            &input.input.session.session_id,
            &mut next_sequence_no,
            RuntimeEventKind::ModelCallStarted,
            serde_json::to_string(&PromptExecutionWorkflow::model_call_started_payload(
                input.input.executing_task.task_id.0.to_string(),
                &input.metadata,
            ))?,
        )
        .await?;
        Ok(next_sequence_no)
    }

    async fn resolve_visible_tools(
        &self,
        mode: PromptExecutionMode,
    ) -> anyhow::Result<crate::task::workflow::visible_tools::VisibleToolResolution> {
        self.resolve_visible_tools_for_prompt_mode(mode).await
    }

    async fn execute_tool_call(
        &self,
        input: ExecuteToolCallInput,
    ) -> anyhow::Result<ToolCallExecutionOutcome> {
        self.execute_tool_runtime_call(input).await
    }

    async fn execute_approved_tool_call(
        &self,
        input: ApprovedToolContinuationInput,
    ) -> anyhow::Result<RegisteredToolExecutionResult> {
        self.execute_approved_tool_runtime_call(input).await
    }

    async fn observe_terminal_task(&self, task: &TaskRecord) -> anyhow::Result<()> {
        self.project_terminal_experience_for_task(task).await
    }

    async fn apply_recommended_tool_transition(
        &self,
        session_id: &SessionId,
        task: TaskRecord,
        recommendation: TaskTransitionRecommendation,
        next_sequence_no: i64,
    ) -> anyhow::Result<RuntimeTaskTransitionOutcome> {
        self.apply_recommended_task_transition(session_id, task, recommendation, next_sequence_no)
            .await
    }

    async fn apply_tool_transition_intent(
        &self,
        intent: ToolTaskTransitionIntent,
    ) -> anyhow::Result<TaskExecutionState> {
        self.apply_tool_transition_intent(intent).await
    }

    async fn handle_unsupported_model_tools(
        &self,
        input: PreparedModelCallStart,
        mut next_sequence_no: i64,
    ) -> anyhow::Result<SubmitPromptResult> {
        let provider = input.metadata.provider.clone();
        let model = input.metadata.model.clone();
        let normalized = zen_agent_domain::NormalizedProviderError::unsupported_capability(
            format!("tool calls unsupported for active model {provider}/{model}"),
        );
        self.append_runtime_event(
            &input.input.session.session_id,
            &mut next_sequence_no,
            RuntimeEventKind::ProviderErrorClassified,
            serde_json::to_string(&PromptExecutionWorkflow::provider_error_classified_payload(
                input.input.executing_task.task_id.0.to_string(),
                provider,
                model,
                &normalized,
            ))?,
        )
        .await?;
        let mut task_events = self
            .list_task_event_records(&input.input.executing_task.task_id)
            .await?;
        let _ = self
            .transition_task_record_with_runtime_effects(
                input.input.executing_task,
                TaskLifecycleState::Failed,
                &normalized.message,
                &mut task_events,
            )
            .await;
        Err(normalized.into())
    }

    async fn execute_model_completion_with_reactive_retry(
        &self,
        input: PreparedModelCompletionAttempt,
    ) -> anyhow::Result<PreparedModelCompletionAttemptResult> {
        let mut task_events = self
            .list_task_event_records(&input.executing_task.task_id)
            .await?;
        let mut next_sequence_no = input.next_sequence_no;
        let completion = ModelCompletionRetryService::execute_model_completion_with_reactive_retry(
            self,
            ModelCompletionRetryInput {
                session: input.session,
                executing_task: input.executing_task,
                messages: input.messages,
                metadata: input.metadata,
                tools: input.tools,
            },
            &mut task_events,
            &mut next_sequence_no,
        )
        .await?;
        Ok(PreparedModelCompletionAttemptResult {
            completion,
            next_sequence_no,
        })
    }

    async fn continue_model_completion_after_attempt(
        &self,
        input: PreparedModelCompletionContinuation,
    ) -> anyhow::Result<SubmitPromptResult> {
        let mut task_events = self
            .list_task_event_records(&input.executing_task.task_id)
            .await?;
        ModelTurnLoopService::execute_model_turn_loop(
            self,
            ModelTurnLoopInput {
                session: input.session,
                executing_task: input.executing_task,
                messages: input.messages,
                next_sequence_no: input.next_sequence_no,
                prompt_mode: input.prompt_mode,
                initial_completion: Some(ModelTurnLoopInitialCompletion::Completion(
                    input.initial_completion,
                )),
            },
            &mut task_events,
        )
        .await
    }
}

#[async_trait]
impl ModelLoopControlRuntimePort for RuntimeArchitecture {
    async fn fail_model_loop_task(
        &self,
        executing_task: TaskRecord,
        reason: &'static str,
        task_events: &mut Vec<TaskEventRecord>,
    ) {
        if let Ok(updated) = self
            .transition_task_record(executing_task, TaskLifecycleState::Failed, reason)
            .await
        {
            if let Ok(updated_events) = self
                .handles
                .task_events
                .list_task_events(&updated.task_id)
                .await
            {
                *task_events = updated_events;
            }
        }
    }
}

#[async_trait]
impl SessionDiagnosticsReader for RuntimeArchitecture {
    async fn read_session_diagnostics_base(
        &self,
        session_id: &str,
        after_sequence_no: i64,
        limit: usize,
    ) -> anyhow::Result<crate::app::contracts::SessionDiagnosticsBaseInput> {
        RuntimeArchitecture::read_session_diagnostics_base(
            self,
            session_id,
            after_sequence_no,
            limit,
        )
        .await
    }

    async fn inspect_session_diagnostics(
        &self,
        session_id: &str,
    ) -> anyhow::Result<crate::session::snapshot::SessionDiagnosticsSnapshot> {
        RuntimeArchitecture::inspect_session_diagnostics(self, session_id).await
    }

    async fn read_session_runtime_events(
        &self,
        session_id: &SessionId,
    ) -> anyhow::Result<Vec<RuntimeEventRecord>> {
        self.services
            .session
            .read_session_runtime_events(session_id)
            .await
    }
}

#[async_trait]
impl AggregatedDiagnosticsReader for RuntimeArchitecture {
    async fn inspect_aggregated_diagnostics_for_session(
        &self,
        session_id: String,
        limit: usize,
    ) -> anyhow::Result<AggregatedDiagnosticsSnapshot> {
        RuntimeArchitecture::inspect_aggregated_diagnostics(
            self,
            self,
            crate::stewardship::api::AggregatedDiagnosticsRequest {
                session_id: Some(session_id),
                goal_id: None,
                channel_adapter_id: None,
                limit,
            },
        )
        .await
    }
}

#[async_trait(?Send)]
impl SessionAppRuntimeBoundary for RuntimeArchitecture {
    async fn get_session(
        &self,
        session_id: String,
    ) -> anyhow::Result<Option<SessionRuntimeSnapshot>> {
        RuntimeArchitecture::get_session(self, session_id).await
    }

    async fn submit_prompt(
        &self,
        executor: &dyn PromptSubmitExecutor,
        session_id: String,
        prompt_text: String,
    ) -> anyhow::Result<SubmitPromptResult> {
        RuntimeArchitecture::submit_prompt(self, executor, session_id, prompt_text).await
    }

    async fn submit_prompt_with_skills(
        &self,
        executor: &dyn PromptSubmitExecutor,
        session_id: String,
        prompt_text: String,
        skill_names: Vec<String>,
    ) -> anyhow::Result<SubmitPromptResult> {
        RuntimeArchitecture::submit_prompt_with_skills(
            self,
            executor,
            session_id,
            prompt_text,
            skill_names,
        )
        .await
    }

    async fn interrupt_session(
        &self,
        session_id: String,
    ) -> anyhow::Result<InterruptSessionResult> {
        RuntimeArchitecture::interrupt_session(self, session_id).await
    }

    async fn resume_session(&self, session_id: String) -> anyhow::Result<ResumeSessionResult> {
        RuntimeArchitecture::resume_session(self, session_id).await
    }

    async fn get_session_transcript(
        &self,
        session_id: String,
    ) -> anyhow::Result<SessionTranscriptSnapshot> {
        RuntimeArchitecture::get_session_transcript(self, session_id).await
    }

    async fn list_runtime_events_after(
        &self,
        session_id: String,
        after_sequence_no: i64,
    ) -> anyhow::Result<Vec<RuntimeEventDeltaSnapshot>> {
        RuntimeArchitecture::list_runtime_events_after(self, session_id, after_sequence_no).await
    }

    async fn list_runtime_events_after_bounded(
        &self,
        session_id: String,
        after_sequence_no: i64,
        limit: usize,
    ) -> anyhow::Result<Vec<RuntimeEventDeltaSnapshot>> {
        RuntimeArchitecture::list_runtime_events_after_bounded(
            self,
            session_id,
            after_sequence_no,
            limit,
        )
        .await
    }

    async fn get_session_budget_usage(
        &self,
        session_id: String,
    ) -> anyhow::Result<crate::session::snapshot::BudgetUsageAppSnapshot> {
        RuntimeArchitecture::read_session_budget_usage(self, &session_id).await
    }

    async fn inspect_session(
        &self,
        session_id: String,
        after_sequence_no: i64,
        limit: usize,
    ) -> anyhow::Result<crate::session::snapshot::SessionDiagnosticsSnapshot> {
        RuntimeArchitecture::inspect_session(self, &session_id, after_sequence_no, limit).await
    }

    async fn inspect_session_diagnostics(
        &self,
        session_id: &str,
    ) -> anyhow::Result<crate::session::snapshot::SessionDiagnosticsSnapshot> {
        RuntimeArchitecture::inspect_session_diagnostics(self, session_id).await
    }
}

#[async_trait]
impl StewardshipRuntimeBoundary for RuntimeArchitecture {
    async fn create_stewardship_goal(
        &self,
        request: crate::stewardship::api::CreateStewardshipGoalRequest,
    ) -> anyhow::Result<StewardshipGoalSnapshot> {
        RuntimeArchitecture::create_stewardship_goal(self, request).await
    }

    async fn list_stewardship_goals(
        &self,
        state: Option<String>,
        limit: usize,
    ) -> anyhow::Result<Vec<StewardshipGoalSnapshot>> {
        RuntimeArchitecture::list_stewardship_goals(self, state, limit).await
    }

    async fn get_stewardship_goal(
        &self,
        goal_id: &str,
    ) -> anyhow::Result<Option<StewardshipGoalSnapshot>> {
        RuntimeArchitecture::get_stewardship_goal(self, goal_id).await
    }

    async fn close_stewardship_goal(
        &self,
        goal_id: &str,
        close_reason: String,
    ) -> anyhow::Result<Option<StewardshipGoalSnapshot>> {
        RuntimeArchitecture::close_stewardship_goal(self, goal_id, close_reason).await
    }

    async fn create_follow_up(
        &self,
        request: crate::stewardship::api::CreateFollowUpRequest,
    ) -> anyhow::Result<FollowUpTaskSnapshot> {
        RuntimeArchitecture::create_follow_up(self, request).await
    }

    async fn create_schedule_intent(
        &self,
        request: crate::stewardship::api::CreateScheduleIntentRequest,
    ) -> anyhow::Result<ScheduleIntentSnapshot> {
        RuntimeArchitecture::create_schedule_intent(self, request).await
    }

    async fn list_schedule_intents(
        &self,
        workspace_id: &str,
        state: Option<String>,
        limit: usize,
    ) -> anyhow::Result<Vec<ScheduleIntentSnapshot>> {
        RuntimeArchitecture::list_schedule_intents(self, workspace_id, state, limit).await
    }

    async fn get_schedule_intent(
        &self,
        schedule_intent_id: &str,
    ) -> anyhow::Result<Option<ScheduleIntentSnapshot>> {
        RuntimeArchitecture::get_schedule_intent(self, schedule_intent_id).await
    }

    async fn preview_schedule(
        &self,
        request: crate::stewardship::api::PreviewScheduleRequest,
    ) -> anyhow::Result<Option<ScheduleRunPreviewSnapshot>> {
        RuntimeArchitecture::preview_schedule(self, request).await
    }

    async fn list_upcoming_schedules(
        &self,
        request: crate::stewardship::api::ListUpcomingSchedulesRequest,
    ) -> anyhow::Result<Vec<ScheduleRunPreviewSnapshot>> {
        RuntimeArchitecture::list_upcoming_schedules(self, request).await
    }

    async fn cancel_schedule_intent(
        &self,
        schedule_intent_id: &str,
        reason: String,
    ) -> anyhow::Result<Option<ScheduleIntentSnapshot>> {
        RuntimeArchitecture::cancel_schedule_intent(self, schedule_intent_id, reason).await
    }

    async fn approve_schedule_intent(
        &self,
        schedule_intent_id: &str,
        review_note: String,
    ) -> anyhow::Result<Option<ScheduleIntentSnapshot>> {
        RuntimeArchitecture::approve_schedule_intent(self, schedule_intent_id, review_note).await
    }

    async fn reject_schedule_intent(
        &self,
        request: crate::stewardship::api::RejectScheduleIntentRequest,
    ) -> anyhow::Result<Option<ScheduleIntentSnapshot>> {
        RuntimeArchitecture::reject_schedule_intent(self, request).await
    }

    async fn activate_schedule_intent(
        &self,
        request: crate::stewardship::api::ActivateScheduleIntentRequest,
    ) -> anyhow::Result<crate::stewardship::api::ActivateScheduleIntentResult> {
        RuntimeArchitecture::activate_schedule_intent(self, request).await
    }

    async fn list_follow_ups_for_goal(
        &self,
        goal_id: &str,
        limit: usize,
    ) -> anyhow::Result<Vec<FollowUpTaskSnapshot>> {
        RuntimeArchitecture::list_follow_ups_for_goal(self, goal_id, limit).await
    }

    async fn get_follow_up(
        &self,
        follow_up_task_id: &str,
    ) -> anyhow::Result<Option<FollowUpTaskSnapshot>> {
        RuntimeArchitecture::get_follow_up(self, follow_up_task_id).await
    }

    async fn cancel_follow_up(
        &self,
        follow_up_task_id: &str,
        reason: String,
    ) -> anyhow::Result<Option<FollowUpTaskSnapshot>> {
        RuntimeArchitecture::cancel_follow_up(self, follow_up_task_id, reason)
            .await
            .map(Some)
    }

    async fn explain_follow_up(&self, follow_up_task_id: &str) -> anyhow::Result<String> {
        RuntimeArchitecture::explain_follow_up(self, follow_up_task_id).await
    }

    async fn create_watch_trigger(
        &self,
        request: crate::stewardship::api::CreateWatchTriggerRequest,
    ) -> anyhow::Result<WatchTriggerSnapshot> {
        RuntimeArchitecture::create_watch_trigger(self, request).await
    }

    async fn list_watch_triggers_for_goal(
        &self,
        goal_id: &str,
        limit: usize,
    ) -> anyhow::Result<Vec<WatchTriggerSnapshot>> {
        RuntimeArchitecture::list_watch_triggers_for_goal(self, goal_id, limit).await
    }

    async fn get_watch_trigger(
        &self,
        watch_trigger_id: &str,
    ) -> anyhow::Result<Option<WatchTriggerSnapshot>> {
        RuntimeArchitecture::get_watch_trigger(self, watch_trigger_id).await
    }

    async fn pause_recurring_trigger(
        &self,
        request: crate::stewardship::api::PauseRecurringTriggerRequest,
    ) -> anyhow::Result<Option<WatchTriggerSnapshot>> {
        RuntimeArchitecture::pause_recurring_trigger(self, request).await
    }

    async fn resume_recurring_trigger(
        &self,
        request: crate::stewardship::api::ResumeRecurringTriggerRequest,
    ) -> anyhow::Result<Option<WatchTriggerSnapshot>> {
        RuntimeArchitecture::resume_recurring_trigger(self, request).await
    }

    async fn cancel_recurring_trigger(
        &self,
        request: crate::stewardship::api::CancelRecurringTriggerRequest,
    ) -> anyhow::Result<Option<WatchTriggerSnapshot>> {
        RuntimeArchitecture::cancel_recurring_trigger(self, request).await
    }

    async fn evaluate_follow_up_triggers(
        &self,
        now: time::OffsetDateTime,
        limit: usize,
    ) -> anyhow::Result<crate::stewardship::snapshot::FollowUpSchedulerTickResult> {
        RuntimeArchitecture::evaluate_follow_up_triggers(self, now, limit).await
    }

    async fn execute_scheduled_automation_runs(
        &self,
        handoff: &dyn crate::stewardship::workflow::schedules::ScheduledAutomationHandoff,
        request: crate::stewardship::api::ExecuteScheduledAutomationRunsRequest,
    ) -> anyhow::Result<crate::stewardship::snapshot::ScheduledAutomationTickResult> {
        RuntimeArchitecture::execute_scheduled_automation_runs(self, handoff, request).await
    }

    async fn manual_resume_follow_up(
        &self,
        follow_up_task_id: &str,
        reason: String,
    ) -> anyhow::Result<FollowUpTaskSnapshot> {
        RuntimeArchitecture::manual_resume_follow_up(self, follow_up_task_id, reason).await
    }

    async fn draft_resume_follow_up(
        &self,
        handoff: &dyn crate::stewardship::workflow::schedules::DraftFollowUpResumeHandoff,
        request: crate::stewardship::api::DraftFollowUpResumeRequest,
    ) -> anyhow::Result<crate::stewardship::snapshot::DraftFollowUpResumeSnapshot> {
        RuntimeArchitecture::draft_resume_follow_up(self, handoff, request).await
    }

    async fn list_ready_follow_ups(
        &self,
        limit: usize,
    ) -> anyhow::Result<Vec<FollowUpTaskSnapshot>> {
        RuntimeArchitecture::list_ready_follow_ups(self, limit).await
    }

    async fn link_task_to_goal_memory(
        &self,
        goal_id: &str,
        task_id: &str,
        source_description: String,
    ) -> anyhow::Result<GoalMemoryLinkSnapshot> {
        RuntimeArchitecture::link_task_to_goal_memory(self, goal_id, task_id, source_description)
            .await
    }

    async fn link_experience_to_goal_memory(
        &self,
        goal_id: &str,
        experience_id: &str,
        source_description: String,
    ) -> anyhow::Result<GoalMemoryLinkSnapshot> {
        RuntimeArchitecture::link_experience_to_goal_memory(
            self,
            goal_id,
            experience_id,
            source_description,
        )
        .await
    }

    async fn link_memory_evidence_chunk_to_goal_memory(
        &self,
        goal_id: &str,
        chunk_id: &str,
    ) -> anyhow::Result<GoalMemoryLinkSnapshot> {
        RuntimeArchitecture::link_memory_evidence_chunk_to_goal_memory(self, goal_id, chunk_id)
            .await
    }

    async fn link_profile_fact_to_goal_memory(
        &self,
        goal_id: &str,
        profile_fact_id: &str,
        source_description: String,
    ) -> anyhow::Result<GoalMemoryLinkSnapshot> {
        RuntimeArchitecture::link_profile_fact_to_goal_memory(
            self,
            goal_id,
            profile_fact_id,
            source_description,
        )
        .await
    }

    async fn link_skill_version_to_goal_memory(
        &self,
        goal_id: &str,
        skill_version_id: &str,
        source_description: String,
    ) -> anyhow::Result<GoalMemoryLinkSnapshot> {
        RuntimeArchitecture::link_skill_version_to_goal_memory(
            self,
            goal_id,
            skill_version_id,
            source_description,
        )
        .await
    }

    async fn list_goal_memory_links(
        &self,
        goal_id: &str,
        limit: usize,
    ) -> anyhow::Result<Vec<GoalMemoryLinkSnapshot>> {
        RuntimeArchitecture::list_goal_memory_links(self, goal_id, limit).await
    }
}

#[async_trait]
impl ExtensionsRuntimeBoundary for RuntimeArchitecture {
    async fn list_extensions(&self) -> anyhow::Result<ExtensionsCatalogSnapshot> {
        RuntimeArchitecture::list_extensions(self).await
    }

    async fn refresh_remote_registry(
        &self,
        registry_id: String,
    ) -> anyhow::Result<RemoteRegistryRefreshSnapshot> {
        RuntimeArchitecture::refresh_remote_registry(self, registry_id).await
    }

    async fn list_remote_registries(
        &self,
    ) -> anyhow::Result<Vec<RemoteRegistrySourceOperatorSnapshot>> {
        RuntimeArchitecture::list_remote_registries(self).await
    }

    async fn inspect_remote_registry(
        &self,
        registry_id: String,
    ) -> anyhow::Result<Option<RemoteRegistrySourceOperatorSnapshot>> {
        RuntimeArchitecture::inspect_remote_registry(self, registry_id).await
    }

    async fn list_remote_catalog_entries(
        &self,
        registry_id: String,
    ) -> anyhow::Result<Vec<RemoteCatalogEntryOperatorSnapshot>> {
        RuntimeArchitecture::list_remote_catalog_entries(self, registry_id).await
    }

    async fn inspect_remote_catalog_entry(
        &self,
        registry_id: String,
        entry_id: String,
    ) -> anyhow::Result<Option<RemoteCatalogEntryOperatorSnapshot>> {
        RuntimeArchitecture::inspect_remote_catalog_entry(self, registry_id, entry_id).await
    }

    async fn list_skill_packages(&self) -> anyhow::Result<Vec<SkillPackageSummarySnapshot>> {
        RuntimeArchitecture::list_skill_packages(self).await
    }

    async fn open_remote_registry_install_review(
        &self,
        registry_id: String,
        entry_id: String,
    ) -> anyhow::Result<RemoteRegistryInstallReviewSnapshot> {
        RuntimeArchitecture::open_remote_registry_install_review(self, registry_id, entry_id).await
    }

    async fn approve_remote_registry_install_review(
        &self,
        review_id: String,
        reviewed_by: String,
        review_note: String,
    ) -> anyhow::Result<RemoteRegistryInstallReviewSnapshot> {
        RuntimeArchitecture::approve_remote_registry_install_review(
            self,
            review_id,
            reviewed_by,
            review_note,
        )
        .await
    }

    async fn reject_remote_registry_install_review(
        &self,
        review_id: String,
        reviewed_by: String,
        review_note: String,
    ) -> anyhow::Result<RemoteRegistryInstallReviewSnapshot> {
        RuntimeArchitecture::reject_remote_registry_install_review(
            self,
            review_id,
            reviewed_by,
            review_note,
        )
        .await
    }

    async fn list_remote_registry_staged_proposals(
        &self,
    ) -> anyhow::Result<Vec<RemoteRegistryStagedProposalSnapshot>> {
        RuntimeArchitecture::list_remote_registry_staged_proposals(self).await
    }

    async fn inspect_skill_package(
        &self,
        skill_name: String,
    ) -> anyhow::Result<SkillPackageInspectSnapshot> {
        RuntimeArchitecture::inspect_skill_package(self, skill_name).await
    }

    async fn view_skill_package_file(
        &self,
        skill_name: String,
        relative_path: String,
    ) -> anyhow::Result<SkillPackageFileViewSnapshot> {
        RuntimeArchitecture::view_skill_package_file(self, skill_name, relative_path).await
    }

    async fn disable_skill_package(
        &self,
        skill_name: String,
        reason: Option<String>,
    ) -> anyhow::Result<SkillPackageStateSnapshot> {
        RuntimeArchitecture::disable_skill_package(self, skill_name, reason).await
    }

    async fn enable_skill_package(
        &self,
        skill_name: String,
    ) -> anyhow::Result<SkillPackageStateSnapshot> {
        RuntimeArchitecture::enable_skill_package(self, skill_name).await
    }

    async fn explain_skill_package(
        &self,
        skill_name: String,
    ) -> anyhow::Result<SkillPackageExplanationSnapshot> {
        RuntimeArchitecture::explain_skill_package(self, skill_name).await
    }

    async fn inspect_skill_package_readiness(
        &self,
    ) -> anyhow::Result<SkillPackageReadinessSnapshot> {
        RuntimeArchitecture::inspect_skill_package_readiness(self).await
    }

    async fn inspect_local_executable_source_readiness_checks(
        &self,
    ) -> anyhow::Result<Vec<ReadinessCheckSnapshot>> {
        RuntimeArchitecture::inspect_local_executable_source_readiness_checks(self).await
    }

    async fn list_executable_source_lifecycles(
        &self,
    ) -> anyhow::Result<Vec<ExecutableSourceLifecycleSnapshot>> {
        RuntimeArchitecture::list_executable_source_lifecycles(self).await
    }

    async fn inspect_executable_source_lifecycle(
        &self,
        source_kind: String,
        source_id: String,
    ) -> anyhow::Result<ExecutableSourceLifecycleSnapshot> {
        RuntimeArchitecture::inspect_executable_source_lifecycle(self, source_kind, source_id).await
    }

    async fn enable_executable_source(
        &self,
        source_kind: String,
        source_id: String,
    ) -> anyhow::Result<ExecutableSourceLifecycleEvidence> {
        RuntimeArchitecture::enable_executable_source(self, source_kind, source_id).await
    }

    async fn disable_executable_source(
        &self,
        source_kind: String,
        source_id: String,
        reason: Option<String>,
    ) -> anyhow::Result<ExecutableSourceLifecycleEvidence> {
        RuntimeArchitecture::disable_executable_source(self, source_kind, source_id, reason).await
    }

    async fn degrade_executable_source(
        &self,
        source_kind: String,
        source_id: String,
        reason: String,
    ) -> anyhow::Result<ExecutableSourceLifecycleEvidence> {
        RuntimeArchitecture::degrade_executable_source(self, source_kind, source_id, reason).await
    }

    async fn recover_executable_source(
        &self,
        source_kind: String,
        source_id: String,
    ) -> anyhow::Result<ExecutableSourceLifecycleEvidence> {
        RuntimeArchitecture::recover_executable_source(self, source_kind, source_id).await
    }

    async fn record_executable_source_rollback_evidence(
        &self,
        request: ExecutableSourceRollbackEvidenceRequest,
    ) -> anyhow::Result<ExecutableSourceLifecycleEvidence> {
        RuntimeArchitecture::record_executable_source_rollback_evidence(self, request).await
    }
}

#[async_trait]
impl ChannelRuntimeBoundary for RuntimeArchitecture {
    async fn ensure_builtin_channel_seeds(&self) -> anyhow::Result<Vec<ChannelSnapshot>> {
        RuntimeArchitecture::ensure_builtin_channel_seeds(self).await
    }

    async fn list_channels(&self) -> anyhow::Result<Vec<ChannelSnapshot>> {
        RuntimeArchitecture::list_channels(self).await
    }

    async fn enable_channel_by_adapter_id(
        &self,
        adapter_id: &str,
    ) -> anyhow::Result<ChannelSnapshot> {
        RuntimeArchitecture::enable_channel_by_adapter_id(self, adapter_id).await
    }

    async fn disable_channel_by_adapter_id(
        &self,
        adapter_id: &str,
    ) -> anyhow::Result<ChannelSnapshot> {
        RuntimeArchitecture::disable_channel_by_adapter_id(self, adapter_id).await
    }

    async fn test_channel_transport(
        &self,
        adapter_id: &str,
    ) -> anyhow::Result<ChannelTransportTestSnapshot> {
        RuntimeArchitecture::test_channel_transport(self, adapter_id).await
    }

    async fn poll_channel_transport(
        &self,
        adapter_id: &str,
        cursor: Option<String>,
        limit: usize,
    ) -> anyhow::Result<ChannelTransportPollWorkflow> {
        RuntimeArchitecture::poll_channel_transport(self, adapter_id, cursor, limit).await
    }

    async fn submit_channel_ingress(
        &self,
        request: crate::channel::api::ChannelIngressRequest,
    ) -> anyhow::Result<ChannelIngressWorkflowStep> {
        RuntimeArchitecture::submit_channel_ingress(self, request).await
    }

    async fn upsert_feishu_channel_config(
        &self,
        config: FeishuChannelConfig,
    ) -> anyhow::Result<FeishuChannelConfig> {
        RuntimeArchitecture::upsert_feishu_channel_config(self, config).await
    }

    async fn submit_feishu_callback_ingress(
        &self,
        request: crate::channel::api::FeishuCallbackIngressRequest,
        verifier: &(dyn FeishuCallbackVerifierPort + Send + Sync),
    ) -> anyhow::Result<FeishuCallbackIngressWorkflowStep> {
        RuntimeArchitecture::submit_feishu_callback_ingress(self, request, verifier).await
    }

    async fn run_feishu_transport_check(
        &self,
        request: crate::channel::api::FeishuTransportCheckRequest,
        transport: &(dyn FeishuOutboundTransportPort + Send + Sync),
    ) -> anyhow::Result<FeishuTransportCheckSnapshot> {
        RuntimeArchitecture::run_feishu_transport_check(self, request, transport).await
    }

    async fn list_channel_identity_bindings(
        &self,
        adapter_id: Option<&str>,
    ) -> anyhow::Result<Vec<ChannelIdentityBindingSnapshot>> {
        RuntimeArchitecture::list_channel_identity_bindings(self, adapter_id).await
    }

    async fn approve_channel_binding(
        &self,
        request: crate::channel::api::ChannelBindingReviewRequest,
    ) -> anyhow::Result<ChannelBindingDecisionSnapshot> {
        RuntimeArchitecture::approve_channel_binding(self, request).await
    }

    async fn reject_channel_binding(
        &self,
        request: crate::channel::api::ChannelBindingReviewRequest,
    ) -> anyhow::Result<ChannelBindingDecisionSnapshot> {
        RuntimeArchitecture::reject_channel_binding(self, request).await
    }

    async fn reset_channel_identity_binding(
        &self,
        binding_id: &str,
        reason: String,
        operator_id: String,
    ) -> anyhow::Result<Option<ChannelIdentityBindingSnapshot>> {
        RuntimeArchitecture::reset_channel_identity_binding(self, binding_id, reason, operator_id)
            .await
    }

    async fn reset_channel_thread_binding(
        &self,
        binding_id: &str,
        reason: String,
        operator_id: String,
    ) -> anyhow::Result<Option<ChannelThreadBindingSnapshot>> {
        RuntimeArchitecture::reset_channel_thread_binding(self, binding_id, reason, operator_id)
            .await
    }

    async fn rebind_channel_thread(
        &self,
        binding_id: &str,
        session_id: &str,
        workspace_id: String,
        reason: String,
        operator_id: String,
    ) -> anyhow::Result<Option<ChannelThreadBindingSnapshot>> {
        RuntimeArchitecture::rebind_channel_thread(
            self,
            binding_id,
            session_id,
            workspace_id,
            reason,
            operator_id,
        )
        .await
    }

    async fn list_channel_thread_bindings(
        &self,
        adapter_id: Option<&str>,
    ) -> anyhow::Result<Vec<ChannelThreadBindingSnapshot>> {
        RuntimeArchitecture::list_channel_thread_bindings(self, adapter_id).await
    }

    async fn list_channel_binding_decisions(
        &self,
        adapter_id: &str,
        limit: usize,
    ) -> anyhow::Result<Vec<ChannelBindingDecisionSnapshot>> {
        RuntimeArchitecture::list_channel_binding_decisions(self, Some(adapter_id), limit).await
    }

    async fn list_channel_ingress_diagnostics(
        &self,
        adapter_id: &str,
        limit: usize,
    ) -> anyhow::Result<Vec<ChannelIngressDiagnosticSnapshot>> {
        RuntimeArchitecture::list_channel_ingress_diagnostics(self, Some(adapter_id), limit).await
    }

    async fn queue_channel_assistant_response(
        &self,
        task_id: &str,
        payload_json: String,
    ) -> anyhow::Result<QueuedChannelDeliverySnapshot> {
        RuntimeArchitecture::queue_channel_assistant_response(self, task_id, payload_json).await
    }

    async fn list_channel_delivery_attempts(
        &self,
        limit: usize,
    ) -> anyhow::Result<Vec<ChannelDeliveryAttemptSnapshot>> {
        RuntimeArchitecture::list_channel_delivery_attempts(self, limit).await
    }

    async fn tick_channel_delivery(
        &self,
        limit: usize,
    ) -> anyhow::Result<ChannelDeliveryTickResult> {
        RuntimeArchitecture::tick_channel_delivery(self, limit).await
    }

    async fn tick_channel_transport_delivery(
        &self,
        adapter_id: &str,
        limit: usize,
    ) -> anyhow::Result<ChannelDeliveryTickResult> {
        RuntimeArchitecture::tick_channel_transport_delivery(self, adapter_id, limit).await
    }

    async fn tick_feishu_delivery(
        &self,
        adapter_id: &str,
        limit: usize,
        transport: &(dyn FeishuOutboundTransportPort + Send + Sync),
    ) -> anyhow::Result<ChannelDeliveryTickResult> {
        RuntimeArchitecture::tick_feishu_delivery(self, adapter_id, limit, transport).await
    }
}

#[async_trait]
impl ChannelIngressPromptSubmitRunner for RuntimeArchitecture {
    async fn execute_channel_ingress_prompt_submit(
        &self,
        prepared: ChannelIngressPromptSubmit,
    ) -> anyhow::Result<ChannelIngressResult> {
        let skill_resolution = self
            .resolve_skill_attachments(&prepared.session.workspace_id, &prepared.skill_names)
            .await?;
        let result = RuntimeArchitecture::execute_prepared_submit_for_session(
            self,
            self,
            PreparedSubmitForSessionInput {
                session: prepared.session,
                prompt_text: prepared.prompt_text,
                skill_resolution,
                gateway_ingress: Some(prepared.gateway_ingress),
                channel_evidence: Some(prepared.channel_evidence),
                prompt_mode: PromptExecutionMode::Normal,
            },
        )
        .await?;
        self.fire_channel_message_watch_triggers(
            &prepared.trigger_adapter_id,
            &prepared.trigger_external_thread_id,
            &prepared.trigger_external_message_id,
            time::OffsetDateTime::now_utc(),
        )
        .await?;

        Ok(ChannelIngressResult {
            session_id: result.session_id,
            task_id: result.task_id,
            task_lifecycle_state: result.task_lifecycle_state,
            created_session: false,
            duplicate_ingress: false,
            binding_state: "ACTIVE".to_owned(),
            binding_decision_id: prepared.binding_decision_id,
            ingress_diagnostic_id: Some(prepared.ingress_diagnostic_id),
            duplicate_reason: None,
        })
    }
}
