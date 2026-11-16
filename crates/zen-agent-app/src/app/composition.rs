use crate::{
    app::{
        constrained_process_descriptor::ConstrainedProcessDescriptor,
        contracts::{
            AggregatedDiagnosticsReader, ChannelDeliverySourceAuthorization,
            ChannelDeliverySourceAuthorizationPort, PromptSubmitExecutor, ReadinessSessionReader,
            ReadinessSessionResolution, ReadinessSkillReader, RuntimeEventJournal,
            RuntimeSideEffects, SessionDiagnosticsReader,
        },
        coordinator::RuntimeCoordinator,
        core_types::{
            ExecuteToolCallInput, PromptContextSourceData, PromptContextSourceRequest,
            ProviderCostEstimate, ProviderCostEstimateRequest, ProviderCostEstimator,
            RegisteredToolCallAppOutcome, RegisteredToolExecutionOutcome,
            RuntimeTaskTransitionOutcome, TaskExecutionState, TaskTransitionRecommendation,
            ToolTaskTransitionIntent,
        },
        sandbox_process_bridge::SandboxProcessBridge,
        scoped_approval_handoff::ScopedApprovalHandoff,
        services::{
            autonomy::{AutonomyService, AutonomyServiceDeps},
            channel::{
                ChannelIngressWorkflowStep, ChannelService, ChannelServiceDeps,
                ChannelTransportPollWorkflow, FeishuCallbackIngressWorkflowStep,
            },
            diagnostics::{DiagnosticsService, DiagnosticsServiceDeps},
            extensions::{ExtensionService, ExtensionServiceDeps},
            knowledge::{KnowledgeService, KnowledgeServiceDeps},
            learning::{LearningService, LearningServiceDeps},
            memory::{MemoryService, MemoryServiceDeps},
            model_assistant_completion::{
                FinalAssistantCompletionInput, ModelAssistantCompletionService,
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
    channel::snapshot::{
        ChannelBindingDecisionSnapshot, ChannelDeliveryAttemptSnapshot, ChannelDeliveryTickResult,
        ChannelDeliveryWorkerStatusSnapshot, ChannelIdentityBindingSnapshot,
        ChannelIngressDiagnosticSnapshot, ChannelPromptEvidenceSnapshot, ChannelSnapshot,
        ChannelThreadBindingSnapshot, ChannelTraceListItemSnapshot, ChannelTraceSnapshot,
        ChannelTransportTestSnapshot, FeishuTransportCheckSnapshot, QueuedChannelDeliverySnapshot,
    },
    extensions::{
        catalog_projection::{
            ExplainSkillCatalogRequest, ListSkillCatalogRequest, SkillCatalogProjectionCache,
        },
        catalog_snapshot::{SkillCatalogExplainSnapshot, SkillCatalogProjection},
        lifecycle::ExecutableSourceRollbackEvidenceRequest,
        skill_daily_plan::{PreviewSkillDailyPlanRequest, SkillDailyPlanSnapshot},
        skill_recommendation::{RecommendSkillsRequest, SkillRecommendationSnapshot},
        snapshot::{
            ExtensionsCatalogSnapshot, RemoteCatalogEntryOperatorSnapshot,
            RemoteRegistryInstallReviewSnapshot, RemoteRegistryRefreshSnapshot,
            RemoteRegistrySourceOperatorSnapshot, RemoteRegistryStagedProposalSnapshot,
            SkillPackageExplanationSnapshot, SkillPackageFileViewSnapshot,
            SkillPackageInspectSnapshot, SkillPackageReadinessSnapshot, SkillPackageStateSnapshot,
            SkillPackageSummarySnapshot,
        },
    },
    mcp::{
        diagnostics::McpRuntimeDiagnosticsInput, operator::McpOperatorConfigCatalogInput,
        resource_read::ReadMcpResourceRequest, snapshot::McpResourceReadSnapshot,
    },
    memory::snapshot::{MemoryEvidenceSnapshot, MemorySnapshot},
    readiness::snapshot::{ReadinessCheckSnapshot, ReadinessRequest, ReadinessSnapshot},
    session::{
        api::{InterruptSessionResult, ResumeSessionResult, SubmitPromptResult},
        session_skill_state::SessionSkillStateService,
        snapshot::{
            RuntimeEventDeltaSnapshot, SessionListSnapshot, SessionRuntimeSnapshot,
            SessionTranscriptSnapshot,
        },
        workflow::{
            calibration::{
                observe_prepared_calibration, prepare_calibration_usage,
                CalibrationObservationOutcome, CalibrationUsagePreparation,
            },
            llm_compaction_integration::{
                apply_llm_compaction_summary, ApplyLlmCompactionInput,
                ChatModelLlmCompactionSummarizer, OwnedChatModelLlmCompactionSummarizer,
            },
            prompt_execution::PromptExecutionWorkflow,
            replay::SessionPromptContext,
            skill_attachment::{
                build_skill_runtime_environment_from_tools,
                resolve_skill_attachments_with_environment, SkillAttachmentPolicySource,
                SkillAttachmentResolution,
            },
            submit_prompt::{
                llm_compaction_pressure_gate_allows, resolve_llm_compaction_pressure_state,
                PromptAssemblyTrace, PromptPressureInput,
            },
        },
    },
    stewardship::snapshot::{
        FollowUpTaskSnapshot, GoalMemoryLinkSnapshot, ScheduleIntentSnapshot,
        ScheduleRunPreviewSnapshot, StewardshipGoalSnapshot, WatchTriggerSnapshot,
    },
    stewardship::workflow::schedules::build_scheduled_automation_run,
    task::api::SchedulerTickResult,
    task::diagnostics::build_task_diagnostics_snapshot,
    task::snapshot::{
        ApprovalRequestSnapshot, BackgroundJobSnapshot, RememberedApprovalDecisionSnapshot,
        TaskDiagnosticsSnapshot, TaskEventDeltaSnapshot, TaskRuntimeSnapshot, ToolCallSnapshot,
        ToolDiagnosticsSnapshot,
    },
    task::workflow::tool_calls::ParsedToolPrompt,
};
use anyhow::anyhow;
use async_trait::async_trait;
use std::{collections::HashMap, path::PathBuf, sync::Arc, time::Duration};
use uuid::Uuid;
use zen_agent_domain::{
    scheduled_action_uuid, AutonomyActionKind, AutonomyLevel,
    CalibrationObservationDegradedPayload, CalibrationPolicyV1, ChannelDeliverySourceEvidence,
    ChannelPromptEvidenceRecordedPayload, CompressionLayer, ContextBudgetPolicy,
    ContextBudgetPolicyOverride, ContextGuardState, ContextReductionPolicy, DelegationScopeId,
    DeliveryAttemptId, ExecutableSourceLifecycleEvidence, ExecutableSourceLifecycleSnapshot,
    ExternalSourceId, ExternalSourceKind, FeishuChannelConfig, FollowUpTask, GoalMemoryLinkKind,
    HookDryRunMode, HookLifecycleEvent, LlmCompactionBreakerPolicy, LlmCompactionMode,
    LlmCompactionPolicy, McpAuthorizationState, McpCatalogSnapshot, McpServerCheckEvidence,
    McpServerOperatorSnapshot, MemoryDepositionPolicy, MemoryEvidenceRetrievalScope,
    MemoryEvidenceSourceKind, MemoryFailureCategory, ModelToolCall, PersonalBudgetLimit,
    ProviderUsageActualEvidence, RuntimeEventId, RuntimeEventKind, RuntimeEventRecord,
    ScheduleIntent, ScheduleIntentId, ScheduleIntentState, ScheduledAutomationRun,
    ScheduledAutomationRunKind, ScheduledAutomationRunState, SchedulerGatePolicy,
    SemanticFoldRuntimeConfig, SessionId, SkillContextBlock, StewardshipGoal, StewardshipGoalId,
    TaskEventRecord, TaskId, TaskLifecycleState, ToolCallCompletedPayload, ToolCallRecord,
    ToolOutputCompactionEvidence, ToolOutputCompactionRule, ToolOutputContextProjectionRecord,
    WatchTrigger, WatchTriggerState,
};
use zen_agent_domain::{SessionRecord, TaskRecord};
use zen_agent_ports::{
    AutonomyStorePort, BackgroundJobStorePort, BudgetLedgerPort, CalibrationStorePort,
    CanaryPromotionStorePort, ChannelDeliveryGovernanceStatePort, ChannelPairingStorePort,
    ChannelStorePort, ChannelTraceStorePort, ChannelTransportRegistryPort,
    ChatModelCapabilityMetadata, ChatModelPort, ContextGuardStorePort, ContextProjectionStorePort,
    CredentialPoolPort, ExecutableSourceLifecycleStorePort, ExperienceRecordStorePort,
    ExtensionCatalogPort, ExternalSourceTrustPolicyStorePort, FeishuCallbackVerifierPort,
    GatewayBindingStorePort, HookLifecycleObservationRequest, HookLifecycleObserverPort,
    HookRegistryPort, LearningIntentStorePort, LegacyApprovalHistoryReader,
    McpAuthorizationStorePort, McpClientPort, McpConfigStorePort,
    McpOAuthAuthorizationWorkflowPort, McpOAuthDeviceAuthorizationStorePort,
    McpOAuthPkceAuthorizationStorePort, McpOAuthPkceCallbackListenerFactoryPort,
    McpOAuthPkceCallbackSessionPort, McpOAuthTokenStorePort, McpOperatorStorePort,
    McpRegistryStorePort, McpToolGrantStorePort, MemoryDepositionStorePort,
    MemoryEvidenceStorePort, MemoryStorePort, PolicyEvaluatorPort, ProfileFactStorePort,
    PromptGuardPort, PromptGuardRequest, ReductionMetricsStorePort, RemoteRegistryCatalogPort,
    RemoteRegistryEvidenceStorePort, RemoteRegistryReviewStorePort, RuntimeEventStorePort,
    SandboxProfileCatalogPort, SemanticRendererPort, SessionSkillConfirmationStorePort,
    SessionSkillOperationsStorePort, SessionSkillStateStorePort, SessionStorePort,
    SkillAttachmentProposalStorePort, SkillCandidateStorePort, SkillEffectivenessFeedbackStorePort,
    SkillPackageStateStorePort, SkillRegistryStorePort, StewardshipStorePort,
    TaskDelegationPlanStorePort, TaskEventStorePort, TaskGraphStorePort, TaskStorePort,
    ToolCallStorePort, ToolExecutorPort, ToolOutputCompactionRequest, ToolOutputCompactorPort,
    ToolRegistryConflict, ToolRegistryPort, ToolSpecQuery, WorkspaceFrontierRuntimePolicyStorePort,
    WorkspaceReductionPolicyStorePort,
};

#[path = "composition_helpers.rs"]
mod composition_helpers;
pub(crate) use composition_helpers::classify_memory_error_category;
use composition_helpers::{
    build_recovery_note, build_reduction_metric_sample, compression_layer_from_str,
    digest_context_reduction_policy, is_terminal_task_state, latest_provider_usage_record,
    mcp_server_id_from_normalized_tool_name, nonnegative_sequence_no,
};

#[derive(Debug, Clone)]
#[allow(dead_code)] // retained for skill-feedback wiring / architecture smoke surface
pub(crate) struct AttachmentFeedbackContext {
    pub decision_id: String,
    pub session_id: String,
    pub task_id: Option<String>,
    pub occurred_at: time::OffsetDateTime,
}
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct McpPkceAuthorizationSecretMaterial {
    pub server_id: String,
    pub state: String,
    pub nonce: String,
    pub code_verifier: String,
}

pub(crate) type McpPkceAuthorizationSecretStore =
    Arc<tokio::sync::Mutex<HashMap<String, McpPkceAuthorizationSecretMaterial>>>;
pub(crate) type McpPkceCallbackSessionStore =
    Arc<tokio::sync::Mutex<HashMap<String, Arc<dyn McpOAuthPkceCallbackSessionPort>>>>;

#[derive(Clone, Default)]
pub(crate) struct RuntimeOptions {
    pub team_enforced: bool,
    pub team_model_max_output_tokens: Option<u32>,
    pub team_risk_policy_path: Option<std::path::PathBuf>,
    pub session_workspace: Option<Arc<crate::workspace::WorkspaceService>>,
    pub team_feishu: Option<zen_agent_core::FeishuProfileConfig>,
    pub im_approval_card_transport: Option<Arc<dyn zen_agent_ports::ImApprovalCardPort>>,
    pub approval_cards: Option<Arc<crate::team_approval_cards::TeamApprovalCards>>,
    pub prompt_guard: Option<Arc<dyn zen_agent_ports::PromptGuardPort>>,
    pub result_admission: Option<crate::mobile_access::dispatch::ResultAdmissionConfig>,
    pub sandbox_process_bridge: Option<Arc<SandboxProcessBridge>>,
    pub production_docker_runtime: Option<
        Arc<
            zen_agent_adapters::DockerSandboxRuntime<
                zen_agent_adapters::ProcessDockerCliTransport,
                zen_agent_adapters::EmptyProductionDockerActivationEnvironmentProvider,
            >,
        >,
    >,
    pub sandbox_readiness_provider: Arc<crate::readiness::snapshot::SandboxReadinessProvider>,
    pub scoped_approval_handoff: Option<Arc<ScopedApprovalHandoff>>,
    pub policy_tool_approval_handoff:
        Option<Arc<super::policy_tool_approval_handoff::PolicyToolApprovalHandoff>>,
    pub constrained_process_descriptor: Option<Arc<ConstrainedProcessDescriptor>>,
    pub credential_pool: Option<Arc<dyn CredentialPoolPort>>,
    pub mcp_client: Option<Arc<dyn McpClientPort>>,
    pub mcp_operator_store: Option<Arc<dyn McpOperatorStorePort>>,
    pub mcp_registry_store: Option<Arc<dyn McpRegistryStorePort>>,
    pub mcp_config_store: Option<Arc<dyn McpConfigStorePort>>,
    pub mcp_tool_grant_store: Option<Arc<dyn McpToolGrantStorePort>>,
    pub mcp_operator_config_catalog: McpOperatorConfigCatalogInput,
    pub mcp_authorization_store: Option<Arc<dyn McpAuthorizationStorePort>>,
    pub mcp_oauth_token_store: Option<Arc<dyn McpOAuthTokenStorePort>>,
    pub mcp_oauth_device_authorization_store: Option<Arc<dyn McpOAuthDeviceAuthorizationStorePort>>,
    pub mcp_oauth_pkce_authorization_store: Option<Arc<dyn McpOAuthPkceAuthorizationStorePort>>,
    pub mcp_oauth_pkce_authorization_secrets: McpPkceAuthorizationSecretStore,
    pub mcp_oauth_pkce_callback_listener_factory:
        Option<Arc<dyn McpOAuthPkceCallbackListenerFactoryPort>>,
    pub mcp_oauth_pkce_callback_sessions: McpPkceCallbackSessionStore,
    pub mcp_oauth_authorization_workflow: Option<Arc<dyn McpOAuthAuthorizationWorkflowPort>>,
    pub mcp_oauth_binding_locks:
        Arc<tokio::sync::Mutex<HashMap<String, std::sync::Weak<tokio::sync::Mutex<()>>>>>,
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
    pub memory_deposition_policy: MemoryDepositionPolicy,
    pub semantic_memory: Option<crate::RuntimeSemanticMemoryDeps>,
    pub semantic_memory_setup_reason: Option<String>,
    pub context_budget_policy: ContextBudgetPolicy,
    pub context_budget_policy_override: Option<ContextBudgetPolicyOverride>,
    pub context_reduction_policy: ContextReductionPolicy,
    pub frontier_release_default: zen_agent_domain::FrontierRuntimeMode,
    pub frontier_kill_switch: bool,
    pub semantic_fold_runtime_config: SemanticFoldRuntimeConfig,
    pub semantic_renderer: Option<Arc<dyn SemanticRendererPort>>,
    pub recall_rollout_policy: zen_agent_domain::RecallRolloutPolicy,
    pub calibration_rollout_policy: zen_agent_domain::CalibrationRolloutPolicy,
    pub frontier_runtime_policy_store: Option<Arc<dyn WorkspaceFrontierRuntimePolicyStorePort>>,
    pub hybrid_recall_triage_evidence:
        Option<crate::app::services::memory::HybridRecallTriageEvidenceInput>,
    pub channel_streaming: crate::channel::workflow::stream::ChannelStreamSupervisorConfig,
    pub channel_transport_registry: Option<Arc<dyn ChannelTransportRegistryPort>>,
    pub max_model_tool_turns: Option<usize>,
    pub skill_discovery_tools_enabled: bool,
    pub skill_daily_use_ui_enabled: bool,
    pub skill_proposal_creation_enabled: bool,
    pub session_skill_prompt_inheritance_enabled: bool,
    pub session_skill_maintenance_policy: crate::SessionSkillMaintenancePolicy,
    pub knowledge: Option<crate::RuntimeKnowledgeDeps>,
    pub web_retrieval: Option<crate::RuntimeWebRetrievalDeps>,
    pub history_deps: Option<crate::RuntimeHistoryDeps>,
    pub knowledge_use_tracker: Option<Arc<crate::KnowledgeUseTracker>>,
    pub knowledge_feedback: Option<crate::RuntimeKnowledgeFeedbackDeps>,
    pub retrieval_state: Option<crate::retrieval::runtime::RetrievalState>,
    pub session_skill_deps: Option<crate::RuntimeSessionSkillDeps>,
    pub team_stores: Option<zen_agent_ports::TeamWorkspaceStoreBundle>,
    pub team_knowledge_store: Option<Arc<dyn zen_agent_ports::TeamKnowledgeStorePort>>,
    pub calibration_store: Option<Arc<dyn zen_agent_ports::CalibrationStorePort>>,
    pub legacy_approval_store_for_test: Option<Arc<dyn zen_agent_ports::ApprovalRequestStorePort>>,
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
    pub llm_compaction_deterministic_fallback_available: bool,
    pub hybrid_recall_enabled: bool,
    pub remote_embedding_enabled: bool,
    pub memory_deposition_enabled: bool,
    pub knowledge_configured: bool,
    pub skill_discovery_tools_enabled: bool,
    pub skill_daily_use_ui_enabled: bool,
    pub skill_proposal_creation_enabled: bool,
    pub session_skill_prompt_inheritance_enabled: bool,
    pub frontier_release_default: zen_agent_domain::FrontierRuntimeMode,
    pub frontier_kill_switch: bool,
    pub semantic_fold_enabled: bool,
    pub semantic_fold_kill_switch: bool,
    pub semantic_fold_allowlisted_workspace_count: usize,
    pub semantic_fold_allowlisted_route_count: usize,
    pub semantic_fold_release_default_enabled: bool,
    pub recall_rollout_configured_mode: zen_agent_domain::RecallRolloutMode,
    pub recall_rollout_effective_default: crate::RecallProductionPath,
    pub recall_rollout_kill_switch: bool,
    pub recall_rollout_canary_basis_points: u16,
    pub calibration_rollout_configured_mode: zen_agent_domain::CalibrationRolloutMode,
    pub calibration_rollout_effective_default: zen_agent_domain::CalibrationProductionPath,
    pub calibration_rollout_kill_switch: bool,
    pub calibration_rollout_canary_basis_points: u16,
}
pub trait TaskGraphRuntimeStore:
    TaskStorePort + TaskGraphStorePort + TaskDelegationPlanStorePort
{
}
impl<T> TaskGraphRuntimeStore for T where
    T: TaskStorePort + TaskGraphStorePort + TaskDelegationPlanStorePort
{
}
#[derive(Clone)]
pub(crate) struct RuntimeChannelDeliverySourceAuthorization {
    stewardship: Arc<dyn StewardshipStorePort>,
    autonomy: Arc<dyn AutonomyStorePort>,
}

impl RuntimeChannelDeliverySourceAuthorization {
    pub(crate) fn new(
        stewardship: Arc<dyn StewardshipStorePort>,
        autonomy: Arc<dyn AutonomyStorePort>,
    ) -> Self {
        Self {
            stewardship,
            autonomy,
        }
    }
}

#[async_trait]
impl ChannelDeliverySourceAuthorizationPort for RuntimeChannelDeliverySourceAuthorization {
    async fn inspect_channel_delivery_source(
        &self,
        evidence: &ChannelDeliverySourceEvidence,
        now: time::OffsetDateTime,
    ) -> anyhow::Result<ChannelDeliverySourceAuthorization> {
        let Some(reference) = evidence.source_reference_id.as_deref() else {
            return Ok(denied_channel_delivery_source());
        };

        if let Some(raw_id) = reference.strip_prefix("schedule_intent:") {
            let intent_id = ScheduleIntentId(Uuid::parse_str(raw_id)?);
            let Some(intent) = self.stewardship.get_schedule_intent(&intent_id).await? else {
                return Ok(denied_channel_delivery_source());
            };
            if intent.workspace_id != evidence.workspace_id {
                return Ok(denied_channel_delivery_source());
            }
            let scheduler_allowed = if let Some(goal_id) = intent.goal_id.as_ref() {
                self.stewardship
                    .list_watch_triggers_for_goal(goal_id, 100)
                    .await?
                    .into_iter()
                    .any(|trigger| {
                        trigger.origin_schedule_intent_id.as_ref() == Some(&intent_id)
                            && trigger.state != WatchTriggerState::Canceled
                            && trigger.scheduler_gate_policy == SchedulerGatePolicy::Normal
                    })
            } else {
                false
            } && intent.state == ScheduleIntentState::Approved;
            let level = self
                .autonomy
                .get_workspace_autonomy_level(&evidence.workspace_id)
                .await?;
            return Ok(ChannelDeliverySourceAuthorization {
                scheduler_allowed,
                autonomy_allowed: autonomy_level_rank(&level)
                    >= autonomy_level_rank(&intent.required_autonomy_level),
                delegation_allowed: true,
            });
        }

        if let Some(raw_id) = reference.strip_prefix("delegation_scope:") {
            let scope_id = DelegationScopeId(Uuid::parse_str(raw_id)?);
            let scope = self.autonomy.get_delegation_scope(&scope_id).await?;
            let delegation_allowed = scope.is_some_and(|scope| {
                scope.workspace_id == evidence.workspace_id
                    && scope.is_active_at(now)
                    && scope.autonomy_level == AutonomyLevel::ScopedAutoAction
                    && scope
                        .allowed_actions
                        .contains(&AutonomyActionKind::ChannelSend)
            });
            let level = self
                .autonomy
                .get_workspace_autonomy_level(&evidence.workspace_id)
                .await?;
            return Ok(ChannelDeliverySourceAuthorization {
                scheduler_allowed: true,
                autonomy_allowed: level == AutonomyLevel::ScopedAutoAction,
                delegation_allowed,
            });
        }

        Ok(denied_channel_delivery_source())
    }
}

fn denied_channel_delivery_source() -> ChannelDeliverySourceAuthorization {
    ChannelDeliverySourceAuthorization {
        scheduler_allowed: false,
        autonomy_allowed: false,
        delegation_allowed: false,
    }
}

fn autonomy_level_rank(level: &AutonomyLevel) -> u8 {
    match level {
        AutonomyLevel::ObserveOnly => 0,
        AutonomyLevel::DraftOnly => 1,
        AutonomyLevel::AskBeforeAction => 2,
        AutonomyLevel::ScopedAutoAction => 3,
    }
}

#[derive(Clone)]
pub(crate) struct RuntimeDependencyHandles {
    pub sessions: Arc<dyn SessionStorePort>,
    pub skill_attachment_proposals: Arc<dyn SkillAttachmentProposalStorePort>,
    pub session_skill_states: Arc<dyn SessionSkillStateStorePort>,
    pub session_skill_confirmations: Arc<dyn SessionSkillConfirmationStorePort>,
    pub session_skill_operations: Arc<dyn SessionSkillOperationsStorePort>,
    pub runtime_events: Arc<dyn RuntimeEventStorePort>,
    pub calibration: Arc<dyn CalibrationStorePort>,
    pub tasks: Arc<dyn TaskStorePort>,
    pub task_graphs: Arc<dyn TaskGraphRuntimeStore>,
    pub task_events: Arc<dyn TaskEventStorePort>,
    pub tool_calls: Arc<dyn ToolCallStorePort>,
    pub approvals: Arc<dyn LegacyApprovalHistoryReader>,
    pub background_jobs: Arc<dyn BackgroundJobStorePort>,
    pub memories: Arc<dyn MemoryStorePort>,
    pub memory_vector_index: Option<Arc<dyn zen_agent_ports::MemoryVectorIndexPort>>,
    pub memory_evidence: Arc<dyn MemoryEvidenceStorePort>,
    pub memory_deposition: Arc<dyn MemoryDepositionStorePort>,
    pub context_guard: Arc<dyn ContextGuardStorePort>,
    pub context_projections: Arc<dyn ContextProjectionStorePort>,
    pub workspace_reduction_policy: Arc<dyn WorkspaceReductionPolicyStorePort>,
    pub reduction_metrics: Arc<dyn ReductionMetricsStorePort>,
    pub canary_promotion: Arc<dyn CanaryPromotionStorePort>,
    pub frontier_runtime_policy: Arc<dyn WorkspaceFrontierRuntimePolicyStorePort>,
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
    pub skill_effectiveness_feedback: Arc<dyn SkillEffectivenessFeedbackStorePort>,
    pub skill_package_state: Arc<dyn SkillPackageStateStorePort>,
    pub gateway_bindings: Arc<dyn GatewayBindingStorePort>,
    pub channels: Arc<dyn ChannelStorePort>,
    pub channel_pairings: Arc<dyn ChannelPairingStorePort>,
    pub channel_traces: Arc<dyn ChannelTraceStorePort>,
    pub channel_delivery_governance: Arc<dyn ChannelDeliveryGovernanceStatePort>,
    pub channel_transport_registry: Arc<dyn ChannelTransportRegistryPort>,
    pub stewardship: Arc<dyn StewardshipStorePort>,
    pub autonomy: Arc<dyn AutonomyStorePort>,
}
#[derive(Clone)]
pub(crate) struct RuntimeServices {
    pub session: Arc<SessionService>,
    pub session_skill_state: Arc<SessionSkillStateService>,
    pub session_skill_maintenance: crate::SessionSkillMaintenanceRunner,
    pub session_skill_metrics: crate::SessionSkillMetricsInspector,
    pub turn: Arc<TurnService>,
    pub task: Arc<TaskService>,
    pub tool: Arc<ToolService>,
    pub prompt_execution: Arc<PromptExecutionEngine>,
    pub memory: Arc<MemoryService>,
    pub knowledge: Arc<KnowledgeService>,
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
        let session = Arc::new(
            SessionService::new(SessionServiceDeps {
                authorization_root: workspace_root.clone(),
                sessions: handles.sessions.clone(),
                runtime_events: handles.runtime_events.clone(),
                context_projections: handles.context_projections.clone(),
                context_guard: handles.context_guard.clone(),
                tasks: handles.tasks.clone(),
                approvals: handles.approvals.clone(),
                scoped_approvals: options.scoped_approval_handoff.clone(),
                background_jobs: handles.background_jobs.clone(),
                session_skill_states: handles.session_skill_states.clone(),
            })
            .with_team_identity_store(
                options
                    .team_feishu
                    .as_ref()
                    .and(options.team_stores.clone()),
            )
            .with_session_workspace(options.session_workspace.clone()),
        );
        let session_skill_state = Arc::new(SessionSkillStateService::new(
            handles.skill_attachment_proposals.clone(),
            handles.session_skill_states.clone(),
            handles.session_skill_confirmations.clone(),
        ));
        let mut knowledge_deps = options
            .knowledge
            .clone()
            .unwrap_or_else(crate::RuntimeKnowledgeDeps::empty);
        if options.team_enforced || options.team_feishu.is_some() {
            knowledge_deps.registry = match options.team_knowledge_store.clone() {
                Some(store) => Arc::new(zen_agent_adapters::TeamKnowledgeRegistry::new(
                    knowledge_deps.registry.clone(),
                    store,
                )),
                None => Arc::new(zen_agent_adapters::EmptyKnowledgeBackendRegistry),
            };
            knowledge_deps.coordinator = Arc::new(
                knowledge_deps
                    .coordinator
                    .with_registry(knowledge_deps.registry.clone()),
            );
        }
        let knowledge = Arc::new(KnowledgeService::new(KnowledgeServiceDeps {
            sessions: session.clone(),
            registry: knowledge_deps.registry,
            coordinator: knowledge_deps.coordinator,
            prompt_guard: handles.prompt_guard.clone(),
            allowed_backend_ids: knowledge_deps.allowed_backend_ids,
            operator: knowledge_deps.operator,
        }));
        let mut prompt_context = PromptContextService::new_with_policies(
            PromptContextServiceDeps {
                memories: handles.memories.clone(),
                memory_deposition: handles.memory_deposition.clone(),
                evidence: handles.memory_evidence.clone(),
                profiles: handles.profiles.clone(),
                skill_registry: handles.skill_registry.clone(),
                vector_index: handles.memory_vector_index.clone(),
                hybrid_triage_evidence: options.hybrid_recall_triage_evidence.clone(),
                knowledge: Some(knowledge.clone()),
            },
            options.context_budget_policy.clone(),
            options.recall_rollout_policy.clone(),
        );
        prompt_context.set_semantic_memory(options.semantic_memory.clone());
        let prompt_context = Arc::new(prompt_context);
        let task = Arc::new(TaskService::new(TaskServiceDeps {
            tasks: handles.tasks.clone(),
            task_events: handles.task_events.clone(),
            approvals: handles.approvals.clone(),
            scoped_approvals: options.scoped_approval_handoff.clone(),
            policy_tool_approvals: options.policy_tool_approval_handoff.clone(),
            sandbox_process_bridge: options.sandbox_process_bridge.clone(),
            tool_calls: handles.tool_calls.clone(),
            sessions: handles.sessions.clone(),
            background_jobs: handles.background_jobs.clone(),
            journal: session.clone(),
            memories: handles.memories.clone(),
            memory_deposition: handles.memory_deposition.clone(),
            learning_intents: handles.learning_intents.clone(),
            memory_deposition_policy: options.memory_deposition_policy.clone(),
            workspace_root: workspace_root.clone(),
            local_approval_profile_id: "local".to_owned(),
        }));
        let channel_delivery_source_authorization =
            Arc::new(RuntimeChannelDeliverySourceAuthorization::new(
                handles.stewardship.clone(),
                handles.autonomy.clone(),
            ));
        let channel = Arc::new(ChannelService::new(ChannelServiceDeps {
            team_identity: if options.team_enforced || options.team_feishu.is_some() {
                options
                    .team_stores
                    .as_ref()
                    .map(|stores| stores.identities.clone())
            } else {
                None
            },
            team_feishu: options.team_feishu.clone(),
            gateway_bindings: handles.gateway_bindings.clone(),
            channels: handles.channels.clone(),
            channel_pairings: handles.channel_pairings.clone(),
            channel_traces: handles.channel_traces.clone(),
            delivery_governance: handles.channel_delivery_governance.clone(),
            delivery_source_authorization: channel_delivery_source_authorization,
            credential_pool: options.credential_pool.clone(),
            sessions: session.clone(),
            control_sessions: session.clone(),
            tasks: task.clone(),
            extension_catalog: handles.extensions.clone(),
            transport_registry: handles.channel_transport_registry.clone(),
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
            tasks: task.clone(),
            experiences: handles.experiences.clone(),
            profiles: handles.profiles.clone(),
            skill_registry: handles.skill_registry.clone(),
        }));
        let memory = Arc::new(MemoryService::new(MemoryServiceDeps {
            prompt_context: prompt_context.clone(),
            memories: handles.memories.clone(),
            evidence: handles.memory_evidence.clone(),
            deposition: handles.memory_deposition.clone(),
            sessions: session.clone(),
            goals: stewardship.clone(),
            goal_links: stewardship.clone(),
            journal: session.clone(),
            background_jobs: handles.background_jobs.clone(),
            learning_intents: handles.learning_intents.clone(),
            deposition_policy: options.memory_deposition_policy.clone(),
        }));
        let skill_catalog_cache = Arc::new(SkillCatalogProjectionCache::new(
            Duration::from_secs(30),
            256,
        ));
        let skill_effectiveness = Arc::new(
            crate::SkillEffectivenessLearningService::with_skill_sources(
                handles.skill_effectiveness_feedback.clone(),
                handles.extensions.clone(),
                handles.skill_registry.clone(),
            ),
        );
        let extensions = Arc::new(ExtensionService::new(ExtensionServiceDeps {
            catalog: handles.extensions.clone(),
            package_state: handles.skill_package_state.clone(),
            skill_registry: handles.skill_registry.clone(),
            skill_catalog_cache: skill_catalog_cache.clone(),
            authoring: Arc::new(crate::SkillAuthoringService::new_with_tools(
                workspace_root.clone(),
                Arc::new(zen_agent_adapters::FilesystemSkillPackageWriter::default()),
                handles.extensions.clone(),
                handles.tool_registry.clone(),
            )),
            tools: handles.tool_registry.clone(),
            model_supports_tools: handles.chat_model.supports_tools(),
            runtime_events: handles.runtime_events.clone(),
            tasks: handles.tasks.clone(),
            task_graphs: handles.task_graphs.clone(),
            workspace_root: workspace_root.clone(),
            mcp_client: options.mcp_client.clone(),
            mcp_operator_store: options.mcp_operator_store.clone(),
            mcp_registry_store: options.mcp_registry_store.clone(),
            mcp_config_store: options.mcp_config_store.clone(),
            mcp_operator_config_catalog: Arc::new(std::sync::RwLock::new(
                options.mcp_operator_config_catalog.clone(),
            )),
            mcp_authorization_store: options.mcp_authorization_store.clone(),
            mcp_oauth_device_authorization_store: options
                .mcp_oauth_device_authorization_store
                .clone(),
            external_source_trust_policy: options.external_source_trust_policy_store.clone(),
            remote_registry_catalog: options.remote_registry_catalog.clone(),
            remote_registry_evidence: options.remote_registry_evidence_store.clone(),
            remote_registry_review: options.remote_registry_review_store.clone(),
            executable_source_lifecycle: options.executable_source_lifecycle_store.clone(),
            skill_effectiveness: skill_effectiveness.clone(),
            sessions: session.clone(),
            session_skill_state: session_skill_state.clone(),
            skill_daily_use_ui_enabled: options.skill_daily_use_ui_enabled,
            skill_proposal_creation_enabled: options.skill_proposal_creation_enabled,
            session_skill_prompt_inheritance_enabled: options
                .session_skill_prompt_inheritance_enabled,
            sandbox_process_bridge: options.sandbox_process_bridge.clone(),
        }));
        let learning = Arc::new(LearningService::new(LearningServiceDeps {
            experiences: handles.experiences.clone(),
            learning_intents: handles.learning_intents.clone(),
            profiles: handles.profiles.clone(),
            skill_candidates: handles.skill_candidates.clone(),
            skill_registry: handles.skill_registry.clone(),
            skill_catalog_cache: skill_catalog_cache.clone(),
            tasks: task.clone(),
            memory_evidence: memory.clone(),
            goal_links: stewardship.clone(),
            extension_catalog: handles.extensions.clone(),
            journal: session.clone(),
            terminal_projection: stewardship.clone(),
            skill_effectiveness,
        }));
        let side_effects = Arc::new(RuntimeSideEffectBridge::new(RuntimeSideEffectBridgeDeps {
            hook_lifecycle_observer: options.hook_lifecycle_observer.clone(),
        }));
        let tool = Arc::new(
            ToolService::new(ToolServiceDeps {
                remote_bindings: options
                    .result_admission
                    .as_ref()
                    .map(|c| c.bindings.clone()),
                retrieval: Arc::new(
                    crate::retrieval::runtime::RetrievalRuntime::new(
                        knowledge.clone(),
                        handles.prompt_guard.clone(),
                    )
                    .with_state(options.retrieval_state.clone().unwrap_or_default())
                    .with_web_deps(options.web_retrieval.clone())
                    .with_knowledge_use_tracker(options.knowledge_use_tracker.clone())
                    .with_knowledge_feedback(options.knowledge_feedback.clone())
                    .with_history(options.history_deps.clone(), handles.sessions.clone()),
                ),
                registry: handles.tool_registry.clone(),
                executor: handles.tool_executor.clone(),
                memory_recall: memory.clone(),
                skill_discovery: extensions.clone(),
                tool_calls: handles.tool_calls.clone(),
                sessions: handles.sessions.clone(),
                policy: handles.policy.clone(),
                sandbox_profiles: handles.sandbox_profiles.clone(),
                budget: handles.budget.clone(),
                output_compactor: handles.tool_output_compactor.clone(),
                approval_requests: handles.approvals.clone(),
                mcp_tool_grants: options.mcp_tool_grant_store.clone(),
                workspace_root: workspace_root.clone(),
                local_approval_profile_id: "local".to_owned(),
                session_tool_budget_limit: session_tool_budget_limit.clone(),
                model_supports_tools: handles.chat_model.supports_tools(),
                journal: session.clone(),
                approvals: task.clone(),
                diagnostics_evidence: extensions.clone(),
                mcp_catalog_registry: Some(extensions.clone()),
                side_effects: Some(side_effects.clone()),
                sandbox_process_bridge: options.sandbox_process_bridge.clone(),
                scoped_approval_handoff: options.scoped_approval_handoff.clone(),
                constrained_process_descriptor: options.constrained_process_descriptor.clone(),
            })
            .with_session_workspace(options.session_workspace.clone()),
        );
        let turn = Arc::new(TurnService::new(TurnServiceDeps {
            chat_model: handles.chat_model.clone(),
            prompt_guard: handles.prompt_guard.clone(),
            context_projections: handles.context_projections.clone(),
            runtime_events: handles.runtime_events.clone(),
            memories: handles.memories.clone(),
            memory_evidence: handles.memory_evidence.clone(),
            profiles: handles.profiles.clone(),
            extension_catalog: handles.extensions.clone(),
            extensions: extensions.clone(),
            tool: tool.clone(),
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
            knowledge: knowledge.clone(),
            session_skill_operations: handles.session_skill_operations.clone(),
            session_skill_stores_configured: options.session_skill_deps.is_some(),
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
        let session_skill_maintenance = crate::SessionSkillMaintenanceRunner::new(
            handles.session_skill_operations.clone(),
            handles.runtime_events.clone(),
            options.session_skill_maintenance_policy.clone(),
        )
        .expect("runtime session skill maintenance policy must be validated");
        let session_skill_metrics =
            crate::SessionSkillMetricsInspector::new(handles.session_skill_operations.clone());

        Self {
            session,
            session_skill_state,
            session_skill_maintenance,
            session_skill_metrics,
            turn,
            task,
            tool,
            prompt_execution,
            memory,
            knowledge,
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
            self.session_skill_state.service_name(),
            self.turn.service_name(),
            self.task.service_name(),
            self.tool.service_name(),
            self.prompt_execution.service_name(),
            self.memory.service_name(),
            self.knowledge.service_name(),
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
            (
                "session_skill_state".to_owned(),
                self.session_skill_state.dependency_count(),
            ),
            ("turn".to_owned(), self.turn.dependency_count()),
            ("task".to_owned(), self.task.dependency_count()),
            ("tool".to_owned(), self.tool.dependency_count()),
            (
                "prompt_execution".to_owned(),
                self.prompt_execution.dependency_count(),
            ),
            ("memory".to_owned(), self.memory.dependency_count()),
            ("knowledge".to_owned(), self.knowledge.dependency_count()),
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
    pub(crate) turn_cancellations: Arc<crate::session::cancellation::TurnCancellationRegistry>,
}

#[allow(dead_code)]
impl RuntimeArchitecture {
    pub(crate) fn feedback_sessions(&self) -> Arc<dyn SessionStorePort> {
        self.handles.sessions.clone()
    }
    pub(crate) fn retrieval_state(&self) -> crate::retrieval::runtime::RetrievalState {
        self.options.retrieval_state.clone().unwrap_or_default()
    }
    pub(crate) fn retrieval_knowledge_service(&self) -> Arc<KnowledgeService> {
        self.services.knowledge.clone()
    }
    pub(crate) fn retrieval_prompt_guard(&self) -> Arc<dyn PromptGuardPort> {
        self.handles.prompt_guard.clone()
    }

    pub(crate) fn new(
        mut handles: RuntimeDependencyHandles,
        mut options: RuntimeOptions,
        skill_attachment_policy_source: SkillAttachmentPolicySource,
        workspace_root: PathBuf,
        session_tool_budget_limit: PersonalBudgetLimit,
    ) -> Self {
        options.retrieval_state = Some(options.retrieval_state.unwrap_or_default());
        if options.team_enforced || options.team_feishu.is_some() {
            if let Some(semantic) = &options.semantic_memory {
                semantic.enable_team_budget(handles.budget.clone());
            }
            handles.chat_model = Arc::new(crate::team_tokens::TeamBudgetChatModel::new(
                handles.chat_model.clone(), handles.budget.clone(),
                options.team_model_max_output_tokens.unwrap_or(crate::team_tokens::DEFAULT_TEAM_MAX_OUTPUT_TOKENS),
            ));
            if options.semantic_fold_runtime_config.enabled {
                options.semantic_renderer = Some(Arc::new(crate::ChatModelSemanticRenderer::new(handles.chat_model.clone())));
            }
        }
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
            turn_cancellations: Arc::new(
                crate::session::cancellation::TurnCancellationRegistry::new(1_024),
            ),
        }
    }

    pub(crate) fn options(&self) -> &RuntimeOptions {
        let _ = &self.options.llm_compaction_breaker_policy;
        &self.options
    }

    pub(crate) fn team_policy_summary(&self) -> Option<zen_agent_domain::TeamPolicySummary> {
        self.handles.policy.team_policy_summary()
    }

    pub(crate) fn skill_attachment_policy_source(&self) -> &SkillAttachmentPolicySource {
        &self.skill_attachment_policy_source
    }

    pub(crate) async fn list_knowledge_backends_for_operator(
        &self,
    ) -> Result<crate::KnowledgeListSnapshot, crate::KnowledgeServiceError> {
        self.services.knowledge.list_for_operator().await
    }

    pub(crate) async fn inspect_knowledge_backend_for_operator(
        &self,
        backend_id: String,
    ) -> Result<crate::KnowledgeBackendOperatorSnapshot, crate::KnowledgeServiceError> {
        self.services
            .knowledge
            .inspect_for_operator(backend_id)
            .await
    }

    pub(crate) async fn check_knowledge_backend_for_operator(
        &self,
        backend_id: String,
    ) -> Result<crate::KnowledgeCheckSnapshot, crate::KnowledgeServiceError> {
        self.services.knowledge.check_for_operator(backend_id).await
    }

    pub(crate) async fn search_knowledge_for_operator(
        &self,
        request: crate::KnowledgeOperatorSearchRequest,
    ) -> Result<crate::KnowledgeSearchResponse, crate::KnowledgeServiceError> {
        self.services.knowledge.search_for_operator(request).await
    }

    pub(crate) async fn knowledge_readiness_for_operator(
        &self,
        now: time::OffsetDateTime,
    ) -> Result<crate::KnowledgeReadinessSnapshot, crate::KnowledgeServiceError> {
        self.services.knowledge.readiness_for_operator(now).await
    }

    pub(crate) fn task_store(&self) -> &dyn TaskStorePort {
        self.handles.tasks.as_ref()
    }
    pub(crate) fn task_store_handle(&self) -> Arc<dyn TaskStorePort> {
        self.handles.tasks.clone()
    }

    pub(crate) fn task_graph_store(&self) -> &dyn TaskGraphRuntimeStore {
        self.handles.task_graphs.as_ref()
    }

    pub(crate) fn context_guard_store(&self) -> &dyn ContextGuardStorePort {
        self.handles.context_guard.as_ref()
    }

    pub(crate) fn context_projection_store(&self) -> &dyn ContextProjectionStorePort {
        self.handles.context_projections.as_ref()
    }

    pub(crate) fn workspace_reduction_policy_store(
        &self,
    ) -> &dyn WorkspaceReductionPolicyStorePort {
        self.handles.workspace_reduction_policy.as_ref()
    }

    pub(crate) fn reduction_metrics_store(&self) -> &dyn ReductionMetricsStorePort {
        self.handles.reduction_metrics.as_ref()
    }

    pub(crate) fn canary_promotion_store(&self) -> &dyn CanaryPromotionStorePort {
        self.handles.canary_promotion.as_ref()
    }

    pub(crate) fn frontier_runtime_policy_store(
        &self,
    ) -> &dyn WorkspaceFrontierRuntimePolicyStorePort {
        self.handles.frontier_runtime_policy.as_ref()
    }

    pub(crate) async fn resolved_context_reduction_policy_for_workspace(
        &self,
        workspace_id: &str,
    ) -> anyhow::Result<zen_agent_domain::ResolvedContextReductionPolicy> {
        Ok(self
            .resolved_context_reduction_policy_with_digest_for_workspace(workspace_id)
            .await?
            .0)
    }

    pub(crate) async fn resolved_context_reduction_policy_with_digest_for_workspace(
        &self,
        workspace_id: &str,
    ) -> anyhow::Result<(zen_agent_domain::ResolvedContextReductionPolicy, String)> {
        let override_record = self
            .workspace_reduction_policy_store()
            .get_workspace_reduction_policy_override(workspace_id)
            .await?;
        let policy_digest = override_record
            .as_ref()
            .map(|record| record.policy_digest.clone())
            .unwrap_or_else(|| {
                digest_context_reduction_policy(&self.options.context_reduction_policy)
            });
        let mut release_default = self.options.context_reduction_policy.clone();
        release_default.global_context_planner_shadow_enabled |= self
            .options
            .context_budget_policy
            .global_context_planner_shadow_enabled;
        let resolved = zen_agent_domain::ContextReductionPolicy::resolve(
            zen_agent_domain::ContextReductionPolicyResolutionInput {
                release_default,
                workspace_override: override_record.map(|record| record.override_policy),
            },
        );
        Ok((resolved, policy_digest))
    }

    pub(crate) fn chat_model(&self) -> &dyn ChatModelPort {
        self.handles.chat_model.as_ref()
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

    pub(crate) fn channel_service(&self) -> &ChannelService {
        self.services.channel.as_ref()
    }

    pub(crate) fn session_service(&self) -> &SessionService {
        self.services.session.as_ref()
    }

    pub(crate) fn session_event_watch_runner(
        &self,
    ) -> crate::session::service::SessionEventWatchRunner {
        crate::session::service::SessionEventWatchRunner::new(self.services.session.clone())
    }

    pub(crate) fn session_skill_maintenance_runner(&self) -> crate::SessionSkillMaintenanceRunner {
        self.services.session_skill_maintenance.clone()
    }

    pub(crate) fn session_skill_metrics_inspector(&self) -> crate::SessionSkillMetricsInspector {
        self.services.session_skill_metrics.clone()
    }

    pub(crate) fn task_event_watch_runner(&self) -> crate::task::service::TaskEventWatchRunner {
        crate::task::service::TaskEventWatchRunner::new(self.services.task.clone())
    }

    pub(crate) fn task_service(&self) -> &TaskService {
        self.services.task.as_ref()
    }

    pub(crate) fn background_scheduler_runner(
        &self,
    ) -> crate::task::service::BackgroundSchedulerRunner {
        crate::task::service::BackgroundSchedulerRunner::new(self.services.task.clone())
    }

    pub(crate) fn stewardship_service(&self) -> &StewardshipService {
        self.services.stewardship.as_ref()
    }

    pub(crate) fn service_names(&self) -> Vec<&'static str> {
        self.coordinator.service_names()
    }

    pub(crate) async fn start_session(&self) -> anyhow::Result<SessionRuntimeSnapshot> {
        self.coordinator.start_session().await
    }

    pub(crate) async fn start_session_with_input(
        &self,
        input: crate::session::api::StartSessionInput,
    ) -> anyhow::Result<SessionRuntimeSnapshot> {
        self.coordinator.start_session_with_input(input).await
    }

    pub(crate) async fn create_session_record(&self) -> anyhow::Result<SessionRecord> {
        self.services.session.create_record().await
    }

    pub(crate) async fn submit_prompt_and_capture_messages<F, M>(
        &self,
        submit: F,
        chat_model: &M,
        expected_user_prompt: Option<&str>,
    ) -> anyhow::Result<Vec<zen_agent_domain::ModelMessage>>
    where
        F: std::future::Future<Output = anyhow::Result<SubmitPromptResult>>,
        M: crate::memory::workflow::retrieval::CapturedMessagesPort + ?Sized,
    {
        self.services
            .session
            .submit_prompt_and_capture_messages(submit, chat_model, expected_user_prompt)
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

    pub(crate) async fn inspect_channel_trace(
        &self,
        channel_trace_id: &str,
    ) -> anyhow::Result<ChannelTraceSnapshot> {
        self.services
            .channel
            .inspect_channel_trace(channel_trace_id)
            .await
    }

    pub(crate) async fn list_channel_traces(
        &self,
        adapter_id: Option<&str>,
        limit: usize,
    ) -> anyhow::Result<Vec<ChannelTraceListItemSnapshot>> {
        self.services
            .channel
            .list_channel_traces(adapter_id, limit)
            .await
    }

    pub(crate) async fn set_channel_enabled_for_actor(
        &self,
        actor: &zen_agent_domain::ActorContext,
        adapter_id: &str,
        enabled: bool,
    ) -> anyhow::Result<ChannelSnapshot> {
        self.services
            .channel
            .set_channel_enabled_for_actor(actor, adapter_id, enabled)
            .await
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

    pub(crate) async fn submit_gateway_prompt(
        &self,
        gateway_name: String,
        external_thread_id: String,
        prompt_text: String,
        skill_names: Vec<String>,
    ) -> anyhow::Result<crate::channel::api::GatewaySubmitPromptResult> {
        self.services
            .channel
            .submit_gateway_prompt(
                self,
                gateway_name,
                external_thread_id,
                prompt_text,
                skill_names,
            )
            .await
    }

    pub(crate) async fn configure_channel_delivery_governance(
        &self,
        request: crate::channel::api::ConfigureChannelDeliveryGovernanceRequest,
    ) -> anyhow::Result<zen_agent_domain::ChannelDeliveryGovernancePolicy> {
        self.services
            .channel
            .configure_channel_delivery_governance(request)
            .await
    }

    pub(crate) async fn configure_channel_im_controls(
        &self,
        request: crate::channel::api::ConfigureChannelImControlsRequest,
    ) -> anyhow::Result<crate::channel::snapshot::ChannelSnapshot> {
        self.services
            .channel
            .configure_channel_im_controls(request)
            .await
    }

    pub(crate) async fn configure_channel_pairing(
        &self,
        request: crate::channel::api::ConfigureChannelPairingRequest,
    ) -> anyhow::Result<crate::channel::snapshot::ChannelSnapshot> {
        self.services
            .channel
            .configure_channel_pairing(request)
            .await
    }

    pub(crate) async fn submit_channel_pairing(
        &self,
        request: crate::channel::api::SubmitChannelPairingRequest,
    ) -> anyhow::Result<crate::channel::snapshot::ChannelPairingSnapshot> {
        self.services.channel.submit_channel_pairing(request).await
    }

    pub(crate) async fn list_channel_pairing_challenges(
        &self,
        adapter_id: Option<&str>,
        limit: usize,
    ) -> anyhow::Result<Vec<crate::channel::snapshot::ChannelPairingSnapshot>> {
        self.services
            .channel
            .list_channel_pairing_challenges(adapter_id, limit)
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
        let step = self
            .services
            .channel
            .submit_feishu_callback_ingress(request, verifier)
            .await?;
        let FeishuCallbackIngressWorkflowStep::SubmitApproval(event, receipt) = step else {
            return Ok(step);
        };
        let Some(cards) = self.options.approval_cards.clone() else {
            return Ok(FeishuCallbackIngressWorkflowStep::Complete(
                crate::team_approval_cards::toast(false, false, "审批卡片未启用，请使用 CLI"),
            ));
        };
        let prepared = tokio::time::timeout(
            std::time::Duration::from_millis(1500),
            cards.prepare(event, receipt, time::OffsetDateTime::now_utc()),
        )
        .await;
        let prepared = match prepared {
            Ok(Ok(Some(prepared))) => prepared,
            Ok(Ok(None)) => {
                return Ok(FeishuCallbackIngressWorkflowStep::Complete(
                    crate::team_approval_cards::toast(true, true, "此审批已处理"),
                ))
            }
            _ => {
                return Ok(FeishuCallbackIngressWorkflowStep::Complete(
                    crate::team_approval_cards::toast(
                        false,
                        false,
                        "审批无效、已过期或当前无权操作",
                    ),
                ))
            }
        };
        let app = super::runtime::ZenAgentApp::from_architecture(self.clone());
        tokio::spawn(async move {
            let request_id = prepared.event.action.request_id;
            let ingress = crate::TrustedIngressContext::channel().with_actor(prepared.actor);
            if let Ok(ingress) = ingress {
                let result = app
                    .task()
                    .respond_approval_from_ingress(
                        request_id.to_string(),
                        if prepared.event.action.decision == "approve" {
                            "approve"
                        } else {
                            "deny"
                        }
                        .into(),
                        "Feishu approval card".into(),
                        crate::RespondApprovalOptions {
                            expected_updated_at: Some(prepared.event.action.expected_updated_at),
                            requested_scope: Some(prepared.scope),
                            ..Default::default()
                        },
                        ingress,
                    )
                    .await;
                if result.is_err() {
                    tracing::warn!(reason_code = "approval.card.decision_or_continuation_failed");
                }
            }
            if cards
                .record_if_decided(&request_id, prepared.receipt)
                .await
                .is_err()
            {
                tracing::warn!(reason_code = "approval.card.receipt_failed");
            }
        });
        Ok(FeishuCallbackIngressWorkflowStep::Complete(
            crate::team_approval_cards::toast(true, false, "审批正在处理"),
        ))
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

    pub(crate) async fn run_feishu_transport_check(
        &self,
        request: crate::channel::api::FeishuTransportCheckRequest,
    ) -> anyhow::Result<FeishuTransportCheckSnapshot> {
        self.services
            .channel
            .run_feishu_transport_check(request)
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

    pub async fn build_prompt_context_snapshot_for_test(
        &self,
        session_id: String,
        prompt_text: &str,
    ) -> anyhow::Result<crate::session::context_service::PromptContextSnapshot> {
        let session_id_value = SessionId(Uuid::parse_str(&session_id)?);
        let session = self
            .get_session_record(&session_id_value)
            .await?
            .ok_or_else(|| anyhow!("session not found"))?;
        let resolved_frontier = crate::app::frontier_rollout::resolve_frontier_runtime_policy(
            &self.options,
            self.frontier_runtime_policy_store(),
            &session.workspace_id,
        )
        .await?;
        let prompt_context =
            crate::session::workflow::replay::load_submit_prompt_context_for_frontier_policy(
                resolved_frontier,
                &session.session_id,
                &session.workspace_id,
                &*self.handles.runtime_events,
                &*self.handles.context_projections,
                &zen_agent_core::ContextCompressionPolicy::for_p4_m2(),
            )
            .await?;
        let pressure_input = self.prompt_pressure_input(
            &session,
            &prompt_context.replay_events,
            prompt_context.through_sequence_no,
        );
        self.build_prompt_context_snapshot_from_parts(
            &session,
            prompt_context,
            prompt_text,
            Vec::new(),
            None,
            pressure_input,
            time::OffsetDateTime::now_utc()
                + time::Duration::milliseconds(
                    crate::app::services::knowledge::prompt_knowledge_timeout_millis(),
                ),
            tokio_util::sync::CancellationToken::new(),
        )
        .await
    }

    pub async fn get_tool_output_projection(
        &self,
        tool_call_id: &str,
    ) -> anyhow::Result<Option<ToolOutputContextProjectionRecord>> {
        self.handles
            .context_projections
            .get_tool_output_projection(tool_call_id)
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

    pub(crate) async fn queue_delegated_channel_response(
        &self,
        session_id: &str,
        workspace_id: String,
        delegation_scope_id: String,
        body_text: String,
    ) -> anyhow::Result<QueuedChannelDeliverySnapshot> {
        self.services
            .channel
            .queue_delegated_channel_response(
                session_id,
                workspace_id,
                format!("delegation_scope:{delegation_scope_id}"),
                body_text,
            )
            .await
    }
    pub(crate) async fn queue_channel_assistant_response_for_thread(
        &self,
        thread_binding_id: &str,
        body_text: String,
    ) -> anyhow::Result<QueuedChannelDeliverySnapshot> {
        self.services
            .channel
            .queue_channel_assistant_response_for_thread(thread_binding_id, body_text)
            .await
    }

    pub(crate) async fn record_channel_stream_finalized_delivery(
        &self,
        task_id: TaskId,
        evidence: ChannelPromptEvidenceRecordedPayload,
        assistant_text: String,
        adapter_payload_hash: String,
    ) -> anyhow::Result<Option<QueuedChannelDeliverySnapshot>> {
        self.services
            .channel
            .record_channel_stream_finalized_delivery(
                task_id,
                evidence,
                assistant_text,
                adapter_payload_hash,
            )
            .await
    }

    pub(crate) async fn queue_channel_task_completion_delivery(
        &self,
        task_id: TaskId,
        evidence: ChannelPromptEvidenceRecordedPayload,
        assistant_text: String,
    ) -> anyhow::Result<Option<QueuedChannelDeliverySnapshot>> {
        self.services
            .channel
            .queue_channel_task_completion_delivery(task_id, evidence, assistant_text)
            .await
    }

    pub(crate) async fn queue_channel_stream_fallback_delivery(
        &self,
        task_id: TaskId,
        evidence: ChannelPromptEvidenceRecordedPayload,
        assistant_text: String,
        reason_code: String,
    ) -> anyhow::Result<Option<QueuedChannelDeliverySnapshot>> {
        self.services
            .channel
            .queue_channel_stream_fallback_delivery(task_id, evidence, assistant_text, reason_code)
            .await
    }

    pub(crate) async fn run_channel_stream_supervisor(
        &self,
        input: crate::channel::workflow::stream::ChannelStreamSupervisorInput,
    ) -> anyhow::Result<crate::channel::workflow::stream::ChannelStreamSupervisorOutcome> {
        self.services
            .channel
            .run_channel_stream_supervisor(input)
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

    pub(crate) async fn tick_channel_delivery_under_worker_lease(
        &self,
        holder_id: String,
        ttl: time::Duration,
        limit: usize,
        adapter_ids: Vec<String>,
    ) -> anyhow::Result<ChannelDeliveryWorkerStatusSnapshot> {
        self.services
            .channel
            .tick_channel_delivery_under_worker_lease(holder_id, ttl, limit, adapter_ids)
            .await
    }

    pub(crate) async fn inspect_channel_delivery_worker_status(
        &self,
        enabled: bool,
        holder_id: &str,
    ) -> anyhow::Result<ChannelDeliveryWorkerStatusSnapshot> {
        self.services
            .channel
            .inspect_channel_delivery_worker_status(enabled, holder_id)
            .await
    }

    pub(crate) async fn release_channel_delivery_worker_lease(
        &self,
        holder_id: String,
    ) -> anyhow::Result<()> {
        self.services
            .channel
            .release_channel_delivery_worker_lease(holder_id)
            .await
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

    pub(crate) async fn tick_feishu_delivery(
        &self,
        adapter_id: &str,
        limit: usize,
    ) -> anyhow::Result<ChannelDeliveryTickResult> {
        self.services
            .channel
            .tick_feishu_delivery(adapter_id, limit)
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

    pub(crate) async fn list_scheduled_automation_runs_for_goal(
        &self,
        goal_id: String,
        limit: usize,
    ) -> anyhow::Result<Vec<crate::stewardship::snapshot::ScheduledAutomationRunSnapshot>> {
        self.services
            .stewardship
            .list_scheduled_automation_runs_for_goal(&goal_id, limit)
            .await
    }

    pub(crate) async fn execute_scoped_scheduled_channel_send(
        &self,
        goal: &StewardshipGoal,
        follow_up: &FollowUpTask,
        trigger: &WatchTrigger,
        schedule_intent: &ScheduleIntent,
        context: &crate::stewardship::workflow::schedules::ScheduledActionContext,
        now: time::OffsetDateTime,
    ) -> anyhow::Result<ScheduledAutomationRun> {
        let dedupe_key = &context.action_identity;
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
            .queue_scheduled_channel_response(
                &follow_up.session_id.0.to_string(),
                schedule_intent.workspace_id.clone(),
                format!("schedule_intent:{}", schedule_intent.schedule_intent_id.0),
                DeliveryAttemptId(scheduled_action_uuid(dedupe_key, "delivery-attempt")),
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
        context: &crate::stewardship::workflow::schedules::ScheduledActionContext,
        now: time::OffsetDateTime,
    ) -> anyhow::Result<String> {
        let dedupe_key = &context.action_identity;
        let scoped = self
            .options()
            .scoped_approval_handoff
            .clone()
            .ok_or_else(|| anyhow::anyhow!("approval.authority_unavailable"))?;
        let request_id = zen_agent_domain::ScopedApprovalRequestId::parse(
            &scheduled_action_uuid(dedupe_key, "approval-request").to_string(),
        )?;
        if let Some(existing) = scoped.get_scoped_request(&request_id.to_string()).await? {
            return Ok(existing.request_id.to_string());
        }
        let task_id = TaskId(scheduled_action_uuid(dedupe_key, "approval-task"));
        let requested_action = serde_json::json!({
            "kind": "scheduled_automation",
            "dedupe_key": dedupe_key,
            "goal_id": goal.goal_id.0.to_string(),
            "follow_up_task_id": follow_up.follow_up_task_id.0.to_string(),
            "watch_trigger_id": trigger.watch_trigger_id.0.to_string(),
            "trigger_run_count": trigger.run_count,
            "schedule_intent_id": schedule_intent.map(|i| i.schedule_intent_id.0.to_string()),
            "target_action": schedule_intent.map(|i| i.target_action.as_str()).unwrap_or("OBSERVE_ONLY"),
            "target_channel_id": schedule_intent.and_then(|i| i.target_channel_id.clone()),
            "allowed_tools": schedule_intent.map(|i| i.allowed_tools.clone()).unwrap_or_default(),
        }).to_string();
        let session = self
            .handles
            .sessions
            .get_session(&follow_up.session_id)
            .await?
            .ok_or_else(|| anyhow::anyhow!("scheduled approval session missing"))?;
        let task = match self.handles.tasks.get_task(&task_id).await? {
            Some(task) => task,
            None => {
                self.handles
                    .tasks
                    .create_task(TaskRecord {
                        task_id,
                        session_id: follow_up.session_id.clone(),
                        turn_id: scheduled_action_uuid(dedupe_key, "approval-turn").to_string(),
                        workspace_id: session.workspace_id.clone(),
                        input_text: format!("approval:{requested_action}"),
                        lifecycle_state: TaskLifecycleState::WaitingApproval,
                        created_at: now,
                        updated_at: now,
                    })
                    .await?
            }
        };
        scoped
            .admit_scheduled_confirmation(&session, &task, &requested_action, request_id, now)
            .await
    }

    pub(crate) async fn execute_scoped_scheduled_tool_execution(
        &self,
        executor: &dyn PromptSubmitExecutor,
        handoff: &dyn crate::stewardship::workflow::schedules::ScheduledAutomationHandoff,
        goal: &StewardshipGoal,
        follow_up: &FollowUpTask,
        trigger: &WatchTrigger,
        schedule_intent: &ScheduleIntent,
        context: &crate::stewardship::workflow::schedules::ScheduledActionContext,
        now: time::OffsetDateTime,
    ) -> anyhow::Result<ScheduledAutomationRun> {
        let dedupe_key = &context.action_identity;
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
                let result = self
                    .coordinator
                    .submit_prompt(
                        executor,
                        follow_up.session_id.0.to_string(),
                        scheduled_tool_prompt(tool_name),
                    )
                    .await?;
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
                        context,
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

    pub(crate) async fn discover_mcp_registry(
        &self,
        request: crate::McpRegistryDiscoverRequest,
    ) -> anyhow::Result<crate::McpRegistryDiscoverSnapshot> {
        self.services
            .extensions
            .discover_mcp_registry(request)
            .await
    }

    pub(crate) async fn inspect_mcp_registry_candidate(
        &self,
        candidate_id: String,
    ) -> anyhow::Result<crate::McpRegistryCandidateSnapshot> {
        self.services
            .extensions
            .inspect_mcp_registry_candidate(candidate_id)
            .await
    }

    pub(crate) async fn approve_mcp_registry_candidate(
        &self,
        request: crate::McpRegistryApproveRequest,
    ) -> anyhow::Result<crate::McpRegistryDraftSnapshot> {
        self.services
            .extensions
            .approve_mcp_registry_candidate(request)
            .await
    }

    pub(crate) async fn revoke_mcp_registry_candidate(
        &self,
        candidate_id: String,
    ) -> anyhow::Result<crate::McpRegistryCandidateSnapshot> {
        self.services
            .extensions
            .revoke_mcp_registry_candidate(candidate_id)
            .await
    }

    pub(crate) async fn inspect_mcp_registry_draft(
        &self,
        candidate_id: String,
        draft_digest: String,
    ) -> anyhow::Result<Option<crate::McpRegistryDraftSnapshot>> {
        self.services
            .extensions
            .inspect_mcp_registry_draft(candidate_id, draft_digest)
            .await
    }

    pub(crate) async fn apply_mcp_registry_draft(
        &self,
        request: crate::McpRegistryApplyRequest,
    ) -> anyhow::Result<crate::McpRegistryApplySnapshot> {
        self.services
            .extensions
            .apply_mcp_registry_draft(request)
            .await
    }

    pub(crate) async fn load_skill_index_entries(
        &self,
    ) -> Vec<crate::session::workflow::skill_context::SkillIndexEntry> {
        self.services.extensions.load_skill_index_entries().await
    }

    pub(crate) async fn list_skill_catalog(
        &self,
        request: ListSkillCatalogRequest,
    ) -> anyhow::Result<SkillCatalogProjection> {
        self.services.extensions.list_skill_catalog(request).await
    }

    pub(crate) async fn explain_skill_catalog(
        &self,
        request: ExplainSkillCatalogRequest,
    ) -> anyhow::Result<SkillCatalogExplainSnapshot> {
        self.services
            .extensions
            .explain_skill_catalog(request)
            .await
    }

    pub(crate) async fn create_skill_package(
        &self,
        request: crate::CreateSkillPackageRequest,
    ) -> anyhow::Result<crate::SkillAuthoringCreateSnapshot> {
        self.services
            .extensions
            .create_skill_package(request)
            .await
            .map_err(anyhow::Error::new)
    }
    pub(crate) async fn check_skill_package(
        &self,
        request: crate::CheckSkillPackageRequest,
    ) -> anyhow::Result<crate::SkillAuthoringCheckSnapshot> {
        self.services
            .extensions
            .check_skill_package(request)
            .await
            .map_err(anyhow::Error::new)
    }
    pub(crate) async fn dry_run_skill_package(
        &self,
        request: crate::DryRunSkillPackageRequest,
    ) -> anyhow::Result<crate::SkillAuthoringDryRunSnapshot> {
        self.services
            .extensions
            .dry_run_skill_package(request)
            .await
            .map_err(anyhow::Error::new)
    }
    pub(crate) async fn preview_skill_daily_plan(
        &self,
        request: PreviewSkillDailyPlanRequest,
    ) -> anyhow::Result<SkillDailyPlanSnapshot> {
        self.services
            .extensions
            .preview_skill_daily_plan(request)
            .await
    }
    pub(crate) async fn recommend_skills(
        &self,
        request: RecommendSkillsRequest,
    ) -> anyhow::Result<SkillRecommendationSnapshot> {
        self.services.extensions.recommend_skills(request).await
    }

    pub(crate) async fn get_session_skill_usage(
        &self,
        request: crate::GetSessionSkillUsageRequest,
    ) -> Result<crate::SessionSkillUsageSnapshot, crate::SkillUsageError> {
        self.services
            .extensions
            .get_session_skill_usage(request)
            .await
    }

    pub(crate) async fn prepare_skill_use(
        &self,
        request: crate::PrepareSkillUseRequest,
    ) -> Result<crate::SkillUseReviewSnapshot, crate::SkillUsageError> {
        let execution = self.services.extensions.prepare_skill_use(request).await?;
        self.append_daily_skill_evidence(&execution.session_id, execution.evidence)
            .await?;
        Ok(execution.snapshot)
    }

    pub(crate) async fn confirm_skill_use(
        &self,
        request: crate::ConfirmSkillUseRequest,
    ) -> Result<crate::SkillUseMutationSnapshot, crate::SkillUsageError> {
        let execution = self.services.extensions.confirm_skill_use(request).await?;
        let session_id = SessionId(
            uuid::Uuid::parse_str(&execution.snapshot.session_id).map_err(|_| {
                crate::SkillUsageError::new(
                    crate::SkillUsageErrorKind::Unavailable,
                    "skill.usage.evidence_unavailable",
                )
            })?,
        );
        self.append_daily_skill_evidence(&session_id, execution.evidence)
            .await?;
        Ok(execution.snapshot)
    }

    async fn append_daily_skill_evidence(
        &self,
        session_id: &SessionId,
        records: Vec<crate::SkillDiscoveryEvidenceRecord>,
    ) -> Result<(), crate::SkillUsageError> {
        if records.is_empty() {
            return Ok(());
        }
        let summary = self
            .handles
            .runtime_events
            .summarize_session_events(session_id)
            .await
            .map_err(|_| {
                crate::SkillUsageError::new(
                    crate::SkillUsageErrorKind::Unavailable,
                    "skill.usage.evidence_unavailable",
                )
            })?;
        let mut next_sequence_no = summary.last_sequence_no.unwrap_or(0).saturating_add(1);
        for record in records {
            self.services
                .session
                .append(
                    session_id,
                    &mut next_sequence_no,
                    record.event_kind,
                    record.payload_json,
                )
                .await
                .map_err(|_| {
                    crate::SkillUsageError::new(
                        crate::SkillUsageErrorKind::Unavailable,
                        "skill.usage.evidence_unavailable",
                    )
                })?;
        }
        Ok(())
    }

    pub(crate) async fn preview_skill_for_session(
        &self,
        request: crate::PreviewSkillForSessionRequest,
    ) -> Result<crate::SkillPreviewSnapshot, crate::SkillPreviewServiceError> {
        let execution = self
            .services
            .extensions
            .preview_skill_for_session(request)
            .await?;
        let events = self
            .services
            .session
            .list(&execution.session_id)
            .await
            .map_err(|_| {
                crate::SkillPreviewServiceError::new(
                    crate::SkillPreviewServiceErrorKind::Unavailable,
                    "skill.preview.evidence_read_unavailable",
                )
            })?;
        let mut next_sequence_no = events
            .iter()
            .map(|event| event.sequence_no)
            .max()
            .unwrap_or(0)
            + 1;
        for record in &execution.evidence {
            self.services
                .session
                .append(
                    &execution.session_id,
                    &mut next_sequence_no,
                    record.event_kind.clone(),
                    record.payload_json.clone(),
                )
                .await
                .map_err(|_| {
                    crate::SkillPreviewServiceError::new(
                        crate::SkillPreviewServiceErrorKind::Unavailable,
                        "skill.preview.evidence_append_unavailable",
                    )
                })?;
        }
        Ok(execution.snapshot)
    }

    pub(crate) async fn resolve_skill_attachment_proposal(
        &self,
        request: crate::ResolveSkillAttachmentProposalRequest,
    ) -> Result<crate::SessionSkillMutationSnapshot, crate::SessionSkillAttachmentServiceError>
    {
        let execution = self
            .services
            .extensions
            .resolve_skill_attachment_proposal(request)
            .await?;
        self.append_session_skill_mutation_evidence(execution).await
    }

    pub(crate) async fn attach_session_skill_direct(
        &self,
        request: crate::AttachSessionSkillDirectRequest,
    ) -> Result<crate::SessionSkillMutationSnapshot, crate::SessionSkillAttachmentServiceError>
    {
        let execution = self
            .services
            .extensions
            .attach_session_skill_direct(request)
            .await?;
        self.append_session_skill_mutation_evidence(execution).await
    }

    pub(crate) async fn detach_session_skill(
        &self,
        request: crate::DetachSessionSkillRequest,
    ) -> Result<crate::SessionSkillMutationSnapshot, crate::SessionSkillAttachmentServiceError>
    {
        let execution = self
            .services
            .extensions
            .detach_session_skill(request)
            .await?;
        self.append_session_skill_mutation_evidence(execution).await
    }

    pub(crate) async fn get_session_skill_state(
        &self,
        request: crate::GetSessionSkillStateRequest,
    ) -> Result<crate::SessionSkillStateSnapshot, crate::SessionSkillAttachmentServiceError> {
        self.services
            .extensions
            .get_session_skill_state(request)
            .await
    }

    async fn append_session_skill_mutation_evidence(
        &self,
        execution: crate::extensions::session_skill_attachment::SessionSkillMutationExecution,
    ) -> Result<crate::SessionSkillMutationSnapshot, crate::SessionSkillAttachmentServiceError>
    {
        let events = self
            .services
            .session
            .list(&execution.session_id)
            .await
            .map_err(|_| {
                crate::SessionSkillAttachmentServiceError::new(
                    crate::SessionSkillAttachmentServiceErrorKind::Unavailable,
                    "skill.session.evidence_read_unavailable",
                )
            })?;
        let mut next_sequence_no = events
            .iter()
            .map(|event| event.sequence_no)
            .max()
            .unwrap_or(0)
            + 1;
        for record in &execution.evidence {
            self.services
                .session
                .append(
                    &execution.session_id,
                    &mut next_sequence_no,
                    record.event_kind.clone(),
                    record.payload_json.clone(),
                )
                .await
                .map_err(|_| {
                    crate::SessionSkillAttachmentServiceError::new(
                        crate::SessionSkillAttachmentServiceErrorKind::Unavailable,
                        "skill.session.evidence_append_unavailable",
                    )
                })?;
        }
        Ok(execution.snapshot)
    }

    pub(crate) async fn recommend_skills_for_session_for_test(
        &self,
        request: crate::SessionSkillRecommendationRequest,
    ) -> anyhow::Result<crate::SkillRecommendationSnapshot> {
        Ok(self
            .services
            .extensions
            .recommend_skills_for_session(request)
            .await?
            .snapshot)
    }

    pub(crate) async fn session_skill_state_for_test(
        &self,
        session_id: SessionId,
    ) -> anyhow::Result<Option<zen_agent_domain::SessionSkillState>> {
        self.handles
            .session_skill_states
            .get_session_skill_state(&session_id)
            .await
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
        if let Some(refresh) = self
            .refresh_mcp_authorization_before_guarded_request(server_id)
            .await?
        {
            if refresh.state != McpAuthorizationState::Authorized {
                return self
                    .services
                    .extensions
                    .record_mcp_authorization_blocked_check(server_id, refresh.reason_code)
                    .await;
            }
        }
        self.services
            .extensions
            .check_mcp_server_for_operator(server_id)
            .await
    }

    async fn refresh_mcp_authorization_before_guarded_request(
        &self,
        server_id: &str,
    ) -> anyhow::Result<Option<crate::mcp::authorization::McpAuthorizationRefreshOperatorResult>>
    {
        let Some(config) = self
            .options
            .mcp_operator_config_catalog
            .configs
            .iter()
            .find(|config| config.server_id == server_id)
        else {
            return Ok(None);
        };
        if !matches!(config.transport.as_str(), "http" | "sse")
            || config.oauth_registration.is_none()
        {
            return Ok(None);
        }

        let workspace_id = crate::build_bootstrap_workspace();
        if let Some(store) = self.options.mcp_operator_store.as_deref() {
            if let Some(override_record) = store
                .get_mcp_server_enabled_override(&workspace_id, server_id)
                .await?
            {
                if !override_record.enabled {
                    return Ok(None);
                }
            }
        }
        if !config.enabled {
            return Ok(None);
        }

        let Some(trust_store) = self.options.external_source_trust_policy_store.as_deref() else {
            return Ok(None);
        };
        let source_id = ExternalSourceId::new(format!("mcp.{}", config.server_id))?;
        let Some(policy) = trust_store
            .get_trust_policy_for_source(ExternalSourceKind::Mcp, &source_id)
            .await?
        else {
            return Ok(None);
        };
        if crate::mcp::operator::remote_trust_block_reason(&policy, &config.transport).is_some() {
            return Ok(None);
        }

        crate::mcp::authorization::McpAuthorizationAppService::new(self)
            .refresh_mcp_authorization_before_request_for_operator(server_id)
            .await
    }

    pub(crate) async fn current_mcp_catalog_snapshot_for_operator(
        &self,
        server_id: &str,
    ) -> anyhow::Result<Option<McpCatalogSnapshot>> {
        self.services
            .extensions
            .current_mcp_catalog_snapshot_for_operator(server_id)
            .await
    }

    pub(crate) async fn read_mcp_resource_for_test(
        &self,
        request: ReadMcpResourceRequest,
    ) -> anyhow::Result<McpResourceReadSnapshot> {
        if let Some(refresh) = self
            .refresh_mcp_authorization_before_guarded_request(&request.server_id)
            .await?
        {
            if refresh.state != McpAuthorizationState::Authorized {
                return Err(anyhow!(refresh.reason_code));
            }
        }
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
        reserved_task_id: Option<TaskId>,
        turn_id: String,
    ) -> anyhow::Result<TaskRecord> {
        Ok(crate::app::contracts::TaskCommands::create_prompt_task(
            &*self.services.task,
            session,
            prompt_text,
            reserved_task_id,
            turn_id,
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
        let store = self
            .options()
            .legacy_approval_store_for_test
            .as_deref()
            .ok_or_else(|| anyhow::anyhow!("legacy fixture store unavailable"))?;
        zen_agent_ports::ApprovalRequestStorePort::remember_approval_decision(
            store,
            zen_agent_domain::RememberedApprovalDecision {
                remembered_approval_id: Uuid::new_v4().to_string(),
                profile_id: "local".to_owned(),
                pattern_key,
                decision: "APPROVED".to_owned(),
                note,
                created_at: time::OffsetDateTime::now_utc(),
            },
        )
        .await?;
        Ok(())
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

    pub(crate) async fn enqueue_memory_archivist_for_test(
        &self,
        session_id: String,
        workspace_id: String,
    ) -> anyhow::Result<BackgroundJobSnapshot> {
        self.services
            .task
            .enqueue_memory_archivist_for_test(session_id, workspace_id)
            .await
    }

    pub(crate) async fn cancel_task_for_owner(
        &self,
        owner: zen_agent_domain::UserId,
        task_id: String,
        note: String,
    ) -> anyhow::Result<TaskRuntimeSnapshot> {
        self.services
            .task
            .cancel_task_for_owner(owner, task_id, note)
            .await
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
        let (session_id, turn_id, recoverable_output_task) = self
            .services
            .task
            .approval_turn_binding(&input.approval_request_id)
            .await?;
        let mut turn_context = self
            .turn_cancellations
            .context(&session_id.0.to_string(), &turn_id)?;
        let mut recovered = false;
        if turn_context.is_none() {
            if let Some(task_id) = recoverable_output_task {
                turn_context = Some(self.turn_cancellations.register(
                    crate::session::cancellation::TurnKey {
                        session_id: session_id.0.to_string(),
                        turn_id: turn_id.clone(),
                    },
                    task_id.0.to_string(),
                )?);
                recovered = true;
            }
        }
        let result = self
            .services
            .task
            .resolve_approval_response(input, turn_context)
            .await;
        if recovered && result.is_err() {
            if let Some(context) = self
                .turn_cancellations
                .context(&session_id.0.to_string(), &turn_id)?
            {
                self.turn_cancellations.abandon(&context);
            }
        }
        result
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

    pub(crate) async fn expire_pending_approvals(
        &self,
        input: crate::task::api::ExpirePendingApprovalsInput,
    ) -> anyhow::Result<crate::task::api::ApprovalExpirySweepResult> {
        self.services.task.expire_pending_approvals(input).await
    }

    pub(crate) async fn reconcile_fail_closed_approvals(
        &self,
        input: crate::task::api::ExpirePendingApprovalsInput,
    ) -> anyhow::Result<crate::task::api::ApprovalExpirySweepResult> {
        self.services
            .task
            .reconcile_fail_closed_approvals(input)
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
        if let Some(failure) = self
            .refresh_mcp_authorization_before_tool_request(&input.tool_call.tool_name)
            .await?
        {
            return Ok(crate::app::core_types::ToolCallExecutionOutcome::Failed(
                failure,
            ));
        }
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
        if let Some(failure) = self
            .refresh_mcp_authorization_before_tool_request(&input.tool_name)
            .await?
        {
            return Ok(crate::app::core_types::RegisteredToolExecutionResult::Failed(failure));
        }
        crate::app::contracts::ToolRuntime::execute_approved(&*self.services.tool, input).await
    }

    async fn refresh_mcp_authorization_before_tool_request(
        &self,
        tool_name: &str,
    ) -> anyhow::Result<Option<crate::app::core_types::ToolCallFailureOutcome>> {
        let Some(server_id) = mcp_server_id_from_normalized_tool_name(tool_name) else {
            return Ok(None);
        };
        let Some(refresh) = self
            .refresh_mcp_authorization_before_guarded_request(server_id)
            .await?
        else {
            return Ok(None);
        };
        if refresh.state == McpAuthorizationState::Authorized {
            return Ok(None);
        }
        Ok(Some(crate::app::core_types::ToolCallFailureOutcome::new(
            refresh.reason_code,
            Vec::new(),
        )))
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
    ) -> anyhow::Result<crate::app::core_types::RegisteredToolCallAppOutcome> {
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

    pub(crate) fn rebuild_with_options(&mut self, mut options: RuntimeOptions) {
        options.retrieval_state = self.options.retrieval_state.clone();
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

    pub(crate) async fn append_runtime_event(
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

    async fn persist_failed_turn_terminal_event(
        &self,
        turn_context: &crate::session::cancellation::TurnExecutionContext,
        previous_state: &str,
        failed_task: &TaskRecord,
        reason: &str,
    ) -> anyhow::Result<()> {
        let mut next_sequence_no = self
            .services
            .session
            .list(&failed_task.session_id)
            .await?
            .into_iter()
            .map(|event| event.sequence_no)
            .max()
            .unwrap_or(0)
            + 1;
        if previous_state != failed_task.lifecycle_state.as_str() {
            self.append_task_state_changed_event(
                &failed_task.session_id,
                &mut next_sequence_no,
                &failed_task.task_id,
                previous_state,
                failed_task.lifecycle_state.as_str(),
                reason,
            )
            .await?;
        }
        // A task transition alone is not an assistant terminal in transcript
        // replay. Publish a safe explanation before releasing the turn.
        let display_message = match reason {
            "sandbox.backend_unavailable" | "approval.execution_admission_denied" => {
                "命令执行环境尚未就绪，本次命令未执行。请配置执行环境，或使用已配置的网页检索工具。"
            }
            "web.advanced_disabled" => "高级网页检索尚未启用，本次请求未完成。请使用普通检索。",
            _ => "工具执行失败，本次请求未能完成。请查看工具或服务状态后重试。",
        };
        let event = self
            .append_runtime_event(
                &failed_task.session_id,
                &mut next_sequence_no,
                RuntimeEventKind::AssistantTurnFailed,
                serde_json::to_string(&zen_agent_domain::AssistantTurnFailedPayload {
                    task_id: failed_task.task_id.0.to_string(),
                    turn_id: failed_task.turn_id.clone(),
                    category: "execution".to_owned(),
                    exhausted: true,
                    recovery_path: "tool_execution".to_owned(),
                    provider: String::new(),
                    model: String::new(),
                    display_message: display_message.to_owned(),
                })?,
            )
            .await?;
        turn_context.persist_terminal(event.sequence_no as u64)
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
            let _ = self
                .services
                .learning
                .project_terminal_experience_for_task(&updated)
                .await;
            let _ = self
                .services
                .task
                .register_memory_archivist_threshold_check(&updated)
                .await;
        }
        Ok(updated)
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
            let _ = self
                .services
                .learning
                .project_terminal_experience_for_task(&task)
                .await;
            let _ = self
                .services
                .task
                .register_memory_archivist_threshold_check(&task)
                .await;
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

    async fn apply_foreground_tool_failure_with_terminal(
        &self,
        failure: crate::app::core_types::ToolCallFailureOutcome,
        turn_context: crate::session::cancellation::TurnExecutionContext,
        fallback_task: TaskRecord,
    ) -> anyhow::Result<()> {
        if !turn_context
            .try_claim_terminal(crate::session::cancellation::TurnTerminalOutcome::Failed)
        {
            return Err(anyhow!("turn.terminal_lost"));
        }
        let message = failure.message;
        let previous_state = fallback_task.lifecycle_state.as_str().to_owned();
        let result: anyhow::Result<()> = async {
            let mut failed_task = None;
            let mut terminal_sequence = None;
            for intent in failure.pending_task_transitions {
                if let crate::app::core_types::ToolTaskTransitionIntent::MarkToolFailed {
                    next_sequence_no,
                    ..
                } = &intent
                {
                    terminal_sequence = Some(*next_sequence_no as u64);
                }
                failed_task = Some(self.apply_model_tool_transition_intent(intent).await?);
            }
            let failed_task = match failed_task {
                Some(task) if task.lifecycle_state == TaskLifecycleState::Failed => task,
                _ => {
                    let mut task_events = Vec::new();
                    self.transition_task_record_with_runtime_effects(
                        fallback_task,
                        TaskLifecycleState::Failed,
                        &message,
                        &mut task_events,
                    )
                    .await?
                }
            };
            self.persist_failed_turn_terminal_event(
                &turn_context,
                if terminal_sequence.is_some() {
                    failed_task.lifecycle_state.as_str()
                } else {
                    &previous_state
                },
                &failed_task,
                &message,
            )
            .await
        }
        .await;
        if let Err(error) = result {
            turn_context.quarantine();
            return Err(error);
        }
        Err(anyhow!(message))
    }

    pub(crate) async fn compact_tool_output_for_replay(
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
            reduction_policy: self.options.context_reduction_policy.clone(),
        };

        match self
            .handles
            .tool_output_compactor
            .compact_tool_output(request)
            .await
        {
            Ok(compacted) => {
                let compacted = self
                    .apply_optional_llm_tool_summary_for_projection(
                        session,
                        tool_call,
                        original_output_json,
                        compacted,
                    )
                    .await?;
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
                let compacted_output_json =
                    zen_agent_adapters::sanitized_tool_output_failure_projection(
                        original_output_json,
                        "tool_result_compaction_failed",
                        self.options
                            .context_reduction_policy
                            .tool_result_budget_bytes
                            .max(64),
                    );
                let evidence = ToolOutputCompactionEvidence::new(
                    tool_call.tool_call_id.0.to_string(),
                    tool_call.tool_name.clone(),
                    ToolOutputCompactionRule::ShellOutputHeadTail,
                    original_output_json.len(),
                    compacted_output_json.len(),
                    Some(format!("compaction_failed: {error}")),
                )?
                .with_reduction_tier(zen_agent_domain::ToolOutputReductionTier::HardTruncate);
                let projection = ToolOutputContextProjectionRecord::new(
                    session.session_id.clone(),
                    task_id.0.to_string(),
                    tool_call.tool_call_id.0.to_string(),
                    tool_call.tool_name.clone(),
                    original_output_json.to_owned(),
                    compacted_output_json.clone(),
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
                        &compacted_output_json,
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
                Ok(compacted_output_json)
            }
        }
    }

    async fn apply_optional_llm_tool_summary_for_projection(
        &self,
        session: &SessionRecord,
        tool_call: &ToolCallRecord,
        original_output_json: &str,
        mut compacted: zen_agent_ports::ToolOutputCompactionResult,
    ) -> anyhow::Result<zen_agent_ports::ToolOutputCompactionResult> {
        let reduction_policy = &self.options.context_reduction_policy;
        if !reduction_policy.new_reduction_stages_enabled
            || !reduction_policy.tool_llm_summarizer_enabled
            || reduction_policy.tool_summarizer_threshold_tokens == 0
            || reduction_policy.tool_summarizer_max_payload_tokens <= 1
            || original_output_json.len() < reduction_policy.tool_summarizer_threshold_tokens
        {
            return Ok(compacted);
        }
        if let Some(guard) = self
            .handles
            .context_guard
            .get_context_guard_state(&session.session_id)
            .await?
        {
            if guard.compaction_disabled {
                return Ok(compacted);
            }
        }

        let max_input_units = reduction_policy.tool_summarizer_max_payload_tokens as u32;
        let request = crate::session::workflow::compression::CompactionSummarizerRequest {
            layer: CompressionLayer::ToolOutputCompaction,
            source_sequence_start: 1,
            source_sequence_end: 1,
            source_summaries: vec![format!(
                "tool_name={}; output_bytes={}; deterministic_projection_bytes={}",
                tool_call.tool_name,
                original_output_json.len(),
                compacted.compacted_output_json.len()
            )],
            retention_policy: "retain_tool_outcome_truth_and_projection_evidence".to_owned(),
            dropped_policy: "drop_raw_tool_output_from_optional_llm_prompt".to_owned(),
            max_input_units,
            max_output_units: (max_input_units / 2).max(1),
            provider_label: Some(self.handles.chat_model.provider_label()),
            model_label: reduction_policy.tool_summarizer_model.clone(),
        };
        let summarizer = ChatModelLlmCompactionSummarizer::new(self.handles.chat_model.as_ref());
        let now = time::OffsetDateTime::now_utc();
        let output = apply_llm_compaction_summary(
            &*self.handles.context_projections,
            &summarizer,
            ApplyLlmCompactionInput {
                session_id: session.session_id.clone(),
                decision_layer: CompressionLayer::ToolOutputCompaction,
                checkpoint_id: None,
                deterministic_summary_text: compacted.compacted_output_json.clone(),
                summarizer_request: request,
                policy: &LlmCompactionPolicy {
                    enabled: true,
                    mode: LlmCompactionMode::LlmAssisted,
                    max_input_units,
                    max_output_units: (max_input_units / 2).max(1),
                    ..LlmCompactionPolicy::default()
                },
                breaker_policy: &self.options.llm_compaction_breaker_policy,
                provider_label: Some(self.handles.chat_model.provider_label()),
                model_label: reduction_policy.tool_summarizer_model.clone(),
                now,
            },
        )
        .await?;
        self.sync_context_guard_after_llm_compaction(
            &session.session_id,
            &output,
            reduction_policy,
            now,
        )
        .await?;
        if output.mode == LlmCompactionMode::LlmAssisted {
            compacted.compacted_output_json = output.summary_text;
        }
        Ok(compacted)
    }

    pub(crate) async fn compact_executed_tool_outcome_for_replay(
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
        if !self
            .options
            .context_reduction_policy
            .new_reduction_stages_enabled
        {
            outcome.tool_result_message.content = compacted_output_json;
        }
        Ok(())
    }

    pub(crate) async fn build_replay_events_with_compacted_tool_outputs(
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

    #[allow(dead_code)] // architecture smoke / effectiveness feedback surface
    pub(crate) async fn resolve_skill_attachments(
        &self,
        workspace_id: &str,
        skill_names: &[String],
        feedback_context: Option<AttachmentFeedbackContext>,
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
        let resolution = resolve_skill_attachments_with_environment(
            skill_names,
            &*self.handles.extensions,
            &*self.handles.skill_registry,
            policy,
            env,
        )
        .await?;
        if let Some(context) = feedback_context {
            for attachment in &resolution.attached {
                let _ = self
                    .services
                    .learning
                    .skill_effectiveness()
                    .record_attachment_decision(crate::AttachmentDecisionFact::Attached {
                        workspace_id: workspace_id.to_owned(),
                        decision_id: format!("{}:{}", context.decision_id, attachment.skill_name),
                        stable_skill_name: attachment.skill_name.clone(),
                        lifecycle_version_id: attachment.skill_version_id.clone(),
                        session_id: context.session_id.clone(),
                        task_id: context.task_id.clone(),
                        occurred_at: context.occurred_at,
                    })
                    .await;
            }
            for skipped in &resolution.skipped {
                let reason_code = match skipped.reason_code.as_str() {
                    "disabled" => zen_agent_domain::SkillReasonCode::PackageDisabled,
                    "blocked_scan" => zen_agent_domain::SkillReasonCode::ScanBlocked,
                    "setup_needed" => zen_agent_domain::SkillReasonCode::SetupRequired,
                    "missing_required_tool" | "missing_required_toolset" => {
                        zen_agent_domain::SkillReasonCode::RequiredToolMissing
                    }
                    _ => zen_agent_domain::SkillReasonCode::RequiredRuntimeMissing,
                };
                let _ = self
                    .services
                    .learning
                    .skill_effectiveness()
                    .record_attachment_decision(crate::AttachmentDecisionFact::Skipped {
                        workspace_id: workspace_id.to_owned(),
                        decision_id: format!("{}:{}", context.decision_id, skipped.skill_name),
                        stable_skill_name: skipped.skill_name.clone(),
                        lifecycle_version_id: skipped.skill_version_id.clone(),
                        session_id: context.session_id.clone(),
                        task_id: context.task_id.clone(),
                        reason_code,
                        occurred_at: context.occurred_at,
                    })
                    .await;
            }
        }
        Ok(resolution)
    }

    async fn apply_optional_llm_compaction_to_prompt_context(
        &self,
        session: &SessionRecord,
        prompt_context: &mut SessionPromptContext,
    ) -> anyhow::Result<()> {
        let reduction_policy = &self.options.context_reduction_policy;
        let pipeline_transcript_enabled = reduction_policy.new_reduction_stages_enabled
            && reduction_policy.transcript_llm_autocompact_enabled
            && reduction_policy.transcript_summarizer_threshold_tokens > 0
            && reduction_policy.transcript_summarizer_max_payload_tokens > 1;
        if pipeline_transcript_enabled {
            return Ok(());
        }
        let legacy_enabled = self.options.llm_compaction_policy.enabled
            && self.options.llm_compaction_policy.mode == LlmCompactionMode::LlmAssisted;
        if !legacy_enabled {
            return Ok(());
        }
        if let Some(guard) = self
            .handles
            .context_guard
            .get_context_guard_state(&session.session_id)
            .await?
        {
            if guard.compaction_disabled {
                return Ok(());
            }
        }
        let effective_policy = self.options.llm_compaction_policy.clone();
        let effective_model_label = Some(self.handles.chat_model.model_label());
        if effective_policy.mode != LlmCompactionMode::LlmAssisted {
            return Ok(());
        }
        let Some(deterministic_summary) = prompt_context.checkpoint_block.clone() else {
            return Ok(());
        };
        let runtime_events = self
            .handles
            .runtime_events
            .list_session_events(&session.session_id)
            .await?;
        let pressure_state = resolve_llm_compaction_pressure_state(
            prompt_context,
            &runtime_events,
            &self.options.context_budget_policy,
        );
        if !llm_compaction_pressure_gate_allows(
            &pressure_state,
            &effective_policy.min_pressure_state,
        ) {
            return Ok(());
        }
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
            max_input_units: effective_policy.max_input_units,
            max_output_units: effective_policy.max_output_units,
            provider_label: Some(self.handles.chat_model.provider_label()),
            model_label: effective_model_label.clone(),
        };
        let summarizer = ChatModelLlmCompactionSummarizer::new(self.handles.chat_model.as_ref());
        let now = time::OffsetDateTime::now_utc();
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
                policy: &effective_policy,
                breaker_policy: &self.options.llm_compaction_breaker_policy,
                provider_label: Some(self.handles.chat_model.provider_label()),
                model_label: effective_model_label,
                now,
            },
        )
        .await?;
        self.sync_context_guard_after_llm_compaction(
            &session.session_id,
            &output,
            reduction_policy,
            now,
        )
        .await?;
        prompt_context.checkpoint_block = Some(output.summary_text);
        Ok(())
    }

    async fn sync_context_guard_after_llm_compaction(
        &self,
        session_id: &SessionId,
        output: &crate::session::workflow::llm_compaction_integration::ApplyLlmCompactionOutput,
        reduction_policy: &ContextReductionPolicy,
        now: time::OffsetDateTime,
    ) -> anyhow::Result<()> {
        let existing = self
            .handles
            .context_guard
            .get_context_guard_state(session_id)
            .await?;
        let state = existing.unwrap_or_else(|| ContextGuardState::new(session_id.clone(), now));
        let utilization = reduction_policy.compaction_trigger_percent;
        let next = if output.mode == LlmCompactionMode::LlmAssisted {
            state.record_compaction_success(utilization, now)
        } else if let Some(reason) = output
            .validation_failure
            .map(|failure| failure.as_str().to_owned())
            .or_else(|| output.fallback_reason.clone())
        {
            state.record_compaction_failure(reduction_policy, utilization, reason, now)
        } else {
            state.record_observation(utilization, now)
        };
        self.handles
            .context_guard
            .upsert_context_guard_state(next)
            .await?;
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

        let channel_evidence_snapshot = channel_evidence
            .map(|input| {
                PromptExecutionWorkflow::channel_prompt_evidence_snapshot(
                    planned_task.task_id.0.to_string(),
                    input,
                )
            })
            .transpose()?;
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
        planned_task: &TaskRecord,
        prompt_text: &str,
        memory_authority: crate::memory::workflow::archivist_source::MemoryArchivistAuthority,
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
                payload_json: PromptExecutionWorkflow::user_prompt_with_memory_provenance(
                    planned_task,
                    prompt_text.to_owned(),
                    memory_authority,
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
        skill_section_selected: Option<bool>,
    ) -> anyhow::Result<()> {
        for skipped in skill_resolution
            .skipped
            .iter()
            .filter(|_| skill_section_selected.is_none())
        {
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

        for attachment in skill_resolution
            .attached
            .iter()
            .filter(|_| skill_section_selected.is_some())
        {
            let selected = skill_section_selected.unwrap_or(false);
            self.handles
                .runtime_events
                .append_event(RuntimeEventRecord {
                    event_id: RuntimeEventId(Uuid::new_v4()),
                    session_id: session.session_id.clone(),
                    sequence_no: *next_sequence_no,
                    event_kind: if selected {
                        RuntimeEventKind::SkillContextAttached
                    } else {
                        RuntimeEventKind::SkillContextSkipped
                    },
                    payload_json: if selected {
                        serde_json::to_string(
                            &PromptExecutionWorkflow::skill_context_attached_payload(
                                planned_task.task_id.0.to_string(),
                                attachment,
                            ),
                        )?
                    } else {
                        serde_json::to_string(
                            &PromptExecutionWorkflow::skill_context_budget_skipped_payload(
                                planned_task.task_id.0.to_string(),
                                attachment,
                            ),
                        )?
                    },
                    recorded_at: time::OffsetDateTime::now_utc(),
                })
                .await?;
            if selected && attachment.source == "lifecycle" {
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
        knowledge_deadline: time::OffsetDateTime,
        knowledge_cancellation: tokio_util::sync::CancellationToken,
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
            knowledge_deadline,
            knowledge_cancellation,
        )
        .await
    }

    async fn build_prompt_context_snapshot_from_parts(
        &self,
        session: &SessionRecord,
        mut prompt_context: SessionPromptContext,
        prompt_text: &str,
        skill_blocks: Vec<SkillContextBlock>,
        channel_evidence: Option<ChannelPromptEvidenceSnapshot>,
        pressure_input: PromptPressureInput,
        knowledge_deadline: time::OffsetDateTime,
        knowledge_cancellation: tokio_util::sync::CancellationToken,
    ) -> anyhow::Result<crate::session::context_service::PromptContextSnapshot> {
        self.apply_optional_llm_compaction_to_prompt_context(session, &mut prompt_context)
            .await?;
        let active_goal_id = self
            .active_goal_for_session(&session.session_id)
            .await?
            .map(|goal| goal.goal_id.0.to_string());
        let prompt_context_source_result = self
            .load_prompt_context(PromptContextSourceRequest {
                owner_id: session.owner_id,
                knowledge_deadline,
                knowledge_cancellation,
                workspace_id: session.workspace_id.clone(),
                session_id: session.session_id.0.to_string(),
                active_goal_id,
                prompt_text: prompt_text.to_owned(),
            })
            .await;
        let (prompt_context_sources, profile_context_state, profile_context_note) =
            match prompt_context_source_result {
                Ok(prompt_context_sources)
                    if prompt_context_sources
                        .profile_context_degraded_reason
                        .is_some() =>
                {
                    let note = prompt_context_sources
                        .profile_context_degraded_reason
                        .clone()
                        .unwrap_or_else(|| "fallback_without_profile".to_owned());
                    (prompt_context_sources, "degraded".to_owned(), note)
                }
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
        let mut memories = prompt_context_sources.memories;
        let working_memories = prompt_context_sources.working_memories;
        let working_memory_state = prompt_context_sources.working_memory_state;
        let working_memory_selected_count = prompt_context_sources.working_memory_selected_count;
        let working_memory_rendered_chars = prompt_context_sources.working_memory_rendered_chars;
        let working_memory_note = prompt_context_sources.working_memory_note;
        let tool_rule_memories = prompt_context_sources.tool_rule_memories;
        let tool_rule_projection_state = prompt_context_sources.tool_rule_projection_state;
        let tool_rule_projection_count = prompt_context_sources.tool_rule_projection_count;
        let tool_rule_projection_rendered_chars =
            prompt_context_sources.tool_rule_projection_rendered_chars;
        let tool_rule_projection_truncated = prompt_context_sources.tool_rule_projection_truncated;
        let tool_rule_projection_note = prompt_context_sources.tool_rule_projection_note;
        if !tool_rule_memories.is_empty() {
            let projected_ids = tool_rule_memories
                .iter()
                .map(|memory| memory.memory_id.clone())
                .collect::<std::collections::HashSet<_>>();
            memories.retain(|memory| !projected_ids.contains(&memory.memory_id));
        }
        let memory_recall_state = prompt_context_sources.memory_recall_state;
        let memory_recall_error = prompt_context_sources.memory_recall_error;
        let memory_recall_note = prompt_context_sources.memory_recall_note;
        let memory_recall_summary = prompt_context_sources.memory_recall_summary;
        let memory_recall_citations = prompt_context_sources.memory_recall_citations;
        let memory_recall_adapter_path = prompt_context_sources.memory_recall_adapter_path;
        let memory_recall_candidate_count = prompt_context_sources.memory_recall_candidate_count;
        let memory_recall_scored_count = prompt_context_sources.memory_recall_scored_count;
        let memory_recall_post_min_score_count =
            prompt_context_sources.memory_recall_post_min_score_count;
        let memory_recall_selected_count = prompt_context_sources.memory_recall_selected_count;
        let memory_recall_zero_match_bucket =
            prompt_context_sources.memory_recall_zero_match_bucket;
        let memory_recall_degraded_reason = prompt_context_sources.memory_recall_degraded_reason;
        let memory_recall_top_result_breakdown =
            prompt_context_sources.memory_recall_top_result_breakdown;
        let memory_recall_vector_readiness_state =
            prompt_context_sources.memory_recall_vector_readiness_state;
        let memory_recall_vector_policy_state =
            prompt_context_sources.memory_recall_vector_policy_state;
        let memory_recall_vector_degraded_reason =
            prompt_context_sources.memory_recall_vector_degraded_reason;
        let memory_recall_vector_candidate_count =
            prompt_context_sources.memory_recall_vector_candidate_count;
        let memory_recall_hybrid_selected_count =
            prompt_context_sources.memory_recall_hybrid_selected_count;
        let memory_recall_index_state = prompt_context_sources.memory_recall_index_state;
        let profile_facts = prompt_context_sources.profile_facts;
        let skill_blocks = if skill_blocks.is_empty() {
            prompt_context_sources.skill_blocks
        } else {
            skill_blocks
        };
        let visible_tools = self.services.tool.list_visible_tools_for_model().await?;
        let skill_index = self
            .services
            .extensions
            .load_skill_index_entries_with_tools(&visible_tools)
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
        recovery_note.push_str(" working_memory=");
        recovery_note.push_str(&working_memory_state);
        recovery_note.push_str(" working_memory_count=");
        recovery_note.push_str(
            &working_memory_selected_count
                .map(|value| value.to_string())
                .unwrap_or_else(|| "0".to_owned()),
        );
        if let Some(note) = working_memory_note.as_deref() {
            recovery_note.push_str(" working_memory_note=");
            recovery_note.push_str(note);
        }
        recovery_note.push_str(" tool_rule_projection=");
        recovery_note.push_str(&tool_rule_projection_state);
        recovery_note.push_str(" tool_rule_projection_count=");
        recovery_note.push_str(&tool_rule_projection_count.to_string());
        recovery_note.push_str(" tool_rule_projection_note=");
        recovery_note.push_str(&tool_rule_projection_note);
        let replay_events = self
            .build_replay_events_with_compacted_tool_outputs(&prompt_context.replay_events)
            .await?;
        let memory_evidence_chunks = prompt_context_sources.memory_evidence;
        let mut snapshot = crate::session::context_service::build_prompt_context_snapshot(
            crate::session::context_service::PromptContextBuildInput {
                recall_evidence: prompt_context_sources.recall_evidence,
                workspace_id: &session.workspace_id,
                working_directory: &session.working_directory,
                prompt_context,
                memories,
                knowledge: prompt_context_sources.knowledge,
                working_memories,
                working_memory_state,
                working_memory_selected_count,
                working_memory_rendered_chars,
                working_memory_note,
                tool_rule_memories,
                tool_rule_projection_state,
                tool_rule_projection_count,
                tool_rule_projection_rendered_chars,
                tool_rule_projection_truncated,
                tool_rule_projection_note,
                memory_evidence_chunks,
                memory_recall_state,
                memory_recall_error,
                memory_recall_note,
                memory_recall_summary,
                memory_recall_citations,
                memory_recall_adapter_path,
                memory_recall_candidate_count,
                memory_recall_scored_count,
                memory_recall_post_min_score_count,
                memory_recall_selected_count,
                memory_recall_zero_match_bucket,
                memory_recall_degraded_reason,
                memory_recall_top_result_breakdown,
                memory_recall_vector_readiness_state,
                memory_recall_vector_policy_state,
                memory_recall_vector_degraded_reason,
                memory_recall_vector_candidate_count,
                memory_recall_hybrid_selected_count,
                memory_recall_index_state,
                profile_facts,
                profile_context_state,
                profile_context_note,
                context_budget_policy: self.options.context_budget_policy.clone(),
                skill_blocks,
                skill_index,
                channel_evidence,
                replay_events,
                prompt_text,
                recovery_note,
                pressure_input,
            },
        )?;
        let guard_state = self
            .context_guard_store()
            .get_context_guard_state(&session.session_id)
            .await?;
        let replay_baseline_ranges =
            crate::session::reduction::replay_baseline_ranges_from_trace(&snapshot.prompt_trace);
        let resolved_reduction_policy = self
            .resolved_context_reduction_policy_for_workspace(&session.workspace_id)
            .await?;
        let resolved_policy = &resolved_reduction_policy.policy;
        let policy_source = resolved_reduction_policy.policy_source;
        snapshot.context_planning_seed.mode = resolved_reduction_policy.context_planning_mode;
        snapshot.context_planning_seed.shadow_enabled =
            resolved_policy.global_context_planner_shadow_enabled;
        snapshot.context_planning_seed.pipeline_enabled =
            resolved_policy.composable_reduction_pipeline_enabled;
        snapshot.context_planning_seed.normalization_reason =
            resolved_reduction_policy.normalization_reason;
        snapshot.context_planning_seed.policy_source = policy_source;
        snapshot.prompt_trace.context_policy_source = policy_source.canonical_name().to_owned();
        let transcript_model_label = resolved_policy.transcript_summarizer_model.clone();
        let applied_reduction = crate::session::reduction::reduce_submit_prompt_messages(
            snapshot.messages,
            &mut snapshot.prompt_trace,
            resolved_reduction_policy.policy,
            session.session_id.clone(),
            session.workspace_id.clone(),
            guard_state,
            replay_baseline_ranges,
            snapshot.replay_events.clone(),
            Some(self.handles.context_projections.clone()),
            Some(Arc::new(OwnedChatModelLlmCompactionSummarizer::for_owner(
                self.handles.chat_model.clone(),
                session.owner_id,
            ))),
            self.options.llm_compaction_breaker_policy.clone(),
            Some("chat_model".to_owned()),
            transcript_model_label,
        )
        .await?;
        if let Some(guard_state) = applied_reduction.guard_state_update {
            self.context_guard_store()
                .upsert_context_guard_state(guard_state)
                .await?;
        }
        if let Some(checkpoint) = applied_reduction.checkpoint_update {
            self.context_projection_store()
                .insert_compaction_checkpoint(checkpoint)
                .await?;
        }
        snapshot.messages = applied_reduction.messages;
        self.apply_submit_frontier_rollout(&mut snapshot).await?;
        snapshot.context_planning_seed =
            crate::session::context_planning::candidate::refresh_seed_for_messages(
                &snapshot.context_planning_seed,
                &snapshot.messages,
                &crate::session::context_planning::estimator::CharFallbackContextUnitEstimator,
            );
        Ok(snapshot)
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
        _approval_source: zen_agent_domain::ApprovalSource,
        ingress: crate::session::api::TrustedIngressContext,
    ) -> anyhow::Result<SubmitPromptResult> {
        let scoped = self
            .options()
            .scoped_approval_handoff
            .clone()
            .ok_or_else(|| anyhow::anyhow!("approval.authority_unavailable"))?;
        let mut next_sequence_no = sequence_start;
        let now = time::OffsetDateTime::now_utc();
        let snapshot = scoped
            .admit_prompt(&session, &executing_task, &requested_action, &ingress, now)
            .await?;
        let record = scoped
            .get_scoped_request(&snapshot.approval_request_id)
            .await?
            .ok_or_else(|| anyhow::anyhow!("approval.prompt.request_missing"))?;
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
        // The record identifies the request as `approval.prompt`; surface the
        // operator-facing action text the user is confirming.
        let mut event =
            crate::app::scoped_approval_handoff::scoped_approval_required_projection(&record);
        event.requested_action = requested_action.clone();
        event.reason = format!("approval required for prompt: {prompt_text}");
        event.operator_explanation = requested_action.clone();
        let approval_event = self
            .append_runtime_event(
                &session.session_id,
                &mut next_sequence_no,
                RuntimeEventKind::ApprovalRequired,
                serde_json::to_string(&event)?,
            )
            .await?;
        Ok(SubmitPromptResult {
            session_id: session.session_id.0.to_string(),
            turn_id: waiting_task.turn_id.clone(),
            lifecycle_state: session.lifecycle_state.as_str().to_owned(),
            workspace_id: session.workspace_id,
            assistant_text: String::new(),
            runtime_event_count: (next_sequence_no - 1) as usize,
            last_event_type: Some(approval_event.event_kind.as_str().to_owned()),
            task_id: waiting_task.task_id.0.to_string(),
            task_lifecycle_state: waiting_task.lifecycle_state.as_str().to_owned(),
            approval_request_id: Some(record.request_id.to_string()),
            approval_request_state: Some(snapshot.approval_state),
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
        approval_source: zen_agent_domain::ApprovalSource,
    ) -> anyhow::Result<SubmitPromptResult> {
        let turn_id = executing_task.turn_id.clone();
        let turn_context = self
            .turn_cancellations
            .context(&session.session_id.0.to_string(), &executing_task.turn_id)?
            .ok_or_else(|| anyhow!("turn.context_not_found"))?;
        let mut outcome = self
            .execute_tool_call(
                self,
                ExecuteToolCallInput {
                    turn_context: turn_context.clone(),
                    session: session.clone(),
                    task: executing_task,
                    tool_call: ModelToolCall {
                        tool_call_id: Uuid::new_v4().to_string(),
                        tool_name: tool_prompt.requested_tool_name,
                        arguments_json: tool_prompt.input_json,
                    },
                    sequence_start,
                    completion_mode: "tool_prompt".to_owned(),
                    approval_source,
                    visible_tool_names: None,
                    provider_callable_tool_names: None,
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
                turn_id: turn_id.clone(),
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
                            turn_context,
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
                    turn_id,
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

    fn prompt_pressure_input(
        &self,
        session: &SessionRecord,
        events: &[RuntimeEventRecord],
        projection_through_sequence_no: Option<i64>,
    ) -> PromptPressureInput {
        let metadata = self.handles.chat_model.capability_metadata();
        let latest_usage = latest_provider_usage_record(events);
        let policy_digest =
            crate::session::workflow::context_pressure::digest_context_budget_policy(
                &self.options.context_budget_policy,
            );
        PromptPressureInput {
            workspace_id: Some(session.workspace_id.clone()),
            session_id: Some(session.session_id.0.to_string()),
            provider: Some(metadata.provider.clone()),
            model: Some(metadata.model.clone()),
            policy_digest: Some(policy_digest),
            section_schema_revision: 1,
            provider_calibration_mode: self.options.context_budget_policy.provider_calibration_mode,
            provider_max_context_units: metadata.max_context_units,
            latest_usage_provider: latest_usage
                .as_ref()
                .map(|record| record.payload.provider.clone()),
            latest_usage_model: latest_usage
                .as_ref()
                .map(|record| record.payload.model.clone()),
            latest_usage_policy_digest: latest_usage
                .as_ref()
                .and_then(|record| record.payload.policy_digest.clone()),
            latest_usage_section_schema_revision: latest_usage
                .as_ref()
                .and_then(|record| record.payload.section_schema_revision),
            latest_usage_total_tokens: latest_usage
                .as_ref()
                .and_then(|record| record.payload.input_tokens.or(record.payload.total_tokens)),
            latest_usage_recorded_at_unix_secs: latest_usage
                .as_ref()
                .map(|record| record.recorded_at_unix_secs),
            latest_usage_recorded_sequence_no: latest_usage
                .as_ref()
                .and_then(|record| nonnegative_sequence_no(record.sequence_no)),
            projection_through_sequence_no: projection_through_sequence_no
                .and_then(nonnegative_sequence_no),
            workspace_override: self.options.context_budget_policy_override.clone(),
            unsafe_allow_exceed_provider_window: false,
        }
    }

    async fn emit_context_signal(
        &self,
        session_id: &SessionId,
        next_sequence_no: &mut i64,
        task_id: &TaskId,
        trace: &PromptAssemblyTrace,
    ) -> anyhow::Result<()> {
        self.append_context_signal_with_shadow_evidence(
            session_id,
            next_sequence_no,
            PromptExecutionWorkflow::context_signal_emitted_payload(task_id.0.to_string(), trace),
        )
        .await?;
        self.append_reduction_metric_sample_from_trace(session_id, task_id, trace)
            .await?;
        Ok(())
    }

    pub(crate) async fn append_reduction_metric_sample_from_trace(
        &self,
        session_id: &SessionId,
        task_id: &TaskId,
        trace: &PromptAssemblyTrace,
    ) -> anyhow::Result<()> {
        let Some(session) = self.get_session_record(session_id).await? else {
            return Ok(());
        };
        let (resolved_policy, policy_digest) = self
            .resolved_context_reduction_policy_with_digest_for_workspace(&session.workspace_id)
            .await?;
        let metadata = self.handles.chat_model.capability_metadata();
        let Some(sample) = build_reduction_metric_sample(
            session.workspace_id.clone(),
            session.session_id.0.to_string(),
            Some(task_id.0.to_string()),
            resolved_policy.policy_source,
            policy_digest,
            metadata.provider,
            metadata.model,
            metadata
                .max_context_units
                .unwrap_or(trace.max_context_units),
            trace,
        ) else {
            return Ok(());
        };
        let sample = self
            .annotate_tool_llm_reduction_metric_sample(session_id, sample)
            .await?;
        self.reduction_metrics_store()
            .append_reduction_invocation_metric_sample(sample)
            .await
    }

    async fn annotate_tool_llm_reduction_metric_sample(
        &self,
        session_id: &SessionId,
        mut sample: zen_agent_domain::ReductionInvocationMetricSample,
    ) -> anyhow::Result<zen_agent_domain::ReductionInvocationMetricSample> {
        if sample.reduction_stage
            != zen_agent_domain::CONTEXT_REDUCTION_STAGE_TOOL_PROJECTION_RELOAD
        {
            return Ok(sample);
        }
        let latest_attempt = self
            .handles
            .context_projections
            .get_latest_llm_compaction_attempt(session_id)
            .await?;
        if latest_attempt
            .as_ref()
            .is_some_and(|attempt| attempt.layer == CompressionLayer::ToolOutputCompaction)
        {
            sample.reduction_stage =
                zen_agent_domain::CONTEXT_REDUCTION_STAGE_TOOL_LLM_SUMMARIZER.to_owned();
        }
        Ok(sample)
    }

    async fn record_provider_usage_and_cost(
        &self,
        session_id: &SessionId,
        task_id: &str,
        next_sequence_no: &mut i64,
        metadata: &ChatModelCapabilityMetadata,
        calibration_estimate: &zen_agent_domain::ProviderUsageEstimateEvidence,
        input_tokens: Option<u32>,
        output_tokens: Option<u32>,
        total_tokens: Option<u32>,
    ) -> anyhow::Result<()> {
        let policy = CalibrationPolicyV1::v0192_m3_selected();
        let actual = input_tokens.map(|actual_input_tokens| ProviderUsageActualEvidence {
            provider_id: metadata.provider.clone(),
            model_id: metadata.model.clone(),
            invocation_id: calibration_estimate.invocation_id.clone(),
            actual_input_tokens,
        });
        let prepared = prepare_calibration_usage(&policy, calibration_estimate, actual);
        let (calibration, calibration_state, calibration_observation_id) = match &prepared {
            CalibrationUsagePreparation::MissingUsage => {
                (None, "missing_actual_input_tokens".to_owned(), None)
            }
            CalibrationUsagePreparation::Rejected { reason } => {
                (None, format!("invalid_{}", reason.canonical_name()), None)
            }
            CalibrationUsagePreparation::Valid {
                observation_id,
                observation,
            } => (
                Some(zen_agent_domain::ProviderUsageCalibrationRecord {
                    provider_id: observation.key.provider_id.clone(),
                    model_id: observation.key.model_id.clone(),
                    estimator_revision: observation.key.estimator_revision,
                    invocation_id: observation.invocation_id.clone(),
                    estimated_input_units: observation.estimated_input_units,
                    actual_input_tokens: observation.actual_input_tokens,
                    observed_ratio_millis: observation.observed_ratio_millis,
                }),
                "valid_same_invocation".to_owned(),
                Some(observation_id.clone()),
            ),
        };
        // The immutable provider truth is authoritative: never mutate calibration
        // state unless this append has succeeded.
        self.append_runtime_event(
            session_id,
            next_sequence_no,
            RuntimeEventKind::ProviderUsageRecorded,
            serde_json::to_string(&PromptExecutionWorkflow::provider_usage_recorded_payload(
                task_id.to_owned(),
                metadata,
                Some(
                    crate::session::workflow::context_pressure::digest_context_budget_policy(
                        &self.options.context_budget_policy,
                    ),
                ),
                Some(1),
                calibration_estimate,
                calibration,
                calibration_state,
                calibration_observation_id.clone(),
                input_tokens,
                output_tokens,
                total_tokens,
            ))?,
        )
        .await?;

        if let CalibrationObservationOutcome::Degraded { reason } = observe_prepared_calibration(
            self.handles.calibration.as_ref(),
            &policy,
            &prepared,
            time::OffsetDateTime::now_utc(),
        )
        .await
        {
            if let Some(observation_id) = calibration_observation_id {
                // Provider success remains successful when calibration persistence
                // is unavailable; diagnostics are intentionally best effort.
                let _ = self
                    .append_runtime_event(
                        session_id,
                        next_sequence_no,
                        RuntimeEventKind::CalibrationObservationDegraded,
                        serde_json::to_string(&CalibrationObservationDegradedPayload {
                            task_id: task_id.to_owned(),
                            provider: metadata.provider.clone(),
                            model: metadata.model.clone(),
                            estimator_revision: calibration_estimate.estimator_revision,
                            observation_id,
                            reason,
                        })?,
                    )
                    .await;
            }
        }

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

include!("runtime_architecture_learning_delegates.rs");
include!("runtime_architecture_session_delegates.rs");

#[path = "boundaries/mod.rs"]
pub(crate) mod boundaries;

impl crate::app::composition::RuntimeArchitecture {
    pub(crate) fn readonly_tools(&self) -> crate::mobile_access::dispatch::ReadonlyDispatcher {
        self.services.tool.readonly_tools()
    }
}

#[cfg(test)]
mod team_risk_catalog_tests {
    use super::*;

    #[tokio::test]
    async fn merged_catalog_uses_the_admission_policy_risk() -> anyhow::Result<()> {
        use zen_agent_domain::{ToolBackend, ToolInputSchema, ToolPolicyRequest, ToolRiskClass, ToolSpec};
        let dir = tempfile::tempdir()?;
        let app = crate::RuntimeBuilder::sqlite_defaults()
            .with_database_url(format!("sqlite://{}", dir.path().join("state.db").display()))
            .with_workspace_root(dir.path().join("workspace"))
            .build().await?;
        let original = app.architecture();
        // Inject a registry projection after the startup wrapper, as dynamic
        // MCP snapshots and Session tools do. Its backend still imposes R3.
        let tool = ToolSpec::native("mcp.docs.search", "remote query", ToolInputSchema::object(vec![]))
            .with_backend(ToolBackend::Mcp)
            .with_risk_class(ToolRiskClass::ReadWorkspace);
        let source = format!("{}\n[tools.\"mcp.docs.search\"]\nrisk_class = \"sensitive_shared\"\ndecision = \"approve_maintainer\"\n",
            include_str!("../../../../packaging/policies/team-risk-policy.toml"));
        let mut handles = original.handles.clone();
        handles.policy = Arc::new(zen_agent_adapters::TomlRiskPolicyEvaluator::from_toml(&source, &[tool.clone()])?);
        handles.tool_registry = Arc::new(zen_agent_adapters::CompositeToolRegistry::from_sources(vec![
            zen_agent_adapters::ToolRegistrySource { source_name: "dynamic-test".into(), tools: vec![tool] },
        ]));
        let services = RuntimeServices::build(&handles, &original.options,
            original.skill_attachment_policy_source.clone(), original.workspace_root.clone(),
            original.session_tool_budget_limit.clone());
        let started = app.session().start_session().await?;
        let session = handles.sessions.get_session(&zen_agent_domain::SessionId(Uuid::parse_str(&started.session_id)?)).await?.unwrap();
        for tools in [
            services.tool.list_registered_tools(ToolSpecQuery::all()).await?,
            services.tool.registered_tools_for_session(&session, None).await?,
        ] {
            let projected = tools.iter().find(|tool| tool.name == "mcp.docs.search").unwrap();
            assert_eq!(projected.risk_class, Some(ToolRiskClass::SensitiveShared));
            let decision = handles.policy.evaluate_tool_request(
                ToolPolicyRequest::test_tool(&projected.name).with_registered_tool(projected)).await?;
            assert_eq!(projected.risk_class, decision.risk_class);
        }
        Ok(())
    }
}
