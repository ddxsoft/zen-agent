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
    pub maintenance: Option<Arc<crate::maintenance::service::MaintenanceService>>,
    pub maintenance_explicit: bool,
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
    pub maintenance_backend_configured: bool,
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

mod accessors_and_sessions;
mod channel_stewardship_scheduler;
mod extensions_memory_task_tool;
mod prompt_execution_helpers;
mod replay_compaction_helpers;
mod services_build;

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

impl std::fmt::Debug for RuntimeArchitecture {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("RuntimeArchitecture")
            .field("snapshot", &self.snapshot())
            .finish()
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
