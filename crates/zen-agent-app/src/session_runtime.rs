use anyhow::{anyhow, Result};
use async_trait::async_trait;
use serde_json::json;
use std::{path::PathBuf, sync::Arc};
use time::{Duration, OffsetDateTime};
use uuid::Uuid;
use zen_agent_adapters::{BuiltinPromptInjectionGuard, BuiltinToolOutputCompactor};
use zen_agent_core::ContextCompressionPolicy;
use zen_agent_domain::{
    ApprovalRequestId, ApprovalRequestRecord, ApprovalRequestState, AssistantTurnCompletedPayload,
    AutonomyActionKind, AutonomyLevel, BackgroundJobId, BackgroundJobLifecycleState,
    BackgroundJobRecord, ChatCompletionRequest, ChatCompletionResult, CompressionLayer,
    DelegationScope, ExecutableSourceLifecycleEvidence, ExecutableSourceLifecycleSnapshot,
    ExperienceRecord, ExperienceRecordId, FeishuChannelConfig, FollowUpTask, GoalMemoryLink,
    GoalMemoryLinkKind, HookDryRunMode, HookLifecycleEvent, LearningIntent, LearningIntentId,
    LearningIntentKind, LearningIntentReviewState, LearningIntentRiskLabel,
    LearningIntentRouteResult, LearningIntentRouteTarget, LearningIntentSourceKind,
    LlmCompactionBreakerPolicy, LlmCompactionPolicy, MemoryEvidenceChunkId,
    MemoryEvidenceSourceKind, MemoryFailureCategory, MemoryRuntimeState, ModelMessage,
    ModelToolCall, PersonalBudgetLimit, ProfileFact, ProfileFactId, PromptGuardSourceKind,
    PromptGuardVerdict, PromptGuardVerdictOutcome, ProviderErrorClassifiedPayload,
    ProviderUsageRecordedPayload, RuntimeEventId, RuntimeEventKind, RuntimeEventRecord,
    ScheduleIntent, ScheduledAutomationRun, ScheduledAutomationRunKind,
    ScheduledAutomationRunState, SessionId, SessionLifecycleState, SessionRecord, SkillCandidate,
    SkillCandidateContentBlock, SkillCandidateId, SkillCandidateRiskLabel,
    SkillCandidateSourceLink, SkillCandidateState, SkillContextAttachedPayload, SkillContextBlock,
    SkillPackageScanVerdict, SkillRegistryEntry, SkillRegistryEntryId, SkillRegistryEntryState,
    SkillVersion, SkillVersionId, SkillVersionRolloutState, StewardshipGoal, StewardshipGoalId,
    TaskEventRecord, TaskId, TaskLifecycleState, TaskRecord, ToolCallCompletedPayload,
    ToolCallRecord, ToolOutputCompactionEvidence, ToolOutputCompactionRule,
    ToolOutputContextProjectionRecord, WatchTrigger,
};
use zen_agent_ports::{
    ApprovalRequestStorePort, AutonomyStorePort, BackgroundJobStorePort, BudgetLedgerPort,
    BudgetUsageQuery, ChannelStorePort, ChatModelCapabilityMetadata, ChatModelPort,
    ContextProjectionStorePort, CredentialPoolPort, ExecutableSourceLifecycleStorePort,
    ExperienceRecordStorePort, ExtensionCatalogPort, ExternalSourceTrustPolicyStorePort,
    FeishuCallbackVerifierPort, FeishuOutboundTransportPort, GatewayBindingStorePort,
    HookLifecycleObservationRequest, HookLifecycleObserverPort, HookRegistryPort,
    LearningIntentStorePort, McpClientPort, McpOperatorStorePort, MemoryEvidenceStorePort,
    MemoryStorePort, PolicyEvaluatorPort, ProfileFactStorePort, PromptGuardPort,
    PromptGuardRequest, RemoteRegistryCatalogPort, RemoteRegistryEvidenceStorePort,
    RemoteRegistryReviewStorePort, RuntimeEventStorePort, SandboxProfileCatalogPort,
    SessionStorePort, SkillCandidateStorePort, SkillPackageExportRequest,
    SkillPackageStateStorePort, SkillRegistryStorePort, StewardshipStorePort,
    TaskDelegationPlanStorePort, TaskEventStorePort, TaskGraphStorePort, TaskStorePort,
    ToolCallStorePort, ToolExecutorPort, ToolOutputCompactionRequest, ToolOutputCompactorPort,
    ToolRegistryPort, ToolSpecQuery,
};

pub use crate::app::core_types::{ProviderCostEstimate, ProviderCostEstimateRequest};
use crate::autonomy::service::AutonomyAppService;
pub use crate::channel::api::GatewaySubmitPromptResult;
use crate::channel::service::{ChannelAppService, ChannelRuntimeFacade};
use crate::extensions::lifecycle::ExecutableSourceRollbackEvidenceRequest;
use crate::extensions::service::{ExtensionsAppService, ExtensionsRuntimeFacade};
pub use crate::extensions::snapshot::{
    ExtensionsCatalogSnapshot, RemoteCatalogEntryOperatorSnapshot,
    RemoteRegistryInstallReviewSnapshot, RemoteRegistryRefreshSnapshot,
    RemoteRegistrySourceOperatorSnapshot, RemoteRegistryStagedProposalSnapshot,
    SkillPackageExplanationSnapshot, SkillPackageFileViewSnapshot, SkillPackageInspectSnapshot,
    SkillPackageReadinessSnapshot, SkillPackageStateSnapshot, SkillPackageSummarySnapshot,
};
use crate::learning::service::LearningAppService;
pub use crate::learning::snapshot::{
    ExperienceRecordSnapshot, LearningIntentRouteResultSnapshot, LearningIntentSnapshot,
    LearningIntentSourceSnapshot, ProfileFactSnapshot, SkillCandidateSnapshot,
    SkillPackageExportSnapshot, SkillRegistryEntrySnapshot,
};
use crate::memory::service::MemoryAppService;
pub use crate::memory::snapshot::{MemoryEvidenceSnapshot, MemorySnapshot};
pub use crate::readiness::snapshot::ReadinessCheckSnapshot;
pub use crate::session::api::{InterruptSessionResult, ResumeSessionResult, SubmitPromptResult};
use crate::session::context_service::{
    build_prompt_context_snapshot as build_prompt_context_snapshot_from_parts,
    PromptContextBuildInput, PromptContextSnapshot,
};
use crate::session::service::{
    SessionAppRuntimePort, SessionAppService, SessionCaptureRuntimePort,
};
pub use crate::session::snapshot::{
    BudgetUsageAppSnapshot, RuntimeEventDeltaSnapshot, SessionDiagnosticsSnapshot,
    SessionRuntimeSnapshot, SessionTranscriptSnapshot,
};
use crate::session::workflow::prompt_execution::PromptExecutionWorkflow;
use crate::stewardship::service::{StewardshipAppService, StewardshipRuntimeFacade};
pub use crate::task::api::{ApprovalResponseResult, RespondApprovalOptions, SchedulerTickResult};
use crate::task::service::{ApprovedToolContinuationRunner, TaskAppService, TaskTerminalObserver};
pub use crate::task::snapshot::{
    ApprovalRequestSnapshot, BackgroundJobSnapshot, RememberedApprovalDecisionSnapshot,
    TaskDiagnosticsSnapshot, TaskEventDeltaSnapshot, TaskRuntimeSnapshot, ToolCallSnapshot,
    ToolDiagnosticsSnapshot,
};

use crate::{
    app::composition::{
        RuntimeArchitecture, RuntimeArchitectureSnapshot, RuntimeDependencyHandles, RuntimeOptions,
        RuntimeOptionsSnapshot,
    },
    app::contracts::{AggregatedDiagnosticsReader, PromptSubmitExecutor, SessionDiagnosticsReader},
    app::core_types::{
        ApprovalResponseResolution, ApprovalResponseResolutionInput, ApprovedToolContinuationInput,
        ChannelPromptEvidenceInput, ExecuteToolCallInput, GatewayIngressContext,
        PreparedApprovalPromptRequest, PreparedBackgroundPromptSubmit, PreparedInlinePromptSubmit,
        PreparedModelCallStart, PreparedModelCompletionAttempt,
        PreparedModelCompletionAttemptResult, PreparedModelCompletionContinuation,
        PreparedModelPromptContext, PreparedModelPromptSubmit, PreparedPromptGuardInput,
        PreparedPromptGuardOutcome, PreparedSubmitEvidenceInput, PreparedSubmitEvidenceOutcome,
        PreparedSubmitForSessionInput, PreparedSubmitPromptContextInput,
        PreparedSubmitPromptContextOutcome, PreparedSubmitSessionInput,
        PreparedSubmitSessionOutcome, PreparedSubmitSkillContextInput,
        PreparedSubmitUserPromptInput, PromptContextSourceRequest, PromptExecutionMode,
        RegisteredToolCallAppOutcome, RegisteredToolExecutionOutcome,
        RegisteredToolExecutionResult, RuntimeTaskTransitionOutcome, TaskExecutionState,
        TaskTransitionInput, TaskTransitionRecommendation, ToolCallExecutionOutcome,
        ToolExecutionAppOutcome, ToolTaskTransitionIntent,
    },
    app::services::approved_tool_continuation::{
        ApprovedToolContinuationRuntimePort, ApprovedToolContinuationService,
        ApprovedToolContinuationTaskOutcome, ApprovedToolMemoryContext,
        ApprovedToolModelLoopReplay, ApprovedToolProfileContext,
    },
    app::services::model_assistant_completion::{
        FinalAssistantCompletionInput, ModelAssistantCompletionRuntimePort,
        ModelAssistantCompletionService,
    },
    app::services::model_call_start::{
        ModelCallStartInput, ModelCallStartRuntimePort, ModelCallStartService,
    },
    app::services::model_chat_request::{
        ModelChatRequestInput, ModelChatRequestRuntimePort, ModelChatRequestService,
    },
    app::services::model_completion_retry::{
        ModelCompletionRetryInput, ModelCompletionRetryRuntimePort, ModelCompletionRetryService,
    },
    app::services::model_loop_context::{
        ModelLoopContextRuntimePort, ModelLoopContextService, ModelLoopContextSignalInput,
    },
    app::services::model_loop_control::{
        ModelLoopControlRuntimePort, ModelLoopControlService, ModelLoopExhaustedInput,
    },
    app::services::model_tool_call::{
        LegacyModelToolCallsOutcome, ModelToolCallOutcomeService, ModelToolCallRuntimePort,
        ModelToolCallsOutcomeInput,
    },
    app::services::model_turn_loop::{
        ModelTurnLoopInitialCompletion, ModelTurnLoopInput, ModelTurnLoopRuntimePort,
        ModelTurnLoopService,
    },
    autonomy::api::{AutonomyDecisionRequest, GrantDelegationScopeRequest},
    autonomy::snapshot::{
        AutonomyAuditEventSnapshot, AutonomyDecisionSnapshot, AutonomyLevelSnapshot,
        DelegationScopeSnapshot,
    },
    channel::api::{
        ChannelBindingReviewRequest, ChannelIngressRequest, ChannelIngressResult,
        FeishuCallbackIngressRequest, FeishuCallbackIngressResult, FeishuTransportCheckRequest,
    },
    channel::snapshot::{
        ChannelBindingDecisionSnapshot, ChannelDeliveryAttemptSnapshot, ChannelDeliveryTickResult,
        ChannelIdentityBindingSnapshot, ChannelIngressDiagnosticSnapshot,
        ChannelPromptEvidenceSnapshot, ChannelSnapshot, ChannelThreadBindingSnapshot,
        ChannelTransportPollSnapshot, ChannelTransportTestSnapshot, FeishuTransportCheckSnapshot,
        QueuedChannelDeliverySnapshot,
    },
    channel::workflow::feishu_callback as feishu_callback_workflow,
    learning::workflow::experience::{
        build_experience_record_from_terminal_task, extract_learning_intents_from_terminal_task,
    },
    learning::workflow::profile_projection::derive_profile_fact_update,
    learning::workflow::skill_candidate::{
        build_skill_candidate_snapshot, derive_skill_candidate_dedupe_key,
        derive_skill_candidate_update,
    },
    learning::workflow::skill_registry::{
        build_imported_skill_version, build_skill_registry_entry_snapshot,
        content_hash_for_filesystem_package, derive_skill_registry_stable_name,
        derive_skill_version_content_hash, render_exported_skill_md,
        skill_md_body_from_package_file, stable_name_for_filesystem_package,
    },
    learning::workflow::skill_rollout::ensure_skill_entry_can_activate,
    mcp::snapshot::McpResourceReadSnapshot,
    mcp::{operator::McpOperatorConfigCatalogInput, resource_read::ReadMcpResourceRequest},
    memory::workflow::evidence_ingestion::build_memory_evidence_ingest_batch,
    memory::workflow::retrieval::CapturedMessagesPort,
    memory::workflow::write::sanitize_memory_write_text,
    readiness::snapshot::{ReadinessRequest, ReadinessSnapshot},
    session::workflow::compression::{
        prepare_reactive_retry_compaction, CompactionSummarizerRequest,
        PreparedReactiveRetryCompaction,
    },
    session::workflow::llm_compaction_integration::{
        apply_llm_compaction_summary, ApplyLlmCompactionInput, StubLlmCompactionSummarizer,
    },
    session::workflow::replay::{load_or_rebuild_session_prompt_context, SessionPromptContext},
    session::workflow::skill_attachment::{
        build_skill_runtime_environment_from_tools, resolve_skill_attachments_with_environment,
        SkillAttachmentPolicySource, SkillAttachmentResolution,
    },
    session::workflow::skill_context::load_skill_index_entries,
    session::workflow::submit_prompt::{PromptAssemblyTrace, PromptPressureInput},
    shared::parsing::{
        parse_learning_intent_review_state_value, parse_profile_fact_state_value,
        parse_skill_candidate_state_value, parse_skill_registry_entry_state_value,
    },
    stewardship::api::{
        ActivateScheduleIntentRequest, ActivateScheduleIntentResult, AggregatedDiagnosticsRequest,
        CancelRecurringTriggerRequest, CreateFollowUpRequest, CreateScheduleIntentRequest,
        CreateStewardshipGoalRequest, CreateWatchTriggerRequest, DraftFollowUpResumeRequest,
        ExecuteScheduledAutomationRunsRequest, ListUpcomingSchedulesRequest,
        NonTimeTriggerFireResult, PauseRecurringTriggerRequest, PreviewScheduleRequest,
        RejectScheduleIntentRequest, ResumeRecurringTriggerRequest,
    },
    stewardship::snapshot::{
        build_goal_memory_link_snapshot, build_scheduled_automation_run_snapshot,
    },
    stewardship::snapshot::{
        AggregatedDiagnosticsSnapshot, DraftFollowUpResumeSnapshot, FollowUpSchedulerTickResult,
        FollowUpTaskSnapshot, GoalMemoryLinkSnapshot, ScheduleIntentSnapshot,
        ScheduleRunPreviewSnapshot, ScheduledAutomationRunSnapshot, ScheduledAutomationTickResult,
        StewardshipGoalSnapshot, WatchTriggerSnapshot,
    },
    stewardship::workflow::schedules::{DraftFollowUpResumeHandoff, ScheduledAutomationHandoff},
    task::diagnostics::latest_channel_prompt_evidence,
    task::workflow::{
        tool_calls::{latest_tool_outcome_projection, ParsedToolPrompt},
        visible_tools::VisibleToolResolution,
    },
};

fn compression_layer_from_str(value: &str) -> Option<CompressionLayer> {
    match value {
        "none" => Some(CompressionLayer::None),
        "tool_output_compaction" => Some(CompressionLayer::ToolOutputCompaction),
        "microcompact" => Some(CompressionLayer::Microcompact),
        "session_memory_checkpoint" => Some(CompressionLayer::SessionMemoryCheckpoint),
        "reactive_retry_compaction" => Some(CompressionLayer::ReactiveRetryCompaction),
        _ => None,
    }
}

const MEMORY_EVIDENCE_DERIVATION_JOB_SCHEMA_VERSION: &str = "v0.5.3-m3-job-v1";

#[derive(Debug, Clone, PartialEq, Eq)]
struct FollowUpTriggerEvidence {
    trigger_kind: String,
    trigger_evidence: String,
}

#[derive(Clone, Default)]
struct OptionalCredentialPool(Option<Arc<dyn CredentialPoolPort>>);

impl std::fmt::Debug for OptionalCredentialPool {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_tuple("OptionalCredentialPool")
            .field(&self.0.as_ref().map(|_| "configured"))
            .finish()
    }
}

#[derive(Clone, Default)]
struct OptionalMcpClient(Option<Arc<dyn McpClientPort>>);

impl std::fmt::Debug for OptionalMcpClient {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_tuple("OptionalMcpClient")
            .field(&self.0.as_ref().map(|_| "configured"))
            .finish()
    }
}

#[derive(Clone, Default)]
struct OptionalMcpOperatorStore(Option<Arc<dyn McpOperatorStorePort>>);

impl std::fmt::Debug for OptionalMcpOperatorStore {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_tuple("OptionalMcpOperatorStore")
            .field(&self.0.as_ref().map(|_| "configured"))
            .finish()
    }
}

#[derive(Clone, Default)]
struct OptionalExecutableSourceLifecycleStore(Option<Arc<dyn ExecutableSourceLifecycleStorePort>>);

impl std::fmt::Debug for OptionalExecutableSourceLifecycleStore {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_tuple("OptionalExecutableSourceLifecycleStore")
            .field(&self.0.as_ref().map(|_| "configured"))
            .finish()
    }
}

#[derive(Clone, Default)]
struct OptionalExternalSourceTrustPolicyStore(Option<Arc<dyn ExternalSourceTrustPolicyStorePort>>);

impl std::fmt::Debug for OptionalExternalSourceTrustPolicyStore {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_tuple("OptionalExternalSourceTrustPolicyStore")
            .field(&self.0.as_ref().map(|_| "configured"))
            .finish()
    }
}

#[derive(Clone, Default)]
struct OptionalHookRegistry(Option<Arc<dyn HookRegistryPort>>);

impl std::fmt::Debug for OptionalHookRegistry {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_tuple("OptionalHookRegistry")
            .field(&self.0.as_ref().map(|_| "configured"))
            .finish()
    }
}

#[derive(Clone, Default)]
struct OptionalHookLifecycleObserver(Option<Arc<dyn HookLifecycleObserverPort>>);

impl std::fmt::Debug for OptionalHookLifecycleObserver {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_tuple("OptionalHookLifecycleObserver")
            .field(&self.0.as_ref().map(|_| "configured"))
            .finish()
    }
}

#[derive(Clone, Default)]
struct OptionalRemoteRegistryCatalog(Option<Arc<dyn RemoteRegistryCatalogPort>>);

impl std::fmt::Debug for OptionalRemoteRegistryCatalog {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_tuple("OptionalRemoteRegistryCatalog")
            .field(&self.0.as_ref().map(|_| "configured"))
            .finish()
    }
}

#[derive(Clone, Default)]
struct OptionalRemoteRegistryEvidenceStore(Option<Arc<dyn RemoteRegistryEvidenceStorePort>>);

impl std::fmt::Debug for OptionalRemoteRegistryEvidenceStore {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_tuple("OptionalRemoteRegistryEvidenceStore")
            .field(&self.0.as_ref().map(|_| "configured"))
            .finish()
    }
}

#[derive(Clone, Default)]
struct OptionalRemoteRegistryReviewStore(Option<Arc<dyn RemoteRegistryReviewStorePort>>);

impl std::fmt::Debug for OptionalRemoteRegistryReviewStore {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_tuple("OptionalRemoteRegistryReviewStore")
            .field(&self.0.as_ref().map(|_| "configured"))
            .finish()
    }
}

type ProviderCostEstimator =
    Arc<dyn Fn(ProviderCostEstimateRequest) -> ProviderCostEstimate + Send + Sync>;

#[derive(Clone, Default)]
struct OptionalProviderCostEstimator(Option<ProviderCostEstimator>);

impl std::fmt::Debug for OptionalProviderCostEstimator {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_tuple("OptionalProviderCostEstimator")
            .field(&self.0.as_ref().map(|_| "configured"))
            .finish()
    }
}

#[derive(Debug, Clone)]
pub struct LlmCompactionRuntimeConfig {
    pub policy: LlmCompactionPolicy,
    pub breaker_policy: LlmCompactionBreakerPolicy,
}

impl Default for LlmCompactionRuntimeConfig {
    fn default() -> Self {
        Self {
            policy: LlmCompactionPolicy::default(),
            breaker_policy: LlmCompactionBreakerPolicy::default(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct SessionRuntimeAppService<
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
> {
    session_store: S,
    runtime_event_store: E,
    task_store: T,
    task_event_store: TE,
    tool_call_store: TC,
    approval_request_store: AR,
    background_job_store: BJ,
    memory_store: N,
    context_projection_store: P,
    #[allow(dead_code)]
    tool_registry: R,
    #[allow(dead_code)]
    tool_executor: X,
    prompt_guard: BuiltinPromptInjectionGuard,
    tool_output_compactor: BuiltinToolOutputCompactor,
    chat_model: M,
    #[allow(dead_code)]
    policy_evaluator: Y,
    budget_ledger: Z,
    #[allow(dead_code)]
    sandbox_profile_catalog: Q,
    extension_catalog: K,
    experience_record_store: H,
    profile_fact_store: I,
    skill_candidate_store: J,
    skill_registry_store: L,
    skill_package_state_store: Arc<dyn SkillPackageStateStorePort>,
    gateway_binding_store: G,
    stewardship_store: U,
    autonomy_store: U,
    session_tool_budget_limit: PersonalBudgetLimit,
    skill_attachment_policy_source: SkillAttachmentPolicySource,
    credential_pool: OptionalCredentialPool,
    mcp_client: OptionalMcpClient,
    mcp_operator_store: OptionalMcpOperatorStore,
    mcp_operator_config_catalog: McpOperatorConfigCatalogInput,
    executable_source_lifecycle_store: OptionalExecutableSourceLifecycleStore,
    external_source_trust_policy_store: OptionalExternalSourceTrustPolicyStore,
    hook_registry: OptionalHookRegistry,
    hook_lifecycle_observer: OptionalHookLifecycleObserver,
    remote_registry_catalog: OptionalRemoteRegistryCatalog,
    remote_registry_evidence_store: OptionalRemoteRegistryEvidenceStore,
    remote_registry_review_store: OptionalRemoteRegistryReviewStore,
    provider_cost_estimator: OptionalProviderCostEstimator,
    llm_compaction: LlmCompactionRuntimeConfig,
    runtime_architecture: RuntimeArchitecture,
}

impl<S, E, T, TE, TC, AR, BJ, N, P, R, X, M, Y, Z, Q, K, H, I, J, L, G, U>
    SessionRuntimeAppService<S, E, T, TE, TC, AR, BJ, N, P, R, X, M, Y, Z, Q, K, H, I, J, L, G, U>
{
    pub fn new(
        session_store: S,
        runtime_event_store: E,
        task_store: T,
        task_event_store: TE,
        tool_call_store: TC,
        approval_request_store: AR,
        background_job_store: BJ,
        memory_store: N,
        context_projection_store: P,
        tool_registry: R,
        tool_executor: X,
        prompt_guard: BuiltinPromptInjectionGuard,
        tool_output_compactor: BuiltinToolOutputCompactor,
        chat_model: M,
        policy_evaluator: Y,
        budget_ledger: Z,
        sandbox_profile_catalog: Q,
        extension_catalog: K,
        experience_record_store: H,
        profile_fact_store: I,
        skill_candidate_store: J,
        skill_registry_store: L,
        skill_package_state_store: Arc<dyn SkillPackageStateStorePort>,
        gateway_binding_store: G,
        stewardship_store: U,
        autonomy_store: U,
        workspace_root: PathBuf,
        session_tool_budget_limit: PersonalBudgetLimit,
    ) -> Self
    where
        S: SessionStorePort + Clone + 'static,
        E: RuntimeEventStorePort + Clone + 'static,
        T: TaskStorePort + Clone + 'static,
        TE: TaskEventStorePort + Clone + 'static,
        TC: ToolCallStorePort + Clone + 'static,
        AR: ApprovalRequestStorePort + Clone + 'static,
        BJ: BackgroundJobStorePort + Clone + 'static,
        N: MemoryStorePort + MemoryEvidenceStorePort + Clone + 'static,
        P: ContextProjectionStorePort + Clone + 'static,
        R: ToolRegistryPort + Clone + 'static,
        X: ToolExecutorPort + Clone + 'static,
        M: ChatModelPort + Clone + 'static,
        Y: PolicyEvaluatorPort + Clone + 'static,
        Z: BudgetLedgerPort + Clone + 'static,
        Q: SandboxProfileCatalogPort + Clone + 'static,
        K: ExtensionCatalogPort + Clone + 'static,
        H: ExperienceRecordStorePort + LearningIntentStorePort + Clone + Send + Sync + 'static,
        I: ProfileFactStorePort + Clone + 'static,
        J: SkillCandidateStorePort + Clone + 'static,
        L: SkillRegistryStorePort + Clone + 'static,
        G: GatewayBindingStorePort + ChannelStorePort + Clone + 'static,
        U: StewardshipStorePort + AutonomyStorePort + Clone + 'static,
    {
        let memory_handle = Arc::new(memory_store.clone());
        let learning_handle = Arc::new(experience_record_store.clone());
        let channel_handle = Arc::new(gateway_binding_store.clone());
        let stewardship_handle = Arc::new(stewardship_store.clone());
        let runtime_options = RuntimeOptions::default();
        let skill_attachment_policy_source = SkillAttachmentPolicySource::default();
        let runtime_architecture = RuntimeArchitecture::new(
            RuntimeDependencyHandles {
                sessions: Arc::new(session_store.clone()),
                runtime_events: Arc::new(runtime_event_store.clone()),
                tasks: Arc::new(task_store.clone()),
                task_events: Arc::new(task_event_store.clone()),
                tool_calls: Arc::new(tool_call_store.clone()),
                approvals: Arc::new(approval_request_store.clone()),
                background_jobs: Arc::new(background_job_store.clone()),
                memories: memory_handle.clone(),
                memory_evidence: memory_handle,
                context_projections: Arc::new(context_projection_store.clone()),
                tool_registry: Arc::new(tool_registry.clone()),
                tool_executor: Arc::new(tool_executor.clone()),
                prompt_guard: Arc::new(prompt_guard.clone()),
                tool_output_compactor: Arc::new(tool_output_compactor.clone()),
                chat_model: Arc::new(chat_model.clone()),
                policy: Arc::new(policy_evaluator.clone()),
                budget: Arc::new(budget_ledger.clone()),
                sandbox_profiles: Arc::new(sandbox_profile_catalog.clone()),
                extensions: Arc::new(extension_catalog.clone()),
                experiences: learning_handle.clone(),
                learning_intents: learning_handle,
                profiles: Arc::new(profile_fact_store.clone()),
                skill_candidates: Arc::new(skill_candidate_store.clone()),
                skill_registry: Arc::new(skill_registry_store.clone()),
                skill_package_state: skill_package_state_store.clone(),
                gateway_bindings: channel_handle.clone(),
                channels: channel_handle,
                stewardship: stewardship_handle,
                autonomy: Arc::new(autonomy_store.clone()),
            },
            runtime_options,
            skill_attachment_policy_source.clone(),
            workspace_root.clone(),
            session_tool_budget_limit.clone(),
        );
        Self {
            session_store,
            runtime_event_store,
            task_store,
            task_event_store,
            tool_call_store,
            approval_request_store,
            background_job_store,
            memory_store,
            context_projection_store,
            tool_registry,
            tool_executor,
            prompt_guard,
            tool_output_compactor,
            chat_model,
            policy_evaluator,
            budget_ledger,
            sandbox_profile_catalog,
            extension_catalog,
            experience_record_store,
            profile_fact_store,
            skill_candidate_store,
            skill_registry_store,
            skill_package_state_store,
            gateway_binding_store,
            stewardship_store,
            autonomy_store,
            session_tool_budget_limit,
            skill_attachment_policy_source,
            credential_pool: OptionalCredentialPool::default(),
            mcp_client: OptionalMcpClient::default(),
            mcp_operator_store: OptionalMcpOperatorStore::default(),
            mcp_operator_config_catalog: McpOperatorConfigCatalogInput::default(),
            executable_source_lifecycle_store: OptionalExecutableSourceLifecycleStore::default(),
            external_source_trust_policy_store: OptionalExternalSourceTrustPolicyStore::default(),
            hook_registry: OptionalHookRegistry::default(),
            hook_lifecycle_observer: OptionalHookLifecycleObserver::default(),
            remote_registry_catalog: OptionalRemoteRegistryCatalog::default(),
            remote_registry_evidence_store: OptionalRemoteRegistryEvidenceStore::default(),
            remote_registry_review_store: OptionalRemoteRegistryReviewStore::default(),
            provider_cost_estimator: OptionalProviderCostEstimator::default(),
            llm_compaction: LlmCompactionRuntimeConfig::default(),
            runtime_architecture,
        }
    }

    pub fn runtime_options_for_test(&self) -> RuntimeOptionsSnapshot {
        self.runtime_architecture.options().snapshot()
    }

    pub fn runtime_service_names_for_test(&self) -> Vec<&'static str> {
        self.runtime_architecture.service_names()
    }

    pub fn runtime_architecture_snapshot_for_test(&self) -> RuntimeArchitectureSnapshot {
        self.runtime_architecture.snapshot()
    }

    pub fn with_credential_pool(mut self, credential_pool: Arc<dyn CredentialPoolPort>) -> Self {
        self.credential_pool = OptionalCredentialPool(Some(credential_pool.clone()));
        self.runtime_architecture
            .update_options(|options| options.credential_pool = Some(credential_pool));
        self
    }

    pub fn with_mcp_client(mut self, mcp_client: Arc<dyn McpClientPort>) -> Self {
        self.mcp_client = OptionalMcpClient(Some(mcp_client.clone()));
        self.runtime_architecture
            .update_options(|options| options.mcp_client = Some(mcp_client));
        self
    }

    pub fn with_mcp_operator_store(mut self, store: Arc<dyn McpOperatorStorePort>) -> Self {
        self.mcp_operator_store = OptionalMcpOperatorStore(Some(store.clone()));
        self.runtime_architecture
            .update_options(|options| options.mcp_operator_store = Some(store));
        self
    }

    pub fn with_mcp_operator_config_catalog(
        mut self,
        catalog: McpOperatorConfigCatalogInput,
    ) -> Self {
        self.mcp_operator_config_catalog = catalog.clone();
        self.runtime_architecture
            .update_options(|options| options.mcp_operator_config_catalog = catalog);
        self
    }

    pub fn with_executable_source_lifecycle_store(
        mut self,
        store: Arc<dyn ExecutableSourceLifecycleStorePort>,
    ) -> Self {
        self.executable_source_lifecycle_store =
            OptionalExecutableSourceLifecycleStore(Some(store.clone()));
        self.runtime_architecture
            .update_options(|options| options.executable_source_lifecycle_store = Some(store));
        self
    }

    pub fn with_external_source_trust_policy_store(
        mut self,
        trust_policy_store: Arc<dyn ExternalSourceTrustPolicyStorePort>,
    ) -> Self {
        self.external_source_trust_policy_store =
            OptionalExternalSourceTrustPolicyStore(Some(trust_policy_store.clone()));
        self.runtime_architecture.update_options(|options| {
            options.external_source_trust_policy_store = Some(trust_policy_store)
        });
        self
    }

    pub fn with_hook_registry(mut self, hook_registry: Arc<dyn HookRegistryPort>) -> Self {
        self.hook_registry = OptionalHookRegistry(Some(hook_registry.clone()));
        self.runtime_architecture
            .update_options(|options| options.hook_registry = Some(hook_registry));
        self
    }

    pub fn with_hook_lifecycle_observer(
        mut self,
        observer: Arc<dyn HookLifecycleObserverPort>,
    ) -> Self {
        self.hook_lifecycle_observer = OptionalHookLifecycleObserver(Some(observer.clone()));
        self.runtime_architecture
            .update_options(|options| options.hook_lifecycle_observer = Some(observer));
        self
    }

    pub fn with_remote_registry_catalog(
        mut self,
        catalog: Arc<dyn RemoteRegistryCatalogPort>,
    ) -> Self {
        self.remote_registry_catalog = OptionalRemoteRegistryCatalog(Some(catalog.clone()));
        self.runtime_architecture
            .update_options(|options| options.remote_registry_catalog = Some(catalog));
        self
    }

    pub fn with_remote_registry_evidence_store(
        mut self,
        store: Arc<dyn RemoteRegistryEvidenceStorePort>,
    ) -> Self {
        self.remote_registry_evidence_store =
            OptionalRemoteRegistryEvidenceStore(Some(store.clone()));
        self.runtime_architecture
            .update_options(|options| options.remote_registry_evidence_store = Some(store));
        self
    }

    pub fn with_remote_registry_review_store(
        mut self,
        store: Arc<dyn RemoteRegistryReviewStorePort>,
    ) -> Self {
        self.remote_registry_review_store = OptionalRemoteRegistryReviewStore(Some(store.clone()));
        self.runtime_architecture
            .update_options(|options| options.remote_registry_review_store = Some(store));
        self
    }

    pub fn with_provider_cost_estimator(
        mut self,
        estimator: impl Fn(ProviderCostEstimateRequest) -> ProviderCostEstimate + Send + Sync + 'static,
    ) -> Self {
        let estimator = Arc::new(estimator);
        self.provider_cost_estimator = OptionalProviderCostEstimator(Some(estimator.clone()));
        self.runtime_architecture
            .update_options(|options| options.provider_cost_estimator = Some(estimator));
        self
    }

    pub fn with_llm_compaction_policy_for_test(mut self, policy: LlmCompactionPolicy) -> Self {
        self.llm_compaction.policy = policy.clone();
        self.runtime_architecture
            .update_options(|options| options.llm_compaction_policy = policy);
        self
    }

    pub(crate) fn disable_skill_package_for_test(&self, skill_name: impl Into<String>) {
        self.skill_attachment_policy_source
            .disable_for_test(skill_name);
    }

    #[allow(dead_code)]
    pub(crate) fn tool_registry_ref(&self) -> &R {
        &self.tool_registry
    }

    pub(crate) fn task_store_ref(&self) -> &T {
        &self.task_store
    }

    pub(crate) fn runtime_architecture_ref(&self) -> &RuntimeArchitecture {
        &self.runtime_architecture
    }

    #[allow(dead_code)]
    pub(crate) fn remote_registry_review_store_ref(
        &self,
    ) -> Option<&dyn RemoteRegistryReviewStorePort> {
        self.remote_registry_review_store.0.as_deref()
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
    pub async fn list_registered_tools(
        &self,
        query: ToolSpecQuery,
    ) -> Result<Vec<zen_agent_domain::ToolSpec>> {
        self.runtime_architecture.list_registered_tools(query).await
    }

    pub async fn list_visible_tools_for_model(&self) -> Result<Vec<zen_agent_domain::ToolSpec>> {
        self.runtime_architecture
            .list_visible_tools_for_model()
            .await
    }

    pub async fn inspect_tool_diagnostics(&self) -> Result<ToolDiagnosticsSnapshot> {
        self.runtime_architecture.inspect_tool_diagnostics().await
    }

    pub async fn read_mcp_resource_for_test(
        &self,
        request: ReadMcpResourceRequest,
    ) -> Result<McpResourceReadSnapshot> {
        self.runtime_architecture
            .read_mcp_resource_for_test(request)
            .await
    }

    async fn resolve_visible_tools_for_prompt_mode(
        &self,
        prompt_mode: PromptExecutionMode,
    ) -> Result<VisibleToolResolution> {
        self.runtime_architecture
            .resolve_visible_tools_for_prompt_mode(prompt_mode)
            .await
    }

    pub async fn list_tool_registry_conflicts(
        &self,
    ) -> Result<Vec<zen_agent_ports::ToolRegistryConflict>> {
        self.runtime_architecture
            .list_tool_registry_conflicts()
            .await
    }

    fn prompt_pressure_input(&self, events: &[RuntimeEventRecord]) -> PromptPressureInput {
        let metadata = self.chat_model.capability_metadata();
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
    ) -> Result<()> {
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

    pub async fn start_session(&self) -> Result<SessionRuntimeSnapshot> {
        self.runtime_architecture.start_session().await
    }

    async fn create_session_record(&self) -> Result<SessionRecord> {
        self.runtime_architecture.create_session_record().await
    }

    pub async fn get_session(&self, session_id: String) -> Result<Option<SessionRuntimeSnapshot>> {
        self.runtime_architecture.get_session(session_id).await
    }

    pub async fn get_readiness(&self, request: ReadinessRequest) -> Result<ReadinessSnapshot> {
        self.runtime_architecture.get_readiness(request).await
    }

    async fn observe_hook_lifecycle_best_effort(&self, event: HookLifecycleEvent) {
        if let Some(observer) = self.hook_lifecycle_observer.0.as_ref() {
            let _ = observer
                .observe_lifecycle_event(HookLifecycleObservationRequest {
                    lifecycle_event: event,
                    dry_run_mode: HookDryRunMode::InspectOnly,
                })
                .await;
        }
    }

    pub async fn create_stewardship_goal(
        &self,
        request: CreateStewardshipGoalRequest,
    ) -> Result<StewardshipGoalSnapshot> {
        self.runtime_architecture
            .create_stewardship_goal(request)
            .await
    }

    pub async fn list_stewardship_goals(
        &self,
        state: Option<String>,
        limit: usize,
    ) -> Result<Vec<StewardshipGoalSnapshot>> {
        self.runtime_architecture
            .list_stewardship_goals(state, limit)
            .await
    }

    pub async fn get_stewardship_goal(
        &self,
        goal_id: &str,
    ) -> Result<Option<StewardshipGoalSnapshot>> {
        self.runtime_architecture
            .get_stewardship_goal(goal_id)
            .await
    }

    pub async fn close_stewardship_goal(
        &self,
        goal_id: &str,
        reason: String,
    ) -> Result<Option<StewardshipGoalSnapshot>> {
        self.runtime_architecture
            .close_stewardship_goal(goal_id, reason)
            .await
    }

    pub async fn create_follow_up(
        &self,
        request: CreateFollowUpRequest,
    ) -> Result<FollowUpTaskSnapshot> {
        self.runtime_architecture.create_follow_up(request).await
    }

    pub async fn create_schedule_intent(
        &self,
        request: CreateScheduleIntentRequest,
    ) -> Result<ScheduleIntentSnapshot> {
        self.runtime_architecture
            .create_schedule_intent(request)
            .await
    }

    pub async fn list_schedule_intents(
        &self,
        workspace_id: &str,
        state: Option<String>,
        limit: usize,
    ) -> Result<Vec<ScheduleIntentSnapshot>> {
        self.runtime_architecture
            .list_schedule_intents(workspace_id, state, limit)
            .await
    }

    pub async fn get_schedule_intent(
        &self,
        schedule_intent_id: &str,
    ) -> Result<Option<ScheduleIntentSnapshot>> {
        self.runtime_architecture
            .get_schedule_intent(schedule_intent_id)
            .await
    }

    pub async fn preview_schedule(
        &self,
        request: PreviewScheduleRequest,
    ) -> Result<Option<ScheduleRunPreviewSnapshot>> {
        self.runtime_architecture.preview_schedule(request).await
    }

    pub async fn list_upcoming_schedules(
        &self,
        request: ListUpcomingSchedulesRequest,
    ) -> Result<Vec<ScheduleRunPreviewSnapshot>> {
        self.runtime_architecture
            .list_upcoming_schedules(request)
            .await
    }

    pub async fn cancel_schedule_intent(
        &self,
        schedule_intent_id: &str,
        reason: String,
    ) -> Result<Option<ScheduleIntentSnapshot>> {
        self.runtime_architecture
            .cancel_schedule_intent(schedule_intent_id, reason)
            .await
    }

    pub async fn approve_schedule_intent(
        &self,
        schedule_intent_id: &str,
        note: String,
    ) -> Result<Option<ScheduleIntentSnapshot>> {
        self.runtime_architecture
            .approve_schedule_intent(schedule_intent_id, note)
            .await
    }

    pub async fn reject_schedule_intent(
        &self,
        request: RejectScheduleIntentRequest,
    ) -> Result<Option<ScheduleIntentSnapshot>> {
        self.runtime_architecture
            .reject_schedule_intent(request)
            .await
    }

    pub async fn activate_schedule_intent(
        &self,
        request: ActivateScheduleIntentRequest,
    ) -> Result<ActivateScheduleIntentResult> {
        self.runtime_architecture
            .activate_schedule_intent(request)
            .await
    }

    pub async fn set_workspace_autonomy_level(
        &self,
        workspace_id: &str,
        level: &str,
    ) -> Result<AutonomyLevelSnapshot> {
        self.runtime_architecture
            .set_workspace_autonomy_level(workspace_id, level)
            .await
    }

    pub async fn get_workspace_autonomy_level(
        &self,
        workspace_id: &str,
    ) -> Result<AutonomyLevelSnapshot> {
        self.runtime_architecture
            .get_workspace_autonomy_level(workspace_id)
            .await
    }

    pub async fn grant_delegation_scope(
        &self,
        request: GrantDelegationScopeRequest,
    ) -> Result<DelegationScopeSnapshot> {
        self.runtime_architecture
            .grant_delegation_scope(request)
            .await
    }

    pub async fn revoke_delegation_scope(
        &self,
        scope_id: &str,
        reason: String,
    ) -> Result<Option<DelegationScopeSnapshot>> {
        self.runtime_architecture
            .revoke_delegation_scope(scope_id, reason)
            .await
    }

    pub async fn list_delegation_scopes(
        &self,
        workspace_id: &str,
        state: Option<String>,
        limit: usize,
    ) -> Result<Vec<DelegationScopeSnapshot>> {
        self.runtime_architecture
            .list_delegation_scopes(workspace_id, state, limit)
            .await
    }

    pub async fn decide_autonomy(
        &self,
        request: AutonomyDecisionRequest,
    ) -> Result<AutonomyDecisionSnapshot> {
        self.runtime_architecture.decide_autonomy(request).await
    }

    pub async fn list_autonomy_audit_events(
        &self,
        workspace_id: &str,
        limit: usize,
    ) -> Result<Vec<AutonomyAuditEventSnapshot>> {
        self.runtime_architecture
            .list_autonomy_audit_events(workspace_id, limit)
            .await
    }

    pub async fn list_follow_ups_for_goal(
        &self,
        goal_id: &str,
        limit: usize,
    ) -> Result<Vec<FollowUpTaskSnapshot>> {
        self.runtime_architecture
            .list_follow_ups_for_goal(goal_id, limit)
            .await
    }

    pub async fn get_follow_up(
        &self,
        follow_up_task_id: &str,
    ) -> Result<Option<FollowUpTaskSnapshot>> {
        self.runtime_architecture
            .get_follow_up(follow_up_task_id)
            .await
    }

    pub async fn cancel_follow_up(
        &self,
        follow_up_task_id: &str,
        reason: String,
    ) -> Result<FollowUpTaskSnapshot> {
        self.runtime_architecture
            .cancel_follow_up(follow_up_task_id, reason)
            .await
    }

    pub async fn explain_follow_up(&self, follow_up_task_id: &str) -> Result<String> {
        self.runtime_architecture
            .explain_follow_up(follow_up_task_id)
            .await
    }

    pub async fn create_watch_trigger(
        &self,
        request: CreateWatchTriggerRequest,
    ) -> Result<WatchTriggerSnapshot> {
        self.runtime_architecture
            .create_watch_trigger(request)
            .await
    }

    pub async fn list_watch_triggers_for_goal(
        &self,
        goal_id: &str,
        limit: usize,
    ) -> Result<Vec<WatchTriggerSnapshot>> {
        self.runtime_architecture
            .list_watch_triggers_for_goal(goal_id, limit)
            .await
    }

    pub async fn get_watch_trigger(
        &self,
        watch_trigger_id: &str,
    ) -> Result<Option<WatchTriggerSnapshot>> {
        self.runtime_architecture
            .get_watch_trigger(watch_trigger_id)
            .await
    }

    pub async fn pause_recurring_trigger(
        &self,
        request: PauseRecurringTriggerRequest,
    ) -> Result<Option<WatchTriggerSnapshot>> {
        self.runtime_architecture
            .pause_recurring_trigger(request)
            .await
    }

    pub async fn resume_recurring_trigger(
        &self,
        request: ResumeRecurringTriggerRequest,
    ) -> Result<Option<WatchTriggerSnapshot>> {
        self.runtime_architecture
            .resume_recurring_trigger(request)
            .await
    }

    pub async fn cancel_recurring_trigger(
        &self,
        request: CancelRecurringTriggerRequest,
    ) -> Result<Option<WatchTriggerSnapshot>> {
        self.runtime_architecture
            .cancel_recurring_trigger(request)
            .await
    }

    pub async fn evaluate_follow_up_triggers(
        &self,
        now: OffsetDateTime,
        limit: usize,
    ) -> Result<FollowUpSchedulerTickResult> {
        self.runtime_architecture
            .evaluate_follow_up_triggers(now, limit)
            .await
    }

    pub async fn execute_scheduled_automation_runs(
        &self,
        request: ExecuteScheduledAutomationRunsRequest,
    ) -> Result<ScheduledAutomationTickResult> {
        self.runtime_architecture
            .execute_scheduled_automation_runs(self, request)
            .await
    }

    pub async fn list_scheduled_automation_runs_for_goal(
        &self,
        goal_id: String,
        limit: usize,
    ) -> Result<Vec<ScheduledAutomationRunSnapshot>> {
        let goal_id = StewardshipGoalId(Uuid::parse_str(&goal_id)?);
        self.stewardship_store
            .list_scheduled_automation_runs_for_goal(&goal_id, limit.clamp(1, 100))
            .await?
            .into_iter()
            .map(build_scheduled_automation_run_snapshot)
            .collect()
    }

    #[allow(dead_code, clippy::too_many_arguments)]
    pub(crate) fn build_scheduled_automation_run(
        &self,
        goal: &StewardshipGoal,
        follow_up: &FollowUpTask,
        trigger: &WatchTrigger,
        schedule_intent: Option<&ScheduleIntent>,
        kind: ScheduledAutomationRunKind,
        state: ScheduledAutomationRunState,
        dedupe_key: &str,
        autonomy_decision_kind: &str,
        approval_request_id: Option<String>,
        delivery_attempt_id: Option<String>,
        tool_call_id: Option<String>,
        draft_task_id: Option<String>,
        audit_event_id: Option<String>,
        blocked_reason: String,
        degraded_reason: String,
        now: OffsetDateTime,
    ) -> ScheduledAutomationRun {
        crate::stewardship::workflow::schedules::build_scheduled_automation_run(
            goal,
            follow_up,
            trigger,
            schedule_intent,
            kind,
            state,
            dedupe_key,
            autonomy_decision_kind,
            approval_request_id,
            delivery_attempt_id,
            tool_call_id,
            draft_task_id,
            audit_event_id,
            blocked_reason,
            degraded_reason,
            now,
        )
    }

    async fn fire_channel_message_watch_triggers(
        &self,
        channel_adapter_id: &str,
        external_thread_id: &str,
        external_message_id: &str,
        now: OffsetDateTime,
    ) -> Result<NonTimeTriggerFireResult> {
        self.runtime_architecture
            .fire_channel_message_watch_triggers(
                channel_adapter_id,
                external_thread_id,
                external_message_id,
                now,
            )
            .await
    }

    async fn fire_task_outcome_watch_triggers(
        &self,
        task_id: &TaskId,
        task_state: &TaskLifecycleState,
        now: OffsetDateTime,
    ) -> Result<NonTimeTriggerFireResult> {
        self.runtime_architecture
            .fire_task_outcome_watch_triggers(task_id, task_state, now)
            .await
    }

    pub async fn manual_resume_follow_up(
        &self,
        follow_up_task_id: &str,
        reason: String,
    ) -> Result<FollowUpTaskSnapshot> {
        self.runtime_architecture
            .manual_resume_follow_up(follow_up_task_id, reason)
            .await
    }

    pub async fn draft_resume_follow_up(
        &self,
        request: DraftFollowUpResumeRequest,
    ) -> Result<DraftFollowUpResumeSnapshot> {
        self.runtime_architecture
            .draft_resume_follow_up(self, request)
            .await
    }

    async fn execute_draft_resume_handoff(
        &self,
        follow_up: FollowUpTask,
        goal: StewardshipGoal,
        request: DraftFollowUpResumeRequest,
    ) -> Result<DraftFollowUpResumeSnapshot> {
        let Some(session) = self
            .session_store
            .get_session(&follow_up.session_id)
            .await?
        else {
            return Err(anyhow!("source session not found"));
        };
        if session.lifecycle_state == SessionLifecycleState::Interrupted {
            return Err(anyhow!("session interrupted"));
        }

        let channel_evidence = self
            .latest_session_channel_evidence(&follow_up.session_id)
            .await?;
        let trigger = self
            .latest_follow_up_trigger_evidence(&follow_up)
            .await?
            .unwrap_or_else(|| FollowUpTriggerEvidence {
                trigger_kind: "READY".to_owned(),
                trigger_evidence: follow_up.ready_reason.clone(),
            });
        let matching_scope = self
            .find_matching_draft_delegation(
                &session.workspace_id,
                &follow_up.goal_id,
                channel_evidence
                    .as_ref()
                    .map(|value| value.adapter_id.as_str()),
            )
            .await?;
        let decision = self
            .decide_autonomy(AutonomyDecisionRequest {
                workspace_id: session.workspace_id.clone(),
                goal_id: Some(goal.goal_id.0.to_string()),
                session_id: Some(session.session_id.0.to_string()),
                action_kind: "DRAFT_RESPONSE".to_owned(),
                channel_adapter_id: channel_evidence
                    .as_ref()
                    .map(|value| value.adapter_id.clone()),
                tool_name: None,
                reason: request.operator_reason.clone(),
            })
            .await?;

        match decision.decision_kind.as_str() {
            "DRAFT_ONLY" | "ALLOWED" => {
                let prompt_text = build_draft_resume_prompt(
                    &goal,
                    &follow_up,
                    &trigger,
                    channel_evidence.as_ref(),
                );
                let guard_verdict = self
                    .prompt_guard
                    .evaluate_prompt(PromptGuardRequest {
                        workspace_id: session.workspace_id.clone(),
                        session_id: Some(session.session_id.0.to_string()),
                        task_id: None,
                        source_kind: PromptGuardSourceKind::ScheduledAutomationPrompt,
                        source_text: prompt_text.clone(),
                    })
                    .await?;
                if guard_verdict.outcome != PromptGuardVerdictOutcome::Allow {
                    let blocked_reason = match guard_verdict.outcome {
                        PromptGuardVerdictOutcome::Review => {
                            format!("prompt guard review required: {}", guard_verdict.detail)
                        }
                        PromptGuardVerdictOutcome::Block => {
                            format!("prompt guard blocked: {}", guard_verdict.detail)
                        }
                        PromptGuardVerdictOutcome::Allow => unreachable!(),
                    };
                    self.record_draft_resume_decision_event(
                        &follow_up,
                        &goal,
                        &trigger,
                        RuntimeEventKind::DraftFollowUpResumeBlocked,
                        serde_json::to_string(
                            &PromptExecutionWorkflow::draft_follow_up_resume_blocked_payload(
                                follow_up.follow_up_task_id.0.to_string(),
                                goal.goal_id.0.to_string(),
                                follow_up.session_id.0.to_string(),
                                decision.decision_kind.clone(),
                                blocked_reason.clone(),
                                trigger.trigger_evidence.clone(),
                            ),
                        )?,
                    )
                    .await?;
                    return Ok(DraftFollowUpResumeSnapshot {
                        follow_up_task_id: follow_up.follow_up_task_id.0.to_string(),
                        goal_id: goal.goal_id.0.to_string(),
                        source_session_id: follow_up.session_id.0.to_string(),
                        draft_task_id: String::new(),
                        status: "BLOCKED".to_owned(),
                        autonomy_decision_kind: decision.decision_kind,
                        blocked_reason,
                        delegation_scope_id: matching_scope
                            .as_ref()
                            .map(|scope| scope.delegation_scope_id.0.to_string())
                            .unwrap_or_default(),
                        channel_adapter_id: channel_evidence
                            .as_ref()
                            .map(|value| value.adapter_id.clone())
                            .unwrap_or_default(),
                        external_thread_id: channel_evidence
                            .as_ref()
                            .map(|value| value.external_thread_id.clone())
                            .unwrap_or_default(),
                        source_channel_message_id: channel_evidence
                            .as_ref()
                            .map(|value| value.external_message_id.clone())
                            .unwrap_or_default(),
                        trigger_evidence: trigger.trigger_evidence,
                    });
                }
                let result = self
                    .submit_prompt_for_session(
                        session,
                        prompt_text,
                        SkillAttachmentResolution::default(),
                        None,
                        None,
                        PromptExecutionMode::DraftOnlyNoTools,
                    )
                    .await?;

                let session_events = self
                    .runtime_event_store
                    .list_session_events(&follow_up.session_id)
                    .await?;
                let mut next_sequence_no = session_events
                    .last()
                    .map(|event| event.sequence_no + 1)
                    .unwrap_or(1);
                self.append_runtime_event(
                    &follow_up.session_id,
                    &mut next_sequence_no,
                    RuntimeEventKind::DraftFollowUpResumeCreated,
                    serde_json::to_string(
                        &PromptExecutionWorkflow::draft_follow_up_resume_created_payload(
                            follow_up.follow_up_task_id.0.to_string(),
                            goal.goal_id.0.to_string(),
                            follow_up.session_id.0.to_string(),
                            result.task_id.clone(),
                            trigger.trigger_kind.clone(),
                            trigger.trigger_evidence.clone(),
                            decision.decision_kind.clone(),
                            matching_scope
                                .as_ref()
                                .map(|scope| scope.delegation_scope_id.0.to_string()),
                            channel_evidence
                                .as_ref()
                                .map(|value| value.adapter_id.clone()),
                            channel_evidence
                                .as_ref()
                                .map(|value| value.external_thread_id.clone()),
                            channel_evidence
                                .as_ref()
                                .map(|value| value.external_message_id.clone()),
                        ),
                    )?,
                )
                .await?;
                self.record_goal_memory_link_idempotent(
                    follow_up.goal_id.clone(),
                    GoalMemoryLinkKind::FollowUpTask,
                    follow_up.follow_up_task_id.0,
                    format!(
                        "Follow-up task {} produced draft task {}",
                        follow_up.follow_up_task_id.0, result.task_id
                    ),
                    format!("FOLLOW_UP_TASK:{}", follow_up.follow_up_task_id.0),
                    90,
                )
                .await?;
                let draft_task_id = Uuid::parse_str(&result.task_id)?;
                self.record_goal_memory_link_idempotent(
                    follow_up.goal_id.clone(),
                    GoalMemoryLinkKind::Task,
                    draft_task_id,
                    format!(
                        "Draft task {} created from follow-up {}",
                        result.task_id, follow_up.follow_up_task_id.0
                    ),
                    format!("TASK:{draft_task_id}"),
                    90,
                )
                .await?;

                Ok(DraftFollowUpResumeSnapshot {
                    follow_up_task_id: follow_up.follow_up_task_id.0.to_string(),
                    goal_id: goal.goal_id.0.to_string(),
                    source_session_id: follow_up.session_id.0.to_string(),
                    draft_task_id: result.task_id,
                    status: "DRAFT_CREATED".to_owned(),
                    autonomy_decision_kind: decision.decision_kind,
                    blocked_reason: String::new(),
                    delegation_scope_id: matching_scope
                        .map(|scope| scope.delegation_scope_id.0.to_string())
                        .unwrap_or_default(),
                    channel_adapter_id: channel_evidence
                        .as_ref()
                        .map(|value| value.adapter_id.clone())
                        .unwrap_or_default(),
                    external_thread_id: channel_evidence
                        .as_ref()
                        .map(|value| value.external_thread_id.clone())
                        .unwrap_or_default(),
                    source_channel_message_id: channel_evidence
                        .as_ref()
                        .map(|value| value.external_message_id.clone())
                        .unwrap_or_default(),
                    trigger_evidence: trigger.trigger_evidence,
                })
            }
            "REQUIRES_APPROVAL" => {
                self.record_draft_resume_decision_event(
                    &follow_up,
                    &goal,
                    &trigger,
                    RuntimeEventKind::DraftFollowUpResumeApprovalEscalated,
                    serde_json::to_string(
                        &PromptExecutionWorkflow::draft_follow_up_resume_approval_escalated_payload(
                            follow_up.follow_up_task_id.0.to_string(),
                            goal.goal_id.0.to_string(),
                            follow_up.session_id.0.to_string(),
                            decision.decision_kind.clone(),
                            decision.reason.clone(),
                            trigger.trigger_evidence.clone(),
                        ),
                    )?,
                )
                .await?;
                Ok(DraftFollowUpResumeSnapshot {
                    follow_up_task_id: follow_up.follow_up_task_id.0.to_string(),
                    goal_id: goal.goal_id.0.to_string(),
                    source_session_id: follow_up.session_id.0.to_string(),
                    draft_task_id: String::new(),
                    status: "REQUIRES_APPROVAL".to_owned(),
                    autonomy_decision_kind: decision.decision_kind,
                    blocked_reason: decision.reason,
                    delegation_scope_id: matching_scope
                        .map(|scope| scope.delegation_scope_id.0.to_string())
                        .unwrap_or_default(),
                    channel_adapter_id: channel_evidence
                        .as_ref()
                        .map(|value| value.adapter_id.clone())
                        .unwrap_or_default(),
                    external_thread_id: channel_evidence
                        .as_ref()
                        .map(|value| value.external_thread_id.clone())
                        .unwrap_or_default(),
                    source_channel_message_id: channel_evidence
                        .as_ref()
                        .map(|value| value.external_message_id.clone())
                        .unwrap_or_default(),
                    trigger_evidence: trigger.trigger_evidence,
                })
            }
            _ => {
                self.record_draft_resume_decision_event(
                    &follow_up,
                    &goal,
                    &trigger,
                    RuntimeEventKind::DraftFollowUpResumeBlocked,
                    serde_json::to_string(
                        &PromptExecutionWorkflow::draft_follow_up_resume_blocked_payload(
                            follow_up.follow_up_task_id.0.to_string(),
                            goal.goal_id.0.to_string(),
                            follow_up.session_id.0.to_string(),
                            decision.decision_kind.clone(),
                            decision.reason.clone(),
                            trigger.trigger_evidence.clone(),
                        ),
                    )?,
                )
                .await?;
                Ok(DraftFollowUpResumeSnapshot {
                    follow_up_task_id: follow_up.follow_up_task_id.0.to_string(),
                    goal_id: goal.goal_id.0.to_string(),
                    source_session_id: follow_up.session_id.0.to_string(),
                    draft_task_id: String::new(),
                    status: "BLOCKED".to_owned(),
                    autonomy_decision_kind: decision.decision_kind,
                    blocked_reason: decision.reason,
                    delegation_scope_id: matching_scope
                        .map(|scope| scope.delegation_scope_id.0.to_string())
                        .unwrap_or_default(),
                    channel_adapter_id: channel_evidence
                        .as_ref()
                        .map(|value| value.adapter_id.clone())
                        .unwrap_or_default(),
                    external_thread_id: channel_evidence
                        .as_ref()
                        .map(|value| value.external_thread_id.clone())
                        .unwrap_or_default(),
                    source_channel_message_id: channel_evidence
                        .as_ref()
                        .map(|value| value.external_message_id.clone())
                        .unwrap_or_default(),
                    trigger_evidence: trigger.trigger_evidence,
                })
            }
        }
    }

    pub async fn list_ready_follow_ups(&self, limit: usize) -> Result<Vec<FollowUpTaskSnapshot>> {
        self.runtime_architecture.list_ready_follow_ups(limit).await
    }

    async fn latest_follow_up_trigger_evidence(
        &self,
        follow_up: &FollowUpTask,
    ) -> Result<Option<FollowUpTriggerEvidence>> {
        let triggers = self
            .stewardship_store
            .list_watch_triggers_for_goal(&follow_up.goal_id, 100)
            .await?;
        Ok(triggers
            .into_iter()
            .filter(|trigger| trigger.follow_up_task_id == follow_up.follow_up_task_id)
            .max_by_key(|trigger| trigger.updated_at)
            .map(|trigger| FollowUpTriggerEvidence {
                trigger_kind: trigger.kind.as_str().to_owned(),
                trigger_evidence: if !trigger.fire_reason.is_empty() {
                    trigger.fire_reason
                } else {
                    follow_up.ready_reason.clone()
                },
            }))
    }

    async fn latest_session_channel_evidence(
        &self,
        session_id: &SessionId,
    ) -> Result<Option<ChannelPromptEvidenceSnapshot>> {
        let events = self
            .runtime_event_store
            .list_session_events(session_id)
            .await?;
        Ok(latest_channel_prompt_evidence(&events, None))
    }

    async fn find_matching_draft_delegation(
        &self,
        workspace_id: &str,
        goal_id: &StewardshipGoalId,
        channel_adapter_id: Option<&str>,
    ) -> Result<Option<DelegationScope>> {
        let now = OffsetDateTime::now_utc();
        let level = self
            .autonomy_store
            .get_workspace_autonomy_level(workspace_id)
            .await?;
        if level != AutonomyLevel::ScopedAutoAction {
            return Ok(None);
        }
        let scopes = self
            .autonomy_store
            .list_active_delegations_for_goal(goal_id, now)
            .await?;
        Ok(scopes.into_iter().find(|scope| {
            scope.covers_action(
                &AutonomyActionKind::DraftResponse,
                channel_adapter_id,
                None,
                now,
            )
        }))
    }

    async fn record_draft_resume_decision_event(
        &self,
        follow_up: &FollowUpTask,
        goal: &StewardshipGoal,
        trigger: &FollowUpTriggerEvidence,
        event_kind: RuntimeEventKind,
        payload_json: String,
    ) -> Result<()> {
        let events = self
            .runtime_event_store
            .list_session_events(&follow_up.session_id)
            .await?;
        let mut next_sequence_no = events
            .last()
            .map(|event| event.sequence_no + 1)
            .unwrap_or(1);
        let _ = goal;
        self.append_runtime_event(
            &follow_up.session_id,
            &mut next_sequence_no,
            event_kind,
            payload_json,
        )
        .await?;
        let _ = trigger;
        Ok(())
    }

    pub async fn link_task_to_goal_memory(
        &self,
        goal_id: &str,
        task_id: &str,
        source_description: String,
    ) -> Result<GoalMemoryLinkSnapshot> {
        let goal_id = self.require_stewardship_goal(goal_id).await?;
        let task_id = TaskId(Uuid::parse_str(task_id)?);
        if self
            .runtime_architecture
            .get_task(task_id.0.to_string())
            .await?
            .is_none()
        {
            return Err(anyhow!("task not found"));
        }
        self.record_goal_memory_link_idempotent(
            goal_id,
            GoalMemoryLinkKind::Task,
            task_id.0,
            source_description,
            format!("TASK:{}", task_id.0),
            100,
        )
        .await
    }

    pub async fn link_experience_to_goal_memory(
        &self,
        goal_id: &str,
        experience_id: &str,
        source_description: String,
    ) -> Result<GoalMemoryLinkSnapshot> {
        let goal_id = self.require_stewardship_goal(goal_id).await?;
        let experience_id = ExperienceRecordId(Uuid::parse_str(experience_id)?);
        if self
            .experience_record_store
            .get_experience_record(&experience_id)
            .await?
            .is_none()
        {
            return Err(anyhow!("experience record not found"));
        }
        self.record_goal_memory_link_idempotent(
            goal_id,
            GoalMemoryLinkKind::ExperienceRecord,
            experience_id.0,
            source_description,
            format!("EXPERIENCE_RECORD:{}", experience_id.0),
            100,
        )
        .await
    }

    pub async fn link_memory_evidence_chunk_to_goal_memory(
        &self,
        goal_id: &str,
        chunk_id: &str,
    ) -> Result<GoalMemoryLinkSnapshot> {
        let goal_id_value = StewardshipGoalId(Uuid::parse_str(goal_id)?);
        let Some(goal) = self.stewardship_store.get_goal(&goal_id_value).await? else {
            return Err(anyhow!("stewardship goal not found"));
        };
        let chunk_id_value = MemoryEvidenceChunkId(chunk_id.to_owned());
        let Some(chunk) = self
            .memory_store
            .get_memory_evidence_chunk(&chunk_id_value)
            .await?
        else {
            return Err(anyhow!("memory evidence chunk not found"));
        };
        if chunk.workspace_id != goal.workspace_id {
            return Err(anyhow!("memory evidence chunk workspace mismatch"));
        }
        if !chunk.is_prompt_eligible() {
            return Err(anyhow!(
                "memory evidence chunk is not admitted and accepted"
            ));
        }
        if chunk
            .provenance
            .source_goal_id
            .as_deref()
            .is_some_and(|source_goal_id| source_goal_id != goal_id)
        {
            return Err(anyhow!("memory evidence chunk goal mismatch"));
        }
        self.record_goal_memory_link_idempotent_source_string(
            goal_id_value,
            GoalMemoryLinkKind::MemoryEvidenceChunk,
            chunk.chunk_id.0.clone(),
            format!("Memory evidence chunk {}", chunk.chunk_id.0),
            format!("MEMORY_EVIDENCE_CHUNK:{}", chunk.chunk_id.0),
            chunk.score,
        )
        .await
    }

    pub async fn link_profile_fact_to_goal_memory(
        &self,
        goal_id: &str,
        profile_fact_id: &str,
        source_description: String,
    ) -> Result<GoalMemoryLinkSnapshot> {
        let goal_id = self.require_stewardship_goal(goal_id).await?;
        let profile_fact_id = ProfileFactId(Uuid::parse_str(profile_fact_id)?);
        if self
            .profile_fact_store
            .get_profile_fact(&profile_fact_id)
            .await?
            .is_none()
        {
            return Err(anyhow!("profile fact not found"));
        }
        self.record_goal_memory_link_idempotent(
            goal_id,
            GoalMemoryLinkKind::ProfileFact,
            profile_fact_id.0,
            source_description,
            format!("PROFILE_FACT:{}", profile_fact_id.0),
            100,
        )
        .await
    }

    pub async fn link_skill_version_to_goal_memory(
        &self,
        goal_id: &str,
        skill_version_id: &str,
        source_description: String,
    ) -> Result<GoalMemoryLinkSnapshot> {
        let goal_id = self.require_stewardship_goal(goal_id).await?;
        let skill_version_id = SkillVersionId(Uuid::parse_str(skill_version_id)?);
        if self
            .skill_registry_store
            .get_skill_version(&skill_version_id)
            .await?
            .is_none()
        {
            return Err(anyhow!("skill version not found"));
        }
        self.record_goal_memory_link_idempotent(
            goal_id,
            GoalMemoryLinkKind::SkillVersion,
            skill_version_id.0,
            source_description,
            format!("SKILL_VERSION:{}", skill_version_id.0),
            100,
        )
        .await
    }

    pub async fn list_goal_memory_links(
        &self,
        goal_id: &str,
        limit: usize,
    ) -> Result<Vec<GoalMemoryLinkSnapshot>> {
        let goal_id = StewardshipGoalId(Uuid::parse_str(goal_id)?);
        let links = self
            .stewardship_store
            .list_goal_memory_links(&goal_id, limit)
            .await?;
        links
            .into_iter()
            .map(build_goal_memory_link_snapshot)
            .collect()
    }

    async fn require_stewardship_goal(&self, goal_id: &str) -> Result<StewardshipGoalId> {
        let goal_id = StewardshipGoalId(Uuid::parse_str(goal_id)?);
        if self.stewardship_store.get_goal(&goal_id).await?.is_none() {
            return Err(anyhow!("stewardship goal not found"));
        }
        Ok(goal_id)
    }

    async fn active_goal_for_session(
        &self,
        session_id: &SessionId,
    ) -> Result<Option<StewardshipGoal>> {
        let goals = self
            .stewardship_store
            .list_goals(Some("ACTIVE"), 100)
            .await?;
        for goal in goals {
            let follow_ups = self
                .stewardship_store
                .list_follow_ups_for_goal(&goal.goal_id, 100)
                .await?;
            if follow_ups
                .iter()
                .any(|follow_up| &follow_up.session_id == session_id)
            {
                return Ok(Some(goal));
            }
        }
        Ok(None)
    }

    async fn record_goal_memory_link_idempotent(
        &self,
        goal_id: StewardshipGoalId,
        kind: GoalMemoryLinkKind,
        source_id: Uuid,
        source_description: String,
        dedupe_key: String,
        confidence: u8,
    ) -> Result<GoalMemoryLinkSnapshot> {
        self.record_goal_memory_link_idempotent_source_string(
            goal_id,
            kind,
            source_id.to_string(),
            source_description,
            dedupe_key,
            confidence,
        )
        .await
    }

    async fn record_goal_memory_link_idempotent_source_string(
        &self,
        goal_id: StewardshipGoalId,
        kind: GoalMemoryLinkKind,
        source_id: String,
        source_description: String,
        dedupe_key: String,
        confidence: u8,
    ) -> Result<GoalMemoryLinkSnapshot> {
        let link = GoalMemoryLink::new(
            Uuid::new_v4(),
            goal_id,
            kind,
            source_id,
            source_description,
            dedupe_key,
            confidence,
            OffsetDateTime::now_utc(),
        );
        link.validate()?;
        build_goal_memory_link_snapshot(self.stewardship_store.record_goal_memory_link(link).await?)
    }

    pub async fn submit_prompt(
        &self,
        session_id: String,
        prompt_text: String,
    ) -> Result<SubmitPromptResult> {
        self.runtime_architecture
            .submit_prompt(self, session_id, prompt_text)
            .await
    }

    pub async fn submit_prompt_with_skills(
        &self,
        session_id: String,
        prompt_text: String,
        skill_names: Vec<String>,
    ) -> Result<SubmitPromptResult> {
        self.runtime_architecture
            .submit_prompt_with_skills(self, session_id, prompt_text, skill_names)
            .await
    }

    pub async fn list_extensions(&self) -> Result<ExtensionsCatalogSnapshot> {
        self.runtime_architecture.list_extensions().await
    }

    pub async fn submit_gateway_prompt(
        &self,
        gateway_name: String,
        external_thread_id: String,
        prompt_text: String,
        skill_names: Vec<String>,
    ) -> Result<GatewaySubmitPromptResult> {
        let Some(_gateway) = self.extension_catalog.get_gateway(&gateway_name).await? else {
            return Err(anyhow!("gateway not found"));
        };

        let existing_binding = self
            .gateway_binding_store
            .get_binding(&gateway_name, &external_thread_id)
            .await?;
        let (session, created_session, binding_state) = if let Some(binding) = existing_binding {
            let session_id = SessionId(Uuid::parse_str(&binding.session_id)?);
            let Some(session) = self
                .runtime_architecture
                .get_session_record(&session_id)
                .await?
            else {
                return Err(anyhow!("gateway binding session not found"));
            };
            (session, false, "REUSED".to_owned())
        } else {
            let session = self.create_session_record().await?;
            self.gateway_binding_store
                .upsert_binding(zen_agent_domain::GatewaySessionBindingRecord::new(
                    Uuid::new_v4(),
                    gateway_name.clone(),
                    external_thread_id.clone(),
                    session.session_id.0.to_string(),
                    session.workspace_id.clone(),
                    OffsetDateTime::now_utc(),
                ))
                .await?;
            (session, true, "CREATED".to_owned())
        };

        if session.lifecycle_state == SessionLifecycleState::Interrupted {
            return Err(anyhow!("session interrupted"));
        }

        let skill_resolution = self
            .resolve_skill_attachments(&session.workspace_id, &skill_names)
            .await?;
        let applied_skills = skill_resolution
            .attached
            .iter()
            .filter(|attachment| attachment.source != "lifecycle")
            .map(|attachment| attachment.skill_name.clone())
            .collect();

        let result = self
            .submit_prompt_for_session(
                session,
                prompt_text,
                skill_resolution,
                Some(GatewayIngressContext {
                    gateway_name,
                    external_thread_id,
                    binding_state,
                }),
                None,
                PromptExecutionMode::Normal,
            )
            .await?;

        Ok(GatewaySubmitPromptResult {
            session_id: result.session_id,
            task_id: result.task_id,
            task_lifecycle_state: result.task_lifecycle_state,
            created_session,
            applied_skills,
        })
    }

    pub async fn ensure_builtin_channel_seeds(&self) -> Result<Vec<ChannelSnapshot>> {
        self.runtime_architecture
            .ensure_builtin_channel_seeds()
            .await
    }

    pub async fn list_channels(&self) -> Result<Vec<ChannelSnapshot>> {
        self.runtime_architecture.list_channels().await
    }

    pub async fn enable_channel_by_adapter_id(&self, adapter_id: &str) -> Result<ChannelSnapshot> {
        self.runtime_architecture
            .enable_channel_by_adapter_id(adapter_id)
            .await
    }

    pub async fn disable_channel_by_adapter_id(&self, adapter_id: &str) -> Result<ChannelSnapshot> {
        self.runtime_architecture
            .disable_channel_by_adapter_id(adapter_id)
            .await
    }

    pub async fn test_channel_transport(
        &self,
        adapter_id: &str,
    ) -> Result<ChannelTransportTestSnapshot> {
        self.runtime_architecture
            .test_channel_transport(adapter_id)
            .await
    }

    pub async fn poll_channel_transport(
        &self,
        adapter_id: &str,
        cursor: Option<String>,
        limit: usize,
    ) -> Result<ChannelTransportPollSnapshot> {
        let workflow = self
            .runtime_architecture
            .poll_channel_transport(adapter_id, cursor, limit)
            .await?;
        for prepared in workflow.prompt_submits {
            let _ = self.execute_channel_ingress_prompt_submit(prepared).await?;
        }
        Ok(workflow.snapshot)
    }

    pub async fn submit_channel_ingress(
        &self,
        request: ChannelIngressRequest,
    ) -> Result<ChannelIngressResult> {
        match self
            .runtime_architecture
            .submit_channel_ingress(request)
            .await?
        {
            crate::app::services::channel::ChannelIngressWorkflowStep::Complete(result) => {
                Ok(result)
            }
            crate::app::services::channel::ChannelIngressWorkflowStep::SubmitPrompt(prepared) => {
                self.execute_channel_ingress_prompt_submit(prepared).await
            }
        }
    }

    async fn execute_channel_ingress_prompt_submit(
        &self,
        prepared: crate::app::services::channel::ChannelIngressPromptSubmit,
    ) -> Result<ChannelIngressResult> {
        let skill_resolution = self
            .resolve_skill_attachments(&prepared.session.workspace_id, &prepared.skill_names)
            .await?;
        let result = self
            .submit_prompt_for_session(
                prepared.session,
                prepared.prompt_text,
                skill_resolution,
                Some(prepared.gateway_ingress),
                Some(prepared.channel_evidence),
                PromptExecutionMode::Normal,
            )
            .await?;
        self.fire_channel_message_watch_triggers(
            &prepared.trigger_adapter_id,
            &prepared.trigger_external_thread_id,
            &prepared.trigger_external_message_id,
            OffsetDateTime::now_utc(),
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

    pub async fn upsert_feishu_channel_config(
        &self,
        config: FeishuChannelConfig,
    ) -> Result<FeishuChannelConfig> {
        self.runtime_architecture
            .upsert_feishu_channel_config(config)
            .await
    }

    pub async fn submit_feishu_callback_ingress<V>(
        &self,
        request: FeishuCallbackIngressRequest,
        verifier: &V,
    ) -> Result<FeishuCallbackIngressResult>
    where
        V: FeishuCallbackVerifierPort + ?Sized,
    {
        match self
            .runtime_architecture
            .submit_feishu_callback_ingress(request, verifier)
            .await?
        {
            crate::app::services::channel::FeishuCallbackIngressWorkflowStep::Complete(result) => {
                Ok(result)
            }
            crate::app::services::channel::FeishuCallbackIngressWorkflowStep::SubmitPrompt(
                prepared,
            ) => Ok(feishu_callback_workflow::accepted_from_ingress(
                self.execute_channel_ingress_prompt_submit(prepared).await?,
            )),
        }
    }

    pub async fn run_feishu_transport_check<F>(
        &self,
        request: FeishuTransportCheckRequest,
        transport: &F,
    ) -> Result<FeishuTransportCheckSnapshot>
    where
        F: FeishuOutboundTransportPort + ?Sized,
    {
        self.runtime_architecture
            .run_feishu_transport_check(request, transport)
            .await
    }

    pub async fn list_channel_identity_bindings(
        &self,
        adapter_id: Option<&str>,
    ) -> Result<Vec<ChannelIdentityBindingSnapshot>> {
        self.runtime_architecture
            .list_channel_identity_bindings(adapter_id)
            .await
    }

    pub async fn approve_channel_binding(
        &self,
        request: ChannelBindingReviewRequest,
    ) -> Result<ChannelBindingDecisionSnapshot> {
        self.runtime_architecture
            .approve_channel_binding(request)
            .await
    }

    pub async fn reject_channel_binding(
        &self,
        request: ChannelBindingReviewRequest,
    ) -> Result<ChannelBindingDecisionSnapshot> {
        self.runtime_architecture
            .reject_channel_binding(request)
            .await
    }

    pub async fn reset_channel_identity_binding(
        &self,
        binding_id: &str,
        reason: String,
        operator_id: String,
    ) -> Result<Option<ChannelIdentityBindingSnapshot>> {
        self.runtime_architecture
            .reset_channel_identity_binding(binding_id, reason, operator_id)
            .await
    }

    pub async fn reset_channel_thread_binding(
        &self,
        binding_id: &str,
        reason: String,
        operator_id: String,
    ) -> Result<Option<ChannelThreadBindingSnapshot>> {
        self.runtime_architecture
            .reset_channel_thread_binding(binding_id, reason, operator_id)
            .await
    }

    pub async fn rebind_channel_thread(
        &self,
        binding_id: &str,
        session_id: &str,
        workspace_id: String,
        reason: String,
        operator_id: String,
    ) -> Result<Option<ChannelThreadBindingSnapshot>> {
        self.runtime_architecture
            .rebind_channel_thread(binding_id, session_id, workspace_id, reason, operator_id)
            .await
    }

    pub async fn list_channel_thread_bindings(
        &self,
        adapter_id: Option<&str>,
    ) -> Result<Vec<ChannelThreadBindingSnapshot>> {
        self.runtime_architecture
            .list_channel_thread_bindings(adapter_id)
            .await
    }

    pub async fn list_channel_binding_decisions(
        &self,
        adapter_id: Option<&str>,
        limit: usize,
    ) -> Result<Vec<ChannelBindingDecisionSnapshot>> {
        self.runtime_architecture
            .list_channel_binding_decisions(adapter_id, limit)
            .await
    }

    pub async fn list_channel_ingress_diagnostics(
        &self,
        adapter_id: Option<&str>,
        limit: usize,
    ) -> Result<Vec<ChannelIngressDiagnosticSnapshot>> {
        self.runtime_architecture
            .list_channel_ingress_diagnostics(adapter_id, limit)
            .await
    }

    pub async fn queue_channel_assistant_response(
        &self,
        session_id: &str,
        body_text: String,
    ) -> Result<QueuedChannelDeliverySnapshot> {
        self.runtime_architecture
            .queue_channel_assistant_response(session_id, body_text)
            .await
    }

    pub async fn list_channel_delivery_attempts(
        &self,
        limit: usize,
    ) -> Result<Vec<ChannelDeliveryAttemptSnapshot>> {
        self.runtime_architecture
            .list_channel_delivery_attempts(limit)
            .await
    }

    pub async fn tick_channel_delivery(&self, limit: usize) -> Result<ChannelDeliveryTickResult> {
        self.runtime_architecture.tick_channel_delivery(limit).await
    }

    pub async fn tick_channel_transport_delivery(
        &self,
        adapter_id: &str,
        limit: usize,
    ) -> Result<ChannelDeliveryTickResult> {
        self.runtime_architecture
            .tick_channel_transport_delivery(adapter_id, limit)
            .await
    }

    pub async fn tick_feishu_delivery<F>(
        &self,
        adapter_id: &str,
        limit: usize,
        transport: &F,
    ) -> Result<ChannelDeliveryTickResult>
    where
        F: FeishuOutboundTransportPort + ?Sized,
    {
        self.runtime_architecture
            .tick_feishu_delivery(adapter_id, limit, transport)
            .await
    }

    async fn resolve_skill_attachments(
        &self,
        workspace_id: &str,
        skill_names: &[String],
    ) -> Result<SkillAttachmentResolution> {
        let mut policy = self.skill_attachment_policy_source.snapshot();
        for disabled in self
            .skill_package_state_store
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
            build_skill_runtime_environment_from_tools(visible_tools, &self.extension_catalog)
                .await?;
        resolve_skill_attachments_with_environment(
            skill_names,
            &self.extension_catalog,
            &self.skill_registry_store,
            policy,
            env,
        )
        .await
    }

    async fn apply_optional_llm_compaction_to_prompt_context(
        &self,
        session: &SessionRecord,
        prompt_context: &mut SessionPromptContext,
    ) -> Result<()> {
        if !self.llm_compaction.policy.enabled {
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
            .context_projection_store
            .get_latest_compaction_checkpoint(&session.session_id)
            .await?;
        let request = CompactionSummarizerRequest {
            layer,
            source_sequence_start,
            source_sequence_end,
            source_summaries: vec![deterministic_summary.clone()],
            retention_policy: "retain_prompt_checkpoint_evidence".to_owned(),
            dropped_policy: "drop_redundant_prompt_context".to_owned(),
            max_input_units: self.llm_compaction.policy.max_input_units,
            max_output_units: self.llm_compaction.policy.max_output_units,
            provider_label: Some(self.chat_model.provider_label()),
            model_label: Some(self.chat_model.model_label()),
        };
        let summarizer = StubLlmCompactionSummarizer::new(format!(
            "LLM COMPACTION CHECKPOINT\n- layer={}\n- source_range={}..{}\n- source=stub",
            layer.as_str(),
            source_sequence_start,
            source_sequence_end
        ));
        let output = apply_llm_compaction_summary(
            &self.context_projection_store,
            &summarizer,
            ApplyLlmCompactionInput {
                session_id: session.session_id.clone(),
                decision_layer: layer,
                checkpoint_id: latest_checkpoint
                    .as_ref()
                    .map(|checkpoint| checkpoint.evidence.checkpoint_id.clone()),
                deterministic_summary_text: deterministic_summary,
                summarizer_request: request,
                policy: &self.llm_compaction.policy,
                breaker_policy: &self.llm_compaction.breaker_policy,
                provider_label: Some(self.chat_model.provider_label()),
                model_label: Some(self.chat_model.model_label()),
                now: OffsetDateTime::now_utc(),
            },
        )
        .await?;
        prompt_context.checkpoint_block = Some(output.summary_text);
        Ok(())
    }

    async fn apply_optional_llm_compaction_to_reactive_retry(
        &self,
        session: &SessionRecord,
        prepared_retry: &mut PreparedReactiveRetryCompaction,
    ) -> Result<()> {
        if !self.llm_compaction.policy.enabled {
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
        let request = CompactionSummarizerRequest {
            layer: CompressionLayer::ReactiveRetryCompaction,
            source_sequence_start,
            source_sequence_end,
            source_summaries: vec![deterministic_summary.clone()],
            retention_policy: "retain_checkpoint_context_for_single_retry".to_owned(),
            dropped_policy: "drop_redundant_prompt_context_for_retry".to_owned(),
            max_input_units: self.llm_compaction.policy.max_input_units,
            max_output_units: self.llm_compaction.policy.max_output_units,
            provider_label: Some(self.chat_model.provider_label()),
            model_label: Some(self.chat_model.model_label()),
        };
        let summarizer = StubLlmCompactionSummarizer::new(format!(
            "LLM COMPACTION CHECKPOINT\n- layer=reactive_retry_compaction\n- source_range={}..{}\n- source=stub",
            source_sequence_start, source_sequence_end
        ));
        let output = apply_llm_compaction_summary(
            &self.context_projection_store,
            &summarizer,
            ApplyLlmCompactionInput {
                session_id: session.session_id.clone(),
                decision_layer: CompressionLayer::ReactiveRetryCompaction,
                checkpoint_id: Some(prepared_retry.checkpoint.evidence.checkpoint_id.clone()),
                deterministic_summary_text: deterministic_summary.clone(),
                summarizer_request: request,
                policy: &self.llm_compaction.policy,
                breaker_policy: &self.llm_compaction.breaker_policy,
                provider_label: Some(self.chat_model.provider_label()),
                model_label: Some(self.chat_model.model_label()),
                now: OffsetDateTime::now_utc(),
            },
        )
        .await?;
        prepared_retry.replace_summary_text(&deterministic_summary, &output.summary_text);
        Ok(())
    }

    async fn record_submit_evidence(
        &self,
        session: &SessionRecord,
        planned_task: &TaskRecord,
        gateway_ingress: Option<&GatewayIngressContext>,
        channel_evidence: Option<&ChannelPromptEvidenceInput>,
        next_sequence_no: &mut i64,
        recorded_at: OffsetDateTime,
    ) -> Result<Option<ChannelPromptEvidenceSnapshot>> {
        if let Some(gateway_ingress) = gateway_ingress {
            self.runtime_event_store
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
            self.runtime_event_store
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
                self.record_goal_memory_link_idempotent(
                    goal.goal_id,
                    GoalMemoryLinkKind::ChannelEvidence,
                    source_id,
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
        recorded_at: OffsetDateTime,
    ) -> Result<()> {
        self.runtime_event_store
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
    ) -> Result<()> {
        for skipped in &skill_resolution.skipped {
            self.runtime_event_store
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
                    recorded_at: OffsetDateTime::now_utc(),
                })
                .await?;
            *next_sequence_no += 1;
        }

        for attachment in &skill_resolution.attached {
            self.runtime_event_store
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
                    recorded_at: OffsetDateTime::now_utc(),
                })
                .await?;
            if attachment.source == "lifecycle" {
                if let (Some(goal), Some(skill_version_id)) = (
                    self.active_goal_for_session(&session.session_id).await?,
                    attachment.skill_version_id.as_ref(),
                ) {
                    let skill_version_uuid = Uuid::parse_str(skill_version_id)?;
                    self.record_goal_memory_link_idempotent(
                        goal.goal_id,
                        GoalMemoryLinkKind::SkillVersion,
                        skill_version_uuid,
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

    async fn submit_prompt_for_session(
        &self,
        session: SessionRecord,
        prompt_text: String,
        skill_resolution: SkillAttachmentResolution,
        gateway_ingress: Option<GatewayIngressContext>,
        channel_evidence: Option<ChannelPromptEvidenceInput>,
        prompt_mode: PromptExecutionMode,
    ) -> Result<SubmitPromptResult> {
        self.runtime_architecture
            .execute_prepared_submit_for_session(
                self,
                PreparedSubmitForSessionInput {
                    session,
                    prompt_text,
                    skill_resolution,
                    gateway_ingress,
                    channel_evidence,
                    prompt_mode,
                },
            )
            .await
    }

    async fn build_prompt_context_snapshot(
        &self,
        session: &SessionRecord,
        prompt_text: &str,
        skill_blocks: Vec<SkillContextBlock>,
        channel_evidence: Option<ChannelPromptEvidenceSnapshot>,
    ) -> Result<PromptContextSnapshot> {
        let prompt_context = load_or_rebuild_session_prompt_context(
            &session.session_id,
            &session.workspace_id,
            &self.runtime_event_store,
            &self.context_projection_store,
            &ContextCompressionPolicy::for_p4_m2(),
        )
        .await?;
        self.build_prompt_context_snapshot_from_parts(
            session,
            prompt_context,
            prompt_text,
            skill_blocks,
            channel_evidence,
            PromptPressureInput::default(),
        )
        .await
    }

    async fn build_prompt_context_snapshot_from_loaded_context(
        &self,
        session: &SessionRecord,
        prompt_context: SessionPromptContext,
        prompt_text: &str,
        skill_resolution: &SkillAttachmentResolution,
        channel_evidence: Option<ChannelPromptEvidenceSnapshot>,
        pressure_input: PromptPressureInput,
    ) -> Result<PromptContextSnapshot> {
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
    ) -> Result<PromptContextSnapshot> {
        let active_goal_id = self
            .active_goal_for_session(&session.session_id)
            .await?
            .map(|goal| goal.goal_id.0.to_string());
        let prompt_context_source_result = self
            .runtime_architecture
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
        let skill_index = load_skill_index_entries(&self.extension_catalog).await;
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
        build_prompt_context_snapshot_from_parts(PromptContextBuildInput {
            workspace_id: &session.workspace_id,
            prompt_context,
            memories,
            memory_recall_state,
            memory_recall_error,
            memory_recall_note,
            memory_recall_summary,
            memory_recall_citations,
            profile_facts,
            profile_context_state,
            profile_context_note,
            memory_evidence_chunks,
            skill_blocks,
            skill_index,
            channel_evidence,
            replay_events,
            prompt_text,
            recovery_note,
            pressure_input,
        })
    }

    pub async fn build_prompt_context_snapshot_for_test(
        &self,
        session_id: String,
        prompt_text: &str,
    ) -> Result<PromptContextSnapshot> {
        let session = self
            .session_store
            .get_session(&SessionId(Uuid::parse_str(&session_id)?))
            .await?
            .ok_or_else(|| anyhow!("session not found"))?;
        self.build_prompt_context_snapshot(&session, prompt_text, Vec::new(), None)
            .await
    }

    async fn evaluate_prompt_guard_for_task(
        &self,
        session: &SessionRecord,
        task_id: &TaskId,
        prompt_text: &str,
        source_kind: PromptGuardSourceKind,
        next_sequence_no: &mut i64,
    ) -> Result<PromptGuardVerdict> {
        let verdict = self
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

    async fn compact_tool_output_for_replay(
        &self,
        session: &SessionRecord,
        task_id: &TaskId,
        tool_call: &ToolCallRecord,
        original_output_json: &str,
    ) -> Result<String> {
        let request = ToolOutputCompactionRequest {
            workspace_id: session.workspace_id.clone(),
            session_id: session.session_id.0.to_string(),
            task_id: task_id.0.to_string(),
            tool_call_id: tool_call.tool_call_id.0.to_string(),
            tool_name: tool_call.tool_name.clone(),
            original_output_json: original_output_json.to_owned(),
        };

        match self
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
                self.context_projection_store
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
                self.context_projection_store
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
                        60,
                    )
                    .await;
                Ok(original_output_json.to_owned())
            }
        }
    }

    pub async fn remember_user_memory(
        &self,
        title: String,
        content: String,
    ) -> Result<MemorySnapshot> {
        self.runtime_architecture
            .remember_user_memory(title, content)
            .await
    }

    async fn emit_repeated_model_loop_context_signal(
        &self,
        session: &SessionRecord,
        executing_task: &TaskRecord,
        messages: &[ModelMessage],
        next_sequence_no: &mut i64,
    ) -> Result<()> {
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

    async fn fail_exhausted_model_tool_loop(
        &self,
        executing_task: TaskRecord,
        task_events: &mut Vec<TaskEventRecord>,
    ) -> Result<SubmitPromptResult> {
        ModelLoopControlService::fail_exhausted_model_tool_loop(
            self,
            ModelLoopExhaustedInput { executing_task },
            task_events,
        )
        .await?;
        unreachable!("model loop exhaustion service always returns an error")
    }

    async fn complete_final_assistant_model_turn(
        &self,
        session: &SessionRecord,
        executing_task: TaskRecord,
        task_events: &mut Vec<TaskEventRecord>,
        next_sequence_no: &mut i64,
        assistant_text: String,
    ) -> Result<SubmitPromptResult> {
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
    ) -> Result<LegacyModelToolCallsOutcome> {
        ModelToolCallOutcomeService::handle_model_tool_calls_outcome(
            self,
            input,
            task_events,
            messages,
            next_sequence_no,
        )
        .await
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
    ) -> Result<ChatCompletionResult> {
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

    async fn execute_chat_model_request(
        &self,
        session_id: &SessionId,
        task_id: &str,
        next_sequence_no: &mut i64,
        metadata: &ChatModelCapabilityMetadata,
        request: ChatCompletionRequest,
    ) -> Result<ChatCompletionResult> {
        ModelChatRequestService::execute_chat_model_request(
            self,
            ModelChatRequestInput {
                session_id: session_id.clone(),
                task_id: task_id.to_owned(),
                metadata: metadata.clone(),
                request,
            },
            next_sequence_no,
        )
        .await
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
    ) -> Result<()> {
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
            .provider_cost_estimator
            .0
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

    async fn persist_assistant_turn_and_complete_task(
        &self,
        session_id: &SessionId,
        task: TaskRecord,
        task_events: &mut Vec<TaskEventRecord>,
        next_sequence_no: &mut i64,
        assistant_text: String,
        completion_reason: &str,
        write_assistant_delta: bool,
    ) -> Result<ToolExecutionAppOutcome> {
        let previous_state = task.lifecycle_state.as_str().to_owned();
        if write_assistant_delta {
            self.append_runtime_event(
                session_id,
                next_sequence_no,
                RuntimeEventKind::AssistantDelta,
                serde_json::to_string(&PromptExecutionWorkflow::assistant_delta_payload(
                    task.task_id.0.to_string(),
                    assistant_text.clone(),
                    0,
                    true,
                ))?,
            )
            .await?;
        }
        self.append_runtime_event(
            session_id,
            next_sequence_no,
            RuntimeEventKind::ModelCallCompleted,
            serde_json::to_string(&PromptExecutionWorkflow::model_call_completed_payload(
                task.task_id.0.to_string(),
                "SUCCEEDED",
                assistant_text.len(),
            ))?,
        )
        .await?;
        self.append_runtime_event(
            session_id,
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
            .transition_task(
                task,
                TaskLifecycleState::Completed,
                completion_reason,
                task_events,
            )
            .await?;
        self.append_task_state_changed_event(
            session_id,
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
            OffsetDateTime::now_utc(),
        )
        .await?;
        Ok(ToolExecutionAppOutcome {
            task: completed_task,
            assistant_text,
            runtime_event_count: (*next_sequence_no - 1) as usize,
            last_event_type: RuntimeEventKind::TaskStateChanged.as_str().to_owned(),
        })
    }

    async fn append_runtime_event(
        &self,
        session_id: &SessionId,
        next_sequence_no: &mut i64,
        event_kind: RuntimeEventKind,
        payload_json: String,
    ) -> Result<RuntimeEventRecord> {
        let event = self
            .runtime_event_store
            .append_event(RuntimeEventRecord {
                event_id: RuntimeEventId(Uuid::new_v4()),
                session_id: session_id.clone(),
                sequence_no: *next_sequence_no,
                event_kind,
                payload_json,
                recorded_at: OffsetDateTime::now_utc(),
            })
            .await?;
        *next_sequence_no += 1;
        Ok(event)
    }

    async fn append_task_state_changed_event(
        &self,
        session_id: &SessionId,
        next_sequence_no: &mut i64,
        task_id: &TaskId,
        from_state: &str,
        to_state: &str,
        reason: &str,
    ) -> Result<RuntimeEventRecord> {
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

    async fn transition_task_and_record_runtime_event(
        &self,
        session_id: &SessionId,
        task: TaskRecord,
        next: TaskLifecycleState,
        reason: &str,
        task_events: &mut Vec<TaskEventRecord>,
        next_sequence_no: &mut i64,
    ) -> Result<TaskRecord> {
        let previous = task.lifecycle_state.as_str().to_owned();
        let updated = self
            .transition_task(task, next, reason, task_events)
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
                OffsetDateTime::now_utc(),
            )
            .await?;
        }
        Ok(updated)
    }

    async fn execute_model_requested_tool_call(
        &self,
        session: SessionRecord,
        executing_task: TaskRecord,
        task_events: &mut Vec<TaskEventRecord>,
        tool_call: ModelToolCall,
        sequence_start: i64,
    ) -> Result<RegisteredToolCallAppOutcome> {
        let mut outcome = self
            .runtime_architecture
            .execute_tool_call(
                self,
                ExecuteToolCallInput {
                    session: session.clone(),
                    task: executing_task,
                    tool_call,
                    sequence_start,
                    completion_mode: "model_turn_loop".to_owned(),
                },
            )
            .await?;
        if let RegisteredToolCallAppOutcome::Executed(executed) = &mut outcome {
            self.compact_executed_tool_outcome_for_replay(&session, executed)
                .await?;
            self.runtime_architecture
                .apply_recommended_tool_transition(self, &session.session_id, executed)
                .await?;
        }
        match &outcome {
            RegisteredToolCallAppOutcome::Executed(executed) => {
                *task_events = self
                    .runtime_architecture
                    .list_task_event_records(&executed.task.task_id)
                    .await?;
            }
            RegisteredToolCallAppOutcome::WaitingApproval(approval) => {
                let task_id = TaskId(Uuid::parse_str(&approval.task_id)?);
                *task_events = self
                    .runtime_architecture
                    .list_task_event_records(&task_id)
                    .await?;
            }
        }
        Ok(outcome)
    }

    pub async fn remember_workspace_memory(
        &self,
        workspace_id: String,
        title: String,
        content: String,
    ) -> Result<MemorySnapshot> {
        self.runtime_architecture
            .remember_workspace_memory(workspace_id, title, content)
            .await
    }

    pub async fn remember_session_memory(
        &self,
        session_id: String,
        source_task_id: Option<String>,
        title: String,
        content: String,
    ) -> Result<MemorySnapshot> {
        self.runtime_architecture
            .remember_session_memory(session_id, source_task_id, title, content)
            .await
    }

    pub async fn list_memory_evidence_for_session(
        &self,
        session_id: String,
        limit: usize,
    ) -> Result<Vec<MemoryEvidenceSnapshot>> {
        self.runtime_architecture
            .list_memory_evidence_for_session(session_id, limit)
            .await
    }

    pub async fn list_memory_evidence_for_goal(
        &self,
        goal_id: String,
        limit: usize,
    ) -> Result<Vec<MemoryEvidenceSnapshot>> {
        self.runtime_architecture
            .list_memory_evidence_for_goal(goal_id, limit)
            .await
    }

    pub async fn list_memory_evidence_for_workspace(
        &self,
        workspace_id: String,
        limit: usize,
    ) -> Result<Vec<MemoryEvidenceSnapshot>> {
        self.runtime_architecture
            .list_memory_evidence_for_workspace(workspace_id, limit)
            .await
    }

    pub async fn ingest_memory_evidence_for_test(
        &self,
        session_id: String,
        goal_id: Option<String>,
        source_text: String,
    ) -> Result<MemoryEvidenceSnapshot> {
        self.runtime_architecture
            .ingest_memory_evidence_for_test(session_id, goal_id, source_text)
            .await
    }

    #[allow(clippy::too_many_arguments)]
    async fn ingest_memory_evidence_from_source(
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
    ) -> Result<zen_agent_domain::MemoryEvidenceIngestReceipt> {
        let link_goal_id = source_goal_id.clone();
        let derivation_session_id = source_session_id.clone();
        let derivation_task_id = source_task_id.clone();
        let sanitized_source_text = sanitize_memory_write_text(source_text);
        let batch = build_memory_evidence_ingest_batch(
            workspace_id,
            &sanitized_source_text,
            source_kind,
            source_identity,
            source_session_id,
            source_task_id,
            source_goal_id,
            source_tool_call_id,
            source_channel_id,
            source_runtime_event_id,
            score,
            OffsetDateTime::now_utc(),
        )?;
        let receipt = self.memory_store.ingest_memory_evidence(batch).await?;
        if let Some(goal_id) = link_goal_id {
            for chunk_id in &receipt.chunk_ids {
                if let Ok(Some(chunk)) = self.memory_store.get_memory_evidence_chunk(chunk_id).await
                {
                    if chunk.is_prompt_eligible() {
                        let _ = self
                            .link_memory_evidence_chunk_to_goal_memory(&goal_id, &chunk_id.0)
                            .await;
                    }
                }
            }
        }
        if let (Some(session_id), Some(task_id)) = (derivation_session_id, derivation_task_id) {
            if receipt.admitted_count > 0 {
                let _ = self
                    .queue_memory_evidence_derivation_jobs(
                        session_id,
                        task_id,
                        receipt
                            .chunk_ids
                            .iter()
                            .map(|chunk_id| chunk_id.0.clone())
                            .collect(),
                        OffsetDateTime::now_utc(),
                    )
                    .await;
            }
        }
        Ok(receipt)
    }

    async fn queue_memory_evidence_derivation_jobs(
        &self,
        session_id: SessionId,
        task_id: TaskId,
        chunk_ids: Vec<String>,
        now: OffsetDateTime,
    ) -> Result<()> {
        let payload_json = json!({
            "chunk_ids": chunk_ids,
            "schema_version": MEMORY_EVIDENCE_DERIVATION_JOB_SCHEMA_VERSION,
        })
        .to_string();

        for job_type in ["memory_evidence.rescore", "memory_evidence.summary"] {
            self.background_job_store
                .create_background_job(BackgroundJobRecord {
                    background_job_id: BackgroundJobId(Uuid::new_v4()),
                    task_id: task_id.clone(),
                    session_id: session_id.clone(),
                    job_type: job_type.to_owned(),
                    payload_json: payload_json.clone(),
                    due_at: now + Duration::minutes(5),
                    lifecycle_state: BackgroundJobLifecycleState::Pending,
                    output_json: None,
                    last_error: None,
                    created_at: now,
                    updated_at: now,
                    started_at: None,
                    finished_at: None,
                })
                .await?;
        }

        Ok(())
    }

    pub async fn attempt_session_memory_write_for_test(
        &self,
        session_id: String,
        task_id: String,
        title: String,
        content: String,
    ) -> Result<()> {
        self.runtime_architecture
            .attempt_session_memory_write_for_test(session_id, task_id, title, content)
            .await
    }

    pub async fn interrupt_session(&self, session_id: String) -> Result<InterruptSessionResult> {
        self.runtime_architecture
            .interrupt_session(session_id)
            .await
    }

    pub async fn resume_session(&self, session_id: String) -> Result<ResumeSessionResult> {
        self.runtime_architecture.resume_session(session_id).await
    }

    pub async fn get_session_transcript(
        &self,
        session_id: String,
    ) -> Result<SessionTranscriptSnapshot> {
        self.runtime_architecture
            .get_session_transcript(session_id)
            .await
    }

    pub async fn list_runtime_events_after(
        &self,
        session_id: String,
        after_sequence_no: i64,
    ) -> Result<Vec<RuntimeEventDeltaSnapshot>> {
        self.runtime_architecture
            .list_runtime_events_after(session_id, after_sequence_no)
            .await
    }

    pub async fn list_runtime_events_after_bounded(
        &self,
        session_id: String,
        after_sequence_no: i64,
        limit: usize,
    ) -> Result<Vec<RuntimeEventDeltaSnapshot>> {
        self.runtime_architecture
            .list_runtime_events_after_bounded(session_id, after_sequence_no, limit)
            .await
    }

    pub async fn get_session_budget_usage(
        &self,
        session_id: String,
    ) -> Result<BudgetUsageAppSnapshot> {
        let session_id_value = SessionId(Uuid::parse_str(&session_id)?);
        let Some(_session) = self
            .runtime_architecture
            .get_session_record(&session_id_value)
            .await?
        else {
            return Err(anyhow!("session not found"));
        };
        let usage = self
            .budget_ledger
            .get_budget_usage(BudgetUsageQuery::session(&session_id))
            .await?;
        Ok(BudgetUsageAppSnapshot {
            session_id,
            consumed_tool_units: usage.consumed_tool_units,
            max_tool_units: self.session_tool_budget_limit.max_tool_units,
        })
    }

    pub async fn inspect_session(
        &self,
        session_id: String,
        after_sequence_no: i64,
        limit: usize,
    ) -> Result<SessionDiagnosticsSnapshot> {
        self.runtime_architecture
            .inspect_session(&session_id, after_sequence_no, limit)
            .await
    }

    pub async fn inspect_session_diagnostics(
        &self,
        session_id: &str,
    ) -> Result<SessionDiagnosticsSnapshot> {
        self.runtime_architecture
            .inspect_session_diagnostics(session_id)
            .await
    }

    pub async fn inspect_aggregated_diagnostics(
        &self,
        request: AggregatedDiagnosticsRequest,
    ) -> Result<AggregatedDiagnosticsSnapshot> {
        self.runtime_architecture
            .inspect_aggregated_diagnostics(self, request)
            .await
    }

    pub async fn get_experience_record_for_task(
        &self,
        task_id: String,
    ) -> Result<Option<ExperienceRecordSnapshot>> {
        let task_id = TaskId(Uuid::parse_str(&task_id)?);
        Ok(self
            .experience_record_store
            .get_experience_record_for_task(&task_id)
            .await?
            .map(build_experience_snapshot))
    }

    pub async fn list_experience_records_for_session(
        &self,
        session_id: String,
        limit: usize,
    ) -> Result<Vec<ExperienceRecordSnapshot>> {
        let session_id = SessionId(Uuid::parse_str(&session_id)?);
        let records = self
            .experience_record_store
            .list_experience_records_for_session(&session_id, limit)
            .await?;
        Ok(records.into_iter().map(build_experience_snapshot).collect())
    }

    pub async fn list_learning_intents(
        &self,
        workspace_id: String,
        state: Option<String>,
        limit: usize,
    ) -> Result<Vec<LearningIntentSnapshot>> {
        let parsed_state = state
            .as_deref()
            .filter(|value| !value.is_empty())
            .map(parse_learning_intent_review_state_value)
            .transpose()?;
        let records = self
            .experience_record_store
            .list_learning_intents(&workspace_id, parsed_state, limit)
            .await?;
        Ok(records
            .into_iter()
            .map(build_learning_intent_snapshot)
            .collect())
    }

    pub async fn get_learning_intent(
        &self,
        learning_intent_id: String,
    ) -> Result<Option<LearningIntentSnapshot>> {
        let learning_intent_id = LearningIntentId(Uuid::parse_str(&learning_intent_id)?);
        Ok(self
            .experience_record_store
            .get_learning_intent(&learning_intent_id)
            .await?
            .map(build_learning_intent_snapshot))
    }

    pub async fn review_learning_intent(
        &self,
        learning_intent_id: String,
        decision: String,
        reviewed_by: String,
        review_note: String,
    ) -> Result<Option<LearningIntentSnapshot>> {
        let learning_intent_id = LearningIntentId(Uuid::parse_str(&learning_intent_id)?);
        let Some(intent) = self
            .experience_record_store
            .get_learning_intent(&learning_intent_id)
            .await?
        else {
            return Ok(None);
        };
        if intent.review_state == LearningIntentReviewState::Routed {
            return Err(anyhow!("routed learning intents cannot be reviewed"));
        }
        let state = match decision.as_str() {
            "APPROVED" => LearningIntentReviewState::Approved,
            "REJECTED" => LearningIntentReviewState::Rejected,
            _ => {
                return Err(anyhow!(
                    "unsupported learning intent review decision: {decision}"
                ));
            }
        };
        Ok(self
            .experience_record_store
            .update_learning_intent_review_state(
                &learning_intent_id,
                state,
                &reviewed_by,
                &review_note,
            )
            .await?
            .map(build_learning_intent_snapshot))
    }

    pub async fn route_learning_intent(
        &self,
        learning_intent_id: String,
        operator_id: String,
        route_note: String,
    ) -> Result<Option<LearningIntentSnapshot>> {
        let learning_intent_id = LearningIntentId(Uuid::parse_str(&learning_intent_id)?);
        let Some(intent) = self
            .experience_record_store
            .get_learning_intent(&learning_intent_id)
            .await?
        else {
            return Ok(None);
        };
        if intent.review_state != LearningIntentReviewState::Approved {
            return Err(anyhow!("only approved learning intents can route"));
        }
        let route_result = match intent.kind {
            LearningIntentKind::ProfileFactUpdate => {
                self.route_profile_learning_intent(&intent).await?
            }
            LearningIntentKind::SkillCandidate => {
                self.route_skill_candidate_learning_intent(&intent, &operator_id, &route_note)
                    .await?
            }
            LearningIntentKind::MemoryNote
            | LearningIntentKind::GoalLearningSummary
            | LearningIntentKind::ScheduleLearningFeedback
            | LearningIntentKind::MemoryEvidenceChunk => LearningIntentRouteResult {
                target: LearningIntentRouteTarget::DeferredReview,
                target_id: None,
                status: "DEFERRED".to_owned(),
                degraded_reason: Some("learning intent target is deferred in M2".to_owned()),
            },
        };
        let routed = self
            .experience_record_store
            .update_learning_intent_route_result(&learning_intent_id, route_result)
            .await?;
        if let Some(routed) = routed.as_ref() {
            let source_text = serde_json::json!({
                "learning_intent_id": routed.learning_intent_id.0.to_string(),
                "kind": routed.kind.as_str(),
                "target": routed
                    .route_result
                    .as_ref()
                    .map(|route| route.target.as_str())
                    .unwrap_or("UNKNOWN"),
                "status": routed
                    .route_result
                    .as_ref()
                    .map(|route| route.status.as_str())
                    .unwrap_or("UNKNOWN"),
                "target_id": routed.route_result.as_ref().and_then(|route| route.target_id.clone()),
            })
            .to_string();
            let _ = self
                .ingest_memory_evidence_from_source(
                    &routed.workspace_id,
                    &source_text,
                    MemoryEvidenceSourceKind::LearningIntentRouteResult,
                    format!("learning-intent-route:{}", routed.learning_intent_id.0),
                    routed.source_session_id.clone(),
                    routed.source_task_id.clone(),
                    routed.source_goal_id.clone(),
                    None,
                    None,
                    None,
                    80,
                )
                .await;
            self.record_learning_intent_goal_link(routed).await?;
        }
        Ok(routed.map(build_learning_intent_snapshot))
    }

    async fn route_profile_learning_intent(
        &self,
        intent: &LearningIntent,
    ) -> Result<LearningIntentRouteResult> {
        let Some(source_task_id) = intent.source_task_id.as_ref() else {
            return Ok(degraded_learning_route(
                LearningIntentRouteTarget::ProfileFact,
                "profile intent missing source task",
            ));
        };
        let Some(task) = self
            .runtime_architecture
            .get_task_record(source_task_id)
            .await?
        else {
            return Ok(degraded_learning_route(
                LearningIntentRouteTarget::ProfileFact,
                "profile intent source task not found",
            ));
        };
        let Some(experience_id) = first_experience_source_id(intent) else {
            return Ok(degraded_learning_route(
                LearningIntentRouteTarget::ProfileFact,
                "profile intent missing experience source",
            ));
        };
        let Some(experience) = self
            .experience_record_store
            .get_experience_record(&experience_id)
            .await?
        else {
            return Ok(degraded_learning_route(
                LearningIntentRouteTarget::ProfileFact,
                "profile intent experience source not found",
            ));
        };
        let Some(profile_key) = derive_profile_key(&experience, &task.input_text) else {
            return Ok(degraded_learning_route(
                LearningIntentRouteTarget::ProfileFact,
                "profile intent profile key could not be derived",
            ));
        };
        let existing = self
            .profile_fact_store
            .get_profile_fact_by_key(&profile_key)
            .await?;
        let Some(mut fact) = derive_profile_fact_update(
            &task.workspace_id,
            existing,
            &experience,
            &task.input_text,
            OffsetDateTime::now_utc(),
        ) else {
            return Ok(degraded_learning_route(
                LearningIntentRouteTarget::ProfileFact,
                "profile intent did not satisfy stable update rules",
            ));
        };
        fact.value = sanitize_memory_write_text(&fact.value);
        fact.explanation = sanitize_memory_write_text(&fact.explanation);
        if let Some(disabled_reason) = fact.disabled_reason.as_mut() {
            *disabled_reason = sanitize_memory_write_text(disabled_reason);
        }
        let fact = self.profile_fact_store.upsert_profile_fact(fact).await?;
        Ok(LearningIntentRouteResult {
            target: LearningIntentRouteTarget::ProfileFact,
            target_id: Some(fact.profile_fact_id.0.to_string()),
            status: "ROUTED".to_owned(),
            degraded_reason: None,
        })
    }

    async fn route_skill_candidate_learning_intent(
        &self,
        intent: &LearningIntent,
        operator_id: &str,
        route_note: &str,
    ) -> Result<LearningIntentRouteResult> {
        let dedupe_key = intent.dedupe_key.clone();
        let existing = self
            .skill_candidate_store
            .get_skill_candidate_by_dedupe_key(&dedupe_key)
            .await?;
        let source_links = intent
            .source_links
            .iter()
            .filter(|source| source.source_kind == LearningIntentSourceKind::ExperienceRecord)
            .filter_map(|source| Uuid::parse_str(&source.source_id).ok())
            .map(|source_id| SkillCandidateSourceLink::experience(ExperienceRecordId(source_id)))
            .collect::<Vec<_>>();
        let risk_label = match intent.risk_label {
            LearningIntentRiskLabel::Low => SkillCandidateRiskLabel::Low,
            LearningIntentRiskLabel::Medium => SkillCandidateRiskLabel::Medium,
            LearningIntentRiskLabel::High => SkillCandidateRiskLabel::High,
        };
        let sanitized_route_note = sanitize_memory_write_text(route_note);
        let sanitized_proposed_content = sanitize_memory_write_text(&intent.proposed_content);
        let now = OffsetDateTime::now_utc();
        let candidate = match existing {
            Some(candidate)
                if matches!(
                    candidate.state,
                    SkillCandidateState::Accepted
                        | SkillCandidateState::Rejected
                        | SkillCandidateState::Archived
                ) =>
            {
                return Ok(degraded_learning_route(
                    LearningIntentRouteTarget::SkillCandidate,
                    "skill candidate already terminal",
                ));
            }
            Some(mut candidate) => {
                for source in source_links {
                    if !candidate.source_links.iter().any(|item| item == &source) {
                        candidate.source_links.push(source);
                    }
                }
                candidate.state = SkillCandidateState::NeedsReview;
                candidate.risk_label = risk_label;
                candidate.confidence = candidate.confidence.max(intent.confidence).min(95);
                candidate.rationale = sanitize_memory_write_text(&format!(
                    "Learning intent routed by {operator_id}: {sanitized_route_note}"
                ));
                for block in &mut candidate.proposed_blocks {
                    block.title = sanitize_memory_write_text(&block.title);
                    block.content = sanitize_memory_write_text(&block.content);
                }
                candidate.updated_at = now;
                candidate
            }
            None => SkillCandidate {
                skill_candidate_id: SkillCandidateId(Uuid::new_v4()),
                dedupe_key,
                title: "Learning intent skill candidate".to_owned(),
                rationale: sanitize_memory_write_text(&format!(
                    "Learning intent routed by {operator_id}: {sanitized_route_note}"
                )),
                proposed_blocks: vec![SkillCandidateContentBlock {
                    title: sanitize_memory_write_text("Learning intent proposal"),
                    content: sanitized_proposed_content,
                }],
                source_links,
                risk_label,
                state: SkillCandidateState::NeedsReview,
                confidence: intent.confidence,
                review_decision: None,
                created_at: now,
                updated_at: now,
            },
        };
        let candidate = self
            .skill_candidate_store
            .upsert_skill_candidate(candidate)
            .await?;
        Ok(LearningIntentRouteResult {
            target: LearningIntentRouteTarget::SkillCandidate,
            target_id: Some(candidate.skill_candidate_id.0.to_string()),
            status: "ROUTED".to_owned(),
            degraded_reason: None,
        })
    }

    async fn record_learning_intent_goal_link(&self, intent: &LearningIntent) -> Result<()> {
        let Some(source_goal_id) = intent.source_goal_id.as_deref() else {
            return Ok(());
        };
        let goal_id = StewardshipGoalId(Uuid::parse_str(source_goal_id)?);
        let summary = sanitize_memory_write_text(&format!(
            "Learning intent {} routed as {}",
            intent.learning_intent_id.0,
            intent
                .route_result
                .as_ref()
                .map(|route| route.target.as_str())
                .unwrap_or("UNKNOWN")
        ));
        let source_ref =
            sanitize_memory_write_text(&format!("LEARNING_INTENT:{}", intent.learning_intent_id.0));
        self.record_goal_memory_link_idempotent(
            goal_id,
            GoalMemoryLinkKind::LearningIntent,
            intent.learning_intent_id.0,
            summary,
            source_ref,
            intent.confidence,
        )
        .await?;
        Ok(())
    }

    pub async fn list_profile_facts(
        &self,
        state: Option<String>,
        limit: usize,
    ) -> Result<Vec<ProfileFactSnapshot>> {
        let parsed_state = state
            .as_deref()
            .filter(|value| !value.is_empty())
            .map(parse_profile_fact_state_value)
            .transpose()?;
        let records = self
            .profile_fact_store
            .list_profile_facts(parsed_state, limit)
            .await?;
        Ok(records
            .into_iter()
            .map(build_profile_fact_snapshot)
            .collect())
    }

    pub async fn get_profile_fact(
        &self,
        profile_fact_id: String,
    ) -> Result<Option<ProfileFactSnapshot>> {
        let profile_fact_id = ProfileFactId(Uuid::parse_str(&profile_fact_id)?);
        Ok(self
            .profile_fact_store
            .get_profile_fact(&profile_fact_id)
            .await?
            .map(build_profile_fact_snapshot))
    }

    pub async fn explain_profile_fact(&self, profile_fact_id: String) -> Result<Option<String>> {
        Ok(self
            .get_profile_fact(profile_fact_id)
            .await?
            .map(|fact| fact.explanation))
    }

    pub async fn disable_profile_fact(
        &self,
        profile_fact_id: String,
        reason: String,
    ) -> Result<Option<ProfileFactSnapshot>> {
        let profile_fact_id = ProfileFactId(Uuid::parse_str(&profile_fact_id)?);
        Ok(self
            .profile_fact_store
            .disable_profile_fact(&profile_fact_id, reason)
            .await?
            .map(build_profile_fact_snapshot))
    }

    pub async fn reset_profile_facts(&self) -> Result<u64> {
        self.profile_fact_store.reset_profile_facts().await
    }

    pub async fn list_skill_candidates(
        &self,
        state: Option<String>,
        limit: usize,
    ) -> Result<Vec<SkillCandidateSnapshot>> {
        let parsed_state = state
            .as_deref()
            .filter(|value| !value.is_empty())
            .map(parse_skill_candidate_state_value)
            .transpose()?;
        let records = self
            .skill_candidate_store
            .list_skill_candidates(parsed_state, limit)
            .await?;
        Ok(records
            .into_iter()
            .map(build_skill_candidate_snapshot)
            .collect())
    }

    pub async fn get_skill_candidate(
        &self,
        skill_candidate_id: String,
    ) -> Result<Option<SkillCandidateSnapshot>> {
        let skill_candidate_id = SkillCandidateId(Uuid::parse_str(&skill_candidate_id)?);
        Ok(self
            .skill_candidate_store
            .get_skill_candidate(&skill_candidate_id)
            .await?
            .map(build_skill_candidate_snapshot))
    }

    pub async fn accept_skill_candidate(
        &self,
        skill_candidate_id: String,
        operator_note: String,
    ) -> Result<Option<SkillCandidateSnapshot>> {
        self.review_skill_candidate(
            skill_candidate_id,
            SkillCandidateState::Accepted,
            operator_note,
        )
        .await
    }

    pub async fn reject_skill_candidate(
        &self,
        skill_candidate_id: String,
        operator_note: String,
    ) -> Result<Option<SkillCandidateSnapshot>> {
        self.review_skill_candidate(
            skill_candidate_id,
            SkillCandidateState::Rejected,
            operator_note,
        )
        .await
    }

    pub async fn archive_skill_candidate(
        &self,
        skill_candidate_id: String,
        operator_note: String,
    ) -> Result<Option<SkillCandidateSnapshot>> {
        self.review_skill_candidate(
            skill_candidate_id,
            SkillCandidateState::Archived,
            operator_note,
        )
        .await
    }

    async fn review_skill_candidate(
        &self,
        skill_candidate_id: String,
        state: SkillCandidateState,
        operator_note: String,
    ) -> Result<Option<SkillCandidateSnapshot>> {
        let skill_candidate_id = SkillCandidateId(Uuid::parse_str(&skill_candidate_id)?);
        Ok(self
            .skill_candidate_store
            .review_skill_candidate(&skill_candidate_id, state, operator_note)
            .await?
            .map(build_skill_candidate_snapshot))
    }

    pub async fn import_skill_candidate(
        &self,
        skill_candidate_id: String,
        operator_note: String,
    ) -> Result<Option<SkillRegistryEntrySnapshot>> {
        let skill_candidate_id = SkillCandidateId(Uuid::parse_str(&skill_candidate_id)?);
        let Some(candidate) = self
            .skill_candidate_store
            .get_skill_candidate(&skill_candidate_id)
            .await?
        else {
            return Ok(None);
        };
        if candidate.state != SkillCandidateState::Accepted {
            return Err(anyhow!(
                "only ACCEPTED skill candidates can be imported into lifecycle registry"
            ));
        }

        let now = OffsetDateTime::now_utc();
        let stable_name = derive_skill_registry_stable_name(&candidate);
        let existing_entry = self
            .skill_registry_store
            .get_skill_registry_entry_by_stable_name(&stable_name)
            .await?;
        let entry = if let Some(mut existing_entry) = existing_entry {
            existing_entry.display_name = candidate.title.clone();
            existing_entry.description = candidate.rationale.clone();
            existing_entry.source_candidate_id = Some(candidate.skill_candidate_id.clone());
            existing_entry.updated_at = now;
            self.skill_registry_store
                .upsert_skill_registry_entry(existing_entry)
                .await?
        } else {
            self.skill_registry_store
                .upsert_skill_registry_entry(SkillRegistryEntry {
                    skill_registry_entry_id: SkillRegistryEntryId(Uuid::new_v4()),
                    stable_name,
                    display_name: candidate.title.clone(),
                    description: candidate.rationale.clone(),
                    state: SkillRegistryEntryState::Active,
                    active_version_id: None,
                    source_candidate_id: Some(candidate.skill_candidate_id.clone()),
                    created_at: now,
                    updated_at: now,
                })
                .await?
        };
        let next_version = self
            .skill_registry_store
            .list_skill_versions(&entry.skill_registry_entry_id)
            .await?
            .last()
            .map(|version| version.version + 1)
            .unwrap_or(1);
        self.skill_registry_store
            .create_skill_version(SkillVersion {
                skill_version_id: SkillVersionId(Uuid::new_v4()),
                skill_registry_entry_id: entry.skill_registry_entry_id.clone(),
                version: next_version,
                source_candidate_id: Some(candidate.skill_candidate_id.clone()),
                content_hash: derive_skill_version_content_hash(&candidate, next_version),
                context_blocks: candidate
                    .proposed_blocks
                    .iter()
                    .map(|block| SkillContextBlock::new(block.title.clone(), block.content.clone()))
                    .collect(),
                rollout_state: SkillVersionRolloutState::Inactive,
                rollback_target_version_id: None,
                operator_note,
                filesystem_provenance: None,
                effectiveness: Default::default(),
                created_at: now,
                updated_at: now,
            })
            .await?;

        self.get_skill_registry_entry(entry.skill_registry_entry_id.0.to_string())
            .await
    }

    pub async fn import_filesystem_skill_package(
        &self,
        skill_name: String,
        operator_note: String,
    ) -> Result<Option<SkillRegistryEntrySnapshot>> {
        let Some(package) = self
            .extension_catalog
            .get_skill_package(&skill_name)
            .await?
        else {
            return Ok(None);
        };
        if package.scan.verdict == SkillPackageScanVerdict::Block || !package.is_attachable {
            return Err(anyhow!(
                "blocked filesystem skill package cannot be imported"
            ));
        }
        let skill_md = self
            .extension_catalog
            .view_skill_package_file(&skill_name, "SKILL.md", 65_536)
            .await?
            .ok_or_else(|| anyhow!("filesystem skill package SKILL.md is not viewable"))?;
        let body = skill_md_body_from_package_file(&skill_md.content);
        let now = OffsetDateTime::now_utc();
        let stable_name = stable_name_for_filesystem_package(&package.metadata.name);
        let existing_entry = self
            .skill_registry_store
            .get_skill_registry_entry_by_stable_name(&stable_name)
            .await?;
        let entry = if let Some(mut existing_entry) = existing_entry {
            existing_entry.display_name = package.metadata.name.clone();
            existing_entry.description = package.metadata.description.clone();
            existing_entry.updated_at = now;
            self.skill_registry_store
                .upsert_skill_registry_entry(existing_entry)
                .await?
        } else {
            self.skill_registry_store
                .upsert_skill_registry_entry(SkillRegistryEntry {
                    skill_registry_entry_id: SkillRegistryEntryId(Uuid::new_v4()),
                    stable_name,
                    display_name: package.metadata.name.clone(),
                    description: package.metadata.description.clone(),
                    state: SkillRegistryEntryState::Active,
                    active_version_id: None,
                    source_candidate_id: None,
                    created_at: now,
                    updated_at: now,
                })
                .await?
        };

        let existing_versions = self
            .skill_registry_store
            .list_skill_versions(&entry.skill_registry_entry_id)
            .await?;
        let content_hash = content_hash_for_filesystem_package(
            &package.metadata.name,
            &package.metadata.version,
            &body,
        );
        if existing_versions
            .iter()
            .any(|version| version.content_hash == content_hash)
        {
            return self
                .get_skill_registry_entry(entry.skill_registry_entry_id.0.to_string())
                .await;
        }
        let next_version = existing_versions
            .last()
            .map(|version| version.version + 1)
            .unwrap_or(1);
        let version = build_imported_skill_version(
            entry.skill_registry_entry_id.clone(),
            &package,
            body,
            next_version,
            operator_note,
            now,
        );
        self.skill_registry_store
            .create_skill_version(version)
            .await?;

        self.get_skill_registry_entry(entry.skill_registry_entry_id.0.to_string())
            .await
    }

    pub async fn list_skill_registry_entries(
        &self,
        state: Option<String>,
        limit: usize,
    ) -> Result<Vec<SkillRegistryEntrySnapshot>> {
        let parsed_state = state
            .as_deref()
            .filter(|value| !value.is_empty())
            .map(parse_skill_registry_entry_state_value)
            .transpose()?;
        let entries = self
            .skill_registry_store
            .list_skill_registry_entries(parsed_state, limit)
            .await?;
        let mut snapshots = Vec::with_capacity(entries.len());
        for entry in entries {
            snapshots.push(self.build_skill_registry_entry_snapshot(entry).await?);
        }
        Ok(snapshots)
    }

    pub async fn get_skill_registry_entry(
        &self,
        skill_registry_entry_id: String,
    ) -> Result<Option<SkillRegistryEntrySnapshot>> {
        let skill_registry_entry_id =
            SkillRegistryEntryId(Uuid::parse_str(&skill_registry_entry_id)?);
        let Some(entry) = self
            .skill_registry_store
            .get_skill_registry_entry(&skill_registry_entry_id)
            .await?
        else {
            return Ok(None);
        };
        Ok(Some(self.build_skill_registry_entry_snapshot(entry).await?))
    }

    pub async fn activate_skill_version(
        &self,
        skill_registry_entry_id: String,
        skill_version_id: String,
    ) -> Result<Option<SkillRegistryEntrySnapshot>> {
        let entry_id = SkillRegistryEntryId(Uuid::parse_str(&skill_registry_entry_id)?);
        let version_id = SkillVersionId(Uuid::parse_str(&skill_version_id)?);
        let Some(entry) = self
            .skill_registry_store
            .get_skill_registry_entry(&entry_id)
            .await?
        else {
            return Ok(None);
        };
        ensure_skill_entry_can_activate(&entry)?;
        self.skill_registry_store
            .set_active_skill_version(&entry_id, &version_id)
            .await?;
        self.get_skill_registry_entry(skill_registry_entry_id).await
    }

    pub async fn disable_skill_registry_entry(
        &self,
        skill_registry_entry_id: String,
    ) -> Result<Option<SkillRegistryEntrySnapshot>> {
        self.set_skill_registry_entry_state(
            skill_registry_entry_id,
            SkillRegistryEntryState::Disabled,
        )
        .await
    }

    pub async fn retire_skill_registry_entry(
        &self,
        skill_registry_entry_id: String,
    ) -> Result<Option<SkillRegistryEntrySnapshot>> {
        self.set_skill_registry_entry_state(
            skill_registry_entry_id,
            SkillRegistryEntryState::Retired,
        )
        .await
    }

    pub async fn rollback_skill_registry_entry(
        &self,
        skill_registry_entry_id: String,
        target_skill_version_id: String,
    ) -> Result<Option<SkillRegistryEntrySnapshot>> {
        let entry_id = SkillRegistryEntryId(Uuid::parse_str(&skill_registry_entry_id)?);
        let target_version_id = SkillVersionId(Uuid::parse_str(&target_skill_version_id)?);
        let Some(entry) = self
            .skill_registry_store
            .get_skill_registry_entry(&entry_id)
            .await?
        else {
            return Ok(None);
        };
        if let Some(active_version_id) = entry.active_version_id.as_ref() {
            self.skill_registry_store
                .mark_skill_version_rolled_back(active_version_id, &target_version_id)
                .await?;
        }
        self.skill_registry_store
            .set_active_skill_version(&entry_id, &target_version_id)
            .await?;
        self.get_skill_registry_entry(skill_registry_entry_id).await
    }

    pub async fn export_active_skill_version(
        &self,
        skill_registry_entry_id: String,
        target_package_dir: Option<String>,
        overwrite: bool,
        operator_note: String,
    ) -> Result<Option<SkillPackageExportSnapshot>> {
        let entry_id = SkillRegistryEntryId(Uuid::parse_str(&skill_registry_entry_id)?);
        let Some(entry) = self
            .skill_registry_store
            .get_skill_registry_entry(&entry_id)
            .await?
        else {
            return Ok(None);
        };
        let active_version_id = entry
            .active_version_id
            .clone()
            .ok_or_else(|| anyhow!("skill registry entry has no active version"))?;
        let version = self
            .skill_registry_store
            .get_skill_version(&active_version_id)
            .await?
            .ok_or_else(|| anyhow!("active skill version not found"))?;
        if version.rollout_state != SkillVersionRolloutState::Active {
            return Err(anyhow!("active skill version is not ACTIVE"));
        }
        let generated_at = OffsetDateTime::now_utc();
        let skill_md = render_exported_skill_md(&entry, &version, &operator_note, generated_at);
        let package_dir =
            target_package_dir.unwrap_or_else(|| format!("exported/{}", entry.stable_name));
        let export = self
            .extension_catalog
            .export_skill_package(SkillPackageExportRequest {
                package_dir,
                skill_md,
                overwrite,
            })
            .await?;

        Ok(Some(SkillPackageExportSnapshot {
            skill_registry_entry_id: entry.skill_registry_entry_id.0.to_string(),
            skill_version_id: version.skill_version_id.0.to_string(),
            stable_name: entry.stable_name,
            package_dir: export.package_dir,
            skill_md_relative_path: export.skill_md_relative_path,
            content_hash: version.content_hash,
            operator_note,
            overwritten: export.overwritten,
        }))
    }

    async fn set_skill_registry_entry_state(
        &self,
        skill_registry_entry_id: String,
        state: SkillRegistryEntryState,
    ) -> Result<Option<SkillRegistryEntrySnapshot>> {
        let entry_id = SkillRegistryEntryId(Uuid::parse_str(&skill_registry_entry_id)?);
        let updated = self
            .skill_registry_store
            .set_skill_registry_entry_state(&entry_id, state)
            .await?;
        match updated {
            Some(entry) => Ok(Some(self.build_skill_registry_entry_snapshot(entry).await?)),
            None => Ok(None),
        }
    }

    async fn build_skill_registry_entry_snapshot(
        &self,
        entry: SkillRegistryEntry,
    ) -> Result<SkillRegistryEntrySnapshot> {
        let versions = self
            .skill_registry_store
            .list_skill_versions(&entry.skill_registry_entry_id)
            .await?;
        Ok(build_skill_registry_entry_snapshot(entry, versions))
    }

    pub async fn get_task(&self, task_id: String) -> Result<Option<TaskRuntimeSnapshot>> {
        self.runtime_architecture.get_task(task_id).await
    }

    pub async fn list_tasks(&self) -> Result<Vec<TaskRuntimeSnapshot>> {
        self.runtime_architecture.list_tasks().await
    }

    pub async fn list_session_tasks(&self, session_id: String) -> Result<Vec<TaskRuntimeSnapshot>> {
        self.runtime_architecture
            .list_session_tasks(session_id)
            .await
    }

    pub async fn list_task_events(&self, task_id: String) -> Result<Vec<TaskEventDeltaSnapshot>> {
        self.runtime_architecture.list_task_events(task_id).await
    }

    pub async fn list_task_events_after(
        &self,
        task_id: String,
        after_sequence_no: i64,
    ) -> Result<Vec<TaskEventDeltaSnapshot>> {
        self.runtime_architecture
            .list_task_events_after(task_id, after_sequence_no)
            .await
    }

    pub async fn inspect_task(
        &self,
        task_id: String,
        after_sequence_no: i64,
        limit: usize,
    ) -> Result<TaskDiagnosticsSnapshot> {
        self.runtime_architecture
            .inspect_task(task_id, after_sequence_no, limit)
            .await
    }

    pub async fn list_task_tool_calls(&self, task_id: String) -> Result<Vec<ToolCallSnapshot>> {
        self.runtime_architecture
            .list_task_tool_calls(task_id)
            .await
    }

    pub async fn get_tool_output_projection(
        &self,
        tool_call_id: String,
    ) -> Result<Option<ToolOutputContextProjectionRecord>> {
        self.context_projection_store
            .get_tool_output_projection(&tool_call_id)
            .await
    }

    async fn build_replay_events_with_compacted_tool_outputs(
        &self,
        replay_events: &[RuntimeEventRecord],
    ) -> Result<Vec<RuntimeEventRecord>> {
        let mut effective_events = Vec::with_capacity(replay_events.len());
        for event in replay_events {
            if event.event_kind != RuntimeEventKind::ToolCallCompleted {
                effective_events.push(event.clone());
                continue;
            }

            let mut payload: ToolCallCompletedPayload = serde_json::from_str(&event.payload_json)?;
            let Some(projection) = self
                .context_projection_store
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

    pub async fn get_background_job(
        &self,
        background_job_id: String,
    ) -> Result<Option<BackgroundJobSnapshot>> {
        self.runtime_architecture
            .get_background_job(background_job_id)
            .await
    }

    pub async fn list_task_background_jobs(
        &self,
        task_id: String,
    ) -> Result<Vec<BackgroundJobSnapshot>> {
        self.runtime_architecture
            .list_task_background_jobs(task_id)
            .await
    }

    pub async fn run_due_background_jobs_once(
        &self,
        now: OffsetDateTime,
    ) -> Result<SchedulerTickResult> {
        self.runtime_architecture
            .run_due_background_jobs_once(now)
            .await
    }

    pub async fn get_approval_request(
        &self,
        approval_request_id: String,
    ) -> Result<Option<ApprovalRequestSnapshot>> {
        self.runtime_architecture
            .get_approval_request(approval_request_id)
            .await
    }

    pub async fn remember_approval_decision_for_test(
        &self,
        pattern_key: String,
        note: String,
    ) -> Result<()> {
        self.runtime_architecture
            .remember_approval_decision_for_test(pattern_key, note)
            .await
    }

    pub async fn list_remembered_approvals(
        &self,
    ) -> Result<Vec<RememberedApprovalDecisionSnapshot>> {
        self.runtime_architecture.list_remembered_approvals().await
    }

    pub async fn revoke_remembered_approval(&self, remembered_approval_id: String) -> Result<bool> {
        self.runtime_architecture
            .revoke_remembered_approval(remembered_approval_id)
            .await
    }

    pub async fn cancel_task(&self, task_id: String, note: String) -> Result<TaskRuntimeSnapshot> {
        self.runtime_architecture.cancel_task(task_id, note).await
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
        let resolution = self
            .runtime_architecture
            .resolve_approval_response(ApprovalResponseResolutionInput {
                approval_request_id,
                decision,
                note,
                remember_for_profile: options.remember_for_profile,
            })
            .await?;

        if resolution.approval_state == "APPROVED" && resolution.policy_tool_action.is_some() {
            return self.continue_approved_tool_response(resolution).await;
        }

        let task = self
            .runtime_architecture
            .complete_resolved_approval_without_tool_continuation(resolution.clone())
            .await?;
        if is_terminal_task_state(&task.lifecycle_state) {
            self.observe_terminal_approval_task(task.clone()).await?;
        }

        Ok(ApprovalResponseResult {
            approval_request_id: resolution.approval_request_id,
            approval_state: resolution.approval_state,
            task_id: task.task_id.0.to_string(),
            task_lifecycle_state: task.lifecycle_state.as_str().to_owned(),
        })
    }

    pub(crate) async fn continue_approved_tool_response(
        &self,
        resolution: crate::app::core_types::ApprovalResponseResolution,
    ) -> Result<ApprovalResponseResult> {
        ApprovedToolContinuationService::continue_after_approved_tool(self, resolution).await
    }

    pub(crate) async fn observe_terminal_approval_task(&self, task: TaskRecord) -> Result<()> {
        if is_terminal_task_state(&task.lifecycle_state) {
            self.fire_task_outcome_watch_triggers(
                &task.task_id,
                &task.lifecycle_state,
                OffsetDateTime::now_utc(),
            )
            .await?;
            let _ = self.project_terminal_experience_for_task(&task).await;
        }
        Ok(())
    }

    async fn execute_tool_prompt(
        &self,
        session: SessionRecord,
        sequence_start: i64,
        _prompt_text: String,
        executing_task: TaskRecord,
        mut task_events: Vec<TaskEventRecord>,
        tool_prompt: ParsedToolPrompt,
    ) -> Result<SubmitPromptResult> {
        let mut outcome = self
            .runtime_architecture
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
            self.runtime_architecture
                .apply_recommended_tool_transition(self, &session.session_id, executed)
                .await?;
        }
        match &outcome {
            RegisteredToolCallAppOutcome::Executed(executed) => {
                task_events = self
                    .task_event_store
                    .list_task_events(&executed.task.task_id)
                    .await?;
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
                let tool_outcome = self
                    .persist_assistant_turn_and_complete_task(
                        &session.session_id,
                        outcome.task,
                        &mut task_events,
                        &mut next_sequence_no,
                        format!("stub-tool: {}", outcome.tool_result_message.content),
                        "tool result persisted",
                        true,
                    )
                    .await?;

                Ok(SubmitPromptResult {
                    session_id: session.session_id.0.to_string(),
                    lifecycle_state: session.lifecycle_state.as_str().to_owned(),
                    workspace_id: session.workspace_id,
                    assistant_text: tool_outcome.assistant_text,
                    runtime_event_count: tool_outcome.runtime_event_count,
                    last_event_type: Some(tool_outcome.last_event_type),
                    task_id: tool_outcome.task.task_id.0.to_string(),
                    task_lifecycle_state: tool_outcome.task.lifecycle_state.as_str().to_owned(),
                    approval_request_id: None,
                    approval_request_state: None,
                    background_job_id: None,
                    background_job_state: None,
                })
            }
        }
    }

    async fn compact_executed_tool_outcome_for_replay(
        &self,
        session: &SessionRecord,
        outcome: &mut RegisteredToolExecutionOutcome,
    ) -> Result<()> {
        let tool_call = self
            .tool_call_store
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

    async fn create_prompt_approval_request(
        &self,
        session: SessionRecord,
        sequence_start: i64,
        prompt_text: String,
        executing_task: TaskRecord,
        mut task_events: Vec<TaskEventRecord>,
        requested_action: String,
    ) -> Result<SubmitPromptResult> {
        let mut next_sequence_no = sequence_start;
        let now = OffsetDateTime::now_utc();
        let approval = self
            .approval_request_store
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

    async fn load_inline_task_events(&self, task: &TaskRecord) -> Result<Vec<TaskEventRecord>> {
        self.runtime_architecture
            .list_task_event_records(&task.task_id)
            .await
    }

    async fn execute_prepared_approval_prompt(
        &self,
        input: PreparedApprovalPromptRequest,
    ) -> Result<SubmitPromptResult> {
        let PreparedApprovalPromptRequest {
            inline,
            requested_action,
        } = input;
        let task_events = self.load_inline_task_events(&inline.executing_task).await?;
        self.create_prompt_approval_request(
            inline.session,
            inline.next_sequence_no,
            inline.prompt_text,
            inline.executing_task,
            task_events,
            requested_action,
        )
        .await
    }

    async fn register_background_prompt(
        &self,
        session: SessionRecord,
        planned_task: TaskRecord,
        job_type: String,
        payload_json: String,
        sequence_start: i64,
    ) -> Result<SubmitPromptResult> {
        self.runtime_architecture
            .register_background_prompt(
                session,
                planned_task,
                job_type,
                payload_json,
                sequence_start,
            )
            .await
    }

    async fn transition_task(
        &self,
        task: TaskRecord,
        next: TaskLifecycleState,
        reason: &str,
        task_events: &mut Vec<TaskEventRecord>,
    ) -> Result<TaskRecord> {
        let updated = self
            .runtime_architecture
            .transition_task_record(task, next, reason)
            .await?;
        *task_events = self
            .task_event_store
            .list_task_events(&updated.task_id)
            .await?;
        if is_terminal_task_state(&updated.lifecycle_state) {
            let _ = self.project_terminal_experience_for_task(&updated).await;
        }
        Ok(updated)
    }

    async fn project_terminal_experience_for_task(&self, task: &TaskRecord) -> Result<()> {
        if self
            .experience_record_store
            .get_experience_record_for_task(&task.task_id)
            .await?
            .is_some()
        {
            return Ok(());
        }

        let runtime_events = self
            .runtime_event_store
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
            OffsetDateTime::now_utc(),
        )?;
        let experience = self
            .experience_record_store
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
            OffsetDateTime::now_utc(),
        ) {
            self.experience_record_store
                .upsert_learning_intent(intent)
                .await?;
        }
        if let Some(goal) = active_goal {
            self.record_goal_memory_link_idempotent(
                goal.goal_id.clone(),
                GoalMemoryLinkKind::Task,
                task.task_id.0,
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
            self.record_goal_memory_link_idempotent(
                goal.goal_id,
                GoalMemoryLinkKind::ExperienceRecord,
                experience.experience_id.0,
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

    async fn update_skill_effectiveness_for_terminal_task(&self, task: &TaskRecord) -> Result<()> {
        let runtime_events = self
            .runtime_event_store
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
                .skill_registry_store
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
            version.updated_at = OffsetDateTime::now_utc();
            let _ = self
                .skill_registry_store
                .update_skill_version_effectiveness(version)
                .await;
        }

        Ok(())
    }

    async fn project_profile_for_experience(
        &self,
        task: &TaskRecord,
        experience: &ExperienceRecord,
    ) -> Result<()> {
        let profile_key = derive_profile_key(experience, &task.input_text);
        let existing = match profile_key.as_deref() {
            Some(profile_key) => {
                self.profile_fact_store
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
            OffsetDateTime::now_utc(),
        ) else {
            return Ok(());
        };
        let profile_fact = self.profile_fact_store.upsert_profile_fact(update).await?;
        if let Some(goal) = self.active_goal_for_session(&task.session_id).await? {
            self.record_goal_memory_link_idempotent(
                goal.goal_id,
                GoalMemoryLinkKind::ProfileFact,
                profile_fact.profile_fact_id.0,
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
    ) -> Result<()> {
        let Some(dedupe_key) = derive_skill_candidate_dedupe_key(experience, &task.input_text)
        else {
            return Ok(());
        };
        let existing = self
            .skill_candidate_store
            .get_skill_candidate_by_dedupe_key(&dedupe_key)
            .await?;
        let active_profile_facts = self
            .profile_fact_store
            .list_active_profile_facts_for_context(&task.workspace_id, 16)
            .await
            .unwrap_or_default();
        let Some(candidate) = derive_skill_candidate_update(
            existing,
            experience,
            &active_profile_facts,
            &task.input_text,
            OffsetDateTime::now_utc(),
        ) else {
            return Ok(());
        };
        self.skill_candidate_store
            .upsert_skill_candidate(candidate)
            .await?;
        Ok(())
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
    M: ChatModelPort + CapturedMessagesPort,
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
    pub async fn submit_prompt_and_capture_messages(
        &self,
        session_id: String,
        prompt_text: String,
    ) -> Result<Vec<ModelMessage>> {
        self.submit_prompt(session_id, prompt_text).await?;
        Ok(self.chat_model.captured_messages())
    }

    pub fn captured_messages_for_test(&self) -> Vec<ModelMessage> {
        self.chat_model.captured_messages()
    }

    pub fn captured_requests_for_test(&self) -> Vec<ChatCompletionRequest> {
        self.chat_model.captured_requests()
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
    pub fn session(&self) -> SessionAppService<'_, Self> {
        SessionAppService::new(self)
    }

    pub fn task(
        &self,
    ) -> TaskAppService<'_, S, E, T, TE, TC, AR, BJ, N, P, R, X, M, Y, Z, Q, K, H, I, J, L, G, U>
    where
        T: TaskGraphStorePort + TaskDelegationPlanStorePort,
    {
        TaskAppService::new(
            self.runtime_architecture_ref(),
            self.task_store_ref(),
            self,
            self,
        )
    }

    pub fn memory(
        &self,
    ) -> MemoryAppService<'_, S, E, T, TE, TC, AR, BJ, N, P, R, X, M, Y, Z, Q, K, H, I, J, L, G, U>
    {
        MemoryAppService::new(self.runtime_architecture.memory_service())
    }

    pub fn learning(
        &self,
    ) -> LearningAppService<'_, S, E, T, TE, TC, AR, BJ, N, P, R, X, M, Y, Z, Q, K, H, I, J, L, G, U>
    {
        LearningAppService::new(self.runtime_architecture.learning_service())
    }

    pub fn channel(
        &self,
    ) -> ChannelAppService<'_, S, E, T, TE, TC, AR, BJ, N, P, R, X, M, Y, Z, Q, K, H, I, J, L, G, U>
    {
        ChannelAppService::new(self)
    }

    pub fn stewardship(
        &self,
    ) -> StewardshipAppService<
        '_,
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
    > {
        StewardshipAppService::new(self)
    }

    pub fn extensions(
        &self,
    ) -> ExtensionsAppService<
        '_,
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
    > {
        ExtensionsAppService::new(self)
    }

    pub fn autonomy(
        &self,
    ) -> AutonomyAppService<'_, S, E, T, TE, TC, AR, BJ, N, P, R, X, M, Y, Z, Q, K, H, I, J, L, G, U>
    {
        AutonomyAppService::new(self.runtime_architecture.autonomy_service())
    }
}

#[async_trait]
impl<S, E, T, TE, TC, AR, BJ, N, P, R, X, M, Y, Z, Q, K, H, I, J, L, G, U> ExtensionsRuntimeFacade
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
    async fn list_extensions(&self) -> Result<ExtensionsCatalogSnapshot> {
        SessionRuntimeAppService::list_extensions(self).await
    }

    async fn refresh_remote_registry(
        &self,
        registry_id: String,
    ) -> Result<RemoteRegistryRefreshSnapshot> {
        self.runtime_architecture
            .refresh_remote_registry(registry_id)
            .await
    }

    async fn list_remote_registries(&self) -> Result<Vec<RemoteRegistrySourceOperatorSnapshot>> {
        self.runtime_architecture.list_remote_registries().await
    }

    async fn inspect_remote_registry(
        &self,
        registry_id: String,
    ) -> Result<Option<RemoteRegistrySourceOperatorSnapshot>> {
        self.runtime_architecture
            .inspect_remote_registry(registry_id)
            .await
    }

    async fn list_remote_catalog_entries(
        &self,
        registry_id: String,
    ) -> Result<Vec<RemoteCatalogEntryOperatorSnapshot>> {
        self.runtime_architecture
            .list_remote_catalog_entries(registry_id)
            .await
    }

    async fn inspect_remote_catalog_entry(
        &self,
        registry_id: String,
        entry_id: String,
    ) -> Result<Option<RemoteCatalogEntryOperatorSnapshot>> {
        self.runtime_architecture
            .inspect_remote_catalog_entry(registry_id, entry_id)
            .await
    }

    async fn list_skill_packages(&self) -> Result<Vec<SkillPackageSummarySnapshot>> {
        self.runtime_architecture.list_skill_packages().await
    }

    async fn open_remote_registry_install_review(
        &self,
        registry_id: String,
        entry_id: String,
    ) -> Result<RemoteRegistryInstallReviewSnapshot> {
        self.runtime_architecture
            .open_remote_registry_install_review(registry_id, entry_id)
            .await
    }

    async fn approve_remote_registry_install_review(
        &self,
        review_id: String,
        reviewed_by: String,
        review_note: String,
    ) -> Result<RemoteRegistryInstallReviewSnapshot> {
        self.runtime_architecture
            .approve_remote_registry_install_review(review_id, reviewed_by, review_note)
            .await
    }

    async fn reject_remote_registry_install_review(
        &self,
        review_id: String,
        reviewed_by: String,
        review_note: String,
    ) -> Result<RemoteRegistryInstallReviewSnapshot> {
        self.runtime_architecture
            .reject_remote_registry_install_review(review_id, reviewed_by, review_note)
            .await
    }

    async fn list_remote_registry_staged_proposals(
        &self,
    ) -> Result<Vec<RemoteRegistryStagedProposalSnapshot>> {
        self.runtime_architecture
            .list_remote_registry_staged_proposals()
            .await
    }

    async fn inspect_skill_package(
        &self,
        skill_name: String,
    ) -> Result<SkillPackageInspectSnapshot> {
        self.runtime_architecture
            .inspect_skill_package(skill_name)
            .await
    }

    async fn view_skill_package_file(
        &self,
        skill_name: String,
        relative_path: String,
    ) -> Result<SkillPackageFileViewSnapshot> {
        self.runtime_architecture
            .view_skill_package_file(skill_name, relative_path)
            .await
    }

    async fn disable_skill_package(
        &self,
        skill_name: String,
        reason: Option<String>,
    ) -> Result<SkillPackageStateSnapshot> {
        self.runtime_architecture
            .disable_skill_package(skill_name, reason)
            .await
    }

    async fn enable_skill_package(&self, skill_name: String) -> Result<SkillPackageStateSnapshot> {
        self.runtime_architecture
            .enable_skill_package(skill_name)
            .await
    }

    async fn explain_skill_package(
        &self,
        skill_name: String,
    ) -> Result<SkillPackageExplanationSnapshot> {
        self.runtime_architecture
            .explain_skill_package(skill_name)
            .await
    }

    async fn inspect_skill_package_readiness(&self) -> Result<SkillPackageReadinessSnapshot> {
        self.runtime_architecture
            .inspect_skill_package_readiness()
            .await
    }

    async fn inspect_local_executable_source_readiness_checks(
        &self,
    ) -> Result<Vec<ReadinessCheckSnapshot>> {
        self.runtime_architecture
            .inspect_local_executable_source_readiness_checks()
            .await
    }

    async fn list_executable_source_lifecycles(
        &self,
    ) -> Result<Vec<ExecutableSourceLifecycleSnapshot>> {
        self.runtime_architecture
            .list_executable_source_lifecycles()
            .await
    }

    async fn inspect_executable_source_lifecycle(
        &self,
        source_kind: String,
        source_id: String,
    ) -> Result<ExecutableSourceLifecycleSnapshot> {
        self.runtime_architecture
            .inspect_executable_source_lifecycle(source_kind, source_id)
            .await
    }

    async fn enable_executable_source(
        &self,
        source_kind: String,
        source_id: String,
    ) -> Result<ExecutableSourceLifecycleEvidence> {
        self.runtime_architecture
            .enable_executable_source(source_kind, source_id)
            .await
    }

    async fn disable_executable_source(
        &self,
        source_kind: String,
        source_id: String,
        reason: Option<String>,
    ) -> Result<ExecutableSourceLifecycleEvidence> {
        self.runtime_architecture
            .disable_executable_source(source_kind, source_id, reason)
            .await
    }

    async fn degrade_executable_source(
        &self,
        source_kind: String,
        source_id: String,
        reason: String,
    ) -> Result<ExecutableSourceLifecycleEvidence> {
        self.runtime_architecture
            .degrade_executable_source(source_kind, source_id, reason)
            .await
    }

    async fn recover_executable_source(
        &self,
        source_kind: String,
        source_id: String,
    ) -> Result<ExecutableSourceLifecycleEvidence> {
        self.runtime_architecture
            .recover_executable_source(source_kind, source_id)
            .await
    }

    async fn record_executable_source_rollback_evidence(
        &self,
        request: ExecutableSourceRollbackEvidenceRequest,
    ) -> Result<ExecutableSourceLifecycleEvidence> {
        self.runtime_architecture
            .record_executable_source_rollback_evidence(request)
            .await
    }
}

#[async_trait]
impl<S, E, T, TE, TC, AR, BJ, N, P, R, X, M, Y, Z, Q, K, H, I, J, L, G, U> ChannelRuntimeFacade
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
    async fn ensure_builtin_channel_seeds(&self) -> Result<Vec<ChannelSnapshot>> {
        SessionRuntimeAppService::ensure_builtin_channel_seeds(self).await
    }

    async fn list_channels(&self) -> Result<Vec<ChannelSnapshot>> {
        SessionRuntimeAppService::list_channels(self).await
    }

    async fn enable_channel_by_adapter_id(&self, adapter_id: &str) -> Result<ChannelSnapshot> {
        SessionRuntimeAppService::enable_channel_by_adapter_id(self, adapter_id).await
    }

    async fn disable_channel_by_adapter_id(&self, adapter_id: &str) -> Result<ChannelSnapshot> {
        SessionRuntimeAppService::disable_channel_by_adapter_id(self, adapter_id).await
    }

    async fn test_channel_transport(
        &self,
        adapter_id: &str,
    ) -> Result<ChannelTransportTestSnapshot> {
        SessionRuntimeAppService::test_channel_transport(self, adapter_id).await
    }

    async fn poll_channel_transport(
        &self,
        adapter_id: &str,
        cursor: Option<String>,
        limit: usize,
    ) -> Result<ChannelTransportPollSnapshot> {
        SessionRuntimeAppService::poll_channel_transport(self, adapter_id, cursor, limit).await
    }

    async fn submit_channel_ingress(
        &self,
        request: ChannelIngressRequest,
    ) -> Result<ChannelIngressResult> {
        SessionRuntimeAppService::submit_channel_ingress(self, request).await
    }

    async fn upsert_feishu_channel_config(
        &self,
        config: FeishuChannelConfig,
    ) -> Result<FeishuChannelConfig> {
        SessionRuntimeAppService::upsert_feishu_channel_config(self, config).await
    }

    async fn submit_feishu_callback_ingress(
        &self,
        request: FeishuCallbackIngressRequest,
        verifier: &(dyn FeishuCallbackVerifierPort + Send + Sync),
    ) -> Result<FeishuCallbackIngressResult> {
        SessionRuntimeAppService::submit_feishu_callback_ingress(self, request, verifier).await
    }

    async fn run_feishu_transport_check(
        &self,
        request: FeishuTransportCheckRequest,
        transport: &(dyn FeishuOutboundTransportPort + Send + Sync),
    ) -> Result<FeishuTransportCheckSnapshot> {
        SessionRuntimeAppService::run_feishu_transport_check(self, request, transport).await
    }

    async fn list_channel_identity_bindings(
        &self,
        adapter_id: Option<&str>,
    ) -> Result<Vec<ChannelIdentityBindingSnapshot>> {
        SessionRuntimeAppService::list_channel_identity_bindings(self, adapter_id).await
    }

    async fn approve_channel_binding(
        &self,
        request: ChannelBindingReviewRequest,
    ) -> Result<ChannelBindingDecisionSnapshot> {
        SessionRuntimeAppService::approve_channel_binding(self, request).await
    }

    async fn reject_channel_binding(
        &self,
        request: ChannelBindingReviewRequest,
    ) -> Result<ChannelBindingDecisionSnapshot> {
        SessionRuntimeAppService::reject_channel_binding(self, request).await
    }

    async fn reset_channel_identity_binding(
        &self,
        binding_id: &str,
        reason: String,
        operator_id: String,
    ) -> Result<Option<ChannelIdentityBindingSnapshot>> {
        SessionRuntimeAppService::reset_channel_identity_binding(
            self,
            binding_id,
            reason,
            operator_id,
        )
        .await
    }

    async fn reset_channel_thread_binding(
        &self,
        binding_id: &str,
        reason: String,
        operator_id: String,
    ) -> Result<Option<ChannelThreadBindingSnapshot>> {
        SessionRuntimeAppService::reset_channel_thread_binding(
            self,
            binding_id,
            reason,
            operator_id,
        )
        .await
    }

    async fn rebind_channel_thread(
        &self,
        binding_id: &str,
        session_id: &str,
        workspace_id: String,
        reason: String,
        operator_id: String,
    ) -> Result<Option<ChannelThreadBindingSnapshot>> {
        SessionRuntimeAppService::rebind_channel_thread(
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
    ) -> Result<Vec<ChannelThreadBindingSnapshot>> {
        SessionRuntimeAppService::list_channel_thread_bindings(self, adapter_id).await
    }

    async fn list_channel_binding_decisions(
        &self,
        adapter_id: &str,
        limit: usize,
    ) -> Result<Vec<ChannelBindingDecisionSnapshot>> {
        SessionRuntimeAppService::list_channel_binding_decisions(self, Some(adapter_id), limit)
            .await
    }

    async fn list_channel_ingress_diagnostics(
        &self,
        adapter_id: &str,
        limit: usize,
    ) -> Result<Vec<ChannelIngressDiagnosticSnapshot>> {
        SessionRuntimeAppService::list_channel_ingress_diagnostics(self, Some(adapter_id), limit)
            .await
    }

    async fn queue_channel_assistant_response(
        &self,
        task_id: &str,
        payload_json: String,
    ) -> Result<QueuedChannelDeliverySnapshot> {
        SessionRuntimeAppService::queue_channel_assistant_response(self, task_id, payload_json)
            .await
    }

    async fn list_channel_delivery_attempts(
        &self,
        limit: usize,
    ) -> Result<Vec<ChannelDeliveryAttemptSnapshot>> {
        SessionRuntimeAppService::list_channel_delivery_attempts(self, limit).await
    }

    async fn tick_channel_delivery(&self, limit: usize) -> Result<ChannelDeliveryTickResult> {
        SessionRuntimeAppService::tick_channel_delivery(self, limit).await
    }

    async fn tick_channel_transport_delivery(
        &self,
        adapter_id: &str,
        limit: usize,
    ) -> Result<ChannelDeliveryTickResult> {
        SessionRuntimeAppService::tick_channel_transport_delivery(self, adapter_id, limit).await
    }

    async fn tick_feishu_delivery(
        &self,
        adapter_id: &str,
        limit: usize,
        transport: &(dyn FeishuOutboundTransportPort + Send + Sync),
    ) -> Result<ChannelDeliveryTickResult> {
        SessionRuntimeAppService::tick_feishu_delivery(self, adapter_id, limit, transport).await
    }
}

#[async_trait]
impl<S, E, T, TE, TC, AR, BJ, N, P, R, X, M, Y, Z, Q, K, H, I, J, L, G, U>
    DraftFollowUpResumeHandoff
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
    async fn execute_draft_resume(
        &self,
        follow_up: FollowUpTask,
        goal: StewardshipGoal,
        request: DraftFollowUpResumeRequest,
    ) -> Result<DraftFollowUpResumeSnapshot> {
        self.execute_draft_resume_handoff(follow_up, goal, request)
            .await
    }
}

#[async_trait]
impl<S, E, T, TE, TC, AR, BJ, N, P, R, X, M, Y, Z, Q, K, H, I, J, L, G, U>
    ScheduledAutomationHandoff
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
    async fn create_scheduled_automation_approval_request(
        &self,
        goal: &StewardshipGoal,
        follow_up: &FollowUpTask,
        trigger: &WatchTrigger,
        schedule_intent: Option<&ScheduleIntent>,
        dedupe_key: &str,
        now: OffsetDateTime,
    ) -> Result<String> {
        self.runtime_architecture
            .create_scheduled_automation_approval_request(
                goal,
                follow_up,
                trigger,
                schedule_intent,
                dedupe_key,
                now,
            )
            .await
    }

    async fn execute_scoped_scheduled_channel_send(
        &self,
        goal: &StewardshipGoal,
        follow_up: &FollowUpTask,
        trigger: &WatchTrigger,
        schedule_intent: &ScheduleIntent,
        dedupe_key: &str,
        now: OffsetDateTime,
    ) -> Result<ScheduledAutomationRun> {
        self.runtime_architecture
            .execute_scoped_scheduled_channel_send(
                goal,
                follow_up,
                trigger,
                schedule_intent,
                dedupe_key,
                now,
            )
            .await
    }

    async fn execute_scoped_scheduled_tool_execution(
        &self,
        goal: &StewardshipGoal,
        follow_up: &FollowUpTask,
        trigger: &WatchTrigger,
        schedule_intent: &ScheduleIntent,
        dedupe_key: &str,
        now: OffsetDateTime,
    ) -> Result<ScheduledAutomationRun> {
        self.runtime_architecture
            .execute_scoped_scheduled_tool_execution(
                self,
                self,
                goal,
                follow_up,
                trigger,
                schedule_intent,
                dedupe_key,
                now,
            )
            .await
    }
}

#[async_trait]
impl<S, E, T, TE, TC, AR, BJ, N, P, R, X, M, Y, Z, Q, K, H, I, J, L, G, U> StewardshipRuntimeFacade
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
    async fn create_stewardship_goal(
        &self,
        request: CreateStewardshipGoalRequest,
    ) -> Result<StewardshipGoalSnapshot> {
        SessionRuntimeAppService::create_stewardship_goal(self, request).await
    }

    async fn list_stewardship_goals(
        &self,
        state: Option<String>,
        limit: usize,
    ) -> Result<Vec<StewardshipGoalSnapshot>> {
        SessionRuntimeAppService::list_stewardship_goals(self, state, limit).await
    }

    async fn get_stewardship_goal(&self, goal_id: &str) -> Result<Option<StewardshipGoalSnapshot>> {
        SessionRuntimeAppService::get_stewardship_goal(self, goal_id).await
    }

    async fn close_stewardship_goal(
        &self,
        goal_id: &str,
        close_reason: String,
    ) -> Result<Option<StewardshipGoalSnapshot>> {
        SessionRuntimeAppService::close_stewardship_goal(self, goal_id, close_reason).await
    }

    async fn create_follow_up(
        &self,
        request: CreateFollowUpRequest,
    ) -> Result<FollowUpTaskSnapshot> {
        SessionRuntimeAppService::create_follow_up(self, request).await
    }

    async fn create_schedule_intent(
        &self,
        request: CreateScheduleIntentRequest,
    ) -> Result<ScheduleIntentSnapshot> {
        SessionRuntimeAppService::create_schedule_intent(self, request).await
    }

    async fn list_schedule_intents(
        &self,
        workspace_id: &str,
        state: Option<String>,
        limit: usize,
    ) -> Result<Vec<ScheduleIntentSnapshot>> {
        SessionRuntimeAppService::list_schedule_intents(self, workspace_id, state, limit).await
    }

    async fn get_schedule_intent(
        &self,
        schedule_intent_id: &str,
    ) -> Result<Option<ScheduleIntentSnapshot>> {
        SessionRuntimeAppService::get_schedule_intent(self, schedule_intent_id).await
    }

    async fn preview_schedule(
        &self,
        request: PreviewScheduleRequest,
    ) -> Result<Option<ScheduleRunPreviewSnapshot>> {
        SessionRuntimeAppService::preview_schedule(self, request).await
    }

    async fn list_upcoming_schedules(
        &self,
        request: ListUpcomingSchedulesRequest,
    ) -> Result<Vec<ScheduleRunPreviewSnapshot>> {
        SessionRuntimeAppService::list_upcoming_schedules(self, request).await
    }

    async fn cancel_schedule_intent(
        &self,
        schedule_intent_id: &str,
        reason: String,
    ) -> Result<Option<ScheduleIntentSnapshot>> {
        SessionRuntimeAppService::cancel_schedule_intent(self, schedule_intent_id, reason).await
    }

    async fn approve_schedule_intent(
        &self,
        schedule_intent_id: &str,
        review_note: String,
    ) -> Result<Option<ScheduleIntentSnapshot>> {
        SessionRuntimeAppService::approve_schedule_intent(self, schedule_intent_id, review_note)
            .await
    }

    async fn reject_schedule_intent(
        &self,
        request: RejectScheduleIntentRequest,
    ) -> Result<Option<ScheduleIntentSnapshot>> {
        SessionRuntimeAppService::reject_schedule_intent(self, request).await
    }

    async fn activate_schedule_intent(
        &self,
        request: ActivateScheduleIntentRequest,
    ) -> Result<ActivateScheduleIntentResult> {
        SessionRuntimeAppService::activate_schedule_intent(self, request).await
    }

    async fn list_follow_ups_for_goal(
        &self,
        goal_id: &str,
        limit: usize,
    ) -> Result<Vec<FollowUpTaskSnapshot>> {
        SessionRuntimeAppService::list_follow_ups_for_goal(self, goal_id, limit).await
    }

    async fn get_follow_up(&self, follow_up_task_id: &str) -> Result<Option<FollowUpTaskSnapshot>> {
        SessionRuntimeAppService::get_follow_up(self, follow_up_task_id).await
    }

    async fn cancel_follow_up(
        &self,
        follow_up_task_id: &str,
        reason: String,
    ) -> Result<Option<FollowUpTaskSnapshot>> {
        SessionRuntimeAppService::cancel_follow_up(self, follow_up_task_id, reason)
            .await
            .map(Some)
    }

    async fn explain_follow_up(&self, follow_up_task_id: &str) -> Result<String> {
        SessionRuntimeAppService::explain_follow_up(self, follow_up_task_id).await
    }

    async fn create_watch_trigger(
        &self,
        request: CreateWatchTriggerRequest,
    ) -> Result<WatchTriggerSnapshot> {
        SessionRuntimeAppService::create_watch_trigger(self, request).await
    }

    async fn list_watch_triggers_for_goal(
        &self,
        goal_id: &str,
        limit: usize,
    ) -> Result<Vec<WatchTriggerSnapshot>> {
        SessionRuntimeAppService::list_watch_triggers_for_goal(self, goal_id, limit).await
    }

    async fn get_watch_trigger(
        &self,
        watch_trigger_id: &str,
    ) -> Result<Option<WatchTriggerSnapshot>> {
        SessionRuntimeAppService::get_watch_trigger(self, watch_trigger_id).await
    }

    async fn pause_recurring_trigger(
        &self,
        request: PauseRecurringTriggerRequest,
    ) -> Result<Option<WatchTriggerSnapshot>> {
        SessionRuntimeAppService::pause_recurring_trigger(self, request).await
    }

    async fn resume_recurring_trigger(
        &self,
        request: ResumeRecurringTriggerRequest,
    ) -> Result<Option<WatchTriggerSnapshot>> {
        SessionRuntimeAppService::resume_recurring_trigger(self, request).await
    }

    async fn cancel_recurring_trigger(
        &self,
        request: CancelRecurringTriggerRequest,
    ) -> Result<Option<WatchTriggerSnapshot>> {
        SessionRuntimeAppService::cancel_recurring_trigger(self, request).await
    }

    async fn evaluate_follow_up_triggers(
        &self,
        now: OffsetDateTime,
        limit: usize,
    ) -> Result<FollowUpSchedulerTickResult> {
        SessionRuntimeAppService::evaluate_follow_up_triggers(self, now, limit).await
    }

    async fn execute_scheduled_automation_runs(
        &self,
        request: ExecuteScheduledAutomationRunsRequest,
    ) -> Result<ScheduledAutomationTickResult> {
        SessionRuntimeAppService::execute_scheduled_automation_runs(self, request).await
    }

    async fn manual_resume_follow_up(
        &self,
        follow_up_task_id: &str,
        reason: String,
    ) -> Result<FollowUpTaskSnapshot> {
        SessionRuntimeAppService::manual_resume_follow_up(self, follow_up_task_id, reason).await
    }

    async fn draft_resume_follow_up(
        &self,
        request: DraftFollowUpResumeRequest,
    ) -> Result<DraftFollowUpResumeSnapshot> {
        SessionRuntimeAppService::draft_resume_follow_up(self, request).await
    }

    async fn list_ready_follow_ups(&self, limit: usize) -> Result<Vec<FollowUpTaskSnapshot>> {
        SessionRuntimeAppService::list_ready_follow_ups(self, limit).await
    }

    async fn link_task_to_goal_memory(
        &self,
        goal_id: &str,
        task_id: &str,
        source_description: String,
    ) -> Result<GoalMemoryLinkSnapshot> {
        SessionRuntimeAppService::link_task_to_goal_memory(
            self,
            goal_id,
            task_id,
            source_description,
        )
        .await
    }

    async fn link_experience_to_goal_memory(
        &self,
        goal_id: &str,
        experience_id: &str,
        source_description: String,
    ) -> Result<GoalMemoryLinkSnapshot> {
        SessionRuntimeAppService::link_experience_to_goal_memory(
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
    ) -> Result<GoalMemoryLinkSnapshot> {
        SessionRuntimeAppService::link_memory_evidence_chunk_to_goal_memory(self, goal_id, chunk_id)
            .await
    }

    async fn link_profile_fact_to_goal_memory(
        &self,
        goal_id: &str,
        profile_fact_id: &str,
        source_description: String,
    ) -> Result<GoalMemoryLinkSnapshot> {
        SessionRuntimeAppService::link_profile_fact_to_goal_memory(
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
    ) -> Result<GoalMemoryLinkSnapshot> {
        SessionRuntimeAppService::link_skill_version_to_goal_memory(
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
    ) -> Result<Vec<GoalMemoryLinkSnapshot>> {
        SessionRuntimeAppService::list_goal_memory_links(self, goal_id, limit).await
    }
}

#[async_trait]
impl<S, E, T, TE, TC, AR, BJ, N, P, R, X, M, Y, Z, Q, K, H, I, J, L, G, U>
    ApprovedToolContinuationRunner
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
    H: ExperienceRecordStorePort + LearningIntentStorePort + Sync,
    I: ProfileFactStorePort,
    J: SkillCandidateStorePort,
    L: SkillRegistryStorePort,
    G: GatewayBindingStorePort + ChannelStorePort,
    U: StewardshipStorePort + AutonomyStorePort,
{
    async fn continue_approved_tool_response(
        &self,
        resolution: ApprovalResponseResolution,
    ) -> Result<ApprovalResponseResult> {
        SessionRuntimeAppService::continue_approved_tool_response(self, resolution).await
    }
}

#[async_trait]
impl<S, E, T, TE, TC, AR, BJ, N, P, R, X, M, Y, Z, Q, K, H, I, J, L, G, U> TaskTerminalObserver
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
    H: ExperienceRecordStorePort + LearningIntentStorePort + Sync,
    I: ProfileFactStorePort,
    J: SkillCandidateStorePort,
    L: SkillRegistryStorePort,
    G: GatewayBindingStorePort + ChannelStorePort,
    U: StewardshipStorePort + AutonomyStorePort,
{
    async fn observe_terminal_approval_task(
        &self,
        task: zen_agent_domain::TaskRecord,
    ) -> Result<()> {
        SessionRuntimeAppService::observe_terminal_approval_task(self, task).await
    }
}

#[async_trait]
impl<S, E, T, TE, TC, AR, BJ, N, P, R, X, M, Y, Z, Q, K, H, I, J, L, G, U>
    AggregatedDiagnosticsReader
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
    H: ExperienceRecordStorePort + LearningIntentStorePort + Sync,
    I: ProfileFactStorePort,
    J: SkillCandidateStorePort,
    L: SkillRegistryStorePort,
    G: GatewayBindingStorePort + ChannelStorePort,
    U: StewardshipStorePort + AutonomyStorePort,
{
    async fn inspect_aggregated_diagnostics_for_session(
        &self,
        session_id: String,
        limit: usize,
    ) -> Result<AggregatedDiagnosticsSnapshot> {
        let _ = (session_id, limit);
        Err(anyhow!(
            "session aggregated diagnostics are owned by DiagnosticsService"
        ))
    }
}

#[async_trait]
impl<S, E, T, TE, TC, AR, BJ, N, P, R, X, M, Y, Z, Q, K, H, I, J, L, G, U> SessionDiagnosticsReader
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
    H: ExperienceRecordStorePort + LearningIntentStorePort + Sync,
    I: ProfileFactStorePort,
    J: SkillCandidateStorePort,
    L: SkillRegistryStorePort,
    G: GatewayBindingStorePort + ChannelStorePort,
    U: StewardshipStorePort + AutonomyStorePort,
{
    async fn inspect_session_diagnostics(
        &self,
        session_id: &str,
    ) -> Result<SessionDiagnosticsSnapshot> {
        SessionRuntimeAppService::inspect_session(self, session_id.to_owned(), 0, 50).await
    }
}

#[async_trait]
impl<S, E, T, TE, TC, AR, BJ, N, P, R, X, M, Y, Z, Q, K, H, I, J, L, G, U> SessionAppRuntimePort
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
    H: ExperienceRecordStorePort + LearningIntentStorePort + Sync,
    I: ProfileFactStorePort,
    J: SkillCandidateStorePort,
    L: SkillRegistryStorePort,
    G: GatewayBindingStorePort + ChannelStorePort,
    U: StewardshipStorePort + AutonomyStorePort,
{
    async fn get_session(&self, session_id: String) -> Result<Option<SessionRuntimeSnapshot>> {
        SessionRuntimeAppService::get_session(self, session_id).await
    }

    async fn submit_prompt(
        &self,
        session_id: String,
        prompt_text: String,
    ) -> Result<SubmitPromptResult> {
        SessionRuntimeAppService::submit_prompt(self, session_id, prompt_text).await
    }

    async fn submit_prompt_with_skills(
        &self,
        session_id: String,
        prompt_text: String,
        skill_names: Vec<String>,
    ) -> Result<SubmitPromptResult> {
        SessionRuntimeAppService::submit_prompt_with_skills(
            self,
            session_id,
            prompt_text,
            skill_names,
        )
        .await
    }

    async fn interrupt_session(&self, session_id: String) -> Result<InterruptSessionResult> {
        SessionRuntimeAppService::interrupt_session(self, session_id).await
    }

    async fn resume_session(&self, session_id: String) -> Result<ResumeSessionResult> {
        SessionRuntimeAppService::resume_session(self, session_id).await
    }

    async fn get_session_transcript(
        &self,
        session_id: String,
    ) -> Result<SessionTranscriptSnapshot> {
        SessionRuntimeAppService::get_session_transcript(self, session_id).await
    }

    async fn list_runtime_events_after(
        &self,
        session_id: String,
        after_sequence_no: i64,
    ) -> Result<Vec<RuntimeEventDeltaSnapshot>> {
        SessionRuntimeAppService::list_runtime_events_after(self, session_id, after_sequence_no)
            .await
    }

    async fn list_runtime_events_after_bounded(
        &self,
        session_id: String,
        after_sequence_no: i64,
        limit: usize,
    ) -> Result<Vec<RuntimeEventDeltaSnapshot>> {
        SessionRuntimeAppService::list_runtime_events_after_bounded(
            self,
            session_id,
            after_sequence_no,
            limit,
        )
        .await
    }

    async fn get_session_budget_usage(&self, session_id: String) -> Result<BudgetUsageAppSnapshot> {
        SessionRuntimeAppService::get_session_budget_usage(self, session_id).await
    }

    async fn inspect_session(
        &self,
        session_id: String,
        after_sequence_no: i64,
        limit: usize,
    ) -> Result<SessionDiagnosticsSnapshot> {
        SessionRuntimeAppService::inspect_session(self, session_id, after_sequence_no, limit).await
    }

    async fn inspect_session_diagnostics(
        &self,
        session_id: &str,
    ) -> Result<SessionDiagnosticsSnapshot> {
        SessionRuntimeAppService::inspect_session_diagnostics(self, session_id).await
    }

    fn disable_skill_package_for_test(&self, skill_name: String) {
        SessionRuntimeAppService::disable_skill_package_for_test(self, skill_name);
    }
}

#[async_trait(?Send)]
impl<S, E, T, TE, TC, AR, BJ, N, P, R, X, M, Y, Z, Q, K, H, I, J, L, G, U> SessionCaptureRuntimePort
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
    M: ChatModelPort + CapturedMessagesPort,
    Y: PolicyEvaluatorPort,
    Z: BudgetLedgerPort,
    Q: SandboxProfileCatalogPort,
    K: ExtensionCatalogPort,
    H: ExperienceRecordStorePort + LearningIntentStorePort + Sync,
    I: ProfileFactStorePort,
    J: SkillCandidateStorePort,
    L: SkillRegistryStorePort,
    G: GatewayBindingStorePort + ChannelStorePort,
    U: StewardshipStorePort + AutonomyStorePort,
{
    async fn submit_prompt_and_capture_messages(
        &self,
        session_id: String,
        prompt_text: String,
    ) -> Result<Vec<ModelMessage>> {
        SessionRuntimeAppService::submit_prompt_and_capture_messages(self, session_id, prompt_text)
            .await
    }

    fn captured_messages_for_test(&self) -> Vec<ModelMessage> {
        SessionRuntimeAppService::captured_messages_for_test(self)
    }

    fn captured_requests_for_test(&self) -> Vec<ChatCompletionRequest> {
        SessionRuntimeAppService::captured_requests_for_test(self)
    }
}

fn build_experience_snapshot(record: ExperienceRecord) -> ExperienceRecordSnapshot {
    ExperienceRecordSnapshot {
        experience_id: record.experience_id.0.to_string(),
        session_id: record.session_id.0.to_string(),
        task_id: record.task_id.0.to_string(),
        outcome: record.outcome.as_str().to_owned(),
        extraction_status: record.extraction_status.as_str().to_owned(),
        source_first_sequence_no: record.source_first_sequence_no,
        source_last_sequence_no: record.source_last_sequence_no,
        summary: record.summary,
        signals: record
            .signals
            .into_iter()
            .map(|signal| signal.kind.as_str().to_owned())
            .collect(),
        confidence: record.confidence,
    }
}

fn build_learning_intent_snapshot(intent: LearningIntent) -> LearningIntentSnapshot {
    LearningIntentSnapshot {
        learning_intent_id: intent.learning_intent_id.0.to_string(),
        workspace_id: intent.workspace_id,
        kind: intent.kind.as_str().to_owned(),
        proposed_content: intent.proposed_content,
        confidence: intent.confidence,
        risk_label: intent.risk_label.as_str().to_owned(),
        dedupe_key: intent.dedupe_key,
        review_state: intent.review_state.as_str().to_owned(),
        source_session_id: intent.source_session_id.map(|id| id.0.to_string()),
        source_task_id: intent.source_task_id.map(|id| id.0.to_string()),
        source_goal_id: intent.source_goal_id,
        source_links: intent
            .source_links
            .into_iter()
            .map(|source| LearningIntentSourceSnapshot {
                source_kind: source.source_kind.as_str().to_owned(),
                source_id: source.source_id,
            })
            .collect(),
        route_result: intent
            .route_result
            .map(|route| LearningIntentRouteResultSnapshot {
                target: route.target.as_str().to_owned(),
                target_id: route.target_id,
                status: route.status,
                degraded_reason: route.degraded_reason,
            }),
    }
}

fn build_profile_fact_snapshot(fact: ProfileFact) -> ProfileFactSnapshot {
    ProfileFactSnapshot {
        profile_fact_id: fact.profile_fact_id.0.to_string(),
        profile_key: fact.profile_key,
        workspace_id: fact.workspace_id,
        kind: fact.kind.as_str().to_owned(),
        scope: fact.scope.as_str().to_owned(),
        state: fact.state.as_str().to_owned(),
        value: fact.value,
        explanation: fact.explanation,
        confidence: fact.confidence,
        stable_evidence_count: fact.stable_evidence_count,
        source_experience_ids: fact
            .source_experience_ids
            .into_iter()
            .map(|id| id.0.to_string())
            .collect(),
        disabled_reason: fact.disabled_reason,
    }
}

fn derive_profile_key(experience: &ExperienceRecord, task_input_text: &str) -> Option<String> {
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

fn first_experience_source_id(intent: &LearningIntent) -> Option<ExperienceRecordId> {
    intent
        .source_links
        .iter()
        .find(|source| source.source_kind == LearningIntentSourceKind::ExperienceRecord)
        .and_then(|source| Uuid::parse_str(&source.source_id).ok())
        .map(ExperienceRecordId)
}

fn degraded_learning_route(
    target: LearningIntentRouteTarget,
    reason: impl Into<String>,
) -> LearningIntentRouteResult {
    LearningIntentRouteResult {
        target,
        target_id: None,
        status: "DEGRADED".to_owned(),
        degraded_reason: Some(reason.into()),
    }
}

fn build_recovery_note(
    prompt_context: &crate::session::workflow::replay::SessionPromptContext,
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

fn build_draft_resume_prompt(
    goal: &StewardshipGoal,
    follow_up: &FollowUpTask,
    trigger: &FollowUpTriggerEvidence,
    channel_evidence: Option<&ChannelPromptEvidenceSnapshot>,
) -> String {
    let mut prompt = format!(
        concat!(
            "DRAFT FOLLOW-UP RESUME\n",
            "goal_id: {}\n",
            "goal_title: {}\n",
            "follow_up_task_id: {}\n",
            "action_summary: {}\n",
            "ready_reason: {}\n",
            "trigger_kind: {}\n",
            "trigger_evidence: {}\n",
            "Create an operator-visible draft reply. Do not execute tools. Do not send externally."
        ),
        goal.goal_id.0,
        goal.title,
        follow_up.follow_up_task_id.0,
        follow_up.action_summary,
        follow_up.ready_reason,
        trigger.trigger_kind,
        trigger.trigger_evidence,
    );
    if let Some(channel_evidence) = channel_evidence {
        prompt.push_str(&format!(
            "\nchannel_adapter_id: {}\nexternal_thread_id: {}\nexternal_message_id: {}",
            channel_evidence.adapter_id,
            channel_evidence.external_thread_id,
            channel_evidence.external_message_id
        ));
    }
    prompt
}

pub(crate) fn scheduled_automation_dedupe_key(trigger: &WatchTrigger) -> String {
    format!(
        "WATCH_TRIGGER:{}:RUN:{}",
        trigger.watch_trigger_id.0, trigger.run_count
    )
}

#[allow(dead_code)]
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

#[allow(dead_code)]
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

fn is_terminal_task_state(state: &TaskLifecycleState) -> bool {
    matches!(
        state,
        TaskLifecycleState::Completed | TaskLifecycleState::Failed | TaskLifecycleState::Canceled
    )
}

#[async_trait]
impl<S, E, T, TE, TC, AR, BJ, N, P, R, X, M, Y, Z, Q, K, H, I, J, L, G, U>
    ModelChatRequestRuntimePort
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
    H: ExperienceRecordStorePort + LearningIntentStorePort + Sync,
    I: ProfileFactStorePort,
    J: SkillCandidateStorePort,
    L: SkillRegistryStorePort,
    G: GatewayBindingStorePort + ChannelStorePort,
    U: StewardshipStorePort + AutonomyStorePort,
{
    fn model_supports_streaming(&self) -> bool {
        self.chat_model.supports_streaming()
    }

    async fn complete_model_request(
        &self,
        request: ChatCompletionRequest,
    ) -> Result<ChatCompletionResult> {
        self.chat_model.complete(request).await
    }

    async fn stream_model_request(
        &self,
        request: ChatCompletionRequest,
    ) -> Result<zen_agent_ports::ChatModelStream> {
        self.chat_model.stream(request).await
    }

    async fn record_stream_assistant_delta(
        &self,
        session_id: &SessionId,
        task_id: &str,
        next_sequence_no: &mut i64,
        delta: String,
        delta_index: u32,
    ) -> Result<()> {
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
    ) -> Result<()> {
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
    ) -> Result<()> {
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
impl<S, E, T, TE, TC, AR, BJ, N, P, R, X, M, Y, Z, Q, K, H, I, J, L, G, U>
    ModelCompletionRetryRuntimePort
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
    H: ExperienceRecordStorePort + LearningIntentStorePort + Sync,
    I: ProfileFactStorePort,
    J: SkillCandidateStorePort,
    L: SkillRegistryStorePort,
    G: GatewayBindingStorePort + ChannelStorePort,
    U: StewardshipStorePort + AutonomyStorePort,
{
    async fn execute_model_completion_request(
        &self,
        session: &SessionRecord,
        executing_task: &TaskRecord,
        next_sequence_no: &mut i64,
        metadata: &ChatModelCapabilityMetadata,
        request: ChatCompletionRequest,
    ) -> Result<ChatCompletionResult> {
        self.execute_chat_model_request(
            &session.session_id,
            &executing_task.task_id.0.to_string(),
            next_sequence_no,
            metadata,
            request,
        )
        .await
    }

    async fn record_provider_error_classified(
        &self,
        session: &SessionRecord,
        executing_task: &TaskRecord,
        next_sequence_no: &mut i64,
        metadata: &ChatModelCapabilityMetadata,
        normalized: &zen_agent_domain::NormalizedProviderError,
    ) -> Result<()> {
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
        let _ = self
            .transition_task(
                executing_task,
                TaskLifecycleState::Failed,
                "model completion failed",
                task_events,
            )
            .await;
    }

    async fn latest_reactive_retry_checkpoint(
        &self,
        session: &SessionRecord,
    ) -> Option<zen_agent_domain::CompactionCheckpointRecord> {
        self.context_projection_store
            .get_latest_compaction_checkpoint(&session.session_id)
            .await
            .ok()
            .flatten()
    }

    fn prepare_reactive_retry_compaction(
        &self,
        session: &SessionRecord,
        executing_task: &TaskRecord,
        normalized: &zen_agent_domain::NormalizedProviderError,
        latest_checkpoint: Option<&zen_agent_domain::CompactionCheckpointRecord>,
        messages: &[ModelMessage],
    ) -> Result<PreparedReactiveRetryCompaction> {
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
    ) -> Result<()> {
        self.apply_optional_llm_compaction_to_reactive_retry(session, prepared_retry)
            .await
    }

    async fn store_reactive_retry_checkpoint(
        &self,
        prepared_retry: &PreparedReactiveRetryCompaction,
    ) {
        let _ = self
            .context_projection_store
            .insert_compaction_checkpoint(prepared_retry.checkpoint.clone())
            .await;
        self.observe_hook_lifecycle_best_effort(HookLifecycleEvent::CompactionCheckpoint)
            .await;
    }

    async fn record_reactive_retry_attempt(
        &self,
        session: &SessionRecord,
        next_sequence_no: &mut i64,
        payload: zen_agent_domain::ReactiveRetryAttemptRecordedPayload,
    ) -> Result<()> {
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
    ) -> Result<()> {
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
impl<S, E, T, TE, TC, AR, BJ, N, P, R, X, M, Y, Z, Q, K, H, I, J, L, G, U> ModelCallStartRuntimePort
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
    H: ExperienceRecordStorePort + LearningIntentStorePort + Sync,
    I: ProfileFactStorePort,
    J: SkillCandidateStorePort,
    L: SkillRegistryStorePort,
    G: GatewayBindingStorePort + ChannelStorePort,
    U: StewardshipStorePort + AutonomyStorePort,
{
    fn model_call_capabilities(&self) -> (ChatModelCapabilityMetadata, bool) {
        (
            self.chat_model.capability_metadata(),
            self.chat_model.supports_tools(),
        )
    }

    async fn record_model_call_started(
        &self,
        session: &SessionRecord,
        executing_task: &TaskRecord,
        metadata: &ChatModelCapabilityMetadata,
        next_sequence_no: &mut i64,
    ) -> Result<()> {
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
        prompt_mode: PromptExecutionMode,
    ) -> Result<VisibleToolResolution> {
        self.resolve_visible_tools_for_prompt_mode(prompt_mode)
            .await
    }

    async fn fail_unsupported_model_call_tools(
        &self,
        session: &SessionRecord,
        executing_task: TaskRecord,
        task_events: &mut Vec<TaskEventRecord>,
        next_sequence_no: &mut i64,
        normalized: &zen_agent_domain::NormalizedProviderError,
        metadata: &ChatModelCapabilityMetadata,
    ) -> Result<()> {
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
        let _ = self
            .transition_task(
                executing_task,
                TaskLifecycleState::Failed,
                &normalized.message,
                task_events,
            )
            .await;
        Ok(())
    }
}

#[async_trait]
impl<S, E, T, TE, TC, AR, BJ, N, P, R, X, M, Y, Z, Q, K, H, I, J, L, G, U>
    ApprovedToolContinuationRuntimePort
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
    H: ExperienceRecordStorePort + LearningIntentStorePort + Sync,
    I: ProfileFactStorePort,
    J: SkillCandidateStorePort,
    L: SkillRegistryStorePort,
    G: GatewayBindingStorePort + ChannelStorePort,
    U: StewardshipStorePort + AutonomyStorePort,
{
    async fn prepare_approved_tool_continuation(
        &self,
        resolution: crate::app::core_types::ApprovalResponseResolution,
    ) -> Result<crate::app::core_types::ApprovedToolContinuationPreparation> {
        self.runtime_architecture
            .prepare_approved_tool_continuation(resolution)
            .await
    }

    async fn load_approved_tool_session(&self, session_id: &SessionId) -> Result<SessionRecord> {
        self.session_store
            .get_session(session_id)
            .await?
            .ok_or_else(|| anyhow!("session not found"))
    }

    async fn execute_approved_tool_call(
        &self,
        input: ApprovedToolContinuationInput,
    ) -> Result<RegisteredToolExecutionOutcome> {
        self.runtime_architecture
            .execute_approved_tool_call(self, input)
            .await
    }

    async fn compact_approved_tool_outcome_for_replay(
        &self,
        session: &SessionRecord,
        outcome: &mut RegisteredToolExecutionOutcome,
    ) -> Result<()> {
        self.compact_executed_tool_outcome_for_replay(session, outcome)
            .await
    }

    async fn apply_approved_tool_transition(
        &self,
        session_id: &SessionId,
        outcome: &mut RegisteredToolExecutionOutcome,
    ) -> Result<()> {
        self.runtime_architecture
            .apply_recommended_tool_transition(self, session_id, outcome)
            .await
    }

    async fn list_approved_tool_task_events(
        &self,
        task: &TaskRecord,
    ) -> Result<Vec<TaskEventRecord>> {
        self.runtime_architecture
            .list_task_event_records(&task.task_id)
            .await
    }

    async fn continue_approved_tool_model_loop(
        &self,
        replay: ApprovedToolModelLoopReplay,
        next_sequence_no: i64,
        task_events: &mut Vec<TaskEventRecord>,
    ) -> Result<TaskRecord> {
        let continued = ModelTurnLoopService::execute_model_turn_loop(
            self,
            ModelTurnLoopInput {
                session: replay.session,
                executing_task: replay.executing_task,
                messages: replay.messages,
                next_sequence_no,
                prompt_mode: PromptExecutionMode::Normal,
                initial_completion: None,
            },
            task_events,
        )
        .await?;
        let continued_task_id = TaskId(
            Uuid::parse_str(&continued.task_id)
                .map_err(|error| anyhow!("invalid continued task id: {error}"))?,
        );
        self.task_store
            .get_task(&continued_task_id)
            .await?
            .ok_or_else(|| anyhow!("continued task not found"))
    }

    async fn complete_stub_tool_result(
        &self,
        session: SessionRecord,
        outcome: RegisteredToolExecutionOutcome,
        task_events: &mut Vec<TaskEventRecord>,
    ) -> Result<ApprovedToolContinuationTaskOutcome> {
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
    ) -> Result<SessionPromptContext> {
        load_or_rebuild_session_prompt_context(
            &session.session_id,
            &session.workspace_id,
            &self.runtime_event_store,
            &self.context_projection_store,
            &ContextCompressionPolicy::for_p4_m2(),
        )
        .await
    }

    async fn load_approved_tool_memory_context(
        &self,
        session: &SessionRecord,
    ) -> ApprovedToolMemoryContext {
        match self
            .memory_store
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
                memories: Vec::new(),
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
            .profile_fact_store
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
                profile_facts: Vec::new(),
                context_state: "degraded".to_owned(),
                context_note: "fallback_without_profile".to_owned(),
            },
        }
    }

    async fn build_approved_tool_replay_events(
        &self,
        prompt_context: &SessionPromptContext,
    ) -> Result<Vec<RuntimeEventRecord>> {
        self.build_replay_events_with_compacted_tool_outputs(&prompt_context.replay_events)
            .await
    }

    async fn emit_approved_tool_context_signal(
        &self,
        session: &SessionRecord,
        executing_task: &TaskRecord,
        next_sequence_no: &mut i64,
        trace: &PromptAssemblyTrace,
    ) -> Result<()> {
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
impl<S, E, T, TE, TC, AR, BJ, N, P, R, X, M, Y, Z, Q, K, H, I, J, L, G, U>
    ModelLoopContextRuntimePort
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
    H: ExperienceRecordStorePort + LearningIntentStorePort + Sync,
    I: ProfileFactStorePort,
    J: SkillCandidateStorePort,
    L: SkillRegistryStorePort,
    G: GatewayBindingStorePort + ChannelStorePort,
    U: StewardshipStorePort + AutonomyStorePort,
{
    async fn load_model_loop_events(
        &self,
        session: &SessionRecord,
    ) -> Result<Vec<RuntimeEventRecord>> {
        self.runtime_event_store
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
    ) -> Result<()> {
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
impl<S, E, T, TE, TC, AR, BJ, N, P, R, X, M, Y, Z, Q, K, H, I, J, L, G, U> ModelTurnLoopRuntimePort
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
    H: ExperienceRecordStorePort + LearningIntentStorePort + Sync,
    I: ProfileFactStorePort,
    J: SkillCandidateStorePort,
    L: SkillRegistryStorePort,
    G: GatewayBindingStorePort + ChannelStorePort,
    U: StewardshipStorePort + AutonomyStorePort,
{
    async fn emit_repeated_model_loop_context_signal(
        &self,
        session: &SessionRecord,
        executing_task: &TaskRecord,
        messages: &[ModelMessage],
        next_sequence_no: &mut i64,
    ) -> Result<()> {
        self.emit_repeated_model_loop_context_signal(
            session,
            executing_task,
            messages,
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
        prompt_mode: PromptExecutionMode,
    ) -> Result<(ChatModelCapabilityMetadata, Vec<zen_agent_domain::ToolSpec>)> {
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
    ) -> Result<ChatCompletionResult> {
        self.execute_model_completion_with_reactive_retry(
            session,
            executing_task,
            task_events,
            messages,
            next_sequence_no,
            metadata,
            tools,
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
    ) -> Result<SubmitPromptResult> {
        self.complete_final_assistant_model_turn(
            session,
            executing_task,
            task_events,
            next_sequence_no,
            assistant_text,
        )
        .await
    }

    async fn handle_model_tool_calls_outcome(
        &self,
        input: ModelToolCallsOutcomeInput,
        task_events: &mut Vec<TaskEventRecord>,
        messages: &mut Vec<ModelMessage>,
        next_sequence_no: &mut i64,
    ) -> Result<LegacyModelToolCallsOutcome> {
        self.handle_model_tool_calls_outcome(input, task_events, messages, next_sequence_no)
            .await
    }

    async fn fail_exhausted_model_tool_loop(
        &self,
        executing_task: TaskRecord,
        task_events: &mut Vec<TaskEventRecord>,
    ) -> Result<SubmitPromptResult> {
        self.fail_exhausted_model_tool_loop(executing_task, task_events)
            .await
    }
}

#[async_trait]
impl<S, E, T, TE, TC, AR, BJ, N, P, R, X, M, Y, Z, Q, K, H, I, J, L, G, U>
    ModelLoopControlRuntimePort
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
    H: ExperienceRecordStorePort + LearningIntentStorePort + Sync,
    I: ProfileFactStorePort,
    J: SkillCandidateStorePort,
    L: SkillRegistryStorePort,
    G: GatewayBindingStorePort + ChannelStorePort,
    U: StewardshipStorePort + AutonomyStorePort,
{
    async fn fail_model_loop_task(
        &self,
        executing_task: TaskRecord,
        reason: &'static str,
        task_events: &mut Vec<TaskEventRecord>,
    ) {
        let _ = self
            .transition_task(
                executing_task,
                TaskLifecycleState::Failed,
                reason,
                task_events,
            )
            .await;
    }
}

#[async_trait]
impl<S, E, T, TE, TC, AR, BJ, N, P, R, X, M, Y, Z, Q, K, H, I, J, L, G, U>
    ModelAssistantCompletionRuntimePort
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
    H: ExperienceRecordStorePort + LearningIntentStorePort + Sync,
    I: ProfileFactStorePort,
    J: SkillCandidateStorePort,
    L: SkillRegistryStorePort,
    G: GatewayBindingStorePort + ChannelStorePort,
    U: StewardshipStorePort + AutonomyStorePort,
{
    async fn persist_final_assistant_turn(
        &self,
        session: &SessionRecord,
        executing_task: TaskRecord,
        task_events: &mut Vec<TaskEventRecord>,
        next_sequence_no: &mut i64,
        assistant_text: String,
        completion_reason: &'static str,
        write_assistant_delta: Option<bool>,
    ) -> Result<ToolExecutionAppOutcome> {
        self.persist_assistant_turn_and_complete_task(
            &session.session_id,
            executing_task,
            task_events,
            next_sequence_no,
            assistant_text,
            completion_reason,
            write_assistant_delta.unwrap_or_else(|| !self.chat_model.supports_streaming()),
        )
        .await
    }
}

#[async_trait]
impl<S, E, T, TE, TC, AR, BJ, N, P, R, X, M, Y, Z, Q, K, H, I, J, L, G, U> ModelToolCallRuntimePort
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
    H: ExperienceRecordStorePort + LearningIntentStorePort + Sync,
    I: ProfileFactStorePort,
    J: SkillCandidateStorePort,
    L: SkillRegistryStorePort,
    G: GatewayBindingStorePort + ChannelStorePort,
    U: StewardshipStorePort + AutonomyStorePort,
{
    async fn fail_model_tool_calls_task(
        &self,
        executing_task: TaskRecord,
        reason: &'static str,
        task_events: &mut Vec<TaskEventRecord>,
    ) {
        let _ = self
            .transition_task(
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
    ) -> Result<()> {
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
    ) -> Result<RegisteredToolCallAppOutcome> {
        SessionRuntimeAppService::execute_model_requested_tool_call(
            self,
            session,
            executing_task,
            task_events,
            tool_call,
            next_sequence_no,
        )
        .await
    }
}

#[async_trait]
impl<S, E, T, TE, TC, AR, BJ, N, P, R, X, M, Y, Z, Q, K, H, I, J, L, G, U> PromptSubmitExecutor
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
    H: ExperienceRecordStorePort + LearningIntentStorePort + Sync,
    I: ProfileFactStorePort,
    J: SkillCandidateStorePort,
    L: SkillRegistryStorePort,
    G: GatewayBindingStorePort + ChannelStorePort,
    U: StewardshipStorePort + AutonomyStorePort,
{
    async fn prepare_submit_session(
        &self,
        input: PreparedSubmitSessionInput,
    ) -> Result<PreparedSubmitSessionOutcome> {
        let PreparedSubmitSessionInput { session_id } = input;
        let session_id = SessionId(Uuid::parse_str(&session_id)?);
        let Some(session) = self
            .runtime_architecture
            .get_session_record(&session_id)
            .await?
        else {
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
    ) -> Result<SkillAttachmentResolution> {
        self.resolve_skill_attachments(&session.workspace_id, skill_names)
            .await
    }

    async fn load_submit_prompt_context(
        &self,
        input: PreparedSubmitPromptContextInput,
    ) -> Result<PreparedSubmitPromptContextOutcome> {
        let PreparedSubmitPromptContextInput { session } = input;
        let mut prompt_context = load_or_rebuild_session_prompt_context(
            &session.session_id,
            &session.workspace_id,
            &self.runtime_event_store,
            &self.context_projection_store,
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
    ) -> Result<TaskRecord> {
        self.runtime_architecture
            .create_prompt_task(session, prompt_text)
            .await
    }

    async fn evaluate_prepared_submit_guard(
        &self,
        input: PreparedPromptGuardInput,
    ) -> Result<PreparedPromptGuardOutcome> {
        let PreparedPromptGuardInput {
            session,
            prompt_text,
            planned_task,
            mut next_sequence_no,
            source_kind,
        } = input;
        let mut task_events = self
            .task_event_store
            .list_task_events(&planned_task.task_id)
            .await?;
        let guard_verdict = self
            .evaluate_prompt_guard_for_task(
                &session,
                &planned_task.task_id,
                &prompt_text,
                source_kind,
                &mut next_sequence_no,
            )
            .await?;
        if guard_verdict.outcome != PromptGuardVerdictOutcome::Allow {
            let reason = match guard_verdict.outcome {
                PromptGuardVerdictOutcome::Review => {
                    format!("prompt guard review required: {}", guard_verdict.detail)
                }
                PromptGuardVerdictOutcome::Block => {
                    format!("prompt guard blocked: {}", guard_verdict.detail)
                }
                PromptGuardVerdictOutcome::Allow => unreachable!(),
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

    async fn record_submit_user_prompt(&self, input: PreparedSubmitUserPromptInput) -> Result<i64> {
        let PreparedSubmitUserPromptInput {
            session,
            prompt_text,
            mut next_sequence_no,
        } = input;
        SessionRuntimeAppService::record_submit_user_prompt(
            self,
            &session,
            &prompt_text,
            &mut next_sequence_no,
            OffsetDateTime::now_utc(),
        )
        .await?;
        Ok(next_sequence_no)
    }

    async fn record_submit_evidence(
        &self,
        input: PreparedSubmitEvidenceInput,
    ) -> Result<PreparedSubmitEvidenceOutcome> {
        let PreparedSubmitEvidenceInput {
            session,
            planned_task,
            gateway_ingress,
            channel_evidence,
            mut next_sequence_no,
        } = input;
        let channel_evidence_snapshot = SessionRuntimeAppService::record_submit_evidence(
            self,
            &session,
            &planned_task,
            gateway_ingress.as_ref(),
            channel_evidence.as_ref(),
            &mut next_sequence_no,
            OffsetDateTime::now_utc(),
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
    ) -> Result<i64> {
        let PreparedSubmitSkillContextInput {
            session,
            planned_task,
            skill_resolution,
            mut next_sequence_no,
        } = input;
        SessionRuntimeAppService::record_submit_skill_context(
            self,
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
    ) -> Result<TaskExecutionState> {
        let task = self
            .runtime_architecture
            .transition_task_record(input.task, input.next, &input.reason)
            .await?;
        Ok(TaskExecutionState { task })
    }

    async fn register_background_prompt(
        &self,
        input: PreparedBackgroundPromptSubmit,
    ) -> Result<SubmitPromptResult> {
        self.register_background_prompt(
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
    ) -> Result<SubmitPromptResult> {
        let task_events = self
            .task_event_store
            .list_task_events(&input.executing_task.task_id)
            .await?;
        self.execute_tool_prompt(
            input.session,
            input.next_sequence_no,
            input.prompt_text,
            input.executing_task,
            task_events,
            tool_prompt,
        )
        .await
    }

    async fn reject_retired_tool_alias(
        &self,
        input: PreparedInlinePromptSubmit,
    ) -> Result<SubmitPromptResult> {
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
    ) -> Result<SubmitPromptResult> {
        self.execute_prepared_approval_prompt(PreparedApprovalPromptRequest {
            inline: input,
            requested_action,
        })
        .await
    }

    async fn prepare_model_prompt(
        &self,
        input: PreparedInlinePromptSubmit,
    ) -> Result<PreparedModelPromptContext> {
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
        let PromptContextSnapshot {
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
    ) -> Result<()> {
        self.emit_context_signal(
            &input.inline.session.session_id,
            next_sequence_no,
            &input.inline.executing_task.task_id,
            &input.prompt_trace,
        )
        .await?;
        Ok(())
    }

    async fn append_inline_execution_started(
        &self,
        input: &PreparedModelPromptContext,
        next_sequence_no: &mut i64,
    ) -> Result<()> {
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
    ) -> Result<PreparedModelCallStart> {
        Ok(PreparedModelCallStart {
            input,
            metadata: self.chat_model.capability_metadata(),
            model_supports_tools: self.chat_model.supports_tools(),
        })
    }

    async fn record_model_call_started(
        &self,
        input: &PreparedModelCallStart,
        mut next_sequence_no: i64,
    ) -> Result<i64> {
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
    ) -> Result<VisibleToolResolution> {
        self.runtime_architecture
            .resolve_visible_tools_for_prompt_mode(mode)
            .await
    }

    async fn execute_tool_call(
        &self,
        input: ExecuteToolCallInput,
    ) -> Result<ToolCallExecutionOutcome> {
        self.runtime_architecture
            .execute_tool_runtime_call(input)
            .await
    }

    async fn execute_approved_tool_call(
        &self,
        input: ApprovedToolContinuationInput,
    ) -> Result<RegisteredToolExecutionResult> {
        self.runtime_architecture
            .execute_approved_tool_runtime_call(input)
            .await
    }

    async fn observe_terminal_task(&self, task: &TaskRecord) -> Result<()> {
        self.project_terminal_experience_for_task(task).await?;
        Ok(())
    }

    async fn apply_recommended_tool_transition(
        &self,
        session_id: &SessionId,
        task: TaskRecord,
        recommendation: TaskTransitionRecommendation,
        next_sequence_no: i64,
    ) -> Result<RuntimeTaskTransitionOutcome> {
        self.runtime_architecture
            .apply_recommended_task_transition(session_id, task, recommendation, next_sequence_no)
            .await
    }

    async fn apply_tool_transition_intent(
        &self,
        intent: ToolTaskTransitionIntent,
    ) -> Result<TaskExecutionState> {
        self.runtime_architecture
            .apply_tool_transition_intent(intent)
            .await
    }

    async fn handle_unsupported_model_tools(
        &self,
        input: PreparedModelCallStart,
        mut next_sequence_no: i64,
    ) -> Result<SubmitPromptResult> {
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
            .task_event_store
            .list_task_events(&input.input.executing_task.task_id)
            .await?;
        let _ = self
            .transition_task(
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
    ) -> Result<PreparedModelCompletionAttemptResult> {
        let mut task_events = self
            .task_event_store
            .list_task_events(&input.executing_task.task_id)
            .await?;
        let mut next_sequence_no = input.next_sequence_no;
        let completion = self
            .execute_model_completion_with_reactive_retry(
                &input.session,
                &input.executing_task,
                &mut task_events,
                &input.messages,
                &mut next_sequence_no,
                &input.metadata,
                input.tools,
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
    ) -> Result<SubmitPromptResult> {
        let mut task_events = self
            .task_event_store
            .list_task_events(&input.executing_task.task_id)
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

#[cfg(test)]
mod tests {
    use super::*;
    use zen_agent_domain::MemoryFailureCategory;

    #[test]
    fn classifies_memory_validation_errors() {
        assert_eq!(
            classify_memory_error_category(
                "SESSION memory must carry both workspace_id and session_id"
            ),
            MemoryFailureCategory::Validation
        );
    }
}
