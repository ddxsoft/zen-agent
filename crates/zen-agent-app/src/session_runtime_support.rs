use anyhow::{anyhow, Result};
use async_trait::async_trait;
use std::{marker::PhantomData, path::PathBuf, sync::Arc};
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_adapters::{BuiltinPromptInjectionGuard, BuiltinToolOutputCompactor};
use zen_agent_core::ContextCompressionPolicy;
use zen_agent_domain::{
    ApprovalRequestId, ApprovalRequestRecord, ApprovalRequestState, AssistantTurnCompletedPayload,
    AutonomyActionKind, AutonomyLevel, ChatCompletionRequest, ChatCompletionResult,
    CompressionLayer, DelegationScope, ExecutableSourceLifecycleEvidence,
    ExecutableSourceLifecycleSnapshot, ExperienceRecord, ExperienceRecordId, FeishuChannelConfig,
    FollowUpTask, GoalMemoryLink, GoalMemoryLinkKind, HookDryRunMode, HookLifecycleEvent,
    LearningIntent, LearningIntentId, LearningIntentKind, LearningIntentReviewState,
    LearningIntentRiskLabel, LearningIntentRouteResult, LearningIntentRouteTarget,
    LearningIntentSourceKind, LlmCompactionBreakerPolicy, LlmCompactionPolicy,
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

pub type CapturedModelMessages = Vec<ModelMessage>;
pub type CapturedModelRequests = Vec<ChatCompletionRequest>;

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
    stewardship::snapshot::build_scheduled_automation_run_snapshot,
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

#[derive(Debug, Clone, PartialEq, Eq)]
struct FollowUpTriggerEvidence {
    trigger_kind: String,
    trigger_evidence: String,
}

#[derive(Clone, Default)]
pub(crate) struct OptionalCredentialPool(Option<Arc<dyn CredentialPoolPort>>);

impl std::fmt::Debug for OptionalCredentialPool {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_tuple("OptionalCredentialPool")
            .field(&self.0.as_ref().map(|_| "configured"))
            .finish()
    }
}

#[derive(Clone, Default)]
pub(crate) struct OptionalMcpClient(Option<Arc<dyn McpClientPort>>);

impl std::fmt::Debug for OptionalMcpClient {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_tuple("OptionalMcpClient")
            .field(&self.0.as_ref().map(|_| "configured"))
            .finish()
    }
}

#[derive(Clone, Default)]
pub(crate) struct OptionalMcpOperatorStore(Option<Arc<dyn McpOperatorStorePort>>);

impl std::fmt::Debug for OptionalMcpOperatorStore {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_tuple("OptionalMcpOperatorStore")
            .field(&self.0.as_ref().map(|_| "configured"))
            .finish()
    }
}

#[derive(Clone, Default)]
pub(crate) struct OptionalExecutableSourceLifecycleStore(
    Option<Arc<dyn ExecutableSourceLifecycleStorePort>>,
);

impl std::fmt::Debug for OptionalExecutableSourceLifecycleStore {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_tuple("OptionalExecutableSourceLifecycleStore")
            .field(&self.0.as_ref().map(|_| "configured"))
            .finish()
    }
}

#[derive(Clone, Default)]
pub(crate) struct OptionalExternalSourceTrustPolicyStore(
    Option<Arc<dyn ExternalSourceTrustPolicyStorePort>>,
);

impl std::fmt::Debug for OptionalExternalSourceTrustPolicyStore {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_tuple("OptionalExternalSourceTrustPolicyStore")
            .field(&self.0.as_ref().map(|_| "configured"))
            .finish()
    }
}

#[derive(Clone, Default)]
pub(crate) struct OptionalHookRegistry(Option<Arc<dyn HookRegistryPort>>);

impl std::fmt::Debug for OptionalHookRegistry {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_tuple("OptionalHookRegistry")
            .field(&self.0.as_ref().map(|_| "configured"))
            .finish()
    }
}

#[derive(Clone, Default)]
pub(crate) struct OptionalHookLifecycleObserver(Option<Arc<dyn HookLifecycleObserverPort>>);

impl std::fmt::Debug for OptionalHookLifecycleObserver {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_tuple("OptionalHookLifecycleObserver")
            .field(&self.0.as_ref().map(|_| "configured"))
            .finish()
    }
}

#[derive(Clone, Default)]
pub(crate) struct OptionalRemoteRegistryCatalog(Option<Arc<dyn RemoteRegistryCatalogPort>>);

impl std::fmt::Debug for OptionalRemoteRegistryCatalog {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_tuple("OptionalRemoteRegistryCatalog")
            .field(&self.0.as_ref().map(|_| "configured"))
            .finish()
    }
}

#[derive(Clone, Default)]
pub(crate) struct OptionalRemoteRegistryEvidenceStore(
    Option<Arc<dyn RemoteRegistryEvidenceStorePort>>,
);

impl std::fmt::Debug for OptionalRemoteRegistryEvidenceStore {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_tuple("OptionalRemoteRegistryEvidenceStore")
            .field(&self.0.as_ref().map(|_| "configured"))
            .finish()
    }
}

#[derive(Clone, Default)]
pub(crate) struct OptionalRemoteRegistryReviewStore(Option<Arc<dyn RemoteRegistryReviewStorePort>>);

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
pub(crate) struct OptionalProviderCostEstimator(Option<ProviderCostEstimator>);

impl std::fmt::Debug for OptionalProviderCostEstimator {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_tuple("OptionalProviderCostEstimator")
            .field(&self.0.as_ref().map(|_| "configured"))
            .finish()
    }
}

