use anyhow::{anyhow, Result};
use serde_json::json;
use std::{path::PathBuf, sync::Arc};
use time::{Duration, OffsetDateTime};
use uuid::Uuid;
use zen_agent_adapters::{
    classify_shell_command, classify_workspace_path, BuiltinPromptInjectionGuard,
    BuiltinToolOutputCompactor, EmailChannelAdapter, FeishuChannelAdapter,
};
use zen_agent_core::ContextCompressionPolicy;
use zen_agent_domain::{
    ApprovalRememberedDecisionAppliedPayload, ApprovalRememberedDecisionRejectedPayload,
    ApprovalRequestId, ApprovalRequestRecord, ApprovalRequestState, ApprovalRequiredPayload,
    ApprovalResolvedPayload, ApprovalSafetyContext, AssistantDeltaPayload,
    AssistantThinkingDeltaPayload, AssistantTurnCompletedPayload, AutonomyActionKind,
    AutonomyAuditEvent, AutonomyAuditEventKind, AutonomyDecision, AutonomyDecisionKind,
    AutonomyLevel, BackgroundJobCompletedPayload, BackgroundJobId, BackgroundJobLifecycleState,
    BackgroundJobRecord, BackgroundJobScheduledPayload, BackgroundJobStartedPayload,
    BudgetChargeId, BudgetChargeRecord, BudgetChargedPayload, Channel, ChannelBindingDecision,
    ChannelBindingDecisionId, ChannelCapability, ChannelId, ChannelIdentityBinding,
    ChannelIdentityBindingId, ChannelIdentityBindingState, ChannelIngressDiagnostic,
    ChannelIngressDiagnosticId, ChannelKind, ChannelPromptEvidenceRecordedPayload,
    ChannelRiskClass, ChannelState, ChannelThreadBinding, ChannelThreadBindingId,
    ChannelThreadBindingState, ChatCompletionOutcome, ChatCompletionRequest, ChatCompletionResult,
    ChatModelStreamEvent, CompressionLayer, ContextSignalEmittedPayload, CredentialScope,
    DelegationScope, DelegationScopeId, DeliveryAttempt,
    DraftFollowUpResumeApprovalEscalatedPayload, DraftFollowUpResumeBlockedPayload,
    DraftFollowUpResumeCreatedPayload, EgressEvent, ExperienceRecord, ExperienceRecordId,
    ExternalSourceId, ExternalSourceKind, FeishuChannelConfig, FeishuChannelReasonCode,
    FollowUpTask, FollowUpTaskId, FollowUpTaskState, GatewayIngressReceivedPayload, GoalMemoryLink,
    GoalMemoryLinkKind, HookDryRunMode, HookLifecycleEvent, IngressEvent, LearningIntent,
    LearningIntentId, LearningIntentKind, LearningIntentReviewState, LearningIntentRiskLabel,
    LearningIntentRouteResult, LearningIntentRouteTarget, LearningIntentSourceKind,
    LlmCompactionBreakerPolicy, LlmCompactionPolicy, MemoryEvidenceChunk, MemoryEvidenceChunkId,
    MemoryEvidenceQuery, MemoryEvidenceRetrievalScope, MemoryEvidenceSourceKind,
    MemoryFailureCategory, MemoryRecallCitationPayload, MemoryRecallQuery, MemoryRecord,
    MemoryRuntimeState, MemoryScope, ModelCallCompletedPayload, ModelCallStartedPayload,
    ModelMessage, ModelToolCall, PersonalBudgetLimit, PolicyDecision, PolicyDecisionOutcome,
    PolicyDecisionRecordedPayload, ProfileFact, ProfileFactId, PromptGuardSourceKind,
    PromptGuardVerdict, PromptGuardVerdictOutcome, PromptGuardVerdictRecordedPayload,
    ProviderCostEstimatedPayload, ProviderErrorClassifiedPayload, ProviderUsageRecordedPayload,
    RememberedApprovalDecision, RuntimeEventId, RuntimeEventKind, RuntimeEventRecord,
    SandboxProfileSelectedPayload, ScheduleIntent, ScheduleIntentId, ScheduleIntentState,
    ScheduleIntentTargetAction, ScheduleMissedRunPolicy, ScheduledAutomationRun,
    ScheduledAutomationRunId, ScheduledAutomationRunKind, ScheduledAutomationRunState,
    SchedulerGatePolicy, SchedulerGateReason, SessionId, SessionInterruptedPayload,
    SessionLifecycleState, SessionRecord, SessionResumedPayload, SkillCandidate,
    SkillCandidateContentBlock, SkillCandidateId, SkillCandidateRiskLabel,
    SkillCandidateSourceLink, SkillCandidateState, SkillContextAttachedPayload, SkillContextBlock,
    SkillContextSkippedPayload, SkillPackageScanVerdict, SkillRegistryEntry, SkillRegistryEntryId,
    SkillRegistryEntryState, SkillVersion, SkillVersionId, SkillVersionRolloutState,
    SourceTransport, StewardshipGoal, StewardshipGoalId, TaskCreatedPayload, TaskEventId,
    TaskEventKind, TaskEventRecord, TaskId, TaskLifecycleState, TaskRecord,
    TaskStateChangedPayload, TaskTransitionedPayload, ToolCallCompletedPayload, ToolCallId,
    ToolCallLifecycleState, ToolCallRecord, ToolCallRequestedPayload, ToolCallStartedPayload,
    ToolOutputCompactionEvidence, ToolOutputCompactionRule, ToolOutputContextProjectionRecord,
    ToolPolicyRequest, ToolRuntimeContractKind, ToolRuntimeOutcome, UserPromptSubmittedPayload,
    WatchTrigger, WatchTriggerId, WatchTriggerKind, WatchTriggerState,
};
use zen_agent_ports::{
    ApprovalRequestStorePort, AutonomyStorePort, BackgroundJobStorePort, BudgetLedgerPort,
    BudgetUsageQuery, ChannelAdapterPort, ChannelStorePort, ChannelTransportPort,
    ChatModelCapabilityMetadata, ChatModelPort, ContextProjectionStorePort, CredentialPoolPort,
    CredentialReadinessQuery, ExecutableSourceLifecycleQuery, ExecutableSourceLifecycleStorePort,
    ExperienceRecordStorePort, ExtensionCatalogPort, ExternalSourceTrustPolicyStorePort,
    FeishuCallbackVerifierPort, FeishuOutboundTransportPort, GatewayBindingStorePort,
    HookLifecycleObservationRequest, HookLifecycleObserverPort, HookLifecycleReadinessQuery,
    HookRegistryPort, LearningIntentStorePort, McpClientPort, McpOperatorStorePort,
    MemoryEvidenceStorePort, MemoryStorePort, PolicyEvaluatorPort, ProfileFactStorePort,
    PromptGuardPort, PromptGuardRequest, RemoteRegistryCatalogPort,
    RemoteRegistryEvidenceStorePort, RemoteRegistryReviewStorePort, RuntimeEventStorePort,
    SandboxProfileCatalogPort, SessionStorePort, SkillCandidateStorePort,
    SkillPackageExportRequest, SkillPackageStateStorePort, SkillRegistryStorePort,
    StewardshipStorePort, TaskEventStorePort, TaskStorePort, ToolCallStorePort,
    ToolExecutionContext, ToolExecutionRequest, ToolExecutorPort, ToolOutputCompactionRequest,
    ToolOutputCompactorPort, ToolRegistryPort, ToolSpecQuery,
};

pub use crate::channel::api::GatewaySubmitPromptResult;
pub use crate::extensions::snapshot::{
    ExtensionsCatalogSnapshot, GatewaySnapshot, PluginSnapshot, SkillSnapshot,
};
pub use crate::learning::snapshot::{
    ExperienceRecordSnapshot, LearningIntentRouteResultSnapshot, LearningIntentSnapshot,
    LearningIntentSourceSnapshot, ProfileFactSnapshot, SkillCandidateSnapshot,
    SkillPackageExportSnapshot, SkillRegistryEntrySnapshot,
};
pub use crate::memory::snapshot::{MemoryEvidenceSnapshot, MemorySnapshot};
pub use crate::session::api::{InterruptSessionResult, ResumeSessionResult, SubmitPromptResult};
use crate::session::context_service::{
    build_prompt_context_snapshot as build_prompt_context_snapshot_from_parts,
    PromptContextBuildInput, PromptContextSnapshot,
};
pub use crate::session::snapshot::{
    BudgetUsageAppSnapshot, RuntimeEventDeltaSnapshot, SessionDiagnosticsSnapshot,
    SessionRuntimeSnapshot, SessionTranscriptItemSnapshot, SessionTranscriptSnapshot,
};
pub use crate::task::api::{ApprovalResponseResult, RespondApprovalOptions, SchedulerTickResult};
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
    autonomy::api::{AutonomyDecisionRequest, GrantDelegationScopeRequest},
    autonomy::snapshot::{
        build_audit_event_snapshot, build_decision_snapshot, build_delegation_scope_snapshot,
        build_level_snapshot, AutonomyAuditEventSnapshot, AutonomyDecisionSnapshot,
        AutonomyLevelSnapshot, DelegationScopeSnapshot,
    },
    build_bootstrap_workspace,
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
    channel::workflow::feishu_transport_check as feishu_transport_check_workflow,
    ecosystem::{
        build_local_ecosystem_snapshot, EcosystemSourceProjectionInput,
        EcosystemToolProjectionInput, LocalEcosystemBuildInput,
    },
    external_source_trust::{
        build_external_source_trust_readiness_input, build_trust_readiness_source,
        ExternalSourceTrustRequirement,
    },
    learning::diagnostics::collect_active_skill_filesystem_diagnostics,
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
    mcp::{
        diagnostics::{build_mcp_tool_invoke_outcome_from_tool_output, McpRuntimeDiagnosticsInput},
        operator::McpOperatorConfigCatalogInput,
        resource_read::{read_mcp_resource, ReadMcpResourceRequest},
    },
    memory::diagnostics::{
        build_memory_recall_citations, memory_records_rendered_chars, render_memory_recall_summary,
        select_memory_recall_results_for_prompt,
    },
    memory::workflow::evidence_ingestion::build_memory_evidence_ingest_batch,
    memory::workflow::retrieval::CapturedMessagesPort,
    memory::workflow::write::{admit_memory_record_write, sanitize_memory_write_text},
    readiness::{
        snapshot::{ReadinessRequest, ReadinessSnapshot},
        workflow::{
            build_basic_readiness_snapshot, build_credential_readiness_check,
            build_ecosystem_readiness_check, build_external_source_trust_readiness_check,
            build_hook_lifecycle_readiness_check, build_invalid_mcp_server_static_readiness_input,
            build_llm_compaction_readiness_check, build_mcp_server_static_readiness_input,
            build_mcp_static_readiness_check, build_path_readiness_check,
            build_policy_sandbox_budget_readiness_check, build_prompt_context_readiness_check,
            build_provider_readiness_check, build_readiness_snapshot,
            build_registry_static_readiness_check, build_shell_readiness_check,
            build_skill_lifecycle_readiness_check, build_skill_package_catalog_readiness_check,
            build_skill_readiness_check, build_tool_readiness_check, BasicReadinessInput,
            CredentialReadinessInput, CredentialReadinessReferenceInput, EcosystemReadinessInput,
            ExternalSourceTrustReadinessSourceInput, HookReadinessInput,
            LlmCompactionReadinessInput, McpServerStaticReadinessConfigInput,
            McpServerStaticReadinessErrorInput, McpStaticReadinessInput, PathReadinessInput,
            PolicySandboxBudgetReadinessInput, PromptContextReadinessInput, ProviderReadinessInput,
            ReadinessBuildInput, RegistryStaticReadinessInput, RegistryStaticReadinessSourceInput,
            ShellReadinessInput, SkillLifecycleReadinessCheckInput,
            SkillPackageReadinessCheckInput, SkillReadinessInput, SkillReadinessSkip,
            ToolReadinessInput,
        },
    },
    session::diagnostics::{
        build_latest_compaction_checkpoint_diagnostics, build_llm_compaction_diagnostics,
        build_prompt_context_compression_readiness_evidence, client_safe_relative_path,
        latest_reactive_retry_attempt_payload,
    },
    session::workflow::compression::{
        prepare_reactive_retry_compaction, CompactionSummarizerRequest,
        PreparedReactiveRetryCompaction,
    },
    session::workflow::llm_compaction_integration::{
        apply_llm_compaction_summary, ApplyLlmCompactionInput, StubLlmCompactionSummarizer,
    },
    session::workflow::prompt_sanitization::sanitize_diagnostic_note,
    session::workflow::replay::{
        load_or_rebuild_session_prompt_context, project_transcript, SessionPromptContext,
    },
    session::workflow::skill_attachment::{
        build_skill_runtime_environment_from_tools, resolve_skill_attachments_with_environment,
        SkillAttachmentPolicySource, SkillAttachmentResolution,
    },
    session::workflow::skill_context::load_skill_index_entries,
    session::workflow::submit_prompt::{
        assemble_replay_messages_with_trace, assemble_turn_messages_with_trace,
        build_prompt_pressure_trace_for_messages, CompressionPromptContext, PromptAssemblyTrace,
        PromptPressureInput,
    },
    shared::{
        hashes::{compute_channel_payload_hash, compute_payload_hash},
        parsing::{
            parse_learning_intent_review_state_value, parse_profile_fact_state_value,
            parse_skill_candidate_state_value, parse_skill_registry_entry_state_value,
            parse_watch_trigger_kind_value,
        },
        time::{format_optional_timestamp, format_rfc3339, parse_optional_rfc3339},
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
        build_follow_up_snapshot, build_goal_memory_link_snapshot,
        build_scheduled_automation_run_snapshot, build_stewardship_goal_snapshot,
        build_watch_trigger_snapshot,
    },
    stewardship::snapshot::{
        AggregatedDiagnosticsSnapshot, DraftFollowUpResumeSnapshot, FollowUpSchedulerTickResult,
        FollowUpTaskSnapshot, GoalMemoryLinkSnapshot, ScheduleIntentSnapshot,
        ScheduleRunPreviewSnapshot, ScheduledAutomationRunSnapshot, ScheduledAutomationTickResult,
        StewardshipGoalSnapshot, WatchTriggerSnapshot,
    },
    stewardship::workflow::schedules::{
        compute_next_due_after, execute_due_scheduled_automation_runs,
        list_upcoming_schedule_snapshots, parse_schedule_intent_text, preview_schedule_snapshot,
        reject_schedule_intent_snapshot,
    },
    task::diagnostics::build_tool_diagnostics_snapshot_with_runtime_evidence,
    task::workflow::{
        approvals::{
            build_approval_pattern_key, build_approval_request_snapshot,
            build_operator_explanation, build_policy_approval_safety_context,
            parse_approval_prompt, parse_policy_tool_approval_action,
        },
        background_jobs::{
            build_background_job_snapshot, execute_deterministic_background_job,
            parse_background_echo_prompt, parse_background_unsupported_prompt,
        },
        tool_calls::{
            build_tool_call_snapshot, latest_tool_outcome_projection, parse_tool_prompt,
            tool_execution_failure_message, tool_failed_output_json,
            tool_failed_output_json_with_evidence, tool_runtime_contract_output_json,
            LatestToolOutcomeProjection, ParsedToolPrompt,
        },
        visible_tools::{
            resolve_visible_tools, runtime_visible_tool_sandbox_capabilities,
            VisibleToolPromptMode, VisibleToolResolution, VisibleToolResolverContext,
        },
    },
};

fn extract_readiness_requested_tool_name(prompt_text: &str) -> Option<String> {
    let trimmed = prompt_text.trim_start();
    let rest = trimmed.strip_prefix("tool:")?;
    rest.split_whitespace().next().map(str::to_owned)
}

fn summarize_registry_index_url(index_url: &str) -> String {
    if let Some(rest) = index_url.strip_prefix("https://") {
        return format!(
            "https://{}",
            rest.split(['/', '?', '#']).next().unwrap_or_default()
        );
    }
    if let Some(rest) = index_url.strip_prefix("http://") {
        return format!(
            "http://{}",
            rest.split(['/', '?', '#']).next().unwrap_or_default()
        );
    }
    let without_query = index_url.split(['?', '#']).next().unwrap_or(index_url);
    without_query
        .rsplit(['/', '\\'])
        .next()
        .filter(|label| !label.is_empty())
        .unwrap_or("registry-index")
        .to_owned()
}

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
struct MemoryEvidenceDiagnosticsProjection {
    chunk_count: u32,
    pending_review_count: u32,
    latest_chunk_id: Option<String>,
    latest_source_kind: Option<String>,
    latest_lifecycle_state: Option<String>,
    degraded_reason: Option<String>,
}

#[derive(Debug, Clone, Default)]
struct LatestPolicyToolMetadataProjection {
    category: Option<String>,
    scope: Option<String>,
    permission_level: Option<String>,
    toolset: Option<String>,
    source: Option<String>,
    availability: Option<String>,
    requires_approval_hint: Option<bool>,
}

#[derive(Debug, Clone, Default)]
struct LatestSandboxToolMetadataProjection {
    required_capabilities: Vec<String>,
    permission_level: Option<String>,
    toolset: Option<String>,
}

#[derive(Debug, Clone, Default)]
struct LatestBudgetToolMetadataProjection {
    toolset: Option<String>,
    source: Option<String>,
    default_compaction_rule: Option<String>,
}

const LOCAL_APPROVAL_PROFILE_ID: &str = "local";
const MEMORY_EVIDENCE_DERIVATION_JOB_SCHEMA_VERSION: &str = "v0.5.3-m3-job-v1";

#[derive(Debug, Clone)]
struct ToolExecutionAppOutcome {
    task: TaskRecord,
    assistant_text: String,
    runtime_event_count: usize,
    last_event_type: String,
}

#[derive(Debug, Clone)]
struct RegisteredToolExecutionOutcome {
    task: TaskRecord,
    tool_result_message: ModelMessage,
    next_sequence_no: i64,
}

fn tool_metadata_for_event(tool: Option<&zen_agent_domain::ToolSpec>) -> ToolEventMetadata {
    tool.map(ToolEventMetadata::from_tool).unwrap_or_default()
}

#[derive(Debug, Clone, Default)]
struct ToolEventMetadata {
    category: String,
    scope: String,
    permission_level: String,
    toolset: String,
    source: String,
    availability: String,
    requires_approval_hint: bool,
    required_sandbox_capabilities: Vec<String>,
    default_compaction_rule: String,
}

impl ToolEventMetadata {
    fn from_tool(tool: &zen_agent_domain::ToolSpec) -> Self {
        Self {
            category: tool.category.as_str().to_owned(),
            scope: tool.scope.as_str().to_owned(),
            permission_level: tool.permission_level.as_str().to_owned(),
            toolset: tool.toolset.clone(),
            source: tool.source.as_str().to_owned(),
            availability: tool.availability.as_str().to_owned(),
            requires_approval_hint: tool.requires_approval_hint,
            required_sandbox_capabilities: tool.required_sandbox_capabilities.clone(),
            default_compaction_rule: tool.default_compaction_rule.clone(),
        }
    }
}

#[derive(Debug, Clone)]
enum RegisteredToolCallAppOutcome {
    Executed(RegisteredToolExecutionOutcome),
    WaitingApproval(ApprovalRequestSnapshot),
}

const MAX_MODEL_TOOL_TURNS: usize = 4;

#[derive(Debug, Clone)]
struct GatewayIngressContext {
    gateway_name: String,
    external_thread_id: String,
    binding_state: String,
}

#[derive(Debug, Clone)]
struct ChannelPromptEvidenceInput {
    adapter_id: String,
    channel_kind: String,
    risk_class: String,
    external_message_id: String,
    external_thread_id: String,
    external_user_id: String,
    identity_binding_id: Option<String>,
    thread_binding_id: Option<String>,
    binding_state: String,
    attachment_skipped_reason: Option<String>,
    ingress_diagnostic_id: Option<String>,
    source_ingress_event_id: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PromptExecutionMode {
    Normal,
    DraftOnlyNoTools,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct FollowUpTriggerEvidence {
    trigger_kind: String,
    trigger_evidence: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ScheduleIntentDiagnostics {
    count: u32,
    pending_count: u32,
    latest_id: Option<String>,
    latest_state: Option<String>,
    latest_next_due_at: Option<String>,
    degraded_reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct RecurringTriggerDiagnostics {
    count: u32,
    due_count: u32,
    latest_id: Option<String>,
    latest_next_due_at: Option<String>,
    latest_last_fired_at: Option<String>,
    latest_gate_policy: Option<String>,
    latest_gate_reason: Option<String>,
    degraded_reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ScheduledAutomationDiagnostics {
    count: u32,
    latest_run_id: Option<String>,
    latest_state: Option<String>,
    latest_kind: Option<String>,
    latest_autonomy_decision_kind: Option<String>,
    latest_delivery_attempt_id: Option<String>,
    latest_tool_call_id: Option<String>,
    latest_approval_request_id: Option<String>,
    degraded_reason: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct LearningIntentDiagnostics {
    count: u32,
    pending_count: u32,
    latest_kind: Option<String>,
    latest_state: Option<String>,
    latest_route_target: Option<String>,
    degraded_reason: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct PromptGuardDiagnostics {
    latest_verdict: Option<String>,
    latest_reason_code: Option<String>,
    degraded_reason: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct ToolCompactionDiagnostics {
    latest_rule_id: Option<String>,
    latest_original_bytes: Option<u32>,
    latest_compacted_bytes: Option<u32>,
    latest_reason: Option<String>,
    degraded_reason: Option<String>,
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

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderCostEstimateRequest {
    pub provider: String,
    pub model: String,
    pub input_tokens: Option<u32>,
    pub output_tokens: Option<u32>,
    pub total_tokens: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderCostEstimate {
    pub currency: String,
    pub input_microunits: Option<u64>,
    pub output_microunits: Option<u64>,
    pub total_microunits: Option<u64>,
    pub state: String,
    pub reason: String,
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
    pub(crate) fn stewardship_store(&self) -> &U {
        &self.stewardship_store
    }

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
            workspace_root,
            session_tool_budget_limit,
            skill_attachment_policy_source: SkillAttachmentPolicySource::default(),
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

    pub(crate) fn extension_catalog_ref(&self) -> &K {
        &self.extension_catalog
    }

    pub(crate) fn skill_package_state_store_ref(&self) -> &dyn SkillPackageStateStorePort {
        self.skill_package_state_store.as_ref()
    }

    pub(crate) fn tool_registry_ref(&self) -> &R {
        &self.tool_registry
    }

    pub(crate) fn task_store_ref(&self) -> &T {
        &self.task_store
    }

    pub(crate) fn mcp_client_for_operator(&self) -> Option<Arc<dyn McpClientPort>> {
        self.mcp_client.0.clone()
    }

    pub(crate) fn mcp_operator_store_ref(&self) -> Option<&dyn McpOperatorStorePort> {
        self.mcp_operator_store.0.as_deref()
    }

    pub(crate) fn mcp_operator_config_catalog_ref(&self) -> &McpOperatorConfigCatalogInput {
        &self.mcp_operator_config_catalog
    }

    pub(crate) fn external_source_trust_policy_store_ref(
        &self,
    ) -> Option<&dyn ExternalSourceTrustPolicyStorePort> {
        self.external_source_trust_policy_store.0.as_deref()
    }

    pub(crate) fn executable_source_lifecycle_store_ref(
        &self,
    ) -> Option<&dyn ExecutableSourceLifecycleStorePort> {
        self.executable_source_lifecycle_store.0.as_deref()
    }

    pub(crate) fn remote_registry_catalog_ref(&self) -> Option<&dyn RemoteRegistryCatalogPort> {
        self.remote_registry_catalog.0.as_deref()
    }

    pub(crate) fn remote_registry_evidence_store_ref(
        &self,
    ) -> Option<&dyn RemoteRegistryEvidenceStorePort> {
        self.remote_registry_evidence_store.0.as_deref()
    }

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
        self.tool_registry.list_tools(query).await
    }

    pub async fn list_visible_tools_for_model(&self) -> Result<Vec<zen_agent_domain::ToolSpec>> {
        Ok(self
            .resolve_visible_tools_for_prompt_mode(PromptExecutionMode::Normal)
            .await?
            .visible_tools)
    }

    pub async fn inspect_tool_diagnostics(&self) -> Result<ToolDiagnosticsSnapshot> {
        self.inspect_tool_diagnostics_with_mcp_evidence(McpRuntimeDiagnosticsInput::default())
            .await
    }

    async fn inspect_tool_diagnostics_with_mcp_evidence(
        &self,
        mut mcp_evidence: McpRuntimeDiagnosticsInput,
    ) -> Result<ToolDiagnosticsSnapshot> {
        let registered_tools = self.tool_registry.list_tools(ToolSpecQuery::all()).await?;
        let visible_resolution = self
            .resolve_visible_tools_for_prompt_mode(PromptExecutionMode::Normal)
            .await?;
        let conflicts = self.tool_registry.list_conflicts().await?;
        let executable_sources = self
            .extension_catalog
            .list_local_executable_sources()
            .await?;
        let workspace_id = build_bootstrap_workspace();
        if let Some(store) = self.mcp_operator_store_ref() {
            for config in &self.mcp_operator_config_catalog_ref().configs {
                if let Some(evidence) = store
                    .latest_mcp_server_check_evidence(&workspace_id, &config.server_id)
                    .await?
                {
                    mcp_evidence.latest_server_checks.push(evidence);
                }
            }
        }
        let executable_lifecycle_evidence =
            if let Some(store) = self.executable_source_lifecycle_store_ref() {
                store
                    .list_executable_source_lifecycle_evidence(ExecutableSourceLifecycleQuery {
                        workspace_id,
                        source_kind: None,
                        source_id: None,
                        limit: 500,
                    })
                    .await?
            } else {
                Vec::new()
            };
        Ok(build_tool_diagnostics_snapshot_with_runtime_evidence(
            registered_tools,
            visible_resolution,
            conflicts,
            mcp_evidence,
            executable_sources,
            executable_lifecycle_evidence,
        ))
    }

    pub async fn read_mcp_resource_for_test(
        &self,
        request: ReadMcpResourceRequest,
    ) -> Result<McpResourceReadSnapshot> {
        let mcp_client = self
            .mcp_client
            .0
            .clone()
            .ok_or_else(|| anyhow!("MCP client is not configured"))?;
        read_mcp_resource(mcp_client, request).await
    }

    async fn resolve_visible_tools_for_prompt_mode(
        &self,
        prompt_mode: PromptExecutionMode,
    ) -> Result<VisibleToolResolution> {
        let registered_tools = self.tool_registry.list_tools(ToolSpecQuery::all()).await?;
        Ok(resolve_visible_tools(
            registered_tools,
            VisibleToolResolverContext {
                prompt_mode: match prompt_mode {
                    PromptExecutionMode::Normal => VisibleToolPromptMode::Normal,
                    PromptExecutionMode::DraftOnlyNoTools => {
                        VisibleToolPromptMode::DraftOnlyNoTools
                    }
                },
                model_supports_tools: self.chat_model.supports_tools(),
                sandbox_capabilities: runtime_visible_tool_sandbox_capabilities(),
                ..VisibleToolResolverContext::default()
            },
        ))
    }

    pub async fn list_tool_registry_conflicts(
        &self,
    ) -> Result<Vec<zen_agent_ports::ToolRegistryConflict>> {
        self.tool_registry.list_conflicts().await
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
        let projection_label = match (
            trace.used_compressed_projection,
            trace.projection_through_sequence_no,
        ) {
            (true, Some(through_sequence_no)) => {
                format!("projection=persisted through={through_sequence_no}")
            }
            (true, None) => "projection=persisted".to_owned(),
            (false, Some(through_sequence_no)) => {
                format!("projection=rebuilt through={through_sequence_no}")
            }
            (false, None) => "projection=none".to_owned(),
        };
        let mut note = format!(
            "context pressure {}: {}/{} units; memory={} profile_facts={} skill_blocks={} {} replay_events={}",
            trace.pressure_state,
            trace.used_context_units,
            trace.max_context_units,
            trace.memory_count,
            trace.profile_fact_count,
            trace.skill_block_count,
            projection_label,
            trace.replay_event_count
        );
        if !trace.profile_context_state.is_empty() {
            note.push_str(" profile_context=");
            note.push_str(&trace.profile_context_state);
        }
        if !trace.recovery_note.is_empty() {
            note.push_str(" recovery=");
            note.push_str(&trace.recovery_note);
        }
        note.push_str(" pressure_source=");
        note.push_str(&trace.pressure_source);
        note.push_str(" calibration_source=");
        note.push_str(&trace.calibration_source);
        if let Some(calibration_note) = trace.calibration_note.as_deref() {
            note.push(' ');
            note.push_str(calibration_note);
        }
        if let Some(reason) = trace.degraded_reason.as_deref() {
            note.push_str(" degraded_reason=");
            note.push_str(reason);
        }
        let note = sanitize_diagnostic_note(&note);
        self.append_runtime_event(
            session_id,
            next_sequence_no,
            RuntimeEventKind::ContextSignalEmitted,
            serde_json::to_string(&ContextSignalEmittedPayload {
                task_id: task_id.0.to_string(),
                pressure_state: trace.pressure_state.clone(),
                used_context_units: trace.used_context_units,
                max_context_units: trace.max_context_units,
                note,
                pressure_source: trace.pressure_source.clone(),
                calibration_source: trace.calibration_source.clone(),
                degraded_reason: trace.degraded_reason.clone(),
                memory_recall_summary: trace.memory_recall_summary.clone(),
                memory_recall_citations: trace.memory_recall_citations.clone(),
            })?,
        )
        .await?;
        Ok(())
    }

    pub async fn start_session(&self) -> Result<SessionRuntimeSnapshot> {
        let persisted = self.create_session_record().await?;
        let events = self
            .runtime_event_store
            .list_session_events(&persisted.session_id)
            .await?;

        Ok(build_session_snapshot(
            &persisted, &events, None, None, None,
        ))
    }

    async fn create_session_record(&self) -> Result<SessionRecord> {
        let now = OffsetDateTime::now_utc();
        let session = SessionRecord {
            session_id: SessionId(Uuid::new_v4()),
            workspace_id: build_bootstrap_workspace().0,
            lifecycle_state: SessionLifecycleState::Idle,
            created_at: now,
            updated_at: now,
        };

        let persisted = self.session_store.create_session(session).await?;
        let event = RuntimeEventRecord {
            event_id: RuntimeEventId(Uuid::new_v4()),
            session_id: persisted.session_id.clone(),
            sequence_no: 1,
            event_kind: RuntimeEventKind::SessionStarted,
            payload_json: json!({
                "session_id": persisted.session_id.0.to_string(),
            })
            .to_string(),
            recorded_at: now,
        };
        self.runtime_event_store.append_event(event).await?;
        Ok(persisted)
    }

    pub async fn get_session(&self, session_id: String) -> Result<Option<SessionRuntimeSnapshot>> {
        let session_id = SessionId(Uuid::parse_str(&session_id)?);
        let Some(session) = self.session_store.get_session(&session_id).await? else {
            return Ok(None);
        };
        let events = self
            .runtime_event_store
            .list_session_events(&session_id)
            .await?;
        let latest_task = self
            .task_store
            .get_latest_task_for_session(&session_id)
            .await?;
        let latest_approval = self
            .approval_request_store
            .get_latest_approval_for_session(&session_id)
            .await?;
        let latest_background_job = self
            .background_job_store
            .get_latest_background_job_for_session(&session_id)
            .await?;
        Ok(Some(build_session_snapshot(
            &session,
            &events,
            latest_task.as_ref(),
            latest_approval.as_ref(),
            latest_background_job.as_ref(),
        )))
    }

    pub async fn get_readiness(&self, request: ReadinessRequest) -> Result<ReadinessSnapshot> {
        let session = match request.session_id.as_deref() {
            Some(raw_session_id) => {
                let session_id = SessionId(Uuid::parse_str(raw_session_id)?);
                self.session_store.get_session(&session_id).await?
            }
            None => None,
        };

        let session_found = request.session_id.as_ref().map(|_| session.is_some());
        let workspace_id = session
            .as_ref()
            .map(|session| session.workspace_id.clone())
            .unwrap_or_else(|| build_bootstrap_workspace().0);

        let basic_input = BasicReadinessInput {
            workspace_id: workspace_id.clone(),
            session_id: request.session_id.clone(),
            session_found,
        };
        let mut checks = build_basic_readiness_snapshot(basic_input)?.checks;
        let requested_tool_name = request
            .prompt_text
            .as_deref()
            .and_then(extract_readiness_requested_tool_name);
        let provider_metadata = self.chat_model.capability_metadata();
        let llm_compaction_provider_capable = provider_metadata
            .max_context_units
            .is_some_and(|units| units > 0);
        let tool_prompt_requested = requested_tool_name.is_some();
        checks.push(build_provider_readiness_check(ProviderReadinessInput {
            provider: provider_metadata.provider,
            model: provider_metadata.model,
            streaming_state: provider_metadata.streaming_state,
            streaming_unsupported_reason: provider_metadata.streaming_unsupported_reason,
            tool_calls_state: provider_metadata.tool_calls_state,
            tool_calls_unsupported_reason: provider_metadata.tool_calls_unsupported_reason,
            max_context_units: provider_metadata.max_context_units,
            tool_prompt_requested,
        }));
        checks.push(build_credential_readiness_check(
            self.load_credential_readiness_input().await?,
        ));
        let tool_diagnostics = self.inspect_tool_diagnostics().await?;
        let requested_tool_visible = requested_tool_name.as_ref().is_some_and(|name| {
            tool_diagnostics
                .tools
                .iter()
                .any(|tool| tool.name == *name && tool.model_visible)
        });
        let requested_tool_conflicted = requested_tool_name.as_ref().is_some_and(|name| {
            tool_diagnostics
                .conflicts
                .iter()
                .any(|conflict| conflict.tool_name == *name)
        });
        let hidden_reason_codes = tool_diagnostics
            .tools
            .iter()
            .filter(|tool| !tool.model_visible)
            .map(|tool| tool.visibility_reason_code.clone())
            .collect::<Vec<_>>();
        checks.push(build_tool_readiness_check(ToolReadinessInput {
            registered_tool_count: tool_diagnostics.registered_tool_count,
            visible_tool_count: tool_diagnostics.visible_tool_count,
            conflict_count: tool_diagnostics.conflict_count,
            toolsets: tool_diagnostics.toolsets.clone(),
            requested_tool_name: requested_tool_name.clone(),
            requested_tool_visible,
            requested_tool_conflicted,
            hidden_reason_codes,
        }));
        let ecosystem_snapshot = build_local_ecosystem_snapshot(LocalEcosystemBuildInput {
            sources: Vec::new(),
            tools: tool_diagnostics
                .tools
                .iter()
                .map(|tool| EcosystemToolProjectionInput {
                    tool_name: tool.name.clone(),
                    source_id: tool.source.clone(),
                    model_visible: tool.model_visible,
                    reason_code: tool.visibility_reason_code.clone(),
                    requires_approval: tool.requires_approval_hint,
                    required_sandbox_capabilities: tool.required_sandbox_capabilities.clone(),
                })
                .collect(),
        });
        checks.push(build_ecosystem_readiness_check(EcosystemReadinessInput {
            snapshot: ecosystem_snapshot,
        }));
        checks.extend(
            self.extensions()
                .inspect_local_executable_source_readiness_checks()
                .await?,
        );
        let mut trust_sources = vec![self.provider_trust_readiness_source().await?];
        let mcp_static_input = self.load_mcp_static_readiness_input().await?;
        trust_sources.extend(mcp_static_input.trust_sources.clone());
        checks.push(build_mcp_static_readiness_check(mcp_static_input));
        checks.push(build_registry_static_readiness_check(
            self.load_registry_static_readiness_input().await?,
        ));
        checks.push(build_external_source_trust_readiness_check(
            build_external_source_trust_readiness_input(trust_sources),
        ));
        checks.push(build_hook_lifecycle_readiness_check(
            self.load_hook_readiness_input().await?,
        ));
        let (skill_input, skill_resolution_for_prompt) = self
            .resolve_skill_readiness_with_resolution(&workspace_id, &request.skill_names)
            .await?;
        checks.push(build_skill_readiness_check(skill_input));
        let skill_package_readiness = self.extensions().inspect_skill_package_readiness().await?;
        checks.push(build_skill_package_catalog_readiness_check(
            SkillPackageReadinessCheckInput {
                package_count: skill_package_readiness.total_count,
                disabled_count: skill_package_readiness.disabled_count,
                setup_needed_count: skill_package_readiness.setup_needed_count,
                blocked_count: skill_package_readiness.blocked_count,
                script_warning_count: skill_package_readiness.script_warning_count,
                reason_codes: skill_package_readiness.reason_codes,
                evidence_json: skill_package_readiness.evidence_json,
            },
        ));
        let skill_lifecycle_readiness = self.learning().inspect_skill_lifecycle_readiness().await?;
        checks.push(build_skill_lifecycle_readiness_check(
            SkillLifecycleReadinessCheckInput {
                active_version_count: skill_lifecycle_readiness.active_version_count,
                rollback_capable_entry_count: skill_lifecycle_readiness
                    .rollback_capable_entry_count,
                candidate_needs_review_count: skill_lifecycle_readiness
                    .candidate_needs_review_count,
                reason_codes: skill_lifecycle_readiness.reason_codes,
                evidence_json: skill_lifecycle_readiness.evidence_json,
            },
        ));
        let prompt_input = self
            .estimate_prompt_context_for_readiness(
                session.as_ref(),
                &workspace_id,
                request.prompt_text.as_deref(),
                &skill_resolution_for_prompt,
            )
            .await?;
        checks.push(build_prompt_context_readiness_check(prompt_input));
        let llm_compaction_policy = self.llm_compaction.policy.clone();
        let llm_compaction_diagnostics = match session.as_ref() {
            Some(session) => {
                build_llm_compaction_diagnostics(
                    &self.context_projection_store,
                    &session.session_id,
                    &llm_compaction_policy,
                )
                .await?
            }
            None => crate::session::diagnostics::LlmCompactionDiagnosticsSnapshot {
                policy_enabled: false,
                configured_mode: llm_compaction_policy.mode.as_str().to_owned(),
                active_mode: "deterministic".to_owned(),
                breaker_state: "operator_disabled".to_owned(),
                breaker_reason: Some("operator_disabled".to_owned()),
                consecutive_failures: 0,
                latest_attempt_id: None,
                latest_attempt_layer: None,
                latest_attempt_state: None,
                latest_attempt_provider: None,
                latest_attempt_model: None,
                latest_attempt_input_units: None,
                latest_attempt_output_units: None,
                latest_attempt_fallback_reason: None,
                latest_attempt_validation_failure: None,
                latest_attempt_cost_micros: None,
                deterministic_fallback_available: true,
            },
        };
        checks.push(build_llm_compaction_readiness_check(
            LlmCompactionReadinessInput {
                policy_enabled: llm_compaction_diagnostics.policy_enabled,
                configured_mode: llm_compaction_diagnostics.configured_mode,
                provider_capable: llm_compaction_provider_capable,
                breaker_state: llm_compaction_diagnostics.breaker_state,
                breaker_reason: llm_compaction_diagnostics.breaker_reason,
                consecutive_failures: llm_compaction_diagnostics.consecutive_failures,
                latest_attempt_state: llm_compaction_diagnostics.latest_attempt_state,
                latest_fallback_reason: llm_compaction_diagnostics.latest_attempt_fallback_reason,
                deterministic_fallback_available: llm_compaction_diagnostics
                    .deterministic_fallback_available,
            },
        ));
        let requested_tool = requested_tool_name.as_ref().and_then(|name| {
            tool_diagnostics
                .tools
                .iter()
                .find(|tool| tool.name == *name)
        });
        let requested_tool_requires_approval = requested_tool
            .map(|tool| tool.requires_approval_hint)
            .unwrap_or(false);
        let requested_tool_missing_sandbox_capabilities = requested_tool
            .filter(|tool| !tool.model_visible && tool.visibility_reason_code == "FILTERED_SANDBOX")
            .map(|tool| tool.required_sandbox_capabilities.clone())
            .unwrap_or_default();
        let approval_required_tool_names = tool_diagnostics
            .tools
            .iter()
            .filter(|tool| tool.model_visible && tool.requires_approval_hint)
            .map(|tool| tool.name.clone())
            .collect::<Vec<_>>();
        let budget = match (session.as_ref(), request.session_id.as_ref()) {
            (Some(_), Some(session_id)) => {
                let usage = self
                    .budget_ledger
                    .get_budget_usage(BudgetUsageQuery::session(session_id))
                    .await?;
                (
                    Some(usage.consumed_tool_units),
                    Some(self.session_tool_budget_limit.max_tool_units),
                )
            }
            _ => (None, None),
        };
        checks.push(build_policy_sandbox_budget_readiness_check(
            PolicySandboxBudgetReadinessInput {
                session_id: request.session_id.clone(),
                requested_tool_name: requested_tool_name.clone(),
                requested_tool_requires_approval,
                requested_tool_missing_sandbox_capabilities,
                approval_required_tool_names,
                consumed_tool_units: budget.0,
                max_tool_units: budget.1,
                estimated_tool_units: requested_tool.map(|_| 1).unwrap_or(0),
            },
        ));
        let shell_classification = request.shell_command.as_deref().map(classify_shell_command);
        checks.push(build_shell_readiness_check(ShellReadinessInput {
            classification: shell_classification
                .as_ref()
                .map(|classification| classification.classification.clone()),
            reason_code: shell_classification
                .as_ref()
                .map(|classification| classification.reason_code.clone()),
            hint: shell_classification
                .as_ref()
                .map(|classification| classification.hint.clone()),
            command_preview_present: request.shell_command.is_some(),
        }));
        let path_classification = request.path.as_deref().map(classify_workspace_path);
        checks.push(build_path_readiness_check(PathReadinessInput {
            state: path_classification
                .as_ref()
                .map(|classification| classification.state.clone()),
            reason_code: path_classification
                .as_ref()
                .map(|classification| classification.reason_code.clone()),
            normalized_path_hint: path_classification
                .as_ref()
                .map(|classification| classification.normalized_path_hint.clone()),
            path_preview_present: request.path.is_some(),
        }));

        build_readiness_snapshot(ReadinessBuildInput {
            workspace_id,
            session_id: request.session_id,
            checks,
        })
    }

    async fn load_hook_readiness_input(&self) -> Result<HookReadinessInput> {
        let Some(registry) = self.hook_registry.0.as_ref() else {
            return Ok(HookReadinessInput::default());
        };
        let snapshot = registry
            .lifecycle_readiness(HookLifecycleReadinessQuery::default())
            .await?;
        Ok(HookReadinessInput {
            total_count: snapshot.total_count,
            enabled_count: snapshot.enabled_count,
            disabled_count: snapshot.disabled_count,
            blocked_count: snapshot.blocked_count,
            setup_needed_count: snapshot.setup_needed_count,
            audit_only_count: snapshot.audit_only_count,
            external_execution_blocked_count: snapshot.external_execution_blocked_count,
            trusted_count: snapshot.trusted_count,
            needs_review_count: snapshot.needs_review_count,
            trust_blocked_count: snapshot.trust_blocked_count,
            unknown_trust_count: snapshot.unknown_trust_count,
            supported_lifecycle_events: snapshot.supported_lifecycle_events,
            blocked_reasons: snapshot.blocked_reasons.clone(),
            reason_codes: snapshot.blocked_reasons,
        })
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

    async fn load_credential_readiness_input(&self) -> Result<CredentialReadinessInput> {
        let Some(pool) = self.credential_pool.0.as_ref() else {
            return Ok(CredentialReadinessInput::default());
        };
        let snapshot = pool
            .readiness_snapshot(CredentialReadinessQuery::default())
            .await?;
        Ok(CredentialReadinessInput {
            total_count: snapshot.total_count,
            configured_count: snapshot.configured_count,
            missing_count: snapshot.missing_count,
            invalid_count: snapshot.invalid_count,
            disabled_count: snapshot.disabled_count,
            setup_needed_count: snapshot.setup_needed_count,
            missing_env_keys: snapshot
                .references
                .iter()
                .filter_map(|item| item.missing_env_key.clone())
                .collect(),
            redaction_markers: snapshot
                .references
                .iter()
                .map(|item| item.redaction_marker.clone())
                .collect(),
            reason_codes: snapshot
                .references
                .iter()
                .filter_map(|item| item.reason_code.clone())
                .collect(),
            references: snapshot
                .references
                .into_iter()
                .map(|item| CredentialReadinessReferenceInput {
                    credential_ref: item.credential_ref.as_str().to_owned(),
                    kind: item.kind.as_str().to_owned(),
                    scope: item.scope.as_str().to_owned(),
                    source: item.source.as_str().to_owned(),
                    state: item.state.as_str().to_owned(),
                    missing_env_key: item.missing_env_key,
                    last_checked_at: item.last_checked_at,
                    rotation_hint: item.rotation_hint,
                    redaction_marker: item.redaction_marker,
                    reason_code: item.reason_code,
                })
                .collect(),
        })
    }

    async fn load_mcp_static_readiness_input(&self) -> Result<McpStaticReadinessInput> {
        let mcp_dir = self.workspace_root.join(".zen-agent").join("mcp");
        match zen_agent_adapters::load_mcp_server_configs_from_dir(&mcp_dir) {
            Ok(report) => {
                let mut trust_sources = Vec::new();
                let mut servers = Vec::new();
                for config in &report.configs {
                    let source_id = ExternalSourceId::new(format!("mcp.{}", config.server_id))?;
                    let requested_transport = match config.transport.as_str() {
                        "stdio" => SourceTransport::Stdio,
                        "http" => SourceTransport::Http,
                        "sse" => SourceTransport::Sse,
                        _ => SourceTransport::Stdio,
                    };
                    let trust_source = self
                        .mcp_trust_readiness_source(source_id, requested_transport)
                        .await?;
                    servers.push(build_mcp_server_static_readiness_input(
                        McpServerStaticReadinessConfigInput {
                            server_id: config.server_id.clone(),
                            display_name: config.display_name.clone(),
                            enabled: config.enabled,
                            transport: config.transport.clone(),
                            read_only: config.read_only,
                            startup_policy: config.startup_policy.clone(),
                            env_keys: config.env_keys.clone(),
                            credential_refs: config
                                .credential_ref
                                .iter()
                                .cloned()
                                .collect::<Vec<_>>(),
                            allowed_tool_name_prefixes: config.allowed_tool_name_prefixes.clone(),
                            allowed_resource_uri_prefixes: config
                                .allowed_resource_uri_prefixes
                                .clone(),
                        },
                        &trust_source,
                    ));
                    trust_sources.push(trust_source);
                }
                for error in &report.errors {
                    servers.push(build_invalid_mcp_server_static_readiness_input(
                        McpServerStaticReadinessErrorInput {
                            file_name: error.file_name.clone(),
                            reason_code: error.reason_code.clone(),
                            message: error.message.clone(),
                        },
                    ));
                }
                Ok(McpStaticReadinessInput {
                    config_count: report.configs.len() + report.errors.len(),
                    enabled_count: report
                        .configs
                        .iter()
                        .filter(|config| config.enabled)
                        .count(),
                    invalid_count: report.errors.len(),
                    conflict_count: 0,
                    server_states: servers
                        .iter()
                        .map(|server| format!("{}:{}", server.server_id, server.state))
                        .collect(),
                    next_actions: report
                        .errors
                        .iter()
                        .map(|error| {
                            format!(
                                "Fix invalid MCP config {}: {}",
                                error.file_name, error.message
                            )
                        })
                        .collect(),
                    trust_sources,
                    servers,
                    conflict_owners: Vec::new(),
                })
            }
            Err(error) => Ok(McpStaticReadinessInput {
                config_count: 0,
                enabled_count: 0,
                invalid_count: 1,
                conflict_count: 0,
                server_states: vec!["mcp_config_loader:blocked".to_owned()],
                next_actions: vec![format!("Fix MCP config directory access: {error}")],
                trust_sources: Vec::new(),
                servers: Vec::new(),
                conflict_owners: Vec::new(),
            }),
        }
    }

    async fn load_registry_static_readiness_input(&self) -> Result<RegistryStaticReadinessInput> {
        let configs = self
            .extension_catalog
            .list_remote_registry_sources()
            .await?;
        let mut sources = Vec::with_capacity(configs.len());
        for config in &configs {
            let latest_refresh = if let Some(store) = self.remote_registry_evidence_store_ref() {
                store
                    .latest_remote_registry_refresh_evidence(&config.registry_id)
                    .await?
            } else {
                None
            };
            sources.push(RegistryStaticReadinessSourceInput {
                registry_id: config.registry_id.clone(),
                display_name: config.display_name.clone(),
                transport: config.transport.as_str().to_owned(),
                enabled: config.enabled,
                state: if config.enabled {
                    "configured".to_owned()
                } else {
                    "disabled".to_owned()
                },
                reason_code: "remote_registry.entry.review_required".to_owned(),
                trust_policy_ref: config.trust_policy_ref.clone(),
                trust_state: "needs_review".to_owned(),
                credential_refs: config.credential_ref.clone().into_iter().collect(),
                index_url_summary: summarize_registry_index_url(&config.index_url),
                network_egress_allowed: config.network_egress_allowed,
                latest_refresh_reason_code: latest_refresh
                    .as_ref()
                    .map(|evidence| evidence.reason_code.clone()),
                latest_refresh_entry_count: latest_refresh
                    .as_ref()
                    .map(|evidence| evidence.entry_count),
                latest_refresh_blocked_entry_count: latest_refresh
                    .as_ref()
                    .map(|evidence| evidence.blocked_entry_count),
                latest_refresh_degraded_entry_count: latest_refresh
                    .as_ref()
                    .map(|evidence| evidence.degraded_entry_count),
                next_action: config
                    .enabled
                    .then(|| "Review registry policy before refresh.".to_owned()),
            });
        }

        Ok(RegistryStaticReadinessInput {
            source_count: configs.len(),
            invalid_count: 0,
            trust_blocked_count: 0,
            credential_missing_count: configs
                .iter()
                .filter(|config| config.credential_ref.is_none())
                .count(),
            sources,
        })
    }

    async fn provider_trust_readiness_source(
        &self,
    ) -> Result<ExternalSourceTrustReadinessSourceInput> {
        self.trust_readiness_source(ExternalSourceTrustRequirement {
            source_kind: ExternalSourceKind::Provider,
            source_id: ExternalSourceId::new("provider.default")?,
            requested_credential_scope: Some(CredentialScope::Provider),
            requested_transport: Some(SourceTransport::Local),
        })
        .await
    }

    async fn mcp_trust_readiness_source(
        &self,
        source_id: ExternalSourceId,
        transport: SourceTransport,
    ) -> Result<ExternalSourceTrustReadinessSourceInput> {
        self.trust_readiness_source(ExternalSourceTrustRequirement {
            source_kind: ExternalSourceKind::Mcp,
            source_id,
            requested_credential_scope: Some(CredentialScope::Mcp),
            requested_transport: Some(transport),
        })
        .await
    }

    async fn trust_readiness_source(
        &self,
        requirement: ExternalSourceTrustRequirement,
    ) -> Result<ExternalSourceTrustReadinessSourceInput> {
        let policy = if let Some(store) = self.external_source_trust_policy_store.0.as_ref() {
            store
                .get_trust_policy_for_source(requirement.source_kind, &requirement.source_id)
                .await?
        } else {
            None
        };
        Ok(build_trust_readiness_source(requirement, policy.as_ref()))
    }

    pub async fn create_stewardship_goal(
        &self,
        request: CreateStewardshipGoalRequest,
    ) -> Result<StewardshipGoalSnapshot> {
        let now = OffsetDateTime::now_utc();
        let goal = StewardshipGoal::new(
            StewardshipGoalId(Uuid::new_v4()),
            build_bootstrap_workspace().0,
            request.title,
            request.success_criteria,
            request.stewardship_scope,
            now,
        );
        goal.validate()?;
        build_stewardship_goal_snapshot(self.stewardship_store.upsert_goal(goal).await?)
    }

    pub async fn list_stewardship_goals(
        &self,
        state: Option<String>,
        limit: usize,
    ) -> Result<Vec<StewardshipGoalSnapshot>> {
        let goals = self
            .stewardship_store
            .list_goals(state.as_deref(), limit)
            .await?;
        goals
            .into_iter()
            .map(build_stewardship_goal_snapshot)
            .collect()
    }

    pub async fn get_stewardship_goal(
        &self,
        goal_id: &str,
    ) -> Result<Option<StewardshipGoalSnapshot>> {
        let goal_id = StewardshipGoalId(Uuid::parse_str(goal_id)?);
        self.stewardship_store
            .get_goal(&goal_id)
            .await?
            .map(build_stewardship_goal_snapshot)
            .transpose()
    }

    pub async fn close_stewardship_goal(
        &self,
        goal_id: &str,
        reason: String,
    ) -> Result<Option<StewardshipGoalSnapshot>> {
        let goal_id = StewardshipGoalId(Uuid::parse_str(goal_id)?);
        let Some(mut goal) = self.stewardship_store.get_goal(&goal_id).await? else {
            return Ok(None);
        };
        goal.close(reason, OffsetDateTime::now_utc());
        build_stewardship_goal_snapshot(self.stewardship_store.upsert_goal(goal).await?).map(Some)
    }

    pub async fn create_follow_up(
        &self,
        request: CreateFollowUpRequest,
    ) -> Result<FollowUpTaskSnapshot> {
        let goal_id = StewardshipGoalId(Uuid::parse_str(&request.goal_id)?);
        let Some(goal) = self.stewardship_store.get_goal(&goal_id).await? else {
            return Err(anyhow!("stewardship goal not found"));
        };
        if goal.state.as_str() != "ACTIVE" {
            return Err(anyhow!("stewardship goal is not active"));
        }
        let session_id = SessionId(Uuid::parse_str(&request.session_id)?);
        if self.session_store.get_session(&session_id).await?.is_none() {
            return Err(anyhow!("session not found"));
        }
        let now = OffsetDateTime::now_utc();
        let follow_up = FollowUpTask::new(
            FollowUpTaskId(Uuid::new_v4()),
            goal_id,
            session_id,
            request.action_summary,
            now,
        );
        follow_up.validate()?;
        let follow_up = self.stewardship_store.upsert_follow_up(follow_up).await?;
        self.record_goal_memory_link_idempotent(
            follow_up.goal_id.clone(),
            GoalMemoryLinkKind::FollowUpTask,
            follow_up.follow_up_task_id.0,
            format!(
                "Follow-up task {} created for session {}",
                follow_up.follow_up_task_id.0, follow_up.session_id.0
            ),
            format!("FOLLOW_UP_TASK:{}", follow_up.follow_up_task_id.0),
            80,
        )
        .await?;
        build_follow_up_snapshot(follow_up)
    }

    pub async fn create_schedule_intent(
        &self,
        request: CreateScheduleIntentRequest,
    ) -> Result<ScheduleIntentSnapshot> {
        let now = OffsetDateTime::now_utc();
        let workspace_id = if request.workspace_id.trim().is_empty() {
            build_bootstrap_workspace().0
        } else {
            request.workspace_id.clone()
        };
        let guard_verdict = self
            .prompt_guard
            .evaluate_prompt(PromptGuardRequest {
                workspace_id: workspace_id.clone(),
                session_id: None,
                task_id: None,
                source_kind: PromptGuardSourceKind::ScheduleIntent,
                source_text: request.natural_language.clone(),
            })
            .await?;
        let parsed = parse_schedule_intent_text(&request.natural_language, now);
        let goal_id = request
            .goal_id
            .as_deref()
            .filter(|value| !value.trim().is_empty())
            .map(Uuid::parse_str)
            .transpose()?
            .map(StewardshipGoalId);
        let goal_proposal = if goal_id.is_none() {
            format!("Create goal for schedule intent: {}", parsed.action_summary)
        } else {
            String::new()
        };
        if let Some(goal_id) = &goal_id {
            let Some(goal) = self.stewardship_store.get_goal(goal_id).await? else {
                return Err(anyhow!("stewardship goal not found"));
            };
            if goal.state.as_str() != "ACTIVE" {
                return Err(anyhow!("stewardship goal is not active"));
            }
        }
        if let Some(channel_id) = request.target_channel_id.as_deref() {
            if !channel_id.trim().is_empty()
                && self
                    .gateway_binding_store
                    .get_channel_by_adapter_id(channel_id)
                    .await?
                    .is_none()
            {
                return Err(anyhow!("target channel not found"));
            }
        }
        let required_autonomy_level = AutonomyLevel::from_str(&request.required_autonomy_level)?;
        let workspace_level = self
            .autonomy_store
            .get_workspace_autonomy_level(&workspace_id)
            .await?;
        let mut intent = ScheduleIntent::new(
            ScheduleIntentId(Uuid::new_v4()),
            workspace_id,
            goal_id.clone(),
            goal_proposal,
            parsed.action_summary,
            parsed.recurrence,
            parsed.timezone,
            parsed.next_due_at,
            ScheduleIntentTargetAction::DraftReport,
            request
                .target_channel_id
                .filter(|value| !value.trim().is_empty()),
            request.allowed_tools,
            required_autonomy_level.clone(),
            request.natural_language,
            guard_verdict.outcome.as_str(),
            now,
        );
        intent.review_note = parsed.review_note;
        if guard_verdict.outcome != PromptGuardVerdictOutcome::Allow {
            intent.block(
                format!(
                    "prompt guard {}: {}",
                    guard_verdict.outcome.as_str(),
                    guard_verdict.detail
                ),
                now,
            );
        } else if parsed.state == "CLARIFICATION_NEEDED" {
            intent.require_clarification(parsed.ambiguous_reason, now);
        } else if goal_id.is_none() {
            intent.require_review("schedule intent requires explicit goal confirmation", now);
        } else if autonomy_rank(&required_autonomy_level) > autonomy_rank(&workspace_level) {
            intent.require_review(
                format!(
                    "required autonomy {} exceeds workspace autonomy {}",
                    required_autonomy_level.as_str(),
                    workspace_level.as_str()
                ),
                now,
            );
        }
        let persisted = self
            .stewardship_store
            .upsert_schedule_intent(intent)
            .await?;
        if let Some(goal_id) = persisted.goal_id.clone() {
            self.record_goal_memory_link_idempotent(
                goal_id,
                GoalMemoryLinkKind::ScheduleIntent,
                persisted.schedule_intent_id.0,
                format!(
                    "Schedule intent {} created with {}",
                    persisted.schedule_intent_id.0,
                    persisted.recurrence.summary()
                ),
                format!("SCHEDULE_INTENT:{}", persisted.schedule_intent_id.0),
                80,
            )
            .await?;
        }
        build_schedule_intent_snapshot(persisted)
    }

    pub async fn list_schedule_intents(
        &self,
        workspace_id: &str,
        state: Option<String>,
        limit: usize,
    ) -> Result<Vec<ScheduleIntentSnapshot>> {
        let intents = self
            .stewardship_store
            .list_schedule_intents(workspace_id, state.as_deref(), limit)
            .await?;
        intents
            .into_iter()
            .map(build_schedule_intent_snapshot)
            .collect()
    }

    pub async fn get_schedule_intent(
        &self,
        schedule_intent_id: &str,
    ) -> Result<Option<ScheduleIntentSnapshot>> {
        let schedule_intent_id = ScheduleIntentId(Uuid::parse_str(schedule_intent_id)?);
        self.stewardship_store
            .get_schedule_intent(&schedule_intent_id)
            .await?
            .map(build_schedule_intent_snapshot)
            .transpose()
    }

    pub async fn preview_schedule(
        &self,
        request: PreviewScheduleRequest,
    ) -> Result<Option<ScheduleRunPreviewSnapshot>> {
        preview_schedule_snapshot(&self.stewardship_store, request).await
    }

    pub async fn list_upcoming_schedules(
        &self,
        request: ListUpcomingSchedulesRequest,
    ) -> Result<Vec<ScheduleRunPreviewSnapshot>> {
        list_upcoming_schedule_snapshots(&self.stewardship_store, request).await
    }

    pub async fn cancel_schedule_intent(
        &self,
        schedule_intent_id: &str,
        reason: String,
    ) -> Result<Option<ScheduleIntentSnapshot>> {
        let schedule_intent_id = ScheduleIntentId(Uuid::parse_str(schedule_intent_id)?);
        let Some(mut intent) = self
            .stewardship_store
            .get_schedule_intent(&schedule_intent_id)
            .await?
        else {
            return Ok(None);
        };
        intent.cancel(reason, OffsetDateTime::now_utc());
        build_schedule_intent_snapshot(
            self.stewardship_store
                .upsert_schedule_intent(intent)
                .await?,
        )
        .map(Some)
    }

    pub async fn approve_schedule_intent(
        &self,
        schedule_intent_id: &str,
        note: String,
    ) -> Result<Option<ScheduleIntentSnapshot>> {
        let schedule_intent_id = ScheduleIntentId(Uuid::parse_str(schedule_intent_id)?);
        let Some(mut intent) = self
            .stewardship_store
            .get_schedule_intent(&schedule_intent_id)
            .await?
        else {
            return Ok(None);
        };
        intent.approve(note, OffsetDateTime::now_utc());
        build_schedule_intent_snapshot(
            self.stewardship_store
                .upsert_schedule_intent(intent)
                .await?,
        )
        .map(Some)
    }

    pub async fn reject_schedule_intent(
        &self,
        request: RejectScheduleIntentRequest,
    ) -> Result<Option<ScheduleIntentSnapshot>> {
        reject_schedule_intent_snapshot(&self.stewardship_store, request, OffsetDateTime::now_utc())
            .await
    }

    pub async fn activate_schedule_intent(
        &self,
        request: ActivateScheduleIntentRequest,
    ) -> Result<ActivateScheduleIntentResult> {
        let schedule_intent_id = ScheduleIntentId(Uuid::parse_str(&request.schedule_intent_id)?);
        let Some(intent) = self
            .stewardship_store
            .get_schedule_intent(&schedule_intent_id)
            .await?
        else {
            return Err(anyhow!("schedule intent not found"));
        };
        if intent.state != ScheduleIntentState::Approved {
            return Err(anyhow!("schedule intent is not approved"));
        }
        if intent.review_state.as_str() != "APPROVED" {
            return Err(anyhow!("schedule intent review is not approved"));
        }
        let Some(goal_id) = intent.goal_id.clone() else {
            return Err(anyhow!("approved schedule intent requires goal id"));
        };
        let Some(goal) = self.stewardship_store.get_goal(&goal_id).await? else {
            return Err(anyhow!("stewardship goal not found"));
        };
        if goal.state.as_str() != "ACTIVE" {
            return Err(anyhow!("stewardship goal is not active"));
        }

        let existing = self
            .stewardship_store
            .list_watch_triggers_for_goal(&goal_id, 100)
            .await?
            .into_iter()
            .find(|trigger| {
                trigger.origin_schedule_intent_id.as_ref() == Some(&schedule_intent_id)
                    && trigger.is_recurring()
                    && trigger.state != WatchTriggerState::Canceled
            });
        if let Some(trigger) = existing {
            return Ok(ActivateScheduleIntentResult {
                schedule_intent: build_schedule_intent_snapshot_with_trigger_state(intent, true)?,
                follow_up_task_id: trigger.follow_up_task_id.0.to_string(),
                watch_trigger_id: trigger.watch_trigger_id.0.to_string(),
                created: false,
            });
        }

        let session = self.create_session_record().await?;
        let now = OffsetDateTime::now_utc();
        let follow_up = self
            .stewardship_store
            .upsert_follow_up(FollowUpTask::new(
                FollowUpTaskId(Uuid::new_v4()),
                goal_id.clone(),
                session.session_id,
                intent.action_summary.clone(),
                now,
            ))
            .await?;
        let trigger = self
            .stewardship_store
            .upsert_watch_trigger(WatchTrigger::recurring_time_due(
                Uuid::new_v4(),
                goal_id.clone(),
                follow_up.follow_up_task_id.clone(),
                schedule_intent_id.clone(),
                intent.recurrence.clone(),
                intent.timezone.clone(),
                intent.next_due_at,
                now,
            ))
            .await?;
        self.record_goal_memory_link_idempotent(
            goal_id.clone(),
            GoalMemoryLinkKind::ScheduleIntent,
            schedule_intent_id.0,
            format!(
                "Schedule intent {} activated by operator: {}",
                schedule_intent_id.0, request.operator_note
            ),
            format!("SCHEDULE_INTENT:{}", schedule_intent_id.0),
            90,
        )
        .await?;
        self.record_goal_memory_link_idempotent(
            goal_id,
            GoalMemoryLinkKind::WatchTrigger,
            trigger.watch_trigger_id.0,
            format!(
                "Recurring watch trigger {} created from schedule intent {}",
                trigger.watch_trigger_id.0, schedule_intent_id.0
            ),
            format!("WATCH_TRIGGER:{}", trigger.watch_trigger_id.0),
            90,
        )
        .await?;

        Ok(ActivateScheduleIntentResult {
            schedule_intent: build_schedule_intent_snapshot_with_trigger_state(intent, true)?,
            follow_up_task_id: follow_up.follow_up_task_id.0.to_string(),
            watch_trigger_id: trigger.watch_trigger_id.0.to_string(),
            created: true,
        })
    }

    pub async fn set_workspace_autonomy_level(
        &self,
        workspace_id: &str,
        level: &str,
    ) -> Result<AutonomyLevelSnapshot> {
        let level = AutonomyLevel::from_str(level)?;
        let persisted = self
            .autonomy_store
            .set_workspace_autonomy_level(workspace_id, level.clone())
            .await?;
        let audit = AutonomyAuditEvent::new(
            Uuid::new_v4(),
            workspace_id,
            AutonomyAuditEventKind::LevelSet,
            None,
            None,
            format!("workspace={workspace_id}; level={}", persisted.as_str()),
            OffsetDateTime::now_utc(),
        );
        self.autonomy_store
            .record_autonomy_audit_event(audit)
            .await?;
        Ok(build_level_snapshot(workspace_id, persisted))
    }

    pub async fn get_workspace_autonomy_level(
        &self,
        workspace_id: &str,
    ) -> Result<AutonomyLevelSnapshot> {
        let level = self
            .autonomy_store
            .get_workspace_autonomy_level(workspace_id)
            .await?;
        Ok(build_level_snapshot(workspace_id, level))
    }

    pub async fn grant_delegation_scope(
        &self,
        request: GrantDelegationScopeRequest,
    ) -> Result<DelegationScopeSnapshot> {
        let goal_id = StewardshipGoalId(Uuid::parse_str(&request.goal_id)?);
        let allowed_actions = request
            .allowed_actions
            .iter()
            .map(|action| AutonomyActionKind::from_str(action))
            .collect::<Result<Vec<_>>>()?;
        let scope = DelegationScope::new(
            DelegationScopeId(Uuid::new_v4()),
            request.workspace_id.clone(),
            goal_id,
            AutonomyLevel::from_str(&request.autonomy_level)?,
            allowed_actions,
            request.allowed_tools,
            request.allowed_channels,
            request.starts_at,
            request.expires_at,
            request.grant_reason,
        );
        let persisted = self.autonomy_store.upsert_delegation_scope(scope).await?;
        let audit = AutonomyAuditEvent::new(
            Uuid::new_v4(),
            persisted.workspace_id.clone(),
            AutonomyAuditEventKind::DelegationGranted,
            Some(persisted.delegation_scope_id.clone()),
            None,
            format!(
                "workspace={}; goal={}; grant_reason={}",
                persisted.workspace_id, persisted.goal_id.0, persisted.grant_reason
            ),
            OffsetDateTime::now_utc(),
        );
        self.autonomy_store
            .record_autonomy_audit_event(audit)
            .await?;
        build_delegation_scope_snapshot(persisted)
    }

    pub async fn revoke_delegation_scope(
        &self,
        scope_id: &str,
        reason: String,
    ) -> Result<Option<DelegationScopeSnapshot>> {
        let scope_id = DelegationScopeId(Uuid::parse_str(scope_id)?);
        let Some(mut scope) = self.autonomy_store.get_delegation_scope(&scope_id).await? else {
            return Ok(None);
        };
        scope.revoke(reason, OffsetDateTime::now_utc());
        let persisted = self.autonomy_store.upsert_delegation_scope(scope).await?;
        let audit = AutonomyAuditEvent::new(
            Uuid::new_v4(),
            persisted.workspace_id.clone(),
            AutonomyAuditEventKind::DelegationRevoked,
            Some(persisted.delegation_scope_id.clone()),
            None,
            format!(
                "workspace={}; goal={}; revoke_reason={}",
                persisted.workspace_id, persisted.goal_id.0, persisted.revoke_reason
            ),
            OffsetDateTime::now_utc(),
        );
        self.autonomy_store
            .record_autonomy_audit_event(audit)
            .await?;
        build_delegation_scope_snapshot(persisted).map(Some)
    }

    pub async fn list_delegation_scopes(
        &self,
        workspace_id: &str,
        state: Option<String>,
        limit: usize,
    ) -> Result<Vec<DelegationScopeSnapshot>> {
        let scopes = self
            .autonomy_store
            .list_delegation_scopes(workspace_id, state.as_deref(), limit)
            .await?;
        scopes
            .into_iter()
            .map(build_delegation_scope_snapshot)
            .collect()
    }

    pub async fn decide_autonomy(
        &self,
        request: AutonomyDecisionRequest,
    ) -> Result<AutonomyDecisionSnapshot> {
        let now = OffsetDateTime::now_utc();
        let action_kind = AutonomyActionKind::from_str(&request.action_kind)?;
        let level = self
            .autonomy_store
            .get_workspace_autonomy_level(&request.workspace_id)
            .await?;
        let scopes = if let Some(goal_id) = &request.goal_id {
            self.autonomy_store
                .list_active_delegations_for_goal(
                    &StewardshipGoalId(Uuid::parse_str(goal_id)?),
                    now,
                )
                .await?
        } else {
            Vec::new()
        };

        let matching_scope = scopes.iter().find(|scope| {
            scope.covers_action(
                &action_kind,
                request.channel_adapter_id.as_deref(),
                request.tool_name.as_deref(),
                now,
            )
        });
        let decision = match level {
            AutonomyLevel::ObserveOnly => {
                AutonomyDecision::blocked(action_kind, "workspace autonomy is OBSERVE_ONLY", now)
            }
            AutonomyLevel::DraftOnly => {
                if action_kind == AutonomyActionKind::DraftResponse {
                    AutonomyDecision::draft_only(action_kind, "draft generation only", now)
                } else {
                    AutonomyDecision::blocked(action_kind, "workspace autonomy is DRAFT_ONLY", now)
                }
            }
            AutonomyLevel::AskBeforeAction => AutonomyDecision::requires_approval(
                action_kind,
                "workspace autonomy requires approval before action",
                now,
            ),
            AutonomyLevel::ScopedAutoAction => {
                if matching_scope.is_some() {
                    if action_kind == AutonomyActionKind::ToolExecution {
                        let Some(tool_name) = request.tool_name.as_deref() else {
                            return build_decision_snapshot(AutonomyDecision::blocked(
                                action_kind,
                                "autonomous tool execution requires tool name evidence",
                                now,
                            ));
                        };
                        let policy_decision = self
                            .policy_evaluator
                            .evaluate_tool_request(ToolPolicyRequest::for_tool(
                                request.workspace_id.clone(),
                                request.session_id.as_deref().unwrap_or("autonomy"),
                                "autonomy",
                                tool_name,
                                1,
                            ))
                            .await?;
                        match policy_decision.outcome {
                            PolicyDecisionOutcome::Allow => AutonomyDecision::allowed(
                                action_kind,
                                "active delegation scope matched and tool policy allowed",
                                now,
                            ),
                            PolicyDecisionOutcome::RequireApproval => {
                                AutonomyDecision::requires_approval(
                                    action_kind,
                                    format!(
                                        "tool policy requires approval: {}",
                                        policy_decision.reason
                                    ),
                                    now,
                                )
                            }
                            PolicyDecisionOutcome::Deny => AutonomyDecision::blocked(
                                action_kind,
                                format!("tool policy denied action: {}", policy_decision.reason),
                                now,
                            ),
                        }
                    } else {
                        AutonomyDecision::allowed(
                            action_kind,
                            "active delegation scope matched",
                            now,
                        )
                    }
                } else {
                    AutonomyDecision::blocked(
                        action_kind,
                        "no active matching delegation scope; delegation may be missing, revoked, or expired",
                        now,
                    )
                }
            }
        };

        let event_kind = match decision.kind {
            AutonomyDecisionKind::Allowed | AutonomyDecisionKind::DraftOnly => {
                AutonomyAuditEventKind::DecisionRecorded
            }
            AutonomyDecisionKind::RequiresApproval => AutonomyAuditEventKind::ApprovalEscalated,
            AutonomyDecisionKind::Blocked => AutonomyAuditEventKind::ActionBlocked,
        };
        let audit = AutonomyAuditEvent::new(
            Uuid::new_v4(),
            request.workspace_id.clone(),
            event_kind,
            matching_scope.map(|scope| scope.delegation_scope_id.clone()),
            Some(decision.clone()),
            format!(
                "workspace={}; goal={}; session={}; channel={}; tool={}; delegation_scope={}; request_reason={}",
                request.workspace_id,
                request.goal_id.as_deref().unwrap_or(""),
                request.session_id.as_deref().unwrap_or(""),
                request.channel_adapter_id.as_deref().unwrap_or(""),
                request.tool_name.as_deref().unwrap_or(""),
                matching_scope
                    .map(|scope| scope.delegation_scope_id.0.to_string())
                    .unwrap_or_default(),
                request.reason
            ),
            now,
        );
        if let Err(error) = self.autonomy_store.record_autonomy_audit_event(audit).await {
            return build_decision_snapshot(AutonomyDecision::blocked(
                decision.action_kind,
                format!("autonomy audit write failed: {error}"),
                now,
            ));
        }
        build_decision_snapshot(decision)
    }

    pub async fn list_autonomy_audit_events(
        &self,
        workspace_id: &str,
        limit: usize,
    ) -> Result<Vec<AutonomyAuditEventSnapshot>> {
        let events = self
            .autonomy_store
            .list_autonomy_audit_events(workspace_id, limit)
            .await?;
        events.into_iter().map(build_audit_event_snapshot).collect()
    }

    pub async fn list_follow_ups_for_goal(
        &self,
        goal_id: &str,
        limit: usize,
    ) -> Result<Vec<FollowUpTaskSnapshot>> {
        let goal_id = StewardshipGoalId(Uuid::parse_str(goal_id)?);
        let follow_ups = self
            .stewardship_store
            .list_follow_ups_for_goal(&goal_id, limit)
            .await?;
        follow_ups
            .into_iter()
            .map(build_follow_up_snapshot)
            .collect()
    }

    pub async fn get_follow_up(
        &self,
        follow_up_task_id: &str,
    ) -> Result<Option<FollowUpTaskSnapshot>> {
        let follow_up_task_id = FollowUpTaskId(Uuid::parse_str(follow_up_task_id)?);
        self.stewardship_store
            .get_follow_up(&follow_up_task_id)
            .await?
            .map(build_follow_up_snapshot)
            .transpose()
    }

    pub async fn cancel_follow_up(
        &self,
        follow_up_task_id: &str,
        reason: String,
    ) -> Result<FollowUpTaskSnapshot> {
        let follow_up_task_id = FollowUpTaskId(Uuid::parse_str(follow_up_task_id)?);
        let Some(mut follow_up) = self
            .stewardship_store
            .get_follow_up(&follow_up_task_id)
            .await?
        else {
            return Err(anyhow!("follow-up task not found"));
        };
        let now = OffsetDateTime::now_utc();
        follow_up.cancel(reason.clone(), now);
        let triggers = self
            .stewardship_store
            .list_watch_triggers_for_goal(&follow_up.goal_id, 100)
            .await?;
        for mut trigger in triggers.into_iter().filter(|trigger| {
            trigger.follow_up_task_id == follow_up_task_id
                && trigger.state == WatchTriggerState::Active
        }) {
            trigger.cancel(reason.clone(), now);
            self.stewardship_store.upsert_watch_trigger(trigger).await?;
        }
        build_follow_up_snapshot(self.stewardship_store.upsert_follow_up(follow_up).await?)
    }

    pub async fn explain_follow_up(&self, follow_up_task_id: &str) -> Result<String> {
        let follow_up_task_id = FollowUpTaskId(Uuid::parse_str(follow_up_task_id)?);
        let Some(follow_up) = self
            .stewardship_store
            .get_follow_up(&follow_up_task_id)
            .await?
        else {
            return Err(anyhow!("follow-up task not found"));
        };
        let Some(goal) = self.stewardship_store.get_goal(&follow_up.goal_id).await? else {
            return Err(anyhow!("stewardship goal not found"));
        };
        Ok(format!(
            "Goal: {}. Success criteria: {}. Stewardship scope: {}. Follow-up: {}. State: {}.",
            goal.title,
            goal.success_criteria,
            goal.stewardship_scope,
            follow_up.action_summary,
            follow_up.state.as_str()
        ))
    }

    pub async fn create_watch_trigger(
        &self,
        request: CreateWatchTriggerRequest,
    ) -> Result<WatchTriggerSnapshot> {
        let goal_id = StewardshipGoalId(Uuid::parse_str(&request.goal_id)?);
        if self.stewardship_store.get_goal(&goal_id).await?.is_none() {
            return Err(anyhow!("stewardship goal not found"));
        }
        let follow_up_task_id = FollowUpTaskId(Uuid::parse_str(&request.follow_up_task_id)?);
        let Some(follow_up) = self
            .stewardship_store
            .get_follow_up(&follow_up_task_id)
            .await?
        else {
            return Err(anyhow!("follow-up task not found"));
        };
        if follow_up.goal_id != goal_id {
            return Err(anyhow!("follow-up does not belong to stewardship goal"));
        }
        let now = OffsetDateTime::now_utc();
        let trigger = WatchTrigger {
            watch_trigger_id: WatchTriggerId(Uuid::new_v4()),
            goal_id,
            follow_up_task_id,
            kind: parse_watch_trigger_kind_value(&request.kind)?,
            state: WatchTriggerState::Active,
            due_at: request.due_at,
            origin_schedule_intent_id: None,
            recurrence: None,
            timezone: String::new(),
            next_due_at: None,
            last_fired_at: None,
            run_count: 0,
            failure_count: 0,
            scheduler_gate_policy: SchedulerGatePolicy::Normal,
            scheduler_gate_reason: None,
            pause_reason: String::new(),
            degraded_reason: String::new(),
            channel_adapter_id: request.channel_adapter_id.unwrap_or_default(),
            external_thread_id: request.external_thread_id.unwrap_or_default(),
            task_id: request
                .task_id
                .as_deref()
                .map(Uuid::parse_str)
                .transpose()?
                .map(TaskId),
            fire_reason: String::new(),
            cancel_reason: String::new(),
            created_at: now,
            updated_at: now,
        };
        trigger.validate()?;
        build_watch_trigger_snapshot(self.stewardship_store.upsert_watch_trigger(trigger).await?)
    }

    pub async fn list_watch_triggers_for_goal(
        &self,
        goal_id: &str,
        limit: usize,
    ) -> Result<Vec<WatchTriggerSnapshot>> {
        let goal_id = StewardshipGoalId(Uuid::parse_str(goal_id)?);
        let triggers = self
            .stewardship_store
            .list_watch_triggers_for_goal(&goal_id, limit)
            .await?;
        triggers
            .into_iter()
            .map(build_watch_trigger_snapshot)
            .collect()
    }

    pub async fn get_watch_trigger(
        &self,
        watch_trigger_id: &str,
    ) -> Result<Option<WatchTriggerSnapshot>> {
        let watch_trigger_id = WatchTriggerId(Uuid::parse_str(watch_trigger_id)?);
        self.stewardship_store
            .get_watch_trigger(&watch_trigger_id)
            .await?
            .map(build_watch_trigger_snapshot)
            .transpose()
    }

    pub async fn pause_recurring_trigger(
        &self,
        request: PauseRecurringTriggerRequest,
    ) -> Result<Option<WatchTriggerSnapshot>> {
        let watch_trigger_id = WatchTriggerId(Uuid::parse_str(&request.watch_trigger_id)?);
        let Some(mut trigger) = self
            .stewardship_store
            .get_watch_trigger(&watch_trigger_id)
            .await?
        else {
            return Ok(None);
        };
        if !trigger.is_recurring() {
            return Err(anyhow!("watch trigger is not recurring"));
        }
        trigger.pause(request.reason.clone(), OffsetDateTime::now_utc());
        let trigger = self.stewardship_store.upsert_watch_trigger(trigger).await?;
        self.record_goal_memory_link_idempotent(
            trigger.goal_id.clone(),
            GoalMemoryLinkKind::WatchTrigger,
            trigger.watch_trigger_id.0,
            format!(
                "Recurring watch trigger {} paused: {}",
                trigger.watch_trigger_id.0, request.reason
            ),
            format!("WATCH_TRIGGER_PAUSE:{}", trigger.watch_trigger_id.0),
            85,
        )
        .await?;
        build_watch_trigger_snapshot(trigger).map(Some)
    }

    pub async fn resume_recurring_trigger(
        &self,
        request: ResumeRecurringTriggerRequest,
    ) -> Result<Option<WatchTriggerSnapshot>> {
        let watch_trigger_id = WatchTriggerId(Uuid::parse_str(&request.watch_trigger_id)?);
        let Some(mut trigger) = self
            .stewardship_store
            .get_watch_trigger(&watch_trigger_id)
            .await?
        else {
            return Ok(None);
        };
        if !trigger.is_recurring() {
            return Err(anyhow!("watch trigger is not recurring"));
        }
        trigger.resume(OffsetDateTime::now_utc());
        let trigger = self.stewardship_store.upsert_watch_trigger(trigger).await?;
        self.record_goal_memory_link_idempotent(
            trigger.goal_id.clone(),
            GoalMemoryLinkKind::WatchTrigger,
            trigger.watch_trigger_id.0,
            format!(
                "Recurring watch trigger {} resumed: {}",
                trigger.watch_trigger_id.0, request.reason
            ),
            format!("WATCH_TRIGGER_RESUME:{}", trigger.watch_trigger_id.0),
            85,
        )
        .await?;
        build_watch_trigger_snapshot(trigger).map(Some)
    }

    pub async fn cancel_recurring_trigger(
        &self,
        request: CancelRecurringTriggerRequest,
    ) -> Result<Option<WatchTriggerSnapshot>> {
        let watch_trigger_id = WatchTriggerId(Uuid::parse_str(&request.watch_trigger_id)?);
        let Some(mut trigger) = self
            .stewardship_store
            .get_watch_trigger(&watch_trigger_id)
            .await?
        else {
            return Ok(None);
        };
        if !trigger.is_recurring() {
            return Err(anyhow!("watch trigger is not recurring"));
        }
        trigger.cancel(request.reason.clone(), OffsetDateTime::now_utc());
        let trigger = self.stewardship_store.upsert_watch_trigger(trigger).await?;
        self.record_goal_memory_link_idempotent(
            trigger.goal_id.clone(),
            GoalMemoryLinkKind::WatchTrigger,
            trigger.watch_trigger_id.0,
            format!(
                "Recurring watch trigger {} canceled: {}",
                trigger.watch_trigger_id.0, request.reason
            ),
            format!("WATCH_TRIGGER_CANCEL:{}", trigger.watch_trigger_id.0),
            85,
        )
        .await?;
        build_watch_trigger_snapshot(trigger).map(Some)
    }

    pub async fn evaluate_follow_up_triggers(
        &self,
        now: OffsetDateTime,
        limit: usize,
    ) -> Result<FollowUpSchedulerTickResult> {
        let triggers = self
            .stewardship_store
            .list_active_watch_triggers_due_before(now, limit)
            .await?;
        let mut fired_trigger_count = 0;
        let mut ready_follow_up_count = 0;
        let mut rescheduled_trigger_count = 0;
        let mut skipped_trigger_count = 0;
        let mut gated_trigger_count = 0;
        let mut degraded_trigger_count = 0;
        for mut trigger in triggers {
            if trigger.kind != WatchTriggerKind::Time || trigger.due_at.is_none_or(|due| due > now)
            {
                continue;
            }
            if trigger.is_recurring() {
                match trigger.scheduler_gate_policy {
                    SchedulerGatePolicy::Paused => {
                        trigger.mark_gate_delayed(
                            SchedulerGatePolicy::Paused,
                            trigger
                                .scheduler_gate_reason
                                .clone()
                                .unwrap_or(SchedulerGateReason::UserDisabled),
                            "scheduler gate paused recurring trigger",
                            now,
                        );
                        let trigger = self.stewardship_store.upsert_watch_trigger(trigger).await?;
                        self.record_goal_memory_link_idempotent(
                            trigger.goal_id.clone(),
                            GoalMemoryLinkKind::WatchTrigger,
                            trigger.watch_trigger_id.0,
                            format!(
                                "Recurring watch trigger {} skipped by scheduler gate PAUSED",
                                trigger.watch_trigger_id.0
                            ),
                            format!(
                                "WATCH_TRIGGER_GATE:{}:{}:{}",
                                trigger.watch_trigger_id.0,
                                trigger.scheduler_gate_policy.as_str(),
                                format_rfc3339(trigger.updated_at)?
                            ),
                            80,
                        )
                        .await?;
                        skipped_trigger_count += 1;
                        gated_trigger_count += 1;
                        continue;
                    }
                    SchedulerGatePolicy::Throttled => {
                        let delayed_due = now + Duration::minutes(15);
                        trigger.due_at = Some(delayed_due);
                        trigger.next_due_at = Some(delayed_due);
                        trigger.mark_gate_delayed(
                            SchedulerGatePolicy::Throttled,
                            trigger
                                .scheduler_gate_reason
                                .clone()
                                .unwrap_or(SchedulerGateReason::HostPressure),
                            "scheduler gate throttled recurring trigger",
                            now,
                        );
                        let trigger = self.stewardship_store.upsert_watch_trigger(trigger).await?;
                        self.record_goal_memory_link_idempotent(
                            trigger.goal_id.clone(),
                            GoalMemoryLinkKind::WatchTrigger,
                            trigger.watch_trigger_id.0,
                            format!(
                                "Recurring watch trigger {} delayed by scheduler gate THROTTLED",
                                trigger.watch_trigger_id.0
                            ),
                            format!(
                                "WATCH_TRIGGER_GATE:{}:{}:{}",
                                trigger.watch_trigger_id.0,
                                trigger.scheduler_gate_policy.as_str(),
                                format_rfc3339(trigger.updated_at)?
                            ),
                            80,
                        )
                        .await?;
                        skipped_trigger_count += 1;
                        gated_trigger_count += 1;
                        continue;
                    }
                    SchedulerGatePolicy::Aggressive | SchedulerGatePolicy::Normal => {}
                }
            }
            let Some(mut follow_up) = self
                .stewardship_store
                .get_follow_up(&trigger.follow_up_task_id)
                .await?
            else {
                continue;
            };
            if trigger.is_recurring() {
                let Some(recurrence) = trigger.recurrence.clone() else {
                    continue;
                };
                let missed_run_policy = match trigger.origin_schedule_intent_id.as_ref() {
                    Some(intent_id) => self
                        .stewardship_store
                        .get_schedule_intent(intent_id)
                        .await?
                        .map(|intent| intent.missed_run_policy)
                        .unwrap_or(ScheduleMissedRunPolicy::RunLatestOnly),
                    None => ScheduleMissedRunPolicy::RunLatestOnly,
                };
                let missed_run_reason = match trigger.due_at {
                    Some(due_at) => compute_next_due_after(&recurrence, due_at)
                        .ok()
                        .filter(|next_after_due| *next_after_due <= now)
                        .map(|_| {
                            format!(
                                "schedule.run.missed policy={} due_at={}",
                                missed_run_policy.as_str(),
                                format_rfc3339(due_at).unwrap_or_else(|_| "unknown".to_owned())
                            )
                        }),
                    None => None,
                };
                let next_due = match compute_next_due_after(&recurrence, now) {
                    Ok(next_due) => next_due,
                    Err(error) => {
                        trigger.failure_count = trigger.failure_count.saturating_add(1);
                        trigger.degraded_reason = error.to_string();
                        let trigger = self.stewardship_store.upsert_watch_trigger(trigger).await?;
                        self.record_goal_memory_link_idempotent(
                            trigger.goal_id.clone(),
                            GoalMemoryLinkKind::WatchTrigger,
                            trigger.watch_trigger_id.0,
                            format!(
                                "Recurring watch trigger {} degraded: {}",
                                trigger.watch_trigger_id.0, trigger.degraded_reason
                            ),
                            format!(
                                "WATCH_TRIGGER_DEGRADED:{}:{}",
                                trigger.watch_trigger_id.0, trigger.failure_count
                            ),
                            70,
                        )
                        .await?;
                        degraded_trigger_count += 1;
                        continue;
                    }
                };
                trigger.mark_recurring_fired("recurring TIME trigger fired", next_due, now);
                if let Some(missed_run_reason) = missed_run_reason {
                    trigger.degraded_reason = missed_run_reason;
                }
                follow_up.mark_ready("recurring TIME trigger fired", now);
                rescheduled_trigger_count += 1;
            } else {
                trigger.fire("TIME trigger fired", now);
                follow_up.mark_ready("TIME trigger fired", now);
            }
            let persisted_trigger = self.stewardship_store.upsert_watch_trigger(trigger).await?;
            let follow_up = self.stewardship_store.upsert_follow_up(follow_up).await?;
            self.record_goal_memory_link_idempotent(
                follow_up.goal_id.clone(),
                GoalMemoryLinkKind::FollowUpTask,
                follow_up.follow_up_task_id.0,
                format!(
                    "Follow-up task {} ready from TIME trigger",
                    follow_up.follow_up_task_id.0
                ),
                format!("FOLLOW_UP_TASK:{}", follow_up.follow_up_task_id.0),
                85,
            )
            .await?;
            if persisted_trigger.is_recurring() {
                self.record_goal_memory_link_idempotent(
                    persisted_trigger.goal_id.clone(),
                    GoalMemoryLinkKind::WatchTrigger,
                    persisted_trigger.watch_trigger_id.0,
                    format!(
                        "Recurring watch trigger {} fired and rescheduled to {}",
                        persisted_trigger.watch_trigger_id.0,
                        persisted_trigger
                            .next_due_at
                            .map(format_rfc3339)
                            .transpose()?
                            .unwrap_or_default()
                    ),
                    format!(
                        "WATCH_TRIGGER_FIRE:{}:{}",
                        persisted_trigger.watch_trigger_id.0, persisted_trigger.run_count
                    ),
                    85,
                )
                .await?;
                if let Some(next_due_at) = persisted_trigger.next_due_at {
                    self.record_goal_memory_link_idempotent(
                        persisted_trigger.goal_id.clone(),
                        GoalMemoryLinkKind::WatchTrigger,
                        persisted_trigger.watch_trigger_id.0,
                        format!(
                            "Recurring watch trigger {} rescheduled",
                            persisted_trigger.watch_trigger_id.0
                        ),
                        format!(
                            "WATCH_TRIGGER_RESCHEDULE:{}:{}",
                            persisted_trigger.watch_trigger_id.0,
                            format_rfc3339(next_due_at)?
                        ),
                        85,
                    )
                    .await?;
                }
            }
            fired_trigger_count += 1;
            ready_follow_up_count += 1;
        }
        Ok(FollowUpSchedulerTickResult {
            fired_trigger_count,
            ready_follow_up_count,
            rescheduled_trigger_count,
            skipped_trigger_count,
            gated_trigger_count,
            degraded_trigger_count,
        })
    }

    pub async fn execute_scheduled_automation_runs(
        &self,
        request: ExecuteScheduledAutomationRunsRequest,
    ) -> Result<ScheduledAutomationTickResult> {
        execute_due_scheduled_automation_runs(self, request).await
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

    #[allow(clippy::too_many_arguments)]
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
        ScheduledAutomationRun {
            scheduled_automation_run_id: ScheduledAutomationRunId(Uuid::new_v4()),
            workspace_id: schedule_intent
                .map(|intent| intent.workspace_id.clone())
                .unwrap_or_else(|| build_bootstrap_workspace().0),
            goal_id: goal.goal_id.clone(),
            follow_up_task_id: follow_up.follow_up_task_id.clone(),
            watch_trigger_id: trigger.watch_trigger_id.clone(),
            origin_schedule_intent_id: trigger.origin_schedule_intent_id.clone(),
            trigger_run_count: trigger.run_count,
            kind,
            state,
            dedupe_key: dedupe_key.to_owned(),
            action_summary: schedule_intent
                .map(|intent| intent.action_summary.clone())
                .unwrap_or_else(|| follow_up.action_summary.clone()),
            autonomy_level: schedule_intent
                .map(|intent| intent.required_autonomy_level.as_str().to_owned())
                .unwrap_or_else(|| "OBSERVE_ONLY".to_owned()),
            autonomy_decision_kind: autonomy_decision_kind.to_owned(),
            scheduler_gate_policy: trigger.scheduler_gate_policy.as_str().to_owned(),
            scheduler_gate_reason: trigger
                .scheduler_gate_reason
                .as_ref()
                .map(|reason| reason.as_str().to_owned())
                .unwrap_or_else(|| "UNKNOWN".to_owned()),
            prompt_guard_verdict: schedule_intent
                .map(|intent| intent.prompt_guard_verdict.clone())
                .unwrap_or_else(|| "ALLOW".to_owned()),
            approval_request_id,
            delivery_attempt_id,
            tool_call_id,
            draft_task_id,
            audit_event_id,
            blocked_reason,
            degraded_reason,
            created_at: now,
            updated_at: now,
        }
    }

    pub(crate) async fn record_scheduled_automation_goal_memory_link(
        &self,
        run: &ScheduledAutomationRun,
    ) -> Result<GoalMemoryLinkSnapshot> {
        self.record_goal_memory_link_idempotent_source_string(
            run.goal_id.clone(),
            GoalMemoryLinkKind::ScheduledAutomationRun,
            run.scheduled_automation_run_id.0.to_string(),
            format!(
                "Scheduled automation run {} {} for trigger {} run {}",
                run.scheduled_automation_run_id.0,
                run.state.as_str(),
                run.watch_trigger_id.0,
                run.trigger_run_count
            ),
            format!("SCHEDULED_AUTOMATION_RUN:{}", run.dedupe_key),
            90,
        )
        .await
    }

    pub(crate) async fn create_scheduled_automation_approval_request(
        &self,
        goal: &StewardshipGoal,
        follow_up: &FollowUpTask,
        trigger: &WatchTrigger,
        schedule_intent: Option<&ScheduleIntent>,
        dedupe_key: &str,
        now: OffsetDateTime,
    ) -> Result<String> {
        let task = self
            .task_store
            .create_task(TaskRecord {
                task_id: TaskId(Uuid::new_v4()),
                session_id: follow_up.session_id.clone(),
                workspace_id: schedule_intent
                    .map(|intent| intent.workspace_id.clone())
                    .unwrap_or_else(|| build_bootstrap_workspace().0),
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
            .approval_request_store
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

    pub(crate) async fn execute_scoped_scheduled_channel_send(
        &self,
        goal: &StewardshipGoal,
        follow_up: &FollowUpTask,
        trigger: &WatchTrigger,
        schedule_intent: &ScheduleIntent,
        dedupe_key: &str,
        now: OffsetDateTime,
    ) -> Result<ScheduledAutomationRun> {
        let target_channel = schedule_intent
            .target_channel_id
            .as_deref()
            .unwrap_or_default();
        if schedule_intent.prompt_guard_verdict != "ALLOW" {
            return Ok(self.build_scheduled_automation_run(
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
            .prompt_guard
            .evaluate_prompt(PromptGuardRequest {
                workspace_id: schedule_intent.workspace_id.clone(),
                session_id: Some(follow_up.session_id.0.to_string()),
                task_id: None,
                source_kind: PromptGuardSourceKind::ScheduledAutomationPrompt,
                source_text: prompt.clone(),
            })
            .await?;
        if guard_verdict.outcome != PromptGuardVerdictOutcome::Allow {
            return Ok(self.build_scheduled_automation_run(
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
            return Ok(self.build_scheduled_automation_run(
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
            .queue_channel_assistant_response(
                &follow_up.session_id.0.to_string(),
                format!(
                    "scheduled automation update\n\ngoal: {}\nfollow_up: {}\naction: {}",
                    goal.title, follow_up.follow_up_task_id.0, schedule_intent.action_summary
                ),
            )
            .await?;
        Ok(self.build_scheduled_automation_run(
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

    pub(crate) async fn execute_scoped_scheduled_tool_execution(
        &self,
        goal: &StewardshipGoal,
        follow_up: &FollowUpTask,
        trigger: &WatchTrigger,
        schedule_intent: &ScheduleIntent,
        dedupe_key: &str,
        now: OffsetDateTime,
    ) -> Result<ScheduledAutomationRun> {
        let Some(tool_name) = schedule_intent.allowed_tools.first() else {
            return Ok(self.build_scheduled_automation_run(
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
            .autonomy_store
            .list_autonomy_audit_events(&schedule_intent.workspace_id, 1)
            .await?
            .first()
            .map(|event| event.autonomy_audit_event_id.0.to_string());
        match decision.decision_kind.as_str() {
            "ALLOWED" => {
                let prompt = scheduled_tool_prompt(tool_name);
                let result = match self
                    .submit_prompt(follow_up.session_id.0.to_string(), prompt)
                    .await
                {
                    Ok(result) => result,
                    Err(error) => {
                        return Ok(self.build_scheduled_automation_run(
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
                    Ok(self.build_scheduled_automation_run(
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
                    Ok(self.build_scheduled_automation_run(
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
                let approval_request_id = self
                    .create_scheduled_automation_approval_request(
                        goal,
                        follow_up,
                        trigger,
                        Some(schedule_intent),
                        dedupe_key,
                        now,
                    )
                    .await?;
                Ok(self.build_scheduled_automation_run(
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
            _ => Ok(self.build_scheduled_automation_run(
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

    async fn fire_channel_message_watch_triggers(
        &self,
        channel_adapter_id: &str,
        external_thread_id: &str,
        external_message_id: &str,
        now: OffsetDateTime,
    ) -> Result<NonTimeTriggerFireResult> {
        let triggers = self
            .stewardship_store
            .list_active_channel_message_watch_triggers(channel_adapter_id, external_thread_id, 100)
            .await?;
        let fire_reason = format!(
            "CHANNEL_MESSAGE fired: adapter={channel_adapter_id} thread={external_thread_id} message={external_message_id}"
        );
        let conflict_reason = format!(
            "CHANNEL_MESSAGE conflict: duplicate active trigger for thread {external_thread_id}"
        );
        self.fire_non_time_watch_triggers(triggers, fire_reason, conflict_reason, now)
            .await
    }

    async fn fire_task_outcome_watch_triggers(
        &self,
        task_id: &TaskId,
        task_state: &TaskLifecycleState,
        now: OffsetDateTime,
    ) -> Result<NonTimeTriggerFireResult> {
        if !is_terminal_task_state(task_state) {
            return Ok(NonTimeTriggerFireResult {
                fired_trigger_count: 0,
                ready_follow_up_count: 0,
                conflict_trigger_count: 0,
            });
        }
        let triggers = self
            .stewardship_store
            .list_active_task_outcome_watch_triggers(task_id, 100)
            .await?;
        let fire_reason = format!(
            "TASK_OUTCOME fired: task_id={} state={}",
            task_id.0,
            task_state.as_str()
        );
        let conflict_reason = format!(
            "TASK_OUTCOME conflict: duplicate active trigger for task {}",
            task_id.0
        );
        self.fire_non_time_watch_triggers(triggers, fire_reason, conflict_reason, now)
            .await
    }

    async fn fire_non_time_watch_triggers(
        &self,
        triggers: Vec<WatchTrigger>,
        fire_reason: String,
        conflict_reason: String,
        now: OffsetDateTime,
    ) -> Result<NonTimeTriggerFireResult> {
        let mut fired_trigger_count = 0;
        let mut ready_follow_up_count = 0;
        let mut conflict_trigger_count = 0;
        let mut seen_follow_up_ids = std::collections::BTreeSet::new();
        for mut trigger in triggers {
            let follow_up_key = trigger.follow_up_task_id.0;
            if !seen_follow_up_ids.insert(follow_up_key) {
                trigger.cancel(conflict_reason.clone(), now);
                self.stewardship_store.upsert_watch_trigger(trigger).await?;
                conflict_trigger_count += 1;
                continue;
            }
            let Some(mut follow_up) = self
                .stewardship_store
                .get_follow_up(&trigger.follow_up_task_id)
                .await?
            else {
                continue;
            };
            if follow_up.state.as_str() != "PENDING" {
                trigger.cancel(
                    format!(
                        "{}; follow-up already {}",
                        conflict_reason,
                        follow_up.state.as_str()
                    ),
                    now,
                );
                self.stewardship_store.upsert_watch_trigger(trigger).await?;
                conflict_trigger_count += 1;
                continue;
            }
            trigger.fire(fire_reason.clone(), now);
            follow_up.mark_ready(fire_reason.clone(), now);
            self.stewardship_store.upsert_watch_trigger(trigger).await?;
            let follow_up = self.stewardship_store.upsert_follow_up(follow_up).await?;
            self.record_goal_memory_link_idempotent(
                follow_up.goal_id.clone(),
                GoalMemoryLinkKind::FollowUpTask,
                follow_up.follow_up_task_id.0,
                format!(
                    "Follow-up task {} ready from {}",
                    follow_up.follow_up_task_id.0, fire_reason
                ),
                format!("FOLLOW_UP_TASK:{}", follow_up.follow_up_task_id.0),
                85,
            )
            .await?;
            fired_trigger_count += 1;
            ready_follow_up_count += 1;
        }
        Ok(NonTimeTriggerFireResult {
            fired_trigger_count,
            ready_follow_up_count,
            conflict_trigger_count,
        })
    }

    pub async fn manual_resume_follow_up(
        &self,
        follow_up_task_id: &str,
        reason: String,
    ) -> Result<FollowUpTaskSnapshot> {
        let follow_up_task_id = FollowUpTaskId(Uuid::parse_str(follow_up_task_id)?);
        let Some(mut follow_up) = self
            .stewardship_store
            .get_follow_up(&follow_up_task_id)
            .await?
        else {
            return Err(anyhow!("follow-up task not found"));
        };
        let now = OffsetDateTime::now_utc();
        let ready_reason = format!("MANUAL resume: {reason}");
        let triggers = self
            .stewardship_store
            .list_watch_triggers_for_goal(&follow_up.goal_id, 100)
            .await?;
        for mut trigger in triggers.into_iter().filter(|trigger| {
            trigger.follow_up_task_id == follow_up_task_id
                && trigger.kind == WatchTriggerKind::Manual
                && trigger.state == WatchTriggerState::Active
        }) {
            trigger.fire(ready_reason.clone(), now);
            self.stewardship_store.upsert_watch_trigger(trigger).await?;
        }
        follow_up.mark_ready(ready_reason, now);
        let follow_up = self.stewardship_store.upsert_follow_up(follow_up).await?;
        self.record_goal_memory_link_idempotent(
            follow_up.goal_id.clone(),
            GoalMemoryLinkKind::FollowUpTask,
            follow_up.follow_up_task_id.0,
            format!(
                "Follow-up task {} ready for session {}",
                follow_up.follow_up_task_id.0, follow_up.session_id.0
            ),
            format!("FOLLOW_UP_TASK:{}", follow_up.follow_up_task_id.0),
            85,
        )
        .await?;
        build_follow_up_snapshot(follow_up)
    }

    pub async fn draft_resume_follow_up(
        &self,
        request: DraftFollowUpResumeRequest,
    ) -> Result<DraftFollowUpResumeSnapshot> {
        let follow_up_task_id = FollowUpTaskId(Uuid::parse_str(&request.follow_up_task_id)?);
        let Some(follow_up) = self
            .stewardship_store
            .get_follow_up(&follow_up_task_id)
            .await?
        else {
            return Err(anyhow!("follow-up task not found"));
        };
        if follow_up.state != FollowUpTaskState::Ready {
            return Err(anyhow!("follow-up task is not ready"));
        }
        let Some(goal) = self.stewardship_store.get_goal(&follow_up.goal_id).await? else {
            return Err(anyhow!("stewardship goal not found"));
        };
        if goal.state.as_str() != "ACTIVE" {
            return Err(anyhow!("stewardship goal is not active"));
        }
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
                        serde_json::to_string(&DraftFollowUpResumeBlockedPayload {
                            follow_up_task_id: follow_up.follow_up_task_id.0.to_string(),
                            goal_id: goal.goal_id.0.to_string(),
                            source_session_id: follow_up.session_id.0.to_string(),
                            autonomy_decision_kind: decision.decision_kind.clone(),
                            blocked_reason: blocked_reason.clone(),
                            trigger_evidence: trigger.trigger_evidence.clone(),
                        })?,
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
                    serde_json::to_string(&DraftFollowUpResumeCreatedPayload {
                        follow_up_task_id: follow_up.follow_up_task_id.0.to_string(),
                        goal_id: goal.goal_id.0.to_string(),
                        source_session_id: follow_up.session_id.0.to_string(),
                        draft_task_id: result.task_id.clone(),
                        trigger_kind: trigger.trigger_kind.clone(),
                        trigger_evidence: trigger.trigger_evidence.clone(),
                        autonomy_decision_kind: decision.decision_kind.clone(),
                        delegation_scope_id: matching_scope
                            .as_ref()
                            .map(|scope| scope.delegation_scope_id.0.to_string()),
                        channel_adapter_id: channel_evidence
                            .as_ref()
                            .map(|value| value.adapter_id.clone()),
                        external_thread_id: channel_evidence
                            .as_ref()
                            .map(|value| value.external_thread_id.clone()),
                        source_channel_message_id: channel_evidence
                            .as_ref()
                            .map(|value| value.external_message_id.clone()),
                    })?,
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
                    serde_json::to_string(&DraftFollowUpResumeApprovalEscalatedPayload {
                        follow_up_task_id: follow_up.follow_up_task_id.0.to_string(),
                        goal_id: goal.goal_id.0.to_string(),
                        source_session_id: follow_up.session_id.0.to_string(),
                        autonomy_decision_kind: decision.decision_kind.clone(),
                        approval_reason: decision.reason.clone(),
                        trigger_evidence: trigger.trigger_evidence.clone(),
                    })?,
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
                    serde_json::to_string(&DraftFollowUpResumeBlockedPayload {
                        follow_up_task_id: follow_up.follow_up_task_id.0.to_string(),
                        goal_id: goal.goal_id.0.to_string(),
                        source_session_id: follow_up.session_id.0.to_string(),
                        autonomy_decision_kind: decision.decision_kind.clone(),
                        blocked_reason: decision.reason.clone(),
                        trigger_evidence: trigger.trigger_evidence.clone(),
                    })?,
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
        let follow_ups = self.stewardship_store.list_ready_follow_ups(limit).await?;
        follow_ups
            .into_iter()
            .map(build_follow_up_snapshot)
            .collect()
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
        if self.task_store.get_task(&task_id).await?.is_none() {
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
        self.submit_prompt_with_skills(session_id, prompt_text, Vec::new())
            .await
    }

    pub async fn submit_prompt_with_skills(
        &self,
        session_id: String,
        prompt_text: String,
        skill_names: Vec<String>,
    ) -> Result<SubmitPromptResult> {
        let session_id = SessionId(Uuid::parse_str(&session_id)?);
        let Some(session) = self.session_store.get_session(&session_id).await? else {
            return Err(anyhow!("session not found"));
        };
        if session.lifecycle_state == SessionLifecycleState::Interrupted {
            return Err(anyhow!("session interrupted"));
        }
        let skill_resolution = self
            .resolve_skill_attachments(&session.workspace_id, &skill_names)
            .await?;
        self.submit_prompt_for_session(
            session,
            prompt_text,
            skill_resolution,
            None,
            None,
            PromptExecutionMode::Normal,
        )
        .await
    }

    pub async fn list_extensions(&self) -> Result<ExtensionsCatalogSnapshot> {
        let gateways = self.extension_catalog.list_gateways().await?;
        let plugins = self.extension_catalog.list_plugins().await?;
        let skills = self.extension_catalog.list_skill_packages().await?;

        Ok(ExtensionsCatalogSnapshot {
            gateways: gateways
                .into_iter()
                .map(|gateway| GatewaySnapshot {
                    name: gateway.name,
                    description: gateway.description,
                })
                .collect(),
            plugins: plugins
                .into_iter()
                .map(|plugin| PluginSnapshot {
                    name: plugin.name,
                    description: plugin.description,
                    allowed_rpcs: plugin.allowed_rpcs,
                })
                .collect(),
            skills: skills
                .into_iter()
                .map(|skill| SkillSnapshot {
                    name: skill.metadata.name,
                    description: skill.metadata.description,
                    context_titles: skill
                        .context_blocks
                        .into_iter()
                        .map(|block| block.title)
                        .collect(),
                    source: format!("{:?}", skill.source.kind),
                    format: format!("{:?}", skill.format),
                    scan_verdict: format!("{:?}", skill.scan.verdict),
                    is_attachable: skill.is_attachable,
                    linked_file_count: skill.linked_files.len() as u32,
                    required_environment_variables: skill.readiness.required_environment_variables,
                    required_config_keys: skill.readiness.required_config_keys,
                })
                .collect(),
        })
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
            let Some(session) = self.session_store.get_session(&session_id).await? else {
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
        let now = OffsetDateTime::now_utc();
        if self
            .gateway_binding_store
            .get_channel_by_adapter_id("feishu.default")
            .await?
            .is_none()
        {
            self.gateway_binding_store
                .upsert_channel(Channel::new(
                    ChannelId(Uuid::new_v4()),
                    ChannelKind::Feishu,
                    "feishu.default",
                    ChannelRiskClass::TeamCollaboration,
                    vec![
                        ChannelCapability::InboundText,
                        ChannelCapability::OutboundText,
                    ],
                    now,
                ))
                .await?;
        }
        if self
            .gateway_binding_store
            .get_channel_by_adapter_id("email.default")
            .await?
            .is_none()
        {
            self.gateway_binding_store
                .upsert_channel(Channel::new(
                    ChannelId(Uuid::new_v4()),
                    ChannelKind::Email,
                    "email.default",
                    ChannelRiskClass::AsyncPersonal,
                    vec![
                        ChannelCapability::InboundText,
                        ChannelCapability::OutboundText,
                    ],
                    now,
                ))
                .await?;
        }
        self.list_channels().await
    }

    pub async fn list_channels(&self) -> Result<Vec<ChannelSnapshot>> {
        let channels = self.gateway_binding_store.list_channels().await?;
        Ok(channels.into_iter().map(build_channel_snapshot).collect())
    }

    pub async fn enable_channel_by_adapter_id(&self, adapter_id: &str) -> Result<ChannelSnapshot> {
        self.set_channel_enabled_by_adapter_id(adapter_id, true)
            .await
    }

    pub async fn disable_channel_by_adapter_id(&self, adapter_id: &str) -> Result<ChannelSnapshot> {
        self.set_channel_enabled_by_adapter_id(adapter_id, false)
            .await
    }

    async fn set_channel_enabled_by_adapter_id(
        &self,
        adapter_id: &str,
        enabled: bool,
    ) -> Result<ChannelSnapshot> {
        let Some(channel) = self
            .gateway_binding_store
            .get_channel_by_adapter_id(adapter_id)
            .await?
        else {
            return Err(anyhow!("channel not found: {adapter_id}"));
        };
        let Some(channel) = self
            .gateway_binding_store
            .set_channel_enabled(&channel.channel_id, enabled)
            .await?
        else {
            return Err(anyhow!("channel not found: {adapter_id}"));
        };
        Ok(build_channel_snapshot(channel))
    }

    pub async fn test_channel_transport(
        &self,
        adapter_id: &str,
    ) -> Result<ChannelTransportTestSnapshot> {
        self.ensure_builtin_channel_seeds().await?;
        let Some(channel) = self
            .gateway_binding_store
            .get_channel_by_adapter_id(adapter_id)
            .await?
        else {
            return Err(anyhow!("channel not found: {adapter_id}"));
        };
        let transport = build_channel_transport(&channel.adapter_id, &channel.kind)?;
        let result = transport.test_transport().await?;
        Ok(ChannelTransportTestSnapshot {
            adapter_id: result.adapter_id,
            status: result.status,
            details: result.details,
            checked_at: result.checked_at,
        })
    }

    pub async fn poll_channel_transport(
        &self,
        adapter_id: &str,
        cursor: Option<String>,
        limit: usize,
    ) -> Result<ChannelTransportPollSnapshot> {
        self.ensure_builtin_channel_seeds().await?;
        let Some(channel) = self
            .gateway_binding_store
            .get_channel_by_adapter_id(adapter_id)
            .await?
        else {
            return Err(anyhow!("channel not found: {adapter_id}"));
        };
        if channel.state != ChannelState::Enabled {
            return Err(anyhow!("channel disabled: {adapter_id}"));
        }

        let transport = build_channel_transport(&channel.adapter_id, &channel.kind)?;
        let batch = transport.poll_inbound(cursor.clone()).await?;
        let mut accepted_messages = 0;
        let mut review_needed = 0;
        let mut duplicate_messages = 0;
        let poll_received_at = format_rfc3339(OffsetDateTime::now_utc())?;

        for message in batch.messages.iter().take(limit) {
            let result = self
                .submit_channel_ingress(ChannelIngressRequest {
                    adapter_id: channel.adapter_id.clone(),
                    external_message_id: message.external_message_id.clone(),
                    external_thread_id: message.external_thread_id.clone(),
                    external_user_id: message.external_user_id.clone(),
                    text: message.text.clone(),
                    attachments_json: message.attachments_json.clone(),
                    cursor: batch.next_cursor.clone(),
                    received_at: Some(poll_received_at.clone()),
                    skill_names: vec![],
                })
                .await?;
            if result.duplicate_ingress {
                duplicate_messages += 1;
            }
            match result.binding_state.as_str() {
                "ACTIVE" => accepted_messages += 1,
                "REVIEW_NEEDED" => review_needed += 1,
                _ => {}
            }
        }

        Ok(ChannelTransportPollSnapshot {
            adapter_id: batch.adapter_id,
            cursor: batch.cursor,
            next_cursor: batch.next_cursor,
            polled_messages: batch.messages.into_iter().take(limit).count(),
            accepted_messages,
            review_needed,
            duplicate_messages,
            degraded_reason: batch.degraded_reason,
        })
    }

    pub async fn submit_channel_ingress(
        &self,
        request: ChannelIngressRequest,
    ) -> Result<ChannelIngressResult> {
        let Some(channel) = self
            .gateway_binding_store
            .get_channel_by_adapter_id(&request.adapter_id)
            .await?
        else {
            return Err(anyhow!("channel not found: {}", request.adapter_id));
        };
        if channel.state != ChannelState::Enabled {
            return Err(anyhow!("channel disabled: {}", request.adapter_id));
        }

        let now = OffsetDateTime::now_utc();
        let cursor = request.cursor.clone().unwrap_or_default();
        let received_at = parse_optional_rfc3339(request.received_at.as_deref()).unwrap_or(now);
        let payload_hash = compute_channel_payload_hash(
            &request.adapter_id,
            &request.external_message_id,
            &request.external_thread_id,
            &request.external_user_id,
            &request.text,
            &request.attachments_json,
        );
        let attachment_skipped_reason = detect_attachment_skipped_reason(&request.attachments_json);

        let identity_binding = self
            .gateway_binding_store
            .get_identity_binding(&channel.channel_id, &request.external_user_id)
            .await?;
        let thread_binding = self
            .gateway_binding_store
            .get_thread_binding(&channel.channel_id, &request.external_thread_id)
            .await?;

        if self
            .gateway_binding_store
            .get_latest_ingress_diagnostic(&channel.channel_id, &request.external_message_id)
            .await?
            .is_some()
        {
            let _ = self
                .gateway_binding_store
                .record_ingress_diagnostic(
                    ChannelIngressDiagnostic::new(
                        ChannelIngressDiagnosticId(Uuid::new_v4()),
                        channel.channel_id.clone(),
                        request.external_message_id.clone(),
                        request.external_thread_id.clone(),
                        request.external_user_id.clone(),
                        cursor,
                        payload_hash,
                        received_at,
                        now,
                    )
                    .with_duplicate_reason("external_message_id already recorded"),
                )
                .await?;
            let (session_id, task_id, task_state) = if let Some(thread) = thread_binding.as_ref() {
                if let Some(task) = self
                    .task_store
                    .get_latest_task_for_session(&thread.session_id)
                    .await?
                {
                    (
                        thread.session_id.0.to_string(),
                        task.task_id.0.to_string(),
                        task.lifecycle_state.as_str().to_owned(),
                    )
                } else {
                    (String::new(), String::new(), String::new())
                }
            } else {
                (String::new(), String::new(), String::new())
            };
            return Ok(ChannelIngressResult {
                session_id,
                task_id,
                task_lifecycle_state: task_state,
                created_session: false,
                duplicate_ingress: true,
                binding_state: derive_binding_state(
                    identity_binding.as_ref(),
                    thread_binding.as_ref(),
                ),
                binding_decision_id: None,
                ingress_diagnostic_id: None,
                duplicate_reason: Some("external_message_id already recorded".to_owned()),
            });
        }

        let mut binding_decision_id = None;

        if matches!(
            identity_binding.as_ref().map(|binding| &binding.state),
            Some(ChannelIdentityBindingState::Rejected)
        ) || matches!(
            thread_binding.as_ref().map(|binding| &binding.state),
            Some(ChannelThreadBindingState::Rejected)
        ) {
            let decision = ChannelBindingDecision {
                binding_decision_id: ChannelBindingDecisionId(Uuid::new_v4()),
                channel_id: channel.channel_id.clone(),
                external_user_id: request.external_user_id.clone(),
                external_thread_id: request.external_thread_id.clone(),
                identity_binding_id: identity_binding
                    .as_ref()
                    .map(|binding| binding.identity_binding_id.clone()),
                thread_binding_id: thread_binding
                    .as_ref()
                    .map(|binding| binding.thread_binding_id.clone()),
                decision_kind: zen_agent_domain::ChannelBindingDecisionKind::Rejected,
                reason: "binding previously rejected".to_owned(),
                operator_id: "system".to_owned(),
                created_at: now,
            };
            self.gateway_binding_store
                .record_binding_decision(decision.clone())
                .await?;
            binding_decision_id = Some(decision.binding_decision_id.0.to_string());
            let diagnostic = self
                .gateway_binding_store
                .record_ingress_diagnostic(
                    ChannelIngressDiagnostic::new(
                        ChannelIngressDiagnosticId(Uuid::new_v4()),
                        channel.channel_id.clone(),
                        request.external_message_id,
                        request.external_thread_id,
                        request.external_user_id,
                        cursor,
                        payload_hash,
                        received_at,
                        now,
                    )
                    .with_binding_decision_id(decision.binding_decision_id),
                )
                .await?;
            return Ok(ChannelIngressResult {
                session_id: String::new(),
                task_id: String::new(),
                task_lifecycle_state: String::new(),
                created_session: false,
                duplicate_ingress: false,
                binding_state: "REJECTED".to_owned(),
                binding_decision_id,
                ingress_diagnostic_id: Some(diagnostic.ingress_diagnostic_id.0.to_string()),
                duplicate_reason: None,
            });
        }

        let identity_binding = if let Some(binding) = identity_binding {
            binding
        } else {
            let mut binding = ChannelIdentityBinding::new(
                Uuid::new_v4(),
                channel.channel_id.clone(),
                request.external_user_id.clone(),
                "default",
                now,
            );
            binding.state = ChannelIdentityBindingState::ReviewNeeded;
            self.gateway_binding_store
                .upsert_identity_binding(binding)
                .await?
        };

        let thread_binding = thread_binding;
        let active_identity = identity_binding.state == ChannelIdentityBindingState::Active;
        let active_thread = matches!(
            thread_binding.as_ref().map(|binding| &binding.state),
            Some(ChannelThreadBindingState::Active)
        );
        if !(active_identity && active_thread) {
            let decision = ChannelBindingDecision {
                binding_decision_id: ChannelBindingDecisionId(Uuid::new_v4()),
                channel_id: channel.channel_id.clone(),
                external_user_id: request.external_user_id.clone(),
                external_thread_id: request.external_thread_id.clone(),
                identity_binding_id: Some(identity_binding.identity_binding_id.clone()),
                thread_binding_id: thread_binding
                    .as_ref()
                    .map(|binding| binding.thread_binding_id.clone()),
                decision_kind: zen_agent_domain::ChannelBindingDecisionKind::Observed,
                reason: "binding review required before runtime task creation".to_owned(),
                operator_id: "system".to_owned(),
                created_at: now,
            };
            self.gateway_binding_store
                .record_binding_decision(decision.clone())
                .await?;
            let mut diagnostic = ChannelIngressDiagnostic::new(
                ChannelIngressDiagnosticId(Uuid::new_v4()),
                channel.channel_id.clone(),
                request.external_message_id,
                request.external_thread_id,
                request.external_user_id,
                cursor,
                payload_hash,
                received_at,
                now,
            )
            .with_binding_decision_id(decision.binding_decision_id.clone());
            if let Some(reason) = attachment_skipped_reason {
                diagnostic = diagnostic.with_attachment_skipped_reason(reason);
            }
            let diagnostic = self
                .gateway_binding_store
                .record_ingress_diagnostic(diagnostic)
                .await?;
            return Ok(ChannelIngressResult {
                session_id: String::new(),
                task_id: String::new(),
                task_lifecycle_state: String::new(),
                created_session: false,
                duplicate_ingress: false,
                binding_state: "REVIEW_NEEDED".to_owned(),
                binding_decision_id: Some(decision.binding_decision_id.0.to_string()),
                ingress_diagnostic_id: Some(diagnostic.ingress_diagnostic_id.0.to_string()),
                duplicate_reason: None,
            });
        }

        let Some(thread) = thread_binding else {
            return Err(anyhow!("active channel thread binding missing"));
        };
        let Some(session) = self.session_store.get_session(&thread.session_id).await? else {
            return Err(anyhow!("channel thread binding session not found"));
        };
        let created_session = false;

        if session.lifecycle_state == SessionLifecycleState::Interrupted {
            return Err(anyhow!("session interrupted"));
        }

        let adapter_id = request.adapter_id.clone();
        let external_message_id = request.external_message_id.clone();
        let external_thread_id = request.external_thread_id.clone();
        let external_user_id = request.external_user_id.clone();
        let prompt_text = request.text.clone();
        let attachments_json = request.attachments_json.clone();
        let skill_names = request.skill_names.clone();

        let mut event = IngressEvent::received_text(
            Uuid::new_v4(),
            channel.channel_id.clone(),
            external_message_id.clone(),
            external_thread_id.clone(),
            external_user_id.clone(),
            prompt_text.clone(),
            now,
        );
        event.attachments_json = attachments_json;
        let recorded_ingress_event = self
            .gateway_binding_store
            .record_ingress_event(event)
            .await?;

        let mut diagnostic = ChannelIngressDiagnostic::new(
            ChannelIngressDiagnosticId(Uuid::new_v4()),
            channel.channel_id.clone(),
            external_message_id.clone(),
            external_thread_id.clone(),
            external_user_id.clone(),
            cursor,
            payload_hash,
            received_at,
            now,
        );
        if let Some(reason) = attachment_skipped_reason.as_ref() {
            diagnostic = diagnostic.with_attachment_skipped_reason(reason.clone());
        }
        let diagnostic = self
            .gateway_binding_store
            .record_ingress_diagnostic(diagnostic)
            .await?;
        let skill_resolution = self
            .resolve_skill_attachments(&session.workspace_id, &skill_names)
            .await?;
        let result = self
            .submit_prompt_for_session(
                session,
                prompt_text,
                skill_resolution,
                Some(GatewayIngressContext {
                    gateway_name: adapter_id.clone(),
                    external_thread_id: external_thread_id.clone(),
                    binding_state: "ACTIVE".to_owned(),
                }),
                Some(ChannelPromptEvidenceInput {
                    adapter_id: adapter_id.clone(),
                    channel_kind: channel.kind.as_str().to_owned(),
                    risk_class: channel.risk_class.as_str().to_owned(),
                    external_message_id: external_message_id.clone(),
                    external_thread_id: external_thread_id.clone(),
                    external_user_id: external_user_id.clone(),
                    identity_binding_id: Some(identity_binding.identity_binding_id.0.to_string()),
                    thread_binding_id: Some(thread.thread_binding_id.0.to_string()),
                    binding_state: "ACTIVE".to_owned(),
                    attachment_skipped_reason: attachment_skipped_reason.clone(),
                    ingress_diagnostic_id: Some(diagnostic.ingress_diagnostic_id.0.to_string()),
                    source_ingress_event_id: Some(
                        recorded_ingress_event.ingress_event_id.0.to_string(),
                    ),
                }),
                PromptExecutionMode::Normal,
            )
            .await?;
        let trigger_adapter_id = adapter_id;
        let trigger_external_thread_id = external_thread_id;
        let trigger_external_message_id = external_message_id;
        self.fire_channel_message_watch_triggers(
            &trigger_adapter_id,
            &trigger_external_thread_id,
            &trigger_external_message_id,
            now,
        )
        .await?;

        Ok(ChannelIngressResult {
            session_id: result.session_id,
            task_id: result.task_id,
            task_lifecycle_state: result.task_lifecycle_state,
            created_session,
            duplicate_ingress: false,
            binding_state: "ACTIVE".to_owned(),
            binding_decision_id,
            ingress_diagnostic_id: Some(diagnostic.ingress_diagnostic_id.0.to_string()),
            duplicate_reason: None,
        })
    }

    pub async fn upsert_feishu_channel_config(
        &self,
        config: FeishuChannelConfig,
    ) -> Result<FeishuChannelConfig> {
        self.gateway_binding_store
            .upsert_feishu_channel_config(config)
            .await
    }

    pub async fn submit_feishu_callback_ingress<V>(
        &self,
        request: FeishuCallbackIngressRequest,
        verifier: &V,
    ) -> Result<FeishuCallbackIngressResult>
    where
        V: FeishuCallbackVerifierPort,
    {
        match feishu_callback_workflow::prepare_callback_ingress(
            &self.gateway_binding_store,
            request,
            verifier,
        )
        .await?
        {
            feishu_callback_workflow::FeishuCallbackWorkflowStep::Complete(result) => Ok(result),
            feishu_callback_workflow::FeishuCallbackWorkflowStep::SubmitIngress(request) => {
                let ingress = self.submit_channel_ingress(request).await?;
                Ok(feishu_callback_workflow::accepted_from_ingress(ingress))
            }
        }
    }

    pub async fn run_feishu_transport_check<F>(
        &self,
        request: FeishuTransportCheckRequest,
        transport: &F,
    ) -> Result<FeishuTransportCheckSnapshot>
    where
        F: FeishuOutboundTransportPort,
    {
        feishu_transport_check_workflow::run_feishu_transport_check(
            &self.gateway_binding_store,
            request,
            transport,
        )
        .await
    }

    pub async fn list_channel_identity_bindings(
        &self,
        adapter_id: Option<&str>,
    ) -> Result<Vec<ChannelIdentityBindingSnapshot>> {
        let channels = match adapter_id {
            Some(value) => self
                .gateway_binding_store
                .get_channel_by_adapter_id(value)
                .await?
                .into_iter()
                .collect::<Vec<_>>(),
            None => self.gateway_binding_store.list_channels().await?,
        };
        let mut snapshots = Vec::new();
        for channel in channels {
            let diagnostics = self
                .gateway_binding_store
                .list_binding_decisions(Some(&channel.channel_id), 256)
                .await?;
            let mut seen = std::collections::BTreeSet::new();
            for decision in diagnostics {
                if !seen.insert(decision.external_user_id.clone()) {
                    continue;
                }
                if let Some(binding) = self
                    .gateway_binding_store
                    .get_identity_binding(&channel.channel_id, &decision.external_user_id)
                    .await?
                {
                    snapshots.push(ChannelIdentityBindingSnapshot {
                        identity_binding_id: binding.identity_binding_id.0.to_string(),
                        adapter_id: channel.adapter_id.clone(),
                        external_user_id: binding.external_user_id,
                        workspace_id: binding.workspace_id,
                        state: binding.state.as_str().to_owned(),
                    });
                }
            }
        }
        Ok(snapshots)
    }

    pub async fn approve_channel_binding(
        &self,
        request: ChannelBindingReviewRequest,
    ) -> Result<ChannelBindingDecisionSnapshot> {
        let Some(channel) = self
            .gateway_binding_store
            .get_channel_by_adapter_id(&request.adapter_id)
            .await?
        else {
            return Err(anyhow!("channel not found: {}", request.adapter_id));
        };
        let now = OffsetDateTime::now_utc();
        let identity = match self
            .gateway_binding_store
            .get_identity_binding(&channel.channel_id, &request.external_user_id)
            .await?
        {
            Some(mut binding) => {
                binding.state = ChannelIdentityBindingState::Active;
                binding.workspace_id = request.workspace_id.clone();
                self.gateway_binding_store
                    .upsert_identity_binding(binding)
                    .await?
            }
            None => {
                self.gateway_binding_store
                    .upsert_identity_binding(ChannelIdentityBinding::new(
                        Uuid::new_v4(),
                        channel.channel_id.clone(),
                        request.external_user_id.clone(),
                        request.workspace_id.clone(),
                        now,
                    ))
                    .await?
            }
        };
        let session = if let Some(session_id) = request.session_id.as_deref() {
            let session_id = SessionId(Uuid::parse_str(session_id)?);
            self.session_store
                .get_session(&session_id)
                .await?
                .ok_or_else(|| anyhow!("session not found"))?
        } else {
            self.create_session_record().await?
        };
        let thread = match self
            .gateway_binding_store
            .get_thread_binding(&channel.channel_id, &request.external_thread_id)
            .await?
        {
            Some(mut binding) => {
                binding.session_id = session.session_id.clone();
                binding.workspace_id = request.workspace_id.clone();
                binding.state = ChannelThreadBindingState::Active;
                self.gateway_binding_store
                    .upsert_thread_binding(binding)
                    .await?
            }
            None => {
                self.gateway_binding_store
                    .upsert_thread_binding(ChannelThreadBinding::new(
                        Uuid::new_v4(),
                        channel.channel_id.clone(),
                        request.external_thread_id.clone(),
                        session.session_id.clone(),
                        request.workspace_id.clone(),
                        now,
                    ))
                    .await?
            }
        };
        let decision = self
            .gateway_binding_store
            .record_binding_decision(ChannelBindingDecision::approved(
                ChannelBindingDecisionId(Uuid::new_v4()),
                channel.channel_id,
                request.external_user_id,
                request.external_thread_id,
                Some(identity.identity_binding_id),
                Some(thread.thread_binding_id),
                request.reason,
                request.operator_id,
                now,
            ))
            .await?;
        build_channel_binding_decision_snapshot(decision, channel.adapter_id)
    }

    pub async fn reject_channel_binding(
        &self,
        request: ChannelBindingReviewRequest,
    ) -> Result<ChannelBindingDecisionSnapshot> {
        let Some(channel) = self
            .gateway_binding_store
            .get_channel_by_adapter_id(&request.adapter_id)
            .await?
        else {
            return Err(anyhow!("channel not found: {}", request.adapter_id));
        };
        let now = OffsetDateTime::now_utc();
        let identity = match self
            .gateway_binding_store
            .get_identity_binding(&channel.channel_id, &request.external_user_id)
            .await?
        {
            Some(mut binding) => {
                binding.state = ChannelIdentityBindingState::Rejected;
                self.gateway_binding_store
                    .upsert_identity_binding(binding)
                    .await?
            }
            None => {
                let mut binding = ChannelIdentityBinding::new(
                    Uuid::new_v4(),
                    channel.channel_id.clone(),
                    request.external_user_id.clone(),
                    request.workspace_id.clone(),
                    now,
                );
                binding.state = ChannelIdentityBindingState::Rejected;
                self.gateway_binding_store
                    .upsert_identity_binding(binding)
                    .await?
            }
        };
        if let Some(mut binding) = self
            .gateway_binding_store
            .get_thread_binding(&channel.channel_id, &request.external_thread_id)
            .await?
        {
            binding.state = ChannelThreadBindingState::Rejected;
            self.gateway_binding_store
                .upsert_thread_binding(binding)
                .await?;
        }
        let decision = self
            .gateway_binding_store
            .record_binding_decision(ChannelBindingDecision {
                binding_decision_id: ChannelBindingDecisionId(Uuid::new_v4()),
                channel_id: channel.channel_id,
                external_user_id: request.external_user_id,
                external_thread_id: request.external_thread_id,
                identity_binding_id: Some(identity.identity_binding_id),
                thread_binding_id: None,
                decision_kind: zen_agent_domain::ChannelBindingDecisionKind::Rejected,
                reason: request.reason,
                operator_id: request.operator_id,
                created_at: now,
            })
            .await?;
        build_channel_binding_decision_snapshot(decision, channel.adapter_id)
    }

    pub async fn reset_channel_identity_binding(
        &self,
        binding_id: &str,
        reason: String,
        operator_id: String,
    ) -> Result<Option<ChannelIdentityBindingSnapshot>> {
        let binding_id = ChannelIdentityBindingId(Uuid::parse_str(binding_id)?);
        let Some(binding) = self
            .gateway_binding_store
            .update_identity_binding_state(&binding_id, ChannelIdentityBindingState::Reset)
            .await?
        else {
            return Ok(None);
        };
        let Some(channel) = self
            .gateway_binding_store
            .get_channel(&binding.channel_id)
            .await?
        else {
            return Ok(None);
        };
        self.gateway_binding_store
            .record_binding_decision(ChannelBindingDecision {
                binding_decision_id: ChannelBindingDecisionId(Uuid::new_v4()),
                channel_id: binding.channel_id.clone(),
                external_user_id: binding.external_user_id.clone(),
                external_thread_id: "*".to_owned(),
                identity_binding_id: Some(binding.identity_binding_id.clone()),
                thread_binding_id: None,
                decision_kind: zen_agent_domain::ChannelBindingDecisionKind::Reset,
                reason,
                operator_id,
                created_at: OffsetDateTime::now_utc(),
            })
            .await?;
        Ok(Some(ChannelIdentityBindingSnapshot {
            identity_binding_id: binding.identity_binding_id.0.to_string(),
            adapter_id: channel.adapter_id,
            external_user_id: binding.external_user_id,
            workspace_id: binding.workspace_id,
            state: binding.state.as_str().to_owned(),
        }))
    }

    pub async fn reset_channel_thread_binding(
        &self,
        binding_id: &str,
        reason: String,
        operator_id: String,
    ) -> Result<Option<ChannelThreadBindingSnapshot>> {
        let binding_id = ChannelThreadBindingId(Uuid::parse_str(binding_id)?);
        let Some(binding) = self
            .gateway_binding_store
            .update_thread_binding_state(&binding_id, ChannelThreadBindingState::Reset)
            .await?
        else {
            return Ok(None);
        };
        let Some(channel) = self
            .gateway_binding_store
            .get_channel(&binding.channel_id)
            .await?
        else {
            return Ok(None);
        };
        self.gateway_binding_store
            .record_binding_decision(ChannelBindingDecision {
                binding_decision_id: ChannelBindingDecisionId(Uuid::new_v4()),
                channel_id: binding.channel_id.clone(),
                external_user_id: "*".to_owned(),
                external_thread_id: binding.external_thread_id.clone(),
                identity_binding_id: None,
                thread_binding_id: Some(binding.thread_binding_id.clone()),
                decision_kind: zen_agent_domain::ChannelBindingDecisionKind::Reset,
                reason,
                operator_id,
                created_at: OffsetDateTime::now_utc(),
            })
            .await?;
        Ok(Some(build_channel_thread_binding_snapshot(
            binding,
            channel.adapter_id,
        )))
    }

    pub async fn rebind_channel_thread(
        &self,
        binding_id: &str,
        session_id: &str,
        workspace_id: String,
        reason: String,
        operator_id: String,
    ) -> Result<Option<ChannelThreadBindingSnapshot>> {
        let binding_id = ChannelThreadBindingId(Uuid::parse_str(binding_id)?);
        let session_id = SessionId(Uuid::parse_str(session_id)?);
        let Some(binding) = self
            .gateway_binding_store
            .rebind_thread(&binding_id, session_id, workspace_id)
            .await?
        else {
            return Ok(None);
        };
        let Some(channel) = self
            .gateway_binding_store
            .get_channel(&binding.channel_id)
            .await?
        else {
            return Ok(None);
        };
        self.gateway_binding_store
            .record_binding_decision(ChannelBindingDecision {
                binding_decision_id: ChannelBindingDecisionId(Uuid::new_v4()),
                channel_id: binding.channel_id.clone(),
                external_user_id: "*".to_owned(),
                external_thread_id: binding.external_thread_id.clone(),
                identity_binding_id: None,
                thread_binding_id: Some(binding.thread_binding_id.clone()),
                decision_kind: zen_agent_domain::ChannelBindingDecisionKind::Rebound,
                reason,
                operator_id,
                created_at: OffsetDateTime::now_utc(),
            })
            .await?;
        Ok(Some(build_channel_thread_binding_snapshot(
            binding,
            channel.adapter_id,
        )))
    }

    pub async fn list_channel_thread_bindings(
        &self,
        adapter_id: Option<&str>,
    ) -> Result<Vec<ChannelThreadBindingSnapshot>> {
        let channel = match adapter_id {
            Some(adapter_id) => {
                self.gateway_binding_store
                    .get_channel_by_adapter_id(adapter_id)
                    .await?
            }
            None => None,
        };
        let bindings = self
            .gateway_binding_store
            .list_thread_bindings(channel.as_ref().map(|channel| &channel.channel_id))
            .await?;
        let mut snapshots = Vec::with_capacity(bindings.len());
        for binding in bindings {
            let Some(channel) = self
                .gateway_binding_store
                .get_channel(&binding.channel_id)
                .await?
            else {
                continue;
            };
            snapshots.push(build_channel_thread_binding_snapshot(
                binding,
                channel.adapter_id,
            ));
        }
        Ok(snapshots)
    }

    pub async fn list_channel_binding_decisions(
        &self,
        adapter_id: Option<&str>,
        limit: usize,
    ) -> Result<Vec<ChannelBindingDecisionSnapshot>> {
        let channel = match adapter_id {
            Some(adapter_id) => {
                self.gateway_binding_store
                    .get_channel_by_adapter_id(adapter_id)
                    .await?
            }
            None => None,
        };
        let decisions = self
            .gateway_binding_store
            .list_binding_decisions(channel.as_ref().map(|value| &value.channel_id), limit)
            .await?;
        let mut snapshots = Vec::with_capacity(decisions.len());
        for decision in decisions {
            let Some(channel) = self
                .gateway_binding_store
                .get_channel(&decision.channel_id)
                .await?
            else {
                continue;
            };
            snapshots.push(build_channel_binding_decision_snapshot(
                decision,
                channel.adapter_id,
            )?);
        }
        Ok(snapshots)
    }

    pub async fn list_channel_ingress_diagnostics(
        &self,
        adapter_id: Option<&str>,
        limit: usize,
    ) -> Result<Vec<ChannelIngressDiagnosticSnapshot>> {
        let channel = match adapter_id {
            Some(adapter_id) => {
                self.gateway_binding_store
                    .get_channel_by_adapter_id(adapter_id)
                    .await?
            }
            None => None,
        };
        let diagnostics = self
            .gateway_binding_store
            .list_ingress_diagnostics(channel.as_ref().map(|value| &value.channel_id), limit)
            .await?;
        let mut snapshots = Vec::with_capacity(diagnostics.len());
        for diagnostic in diagnostics {
            let Some(channel) = self
                .gateway_binding_store
                .get_channel(&diagnostic.channel_id)
                .await?
            else {
                continue;
            };
            let identity_binding = self
                .gateway_binding_store
                .get_identity_binding(&diagnostic.channel_id, &diagnostic.external_user_id)
                .await?;
            let thread_binding = self
                .gateway_binding_store
                .get_thread_binding(&diagnostic.channel_id, &diagnostic.external_thread_id)
                .await?;
            snapshots.push(build_channel_ingress_diagnostic_snapshot(
                diagnostic,
                channel.adapter_id,
                derive_binding_state(identity_binding.as_ref(), thread_binding.as_ref()),
            )?);
        }
        Ok(snapshots)
    }

    pub async fn queue_channel_assistant_response(
        &self,
        session_id: &str,
        body_text: String,
    ) -> Result<QueuedChannelDeliverySnapshot> {
        let session_id = SessionId(Uuid::parse_str(session_id)?);
        let Some(thread) = self
            .gateway_binding_store
            .list_thread_bindings(None)
            .await?
            .into_iter()
            .find(|binding| binding.session_id == session_id)
        else {
            return Err(anyhow!("channel thread binding not found for session"));
        };

        let now = OffsetDateTime::now_utc();
        let egress = self
            .gateway_binding_store
            .record_egress_event(EgressEvent::assistant_response(
                Uuid::new_v4(),
                thread.channel_id,
                thread.thread_binding_id,
                body_text,
                now,
            ))
            .await?;
        let attempt = self
            .gateway_binding_store
            .enqueue_delivery_attempt(DeliveryAttempt::queued(
                Uuid::new_v4(),
                egress.egress_event_id.clone(),
                now,
            ))
            .await?;
        Ok(QueuedChannelDeliverySnapshot {
            egress_event_id: egress.egress_event_id.0.to_string(),
            delivery_attempt_id: attempt.delivery_attempt_id.0.to_string(),
            delivery_state: attempt.state.as_str().to_owned(),
        })
    }

    pub async fn list_channel_delivery_attempts(
        &self,
        limit: usize,
    ) -> Result<Vec<ChannelDeliveryAttemptSnapshot>> {
        let attempts = self
            .gateway_binding_store
            .list_delivery_attempts(limit)
            .await?;
        Ok(attempts
            .into_iter()
            .map(|attempt| ChannelDeliveryAttemptSnapshot {
                delivery_attempt_id: attempt.delivery_attempt_id.0.to_string(),
                egress_event_id: attempt.egress_event_id.0.to_string(),
                state: attempt.state.as_str().to_owned(),
                details: attempt.details,
                retry_count: attempt.retry_count,
                max_attempts: attempt.max_attempts,
                next_attempt_at: format_optional_timestamp(attempt.next_attempt_at),
                last_error: attempt.last_error.unwrap_or_default(),
                terminal_reason: attempt.terminal_reason.unwrap_or_default(),
                adapter_payload_hash: attempt.adapter_payload_hash.unwrap_or_default(),
            })
            .collect())
    }

    pub async fn tick_channel_delivery(&self, limit: usize) -> Result<ChannelDeliveryTickResult> {
        let now = OffsetDateTime::now_utc();
        let attempts = self
            .gateway_binding_store
            .list_due_delivery_attempts(now, limit)
            .await?;
        let mut result = ChannelDeliveryTickResult {
            processed_attempts: 0,
            sent: 0,
            retry_scheduled: 0,
            degraded: 0,
            failed: 0,
        };

        for attempt in attempts {
            result.processed_attempts += 1;
            let in_progress = self
                .gateway_binding_store
                .update_delivery_attempt(attempt.clone().in_progress(now))
                .await?;
            let Some(egress) = self
                .gateway_binding_store
                .get_egress_event(&in_progress.egress_event_id)
                .await?
            else {
                let _ = self
                    .gateway_binding_store
                    .update_delivery_attempt(in_progress.failed("egress event missing", now))
                    .await?;
                result.failed += 1;
                continue;
            };
            let Some(channel) = self
                .gateway_binding_store
                .get_channel(&egress.channel_id)
                .await?
            else {
                let _ = self
                    .gateway_binding_store
                    .update_delivery_attempt(in_progress.failed("channel missing", now))
                    .await?;
                result.failed += 1;
                continue;
            };

            let adapter = build_channel_adapter(&channel.adapter_id, &channel.kind);
            match adapter.render_outbound(&egress).await {
                Ok(outbound) => {
                    let payload_hash = compute_payload_hash(&outbound.payload_json);
                    let _ = self
                        .gateway_binding_store
                        .update_delivery_attempt(in_progress.sent(payload_hash, now))
                        .await?;
                    result.sent += 1;
                }
                Err(error) => {
                    let message = error.to_string();
                    let max_attempts = in_progress.max_attempts;
                    if in_progress.retry_count + 1 < max_attempts {
                        let _ = self
                            .gateway_binding_store
                            .update_delivery_attempt(in_progress.retry_scheduled(message, now, now))
                            .await?;
                        result.retry_scheduled += 1;
                    } else {
                        let _ = self
                            .gateway_binding_store
                            .update_delivery_attempt(in_progress.degraded(
                                format!(
                                    "retry exhausted after {} attempts: {}",
                                    max_attempts, message
                                ),
                                now,
                            ))
                            .await?;
                        result.degraded += 1;
                    }
                }
            }
        }

        Ok(result)
    }

    pub async fn tick_channel_transport_delivery(
        &self,
        adapter_id: &str,
        limit: usize,
    ) -> Result<ChannelDeliveryTickResult> {
        self.ensure_builtin_channel_seeds().await?;
        let now = OffsetDateTime::now_utc();
        let attempts = self
            .gateway_binding_store
            .list_due_delivery_attempts(now, limit)
            .await?;
        let mut result = ChannelDeliveryTickResult {
            processed_attempts: 0,
            sent: 0,
            retry_scheduled: 0,
            degraded: 0,
            failed: 0,
        };

        for attempt in attempts {
            let Some(egress) = self
                .gateway_binding_store
                .get_egress_event(&attempt.egress_event_id)
                .await?
            else {
                result.processed_attempts += 1;
                let _ = self
                    .gateway_binding_store
                    .update_delivery_attempt(attempt.failed("egress event missing", now))
                    .await?;
                result.failed += 1;
                continue;
            };
            let Some(channel) = self
                .gateway_binding_store
                .get_channel(&egress.channel_id)
                .await?
            else {
                result.processed_attempts += 1;
                let _ = self
                    .gateway_binding_store
                    .update_delivery_attempt(attempt.failed("channel missing", now))
                    .await?;
                result.failed += 1;
                continue;
            };
            if channel.adapter_id != adapter_id {
                continue;
            }

            result.processed_attempts += 1;
            let in_progress = self
                .gateway_binding_store
                .update_delivery_attempt(attempt.clone().in_progress(now))
                .await?;
            let adapter = build_channel_adapter(&channel.adapter_id, &channel.kind);
            let outbound = match adapter.render_outbound(&egress).await {
                Ok(outbound) => outbound,
                Err(error) => {
                    apply_delivery_failure(
                        &self.gateway_binding_store,
                        in_progress,
                        error.to_string(),
                        now,
                        &mut result,
                    )
                    .await?;
                    continue;
                }
            };
            let transport = build_channel_transport(&channel.adapter_id, &channel.kind)?;
            match transport.send_outbound(outbound.clone()).await {
                Ok(outcome) => {
                    let payload_hash = compute_payload_hash(&format!(
                        "{}:{}",
                        outbound.payload_json,
                        outcome.provider_message_id.unwrap_or_default()
                    ));
                    let _ = self
                        .gateway_binding_store
                        .update_delivery_attempt(in_progress.sent(payload_hash, now))
                        .await?;
                    result.sent += 1;
                }
                Err(error) => {
                    apply_delivery_failure(
                        &self.gateway_binding_store,
                        in_progress,
                        error.to_string(),
                        now,
                        &mut result,
                    )
                    .await?;
                }
            }
        }

        Ok(result)
    }

    pub async fn tick_feishu_delivery<F>(
        &self,
        adapter_id: &str,
        limit: usize,
        transport: &F,
    ) -> Result<ChannelDeliveryTickResult>
    where
        F: FeishuOutboundTransportPort,
    {
        let now = OffsetDateTime::now_utc();
        let attempts = self
            .gateway_binding_store
            .list_due_delivery_attempts(now, limit)
            .await?;
        let mut result = ChannelDeliveryTickResult {
            processed_attempts: 0,
            sent: 0,
            retry_scheduled: 0,
            degraded: 0,
            failed: 0,
        };

        for attempt in attempts {
            let Some(egress) = self
                .gateway_binding_store
                .get_egress_event(&attempt.egress_event_id)
                .await?
            else {
                continue;
            };
            let Some(channel) = self
                .gateway_binding_store
                .get_channel(&egress.channel_id)
                .await?
            else {
                continue;
            };
            if channel.adapter_id != adapter_id || channel.kind != ChannelKind::Feishu {
                continue;
            }

            result.processed_attempts += 1;
            let in_progress = self
                .gateway_binding_store
                .update_delivery_attempt(attempt.in_progress(now))
                .await?;

            if channel.state != ChannelState::Enabled {
                mark_feishu_degraded(
                    &self.gateway_binding_store,
                    in_progress,
                    FeishuChannelReasonCode::DeliveryConfigMissing,
                    now,
                    &mut result,
                )
                .await?;
                continue;
            }

            let Some(config) = self
                .gateway_binding_store
                .get_feishu_channel_config_by_adapter_id(adapter_id)
                .await?
            else {
                mark_feishu_degraded(
                    &self.gateway_binding_store,
                    in_progress,
                    FeishuChannelReasonCode::DeliveryConfigMissing,
                    now,
                    &mut result,
                )
                .await?;
                continue;
            };

            if config
                .network_egress_policy_ref
                .as_deref()
                .is_none_or(str::is_empty)
            {
                mark_feishu_degraded(
                    &self.gateway_binding_store,
                    in_progress,
                    FeishuChannelReasonCode::DeliveryNetworkEgressDenied,
                    now,
                    &mut result,
                )
                .await?;
                continue;
            }

            let Some(thread) = self
                .gateway_binding_store
                .list_thread_bindings(Some(&channel.channel_id))
                .await?
                .into_iter()
                .find(|binding| binding.thread_binding_id == egress.thread_binding_id)
            else {
                mark_feishu_degraded(
                    &self.gateway_binding_store,
                    in_progress,
                    FeishuChannelReasonCode::DeliveryBindingUnapproved,
                    now,
                    &mut result,
                )
                .await?;
                continue;
            };
            if thread.state != ChannelThreadBindingState::Active {
                mark_feishu_degraded(
                    &self.gateway_binding_store,
                    in_progress,
                    FeishuChannelReasonCode::DeliveryBindingUnapproved,
                    now,
                    &mut result,
                )
                .await?;
                continue;
            }

            let send = transport
                .send_text(zen_agent_ports::FeishuSendTextRequest {
                    adapter_id: adapter_id.to_owned(),
                    config,
                    receive_id_type: "chat_id".to_owned(),
                    receive_id: thread.external_thread_id,
                    text: egress.body_text,
                    timeout_ms: 1_000,
                })
                .await?;
            if send.reason_code == FeishuChannelReasonCode::DeliveryReady {
                let _ = self
                    .gateway_binding_store
                    .update_delivery_attempt(in_progress.sent(send.adapter_payload_hash, now))
                    .await?;
                result.sent += 1;
            } else if send.retryable && in_progress.retry_count + 1 < in_progress.max_attempts {
                let _ = self
                    .gateway_binding_store
                    .update_delivery_attempt(in_progress.retry_scheduled(
                        send.reason_code.as_str(),
                        now,
                        now,
                    ))
                    .await?;
                result.retry_scheduled += 1;
            } else {
                mark_feishu_degraded(
                    &self.gateway_binding_store,
                    in_progress,
                    send.reason_code,
                    now,
                    &mut result,
                )
                .await?;
            }
        }

        Ok(result)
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

    async fn resolve_skill_readiness_with_resolution(
        &self,
        workspace_id: &str,
        skill_names: &[String],
    ) -> Result<(SkillReadinessInput, SkillAttachmentResolution)> {
        let mut missing_skill_names = Vec::new();
        let mut present_skill_names = Vec::new();
        for skill_name in skill_names {
            if self
                .extension_catalog
                .get_skill_package(skill_name)
                .await?
                .is_some()
            {
                present_skill_names.push(skill_name.clone());
            } else {
                missing_skill_names.push(skill_name.clone());
            }
        }

        let resolution = if present_skill_names.is_empty() {
            SkillAttachmentResolution::default()
        } else {
            self.resolve_skill_attachments(workspace_id, &present_skill_names)
                .await?
        };

        let input = SkillReadinessInput {
            requested_skill_names: skill_names.to_vec(),
            attached_skill_names: resolution
                .attached
                .iter()
                .filter(|attachment| {
                    present_skill_names
                        .iter()
                        .any(|name| name == &attachment.skill_name)
                })
                .map(|attachment| attachment.skill_name.clone())
                .collect(),
            skipped: resolution
                .skipped
                .iter()
                .map(|skip| SkillReadinessSkip {
                    skill_name: skip.skill_name.clone(),
                    reason_code: skip.reason_code.clone(),
                    reason: skip.reason.clone(),
                })
                .collect(),
            missing_skill_names,
        };
        let resolution_for_prompt = if input.missing_skill_names.is_empty() {
            resolution
        } else {
            SkillAttachmentResolution::default()
        };
        Ok((input, resolution_for_prompt))
    }

    async fn estimate_prompt_context_for_readiness(
        &self,
        session: Option<&SessionRecord>,
        workspace_id: &str,
        prompt_text: Option<&str>,
        skill_resolution: &SkillAttachmentResolution,
    ) -> Result<PromptContextReadinessInput> {
        let prompt_text = prompt_text.unwrap_or_default();
        let (
            replay_events,
            compressed_block,
            used_compressed_projection,
            through_sequence_no,
            source_first,
            source_last,
            compression_reason,
            checkpoint_block,
            checkpoint_layer,
            checkpoint_source_range,
            latest_sequence_no,
            recovery_base_note,
        ) = if let Some(session) = session {
            let prompt_context = load_or_rebuild_session_prompt_context(
                &session.session_id,
                workspace_id,
                &self.runtime_event_store,
                &self.context_projection_store,
                &ContextCompressionPolicy::for_p4_m2(),
            )
            .await?;
            let used_compressed_projection = prompt_context.compressed_block.is_some();
            let replay_events = self
                .build_replay_events_with_compacted_tool_outputs(&prompt_context.replay_events)
                .await?;
            let recovery_note = build_recovery_note(
                &prompt_context,
                MemoryRuntimeState::Skipped.as_note_str(),
                0,
                "readiness_estimate",
                None,
            );
            (
                replay_events,
                prompt_context.compressed_block,
                used_compressed_projection,
                prompt_context.through_sequence_no,
                prompt_context.source_first_sequence_no,
                prompt_context.source_last_sequence_no,
                prompt_context.compression_reason,
                prompt_context.checkpoint_block,
                prompt_context.checkpoint_layer,
                prompt_context.checkpoint_source_range,
                Some(prompt_context.latest_sequence_no),
                recovery_note,
            )
        } else {
            (
                Vec::new(),
                None,
                false,
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                "projection=none memory_recall=skipped memory_recall_count=0 memory_recall_note=no_session".to_owned(),
            )
        };

        let memories = match session {
            Some(session) => self
                .memory_store
                .list_memories_for_context(workspace_id, Some(&session.session_id))
                .await
                .unwrap_or_default(),
            None => Vec::new(),
        };
        let (profile_facts, profile_context_state, profile_context_note) = match self
            .profile_fact_store
            .list_active_profile_facts_for_context(workspace_id, 16)
            .await
        {
            Ok(profile_facts) if profile_facts.is_empty() => (
                profile_facts,
                "skipped".to_owned(),
                "no_profile_facts".to_owned(),
            ),
            Ok(profile_facts) => (profile_facts, "ok".to_owned(), "used".to_owned()),
            Err(_) => (
                Vec::new(),
                "degraded".to_owned(),
                "fallback_without_profile".to_owned(),
            ),
        };
        let skill_blocks = skill_resolution
            .attached
            .iter()
            .flat_map(|attachment| attachment.blocks.clone())
            .collect::<Vec<_>>();
        let skill_index = load_skill_index_entries(&self.extension_catalog).await;
        let memory_evidence_chunks = match session {
            Some(session) => self
                .retrieve_memory_evidence_for_prompt(session, 8)
                .await
                .unwrap_or_default(),
            None => Vec::new(),
        };
        let mut recovery_note = recovery_base_note;
        recovery_note.push_str(" profile_context=");
        recovery_note.push_str(&profile_context_state);
        recovery_note.push_str(" profile_facts=");
        recovery_note.push_str(&profile_facts.len().to_string());
        recovery_note.push_str(" profile_context_note=");
        recovery_note.push_str(&profile_context_note);

        let (_, mut trace) = assemble_turn_messages_with_trace(
            workspace_id,
            &memories,
            &memory_evidence_chunks,
            &profile_facts,
            &skill_blocks,
            &skill_index,
            None,
            CompressionPromptContext {
                compressed_context: compressed_block.as_deref(),
                checkpoint_block: checkpoint_block.as_deref(),
                checkpoint_layer: checkpoint_layer.as_deref(),
                checkpoint_source_range,
            },
            &replay_events,
            prompt_text,
            used_compressed_projection,
            through_sequence_no,
            source_first,
            source_last,
            compression_reason.as_deref(),
            recovery_note,
        )?;
        trace.profile_context_state = profile_context_state.to_ascii_uppercase();
        let checkpoint_diagnostics = match session {
            Some(session) => build_latest_compaction_checkpoint_diagnostics(
                &self.context_projection_store,
                &session.session_id,
                latest_sequence_no,
            )
            .await
            .ok(),
            None => None,
        };
        let latest_retry_attempt = match session {
            Some(session) => self
                .runtime_event_store
                .list_session_events(&session.session_id)
                .await
                .ok()
                .and_then(|events| latest_reactive_retry_attempt_payload(&events)),
            None => None,
        };
        let compression_evidence = build_prompt_context_compression_readiness_evidence(
            checkpoint_diagnostics.as_ref(),
            latest_retry_attempt.as_ref(),
            checkpoint_layer,
        );

        Ok(PromptContextReadinessInput {
            used_context_units: trace.used_context_units,
            max_context_units: trace.max_context_units,
            pressure_state: trace.pressure_state,
            memory_count: trace.memory_count,
            profile_fact_count: trace.profile_fact_count,
            skill_block_count: trace.skill_block_count,
            replay_event_count: trace.replay_event_count,
            used_compressed_projection: trace.used_compressed_projection,
            projection_through_sequence_no: trace.projection_through_sequence_no,
            profile_context_state: trace.profile_context_state,
            recovery_note: trace.recovery_note,
            compression_layer: compression_evidence.compression_layer,
            latest_checkpoint_id: compression_evidence.latest_checkpoint_id,
            checkpoint_gap: compression_evidence.checkpoint_gap,
            microcompact_available: compression_evidence.microcompact_available,
            reactive_retry_available: compression_evidence.reactive_retry_available,
            latest_retry_state: compression_evidence.latest_retry_state,
            input_units: trace.used_context_units,
            projected_output_units: trace
                .max_context_units
                .saturating_sub(trace.used_context_units),
        })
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

    async fn submit_prompt_for_session(
        &self,
        session: SessionRecord,
        prompt_text: String,
        skill_resolution: SkillAttachmentResolution,
        gateway_ingress: Option<GatewayIngressContext>,
        channel_evidence: Option<ChannelPromptEvidenceInput>,
        prompt_mode: PromptExecutionMode,
    ) -> Result<SubmitPromptResult> {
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
        let now = OffsetDateTime::now_utc();
        let created_task = self
            .task_store
            .create_task(TaskRecord {
                task_id: TaskId(Uuid::new_v4()),
                session_id: session.session_id.clone(),
                workspace_id: session.workspace_id.clone(),
                input_text: prompt_text.clone(),
                lifecycle_state: TaskLifecycleState::Queued,
                created_at: now,
                updated_at: now,
            })
            .await?;
        let mut task_events = vec![
            self.task_event_store
                .append_task_event(TaskEventRecord {
                    event_id: TaskEventId(Uuid::new_v4()),
                    task_id: created_task.task_id.clone(),
                    sequence_no: 1,
                    event_kind: TaskEventKind::TaskCreated,
                    payload_json: serde_json::to_string(&TaskCreatedPayload {
                        input_text: prompt_text.clone(),
                    })?,
                    recorded_at: now,
                })
                .await?,
        ];
        let planned_task = self
            .transition_task(
                created_task,
                TaskLifecycleState::Planned,
                "prompt accepted",
                &mut task_events,
            )
            .await?;

        let mut next_sequence_no = prompt_context.latest_sequence_no + 1;
        if let Some(gateway_ingress) = gateway_ingress.as_ref() {
            self.runtime_event_store
                .append_event(RuntimeEventRecord {
                    event_id: RuntimeEventId(Uuid::new_v4()),
                    session_id: session.session_id.clone(),
                    sequence_no: next_sequence_no,
                    event_kind: RuntimeEventKind::GatewayIngressReceived,
                    payload_json: serde_json::to_string(&GatewayIngressReceivedPayload {
                        gateway_name: gateway_ingress.gateway_name.clone(),
                        external_thread_id: gateway_ingress.external_thread_id.clone(),
                        session_id: session.session_id.0.to_string(),
                        task_id: planned_task.task_id.0.to_string(),
                        binding_state: gateway_ingress.binding_state.clone(),
                    })?,
                    recorded_at: now,
                })
                .await?;
            next_sequence_no += 1;
        }

        let channel_evidence_snapshot =
            channel_evidence
                .as_ref()
                .map(|input| ChannelPromptEvidenceSnapshot {
                    task_id: planned_task.task_id.0.to_string(),
                    adapter_id: input.adapter_id.clone(),
                    channel_kind: input.channel_kind.clone(),
                    risk_class: input.risk_class.clone(),
                    external_message_id: input.external_message_id.clone(),
                    external_thread_id: input.external_thread_id.clone(),
                    external_user_id: input.external_user_id.clone(),
                    identity_binding_id: input.identity_binding_id.clone(),
                    thread_binding_id: input.thread_binding_id.clone(),
                    binding_state: input.binding_state.clone(),
                    attachment_skipped_reason: input.attachment_skipped_reason.clone(),
                    ingress_diagnostic_id: input.ingress_diagnostic_id.clone(),
                    source_ingress_event_id: input.source_ingress_event_id.clone(),
                });
        if let Some(channel_evidence) = channel_evidence_snapshot.as_ref() {
            self.runtime_event_store
                .append_event(RuntimeEventRecord {
                    event_id: RuntimeEventId(Uuid::new_v4()),
                    session_id: session.session_id.clone(),
                    sequence_no: next_sequence_no,
                    event_kind: RuntimeEventKind::ChannelPromptEvidenceRecorded,
                    payload_json: serde_json::to_string(&ChannelPromptEvidenceRecordedPayload {
                        task_id: channel_evidence.task_id.clone(),
                        adapter_id: channel_evidence.adapter_id.clone(),
                        channel_kind: channel_evidence.channel_kind.clone(),
                        risk_class: channel_evidence.risk_class.clone(),
                        external_message_id: channel_evidence.external_message_id.clone(),
                        external_thread_id: channel_evidence.external_thread_id.clone(),
                        external_user_id: channel_evidence.external_user_id.clone(),
                        identity_binding_id: channel_evidence.identity_binding_id.clone(),
                        thread_binding_id: channel_evidence.thread_binding_id.clone(),
                        binding_state: channel_evidence.binding_state.clone(),
                        attachment_skipped_reason: channel_evidence
                            .attachment_skipped_reason
                            .clone(),
                        ingress_diagnostic_id: channel_evidence.ingress_diagnostic_id.clone(),
                        source_ingress_event_id: channel_evidence.source_ingress_event_id.clone(),
                    })?,
                    recorded_at: now,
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
            next_sequence_no += 1;
        }

        self.runtime_event_store
            .append_event(RuntimeEventRecord {
                event_id: RuntimeEventId(Uuid::new_v4()),
                session_id: session.session_id.clone(),
                sequence_no: next_sequence_no,
                event_kind: RuntimeEventKind::UserPromptSubmitted,
                payload_json: serde_json::to_string(&UserPromptSubmittedPayload {
                    prompt_text: prompt_text.clone(),
                })?,
                recorded_at: now,
            })
            .await?;
        next_sequence_no += 1;
        self.observe_hook_lifecycle_best_effort(HookLifecycleEvent::UserPromptSubmitted)
            .await;

        let guard_source_kind = if channel_evidence_snapshot.is_some() {
            PromptGuardSourceKind::ChannelIngress
        } else if prompt_mode == PromptExecutionMode::DraftOnlyNoTools {
            PromptGuardSourceKind::ScheduledAutomationPrompt
        } else {
            PromptGuardSourceKind::UserPrompt
        };
        let guard_verdict = self
            .evaluate_prompt_guard_for_task(
                &session,
                &planned_task.task_id,
                &prompt_text,
                guard_source_kind,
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

        for skipped in &skill_resolution.skipped {
            self.runtime_event_store
                .append_event(RuntimeEventRecord {
                    event_id: RuntimeEventId(Uuid::new_v4()),
                    session_id: session.session_id.clone(),
                    sequence_no: next_sequence_no,
                    event_kind: RuntimeEventKind::SkillContextSkipped,
                    payload_json: serde_json::to_string(&SkillContextSkippedPayload {
                        task_id: planned_task.task_id.0.to_string(),
                        skill_name: skipped.skill_name.clone(),
                        skill_version_id: skipped.skill_version_id.clone(),
                        source: Some(skipped.source.clone()),
                        reason_code: skipped.reason_code.clone(),
                        reason: skipped.reason.clone(),
                    })?,
                    recorded_at: OffsetDateTime::now_utc(),
                })
                .await?;
            next_sequence_no += 1;
        }

        for attachment in &skill_resolution.attached {
            self.runtime_event_store
                .append_event(RuntimeEventRecord {
                    event_id: RuntimeEventId(Uuid::new_v4()),
                    session_id: session.session_id.clone(),
                    sequence_no: next_sequence_no,
                    event_kind: RuntimeEventKind::SkillContextAttached,
                    payload_json: serde_json::to_string(&SkillContextAttachedPayload {
                        task_id: planned_task.task_id.0.to_string(),
                        skill_name: attachment.skill_name.clone(),
                        skill_version_id: attachment.skill_version_id.clone(),
                        source: Some(attachment.source.clone()),
                    })?,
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
            next_sequence_no += 1;
        }

        if prompt_mode == PromptExecutionMode::Normal {
            if let Some(echo_text) = parse_background_echo_prompt(&prompt_text) {
                return self
                    .register_background_prompt(
                        session,
                        planned_task,
                        "background:echo".to_owned(),
                        json!({ "text": echo_text }).to_string(),
                        next_sequence_no,
                    )
                    .await;
            }

            if let Some(unsupported_text) = parse_background_unsupported_prompt(&prompt_text) {
                return self
                    .register_background_prompt(
                        session,
                        planned_task,
                        "background:unsupported".to_owned(),
                        json!({ "text": unsupported_text }).to_string(),
                        next_sequence_no,
                    )
                    .await;
            }
        }

        let executing_task = self
            .transition_task(
                planned_task,
                TaskLifecycleState::Executing,
                "starting inline execution",
                &mut task_events,
            )
            .await?;

        if prompt_mode == PromptExecutionMode::Normal {
            if let Some(tool_prompt) = parse_tool_prompt(&prompt_text) {
                return self
                    .execute_tool_prompt(
                        session,
                        next_sequence_no,
                        prompt_text,
                        executing_task,
                        task_events,
                        tool_prompt,
                    )
                    .await;
            }
            if prompt_text.starts_with("tool:echo ") || prompt_text.trim() == "tool:echo" {
                let _ = self
                    .transition_task(
                        executing_task,
                        TaskLifecycleState::Failed,
                        "retired tool alias",
                        &mut task_events,
                    )
                    .await;
                return Err(anyhow!(
                    "tool alias `echo` retired in p5-m4; use `tool:native.echo {{\"text\":\"...\"}}` or `tool:legacy.echo ...`"
                ));
            }
            if let Some(requested_action) = parse_approval_prompt(&prompt_text) {
                return self
                    .execute_approval_prompt(
                        session,
                        next_sequence_no,
                        prompt_text,
                        executing_task,
                        task_events,
                        requested_action,
                    )
                    .await;
            }
        }

        let pressure_input = self.prompt_pressure_input(&prompt_context.replay_events);
        let prompt_context_snapshot = self
            .build_prompt_context_snapshot_from_loaded_context(
                &session,
                prompt_context,
                &prompt_text,
                &skill_resolution,
                channel_evidence_snapshot,
                pressure_input,
            )
            .await?;
        let PromptContextSnapshot {
            messages,
            prompt_trace,
            ..
        } = prompt_context_snapshot;
        self.emit_context_signal(
            &session.session_id,
            &mut next_sequence_no,
            &executing_task.task_id,
            &prompt_trace,
        )
        .await?;
        self.append_task_state_changed_event(
            &session.session_id,
            &mut next_sequence_no,
            &executing_task.task_id,
            TaskLifecycleState::Planned.as_str(),
            executing_task.lifecycle_state.as_str(),
            "starting inline execution",
        )
        .await?;
        self.execute_model_turn_loop(
            session,
            executing_task,
            &mut task_events,
            messages,
            next_sequence_no,
            prompt_mode,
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
        const MEMORY_RECALL_LIMIT: usize = 12;
        const MEMORY_RECALL_CHAR_BUDGET: usize = 4096;

        let (
            memories,
            memory_recall_state,
            memory_recall_error,
            memory_recall_note,
            memory_recall_summary,
            memory_recall_citations,
        ) = match self
            .memory_store
            .recall_memories_for_context(MemoryRecallQuery {
                workspace_id: session.workspace_id.clone(),
                session_id: Some(session.session_id.clone()),
                scopes: vec![
                    MemoryScope::Session,
                    MemoryScope::User,
                    MemoryScope::Workspace,
                ],
                prompt: prompt_text.to_owned(),
                limit: MEMORY_RECALL_LIMIT,
                char_budget: MEMORY_RECALL_CHAR_BUDGET,
                min_score: Some(1),
                now: OffsetDateTime::now_utc(),
            })
            .await
        {
            Ok(results) if results.is_empty() => (
                Vec::new(),
                MemoryRuntimeState::Skipped.as_note_str().to_owned(),
                None,
                "no_recall_matches".to_owned(),
                None,
                Vec::new(),
            ),
            Ok(results) => {
                let selected_results =
                    select_memory_recall_results_for_prompt(results, MEMORY_RECALL_CHAR_BUDGET);
                let rendered_chars = memory_records_rendered_chars(&selected_results);
                let memory_recall_citations = build_memory_recall_citations(&selected_results);
                let memory_recall_summary = render_memory_recall_summary(
                    &memory_recall_citations,
                    MEMORY_RECALL_LIMIT,
                    MEMORY_RECALL_CHAR_BUDGET,
                    rendered_chars,
                );
                let memories = selected_results
                    .into_iter()
                    .map(|result| result.record)
                    .collect::<Vec<_>>();
                if memories.is_empty() {
                    (
                        memories,
                        MemoryRuntimeState::Skipped.as_note_str().to_owned(),
                        None,
                        "no_recall_matches".to_owned(),
                        None,
                        Vec::new(),
                    )
                } else {
                    (
                        memories,
                        MemoryRuntimeState::Ok.as_note_str().to_owned(),
                        None,
                        "used_selective".to_owned(),
                        memory_recall_summary,
                        memory_recall_citations,
                    )
                }
            }
            Err(error) => (
                Vec::new(),
                MemoryRuntimeState::Degraded.as_note_str().to_owned(),
                Some(classify_memory_error_category(&error.to_string())),
                "fallback_without_memory".to_owned(),
                None,
                Vec::new(),
            ),
        };
        let (profile_facts, profile_context_state, profile_context_note) = match self
            .profile_fact_store
            .list_active_profile_facts_for_context(&session.workspace_id, 16)
            .await
        {
            Ok(profile_facts) if profile_facts.is_empty() => (
                profile_facts,
                "skipped".to_owned(),
                "no_profile_facts".to_owned(),
            ),
            Ok(profile_facts) => (profile_facts, "ok".to_owned(), "used".to_owned()),
            Err(_) => (
                Vec::new(),
                "degraded".to_owned(),
                "fallback_without_profile".to_owned(),
            ),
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
        let memory_evidence_chunks = self
            .retrieve_memory_evidence_for_prompt(session, 8)
            .await
            .unwrap_or_default();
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
            serde_json::to_string(&PromptGuardVerdictRecordedPayload {
                task_id: task_id.0.to_string(),
                outcome: verdict.outcome.as_str().to_owned(),
                reason_code: verdict.reason_code.as_str().to_owned(),
                source_kind: verdict.source_kind.as_str().to_owned(),
                score: verdict.score,
                detail: verdict.detail.clone(),
            })?,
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
        let now = OffsetDateTime::now_utc();
        let record = MemoryRecord::new_user(title, content, now);
        let admission = admit_memory_record_write(record);
        let stored = self.memory_store.create_memory(admission.record).await?;
        Ok(build_memory_snapshot(stored))
    }

    async fn execute_model_turn_loop(
        &self,
        session: SessionRecord,
        mut executing_task: TaskRecord,
        task_events: &mut Vec<TaskEventRecord>,
        mut messages: Vec<ModelMessage>,
        mut next_sequence_no: i64,
        prompt_mode: PromptExecutionMode,
    ) -> Result<SubmitPromptResult> {
        for turn_index in 0..MAX_MODEL_TOOL_TURNS {
            if turn_index > 0 {
                let events = self
                    .runtime_event_store
                    .list_session_events(&session.session_id)
                    .await?;
                let trace = build_prompt_pressure_trace_for_messages(
                    &messages,
                    self.prompt_pressure_input(&events),
                );
                self.emit_context_signal(
                    &session.session_id,
                    &mut next_sequence_no,
                    &executing_task.task_id,
                    &trace,
                )
                .await?;
            }
            let metadata = self.chat_model.capability_metadata();
            let provider = metadata.provider.clone();
            let model = metadata.model.clone();
            self.append_runtime_event(
                &session.session_id,
                &mut next_sequence_no,
                RuntimeEventKind::ModelCallStarted,
                serde_json::to_string(&ModelCallStartedPayload {
                    task_id: executing_task.task_id.0.to_string(),
                    provider: provider.clone(),
                    model: model.clone(),
                    streaming_state: metadata.streaming_state.clone(),
                    streaming_unsupported_reason: metadata.streaming_unsupported_reason.clone(),
                    tool_calls_state: metadata.tool_calls_state.clone(),
                    tool_calls_unsupported_reason: metadata.tool_calls_unsupported_reason.clone(),
                    max_context_units: metadata.max_context_units,
                })?,
            )
            .await?;
            let visible_tool_resolution = self
                .resolve_visible_tools_for_prompt_mode(prompt_mode)
                .await?;
            let tools = visible_tool_resolution.visible_tools;
            if visible_tool_resolution.would_be_visible_without_model_capability_count > 0
                && !self.chat_model.supports_tools()
            {
                let normalized = zen_agent_domain::NormalizedProviderError::unsupported_capability(
                    format!("tool calls unsupported for active model {provider}/{model}"),
                );
                self.append_runtime_event(
                    &session.session_id,
                    &mut next_sequence_no,
                    RuntimeEventKind::ProviderErrorClassified,
                    serde_json::to_string(&ProviderErrorClassifiedPayload {
                        task_id: executing_task.task_id.0.to_string(),
                        provider: provider.clone(),
                        model: model.clone(),
                        category: normalized.category.clone(),
                        message: normalized.message.clone(),
                        operator_note: normalized.operator_note.clone(),
                    })?,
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
                return Err(normalized.into());
            }
            let completion = match self
                .execute_chat_model_request(
                    &session.session_id,
                    &executing_task.task_id.0.to_string(),
                    &mut next_sequence_no,
                    &metadata,
                    ChatCompletionRequest {
                        messages: messages.clone(),
                        tools: tools.clone(),
                    },
                )
                .await
            {
                Ok(completion) => completion,
                Err(error) => {
                    let normalized = normalize_provider_error(&error);
                    self.append_runtime_event(
                        &session.session_id,
                        &mut next_sequence_no,
                        RuntimeEventKind::ProviderErrorClassified,
                        serde_json::to_string(&ProviderErrorClassifiedPayload {
                            task_id: executing_task.task_id.0.to_string(),
                            provider: provider.clone(),
                            model: model.clone(),
                            category: normalized.category.clone(),
                            message: normalized.message.clone(),
                            operator_note: normalized.operator_note.clone(),
                        })?,
                    )
                    .await?;
                    if normalized.category == "prompt_too_long" {
                        let latest_checkpoint = self
                            .context_projection_store
                            .get_latest_compaction_checkpoint(&session.session_id)
                            .await
                            .ok()
                            .flatten();
                        let mut prepared_retry = prepare_reactive_retry_compaction(
                            session.session_id.clone(),
                            &executing_task.task_id.0.to_string(),
                            &normalized.message,
                            latest_checkpoint.as_ref(),
                            &messages,
                        )?;
                        self.apply_optional_llm_compaction_to_reactive_retry(
                            &session,
                            &mut prepared_retry,
                        )
                        .await?;
                        let _ = self
                            .context_projection_store
                            .insert_compaction_checkpoint(prepared_retry.checkpoint.clone())
                            .await;
                        self.observe_hook_lifecycle_best_effort(
                            HookLifecycleEvent::CompactionCheckpoint,
                        )
                        .await;
                        self.append_runtime_event(
                            &session.session_id,
                            &mut next_sequence_no,
                            RuntimeEventKind::ReactiveRetryAttemptRecorded,
                            serde_json::to_string(&prepared_retry.prepared_payload)?,
                        )
                        .await?;
                        self.append_runtime_event(
                            &session.session_id,
                            &mut next_sequence_no,
                            RuntimeEventKind::ModelCallStarted,
                            serde_json::to_string(&ModelCallStartedPayload {
                                task_id: executing_task.task_id.0.to_string(),
                                provider: provider.clone(),
                                model: model.clone(),
                                streaming_state: metadata.streaming_state.clone(),
                                streaming_unsupported_reason: metadata
                                    .streaming_unsupported_reason
                                    .clone(),
                                tool_calls_state: metadata.tool_calls_state.clone(),
                                tool_calls_unsupported_reason: metadata
                                    .tool_calls_unsupported_reason
                                    .clone(),
                                max_context_units: metadata.max_context_units,
                            })?,
                        )
                        .await?;
                        match self
                            .execute_chat_model_request(
                                &session.session_id,
                                &executing_task.task_id.0.to_string(),
                                &mut next_sequence_no,
                                &metadata,
                                ChatCompletionRequest {
                                    messages: prepared_retry.retry_messages.clone(),
                                    tools,
                                },
                            )
                            .await
                        {
                            Ok(completion) => {
                                self.append_runtime_event(
                                    &session.session_id,
                                    &mut next_sequence_no,
                                    RuntimeEventKind::ReactiveRetryAttemptRecorded,
                                    serde_json::to_string(
                                        &prepared_retry.result_payload("succeeded"),
                                    )?,
                                )
                                .await?;
                                completion
                            }
                            Err(retry_error) => {
                                let retry_normalized = normalize_provider_error(&retry_error);
                                self.append_runtime_event(
                                    &session.session_id,
                                    &mut next_sequence_no,
                                    RuntimeEventKind::ProviderErrorClassified,
                                    serde_json::to_string(&ProviderErrorClassifiedPayload {
                                        task_id: executing_task.task_id.0.to_string(),
                                        provider: provider.clone(),
                                        model: model.clone(),
                                        category: retry_normalized.category.clone(),
                                        message: retry_normalized.message.clone(),
                                        operator_note: retry_normalized.operator_note.clone(),
                                    })?,
                                )
                                .await?;
                                self.append_runtime_event(
                                    &session.session_id,
                                    &mut next_sequence_no,
                                    RuntimeEventKind::ReactiveRetryAttemptRecorded,
                                    serde_json::to_string(
                                        &prepared_retry.result_payload("failed"),
                                    )?,
                                )
                                .await?;
                                let _ = self
                                    .transition_task(
                                        executing_task,
                                        TaskLifecycleState::Failed,
                                        "model completion failed",
                                        task_events,
                                    )
                                    .await;
                                return Err(retry_error);
                            }
                        }
                    } else {
                        let _ = self
                            .transition_task(
                                executing_task,
                                TaskLifecycleState::Failed,
                                "model completion failed",
                                task_events,
                            )
                            .await;
                        return Err(error);
                    }
                }
            };

            match completion.outcome {
                ChatCompletionOutcome::FinalAssistantMessage { assistant_message } => {
                    let outcome = self
                        .persist_assistant_turn_and_complete_task(
                            &session.session_id,
                            executing_task,
                            task_events,
                            &mut next_sequence_no,
                            assistant_message.content,
                            "assistant reply persisted",
                            !self.chat_model.supports_streaming(),
                        )
                        .await?;
                    return Ok(SubmitPromptResult {
                        session_id: session.session_id.0.to_string(),
                        lifecycle_state: session.lifecycle_state.as_str().to_owned(),
                        workspace_id: session.workspace_id.clone(),
                        assistant_text: outcome.assistant_text,
                        runtime_event_count: outcome.runtime_event_count,
                        last_event_type: Some(outcome.last_event_type),
                        task_id: outcome.task.task_id.0.to_string(),
                        task_lifecycle_state: outcome.task.lifecycle_state.as_str().to_owned(),
                        approval_request_id: None,
                        approval_request_state: None,
                        background_job_id: None,
                        background_job_state: None,
                    });
                }
                ChatCompletionOutcome::ToolCalls { tool_calls } => {
                    if prompt_mode == PromptExecutionMode::DraftOnlyNoTools {
                        let _ = self
                            .transition_task(
                                executing_task,
                                TaskLifecycleState::Failed,
                                "draft resume does not allow model tool calls",
                                task_events,
                            )
                            .await;
                        return Err(anyhow!("draft resume does not allow model tool calls"));
                    }
                    self.append_runtime_event(
                        &session.session_id,
                        &mut next_sequence_no,
                        RuntimeEventKind::ModelCallCompleted,
                        serde_json::to_string(&ModelCallCompletedPayload {
                            task_id: executing_task.task_id.0.to_string(),
                            outcome: "TOOL_CALLS".to_owned(),
                            output_text_len: 0,
                        })?,
                    )
                    .await?;
                    if tool_calls.is_empty() {
                        let _ = self
                            .transition_task(
                                executing_task,
                                TaskLifecycleState::Failed,
                                "model returned empty tool call list",
                                task_events,
                            )
                            .await;
                        return Err(anyhow!("model returned empty tool call list"));
                    }

                    messages.push(ModelMessage::assistant_tool_calls(tool_calls.clone()));
                    for tool_call in tool_calls {
                        match self
                            .execute_model_requested_tool_call(
                                session.clone(),
                                executing_task.clone(),
                                task_events,
                                tool_call,
                                next_sequence_no,
                            )
                            .await?
                        {
                            RegisteredToolCallAppOutcome::Executed(outcome) => {
                                next_sequence_no = outcome.next_sequence_no;
                                executing_task = outcome.task;
                                messages.push(outcome.tool_result_message);
                            }
                            RegisteredToolCallAppOutcome::WaitingApproval(approval) => {
                                return Ok(SubmitPromptResult {
                                    session_id: session.session_id.0.to_string(),
                                    lifecycle_state: session.lifecycle_state.as_str().to_owned(),
                                    workspace_id: session.workspace_id.clone(),
                                    assistant_text: String::new(),
                                    runtime_event_count: (next_sequence_no + 1) as usize,
                                    last_event_type: Some("ApprovalRequired".to_owned()),
                                    task_id: approval.task_id,
                                    task_lifecycle_state: "WAITING_APPROVAL".to_owned(),
                                    approval_request_id: Some(approval.approval_request_id),
                                    approval_request_state: Some(approval.approval_state),
                                    background_job_id: None,
                                    background_job_state: None,
                                });
                            }
                        }
                    }
                }
            }
        }

        let _ = self
            .transition_task(
                executing_task,
                TaskLifecycleState::Failed,
                "model tool loop exhausted",
                task_events,
            )
            .await;
        Err(anyhow!(
            "model tool loop exhausted after {MAX_MODEL_TOOL_TURNS} iterations"
        ))
    }

    async fn execute_chat_model_request(
        &self,
        session_id: &SessionId,
        task_id: &str,
        next_sequence_no: &mut i64,
        metadata: &ChatModelCapabilityMetadata,
        request: ChatCompletionRequest,
    ) -> Result<ChatCompletionResult> {
        if !self.chat_model.supports_streaming() {
            return self.chat_model.complete(request).await;
        }

        let mut stream = self.chat_model.stream(request).await?;
        let mut assistant_text = String::new();
        let mut text_delta_index = 0_u32;
        let mut thinking_delta_index = 0_u32;
        let mut tool_calls = Vec::<ModelToolCall>::new();
        let mut active_tool_call_id: Option<String> = None;
        let mut active_tool_call_name: Option<String> = None;
        let mut active_tool_call_arguments = String::new();

        while let Some(event) = tokio_stream::StreamExt::next(&mut stream).await {
            match event? {
                ChatModelStreamEvent::MessageStarted => {}
                ChatModelStreamEvent::AssistantTextDelta { delta } => {
                    self.append_runtime_event(
                        session_id,
                        next_sequence_no,
                        RuntimeEventKind::AssistantDelta,
                        serde_json::to_string(&AssistantDeltaPayload {
                            task_id: task_id.to_owned(),
                            delta_text: delta.clone(),
                            delta_index: text_delta_index,
                            is_final_delta: false,
                        })?,
                    )
                    .await?;
                    text_delta_index += 1;
                    assistant_text.push_str(&delta);
                }
                ChatModelStreamEvent::ThinkingDelta { delta } => {
                    self.append_runtime_event(
                        session_id,
                        next_sequence_no,
                        RuntimeEventKind::AssistantThinkingDelta,
                        serde_json::to_string(&AssistantThinkingDeltaPayload {
                            task_id: task_id.to_owned(),
                            delta_text: delta,
                            delta_index: thinking_delta_index,
                        })?,
                    )
                    .await?;
                    thinking_delta_index += 1;
                }
                ChatModelStreamEvent::ToolCallStarted { id, name } => {
                    active_tool_call_id = Some(id);
                    active_tool_call_name = Some(name);
                    active_tool_call_arguments.clear();
                }
                ChatModelStreamEvent::ToolCallArgumentsDelta { id, delta } => {
                    if active_tool_call_id.as_deref() == Some(id.as_str()) {
                        active_tool_call_arguments.push_str(&delta);
                    }
                }
                ChatModelStreamEvent::ToolCallEnded { id } => {
                    if active_tool_call_id.as_deref() == Some(id.as_str()) {
                        let tool_name = active_tool_call_name
                            .take()
                            .ok_or_else(|| anyhow!("streamed tool call ended without tool name"))?;
                        tool_calls.push(ModelToolCall {
                            tool_call_id: id,
                            tool_name,
                            arguments_json: active_tool_call_arguments.clone(),
                        });
                        active_tool_call_id = None;
                        active_tool_call_arguments.clear();
                    }
                }
                ChatModelStreamEvent::ToolCallsReady {
                    tool_calls: ready_tool_calls,
                } => {
                    tool_calls.extend(ready_tool_calls);
                }
                ChatModelStreamEvent::Usage {
                    input_tokens,
                    output_tokens,
                    total_tokens,
                } => {
                    self.record_provider_usage_and_cost(
                        session_id,
                        task_id,
                        next_sequence_no,
                        metadata,
                        input_tokens,
                        output_tokens,
                        total_tokens,
                    )
                    .await?;
                }
                ChatModelStreamEvent::MessageEnded { .. } => {}
            }
        }

        if !tool_calls.is_empty() {
            return Ok(ChatCompletionResult {
                outcome: ChatCompletionOutcome::ToolCalls { tool_calls },
            });
        }

        Ok(ChatCompletionResult {
            outcome: ChatCompletionOutcome::FinalAssistantMessage {
                assistant_message: ModelMessage::assistant(assistant_text),
            },
        })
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
            serde_json::to_string(&ProviderUsageRecordedPayload {
                task_id: task_id.to_owned(),
                provider: metadata.provider.clone(),
                model: metadata.model.clone(),
                input_tokens,
                output_tokens,
                total_tokens,
            })?,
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
            serde_json::to_string(&ProviderCostEstimatedPayload {
                task_id: task_id.to_owned(),
                provider: metadata.provider.clone(),
                model: metadata.model.clone(),
                currency: cost.currency,
                input_microunits: cost.input_microunits,
                output_microunits: cost.output_microunits,
                total_microunits: cost.total_microunits,
                state: cost.state,
                reason: cost.reason,
            })?,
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
                serde_json::to_string(&AssistantDeltaPayload {
                    task_id: task.task_id.0.to_string(),
                    delta_text: assistant_text.clone(),
                    delta_index: 0,
                    is_final_delta: true,
                })?,
            )
            .await?;
        }
        self.append_runtime_event(
            session_id,
            next_sequence_no,
            RuntimeEventKind::ModelCallCompleted,
            serde_json::to_string(&ModelCallCompletedPayload {
                task_id: task.task_id.0.to_string(),
                outcome: "SUCCEEDED".to_owned(),
                output_text_len: assistant_text.len(),
            })?,
        )
        .await?;
        self.append_runtime_event(
            session_id,
            next_sequence_no,
            RuntimeEventKind::AssistantTurnCompleted,
            serde_json::to_string(&AssistantTurnCompletedPayload {
                assistant_text: assistant_text.clone(),
            })?,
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
            serde_json::to_string(&TaskStateChangedPayload {
                task_id: task_id.0.to_string(),
                from_state: from_state.to_owned(),
                to_state: to_state.to_owned(),
                reason: reason.to_owned(),
            })?,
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

    async fn append_non_executed_tool_outcome(
        &self,
        session_id: &SessionId,
        next_sequence_no: &mut i64,
        task_id: &TaskId,
        tool_name: String,
        outcome: ToolRuntimeOutcome,
        contract_kind: ToolRuntimeContractKind,
        error: impl Into<String>,
        message: impl Into<String>,
        reason: impl Into<String>,
    ) -> Result<()> {
        self.append_runtime_event(
            session_id,
            next_sequence_no,
            RuntimeEventKind::ToolCallCompleted,
            serde_json::to_string(&ToolCallCompletedPayload {
                tool_call_id: format!("{}-{}", contract_kind.as_str(), Uuid::new_v4()),
                task_id: task_id.0.to_string(),
                tool_name,
                outcome: outcome.as_str().to_owned(),
                output_json: tool_runtime_contract_output_json(
                    contract_kind,
                    error,
                    message,
                    reason,
                    true,
                ),
            })?,
        )
        .await?;
        self.observe_hook_lifecycle_best_effort(HookLifecycleEvent::PostToolUse)
            .await;
        Ok(())
    }

    async fn execute_model_requested_tool_call(
        &self,
        session: SessionRecord,
        executing_task: TaskRecord,
        task_events: &mut Vec<TaskEventRecord>,
        tool_call: ModelToolCall,
        sequence_start: i64,
    ) -> Result<RegisteredToolCallAppOutcome> {
        if tool_call.tool_name.trim().is_empty() {
            let _ = self
                .persist_invalid_model_tool_call(
                    session,
                    executing_task,
                    task_events,
                    tool_call,
                    sequence_start,
                    "model requested invalid tool call: missing tool name",
                )
                .await?;
            return Err(anyhow!(
                "model requested invalid tool call: missing tool name"
            ));
        }

        self.execute_registered_tool_request(
            session,
            executing_task,
            task_events,
            ParsedToolPrompt {
                requested_tool_name: tool_call.tool_name,
                input_json: tool_call.arguments_json,
                provider_tool_call_id: Some(tool_call.tool_call_id),
            },
            sequence_start,
            "model_turn_loop",
        )
        .await
    }

    async fn persist_invalid_model_tool_call(
        &self,
        session: SessionRecord,
        executing_task: TaskRecord,
        task_events: &mut Vec<TaskEventRecord>,
        tool_call: ModelToolCall,
        sequence_start: i64,
        error_message: &str,
    ) -> Result<()> {
        let now = OffsetDateTime::now_utc();
        let mut stored_tool_call = self
            .tool_call_store
            .create_tool_call(ToolCallRecord {
                tool_call_id: ToolCallId(Uuid::new_v4()),
                task_id: executing_task.task_id.clone(),
                session_id: session.session_id.clone(),
                tool_name: tool_call.tool_name,
                input_json: tool_call.arguments_json,
                lifecycle_state: ToolCallLifecycleState::Requested,
                output_json: None,
                created_at: now,
                updated_at: now,
            })
            .await?;
        let waiting_task = self
            .transition_task(
                executing_task,
                TaskLifecycleState::WaitingTool,
                "tool requested",
                task_events,
            )
            .await?;
        self.runtime_event_store
            .append_event(RuntimeEventRecord {
                event_id: RuntimeEventId(Uuid::new_v4()),
                session_id: session.session_id.clone(),
                sequence_no: sequence_start,
                event_kind: RuntimeEventKind::ToolCallRequested,
                payload_json: serde_json::to_string(&ToolCallRequestedPayload {
                    tool_call_id: stored_tool_call.tool_call_id.0.to_string(),
                    task_id: waiting_task.task_id.0.to_string(),
                    tool_name: stored_tool_call.tool_name.clone(),
                })?,
                recorded_at: now,
            })
            .await?;

        stored_tool_call.lifecycle_state = ToolCallLifecycleState::Failed;
        stored_tool_call.output_json = Some(json!({ "error": error_message }).to_string());
        stored_tool_call.updated_at = OffsetDateTime::now_utc();
        let stored_tool_call = self
            .tool_call_store
            .update_tool_call(stored_tool_call)
            .await?;
        self.runtime_event_store
            .append_event(RuntimeEventRecord {
                event_id: RuntimeEventId(Uuid::new_v4()),
                session_id: session.session_id.clone(),
                sequence_no: sequence_start + 1,
                event_kind: RuntimeEventKind::ToolCallCompleted,
                payload_json: serde_json::to_string(&ToolCallCompletedPayload {
                    tool_call_id: stored_tool_call.tool_call_id.0.to_string(),
                    task_id: waiting_task.task_id.0.to_string(),
                    tool_name: stored_tool_call.tool_name.clone(),
                    outcome: stored_tool_call.lifecycle_state.as_str().to_owned(),
                    output_json: stored_tool_call.output_json.clone().unwrap_or_default(),
                })?,
                recorded_at: stored_tool_call.updated_at,
            })
            .await?;
        let _ = self
            .transition_task(
                waiting_task,
                TaskLifecycleState::Failed,
                "invalid model tool call",
                task_events,
            )
            .await?;
        Ok(())
    }

    pub async fn remember_workspace_memory(
        &self,
        workspace_id: String,
        title: String,
        content: String,
    ) -> Result<MemorySnapshot> {
        let now = OffsetDateTime::now_utc();
        let record = MemoryRecord::new_workspace(workspace_id, title, content, now);
        let admission = admit_memory_record_write(record);
        let stored = self.memory_store.create_memory(admission.record).await?;
        Ok(build_memory_snapshot(stored))
    }

    pub async fn remember_session_memory(
        &self,
        session_id: String,
        source_task_id: Option<String>,
        title: String,
        content: String,
    ) -> Result<MemorySnapshot> {
        let session_id = SessionId(Uuid::parse_str(&session_id)?);
        let Some(session) = self.session_store.get_session(&session_id).await? else {
            return Err(anyhow!("session not found"));
        };
        let source_task_id = source_task_id
            .as_deref()
            .map(Uuid::parse_str)
            .transpose()?
            .map(TaskId);
        let now = OffsetDateTime::now_utc();
        let record = MemoryRecord::new_session(
            session.workspace_id.clone(),
            session.session_id,
            source_task_id,
            title,
            content,
            now,
        );
        let admission = admit_memory_record_write(record);
        let stored = self.memory_store.create_memory(admission.record).await?;
        Ok(build_memory_snapshot(stored))
    }

    pub async fn list_memory_evidence_for_session(
        &self,
        session_id: String,
        limit: usize,
    ) -> Result<Vec<MemoryEvidenceSnapshot>> {
        let session_id = SessionId(Uuid::parse_str(&session_id)?);
        let Some(session) = self.session_store.get_session(&session_id).await? else {
            return Err(anyhow!("session not found"));
        };
        let chunks = self
            .memory_store
            .list_memory_evidence(MemoryEvidenceQuery {
                workspace_id: session.workspace_id,
                scope: MemoryEvidenceRetrievalScope::Session,
                goal_id: None,
                session_id: Some(session_id),
                include_lifecycle_states: None,
                include_review_states: None,
                limit: limit as u32,
            })
            .await?;
        Ok(chunks
            .into_iter()
            .map(build_memory_evidence_snapshot)
            .collect())
    }

    pub async fn list_memory_evidence_for_goal(
        &self,
        goal_id: String,
        limit: usize,
    ) -> Result<Vec<MemoryEvidenceSnapshot>> {
        let goal_id_value = StewardshipGoalId(Uuid::parse_str(&goal_id)?);
        let Some(goal) = self.stewardship_store.get_goal(&goal_id_value).await? else {
            return Err(anyhow!("stewardship goal not found"));
        };
        let chunks = self
            .memory_store
            .list_memory_evidence(MemoryEvidenceQuery {
                workspace_id: goal.workspace_id,
                scope: MemoryEvidenceRetrievalScope::Goal,
                goal_id: Some(goal_id),
                session_id: None,
                include_lifecycle_states: None,
                include_review_states: None,
                limit: limit as u32,
            })
            .await?;
        Ok(chunks
            .into_iter()
            .map(build_memory_evidence_snapshot)
            .collect())
    }

    pub async fn list_memory_evidence_for_workspace(
        &self,
        workspace_id: String,
        limit: usize,
    ) -> Result<Vec<MemoryEvidenceSnapshot>> {
        let chunks = self
            .memory_store
            .list_memory_evidence(MemoryEvidenceQuery {
                workspace_id,
                scope: MemoryEvidenceRetrievalScope::Workspace,
                goal_id: None,
                session_id: None,
                include_lifecycle_states: None,
                include_review_states: None,
                limit: limit as u32,
            })
            .await?;
        Ok(chunks
            .into_iter()
            .map(build_memory_evidence_snapshot)
            .collect())
    }

    pub async fn ingest_memory_evidence_for_test(
        &self,
        session_id: String,
        goal_id: Option<String>,
        source_text: String,
    ) -> Result<MemoryEvidenceSnapshot> {
        let session_id = SessionId(Uuid::parse_str(&session_id)?);
        let Some(session) = self.session_store.get_session(&session_id).await? else {
            return Err(anyhow!("session not found"));
        };
        let receipt = self
            .ingest_memory_evidence_from_source(
                &session.workspace_id,
                &source_text,
                MemoryEvidenceSourceKind::Manual,
                format!("manual:test:{}", Uuid::new_v4()),
                Some(session_id),
                None,
                goal_id,
                None,
                None,
                None,
                80,
            )
            .await?;
        let Some(chunk_id) = receipt.chunk_ids.first() else {
            return Err(anyhow!("memory evidence ingest produced no chunks"));
        };
        let Some(chunk) = self
            .memory_store
            .get_memory_evidence_chunk(chunk_id)
            .await?
        else {
            return Err(anyhow!("memory evidence chunk not found after ingest"));
        };
        Ok(build_memory_evidence_snapshot(chunk))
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

    async fn retrieve_memory_evidence_for_prompt(
        &self,
        session: &SessionRecord,
        limit: usize,
    ) -> Result<Vec<MemoryEvidenceChunk>> {
        let mut chunks = Vec::new();
        let active_goal = self.active_goal_for_session(&session.session_id).await?;
        if let Some(goal) = active_goal {
            self.append_memory_evidence_query_results(
                &mut chunks,
                MemoryEvidenceQuery {
                    workspace_id: session.workspace_id.clone(),
                    scope: MemoryEvidenceRetrievalScope::Goal,
                    goal_id: Some(goal.goal_id.0.to_string()),
                    session_id: None,
                    include_lifecycle_states: None,
                    include_review_states: None,
                    limit: limit as u32,
                },
                limit,
            )
            .await?;
            if chunks.len() < limit {
                let remaining = limit - chunks.len();
                self.append_memory_evidence_query_results(
                    &mut chunks,
                    MemoryEvidenceQuery {
                        workspace_id: session.workspace_id.clone(),
                        scope: MemoryEvidenceRetrievalScope::Session,
                        goal_id: None,
                        session_id: Some(session.session_id.clone()),
                        include_lifecycle_states: None,
                        include_review_states: None,
                        limit: remaining as u32,
                    },
                    limit,
                )
                .await?;
            }
            if chunks.len() < limit {
                let remaining = limit - chunks.len();
                self.append_memory_evidence_query_results(
                    &mut chunks,
                    MemoryEvidenceQuery {
                        workspace_id: session.workspace_id.clone(),
                        scope: MemoryEvidenceRetrievalScope::Workspace,
                        goal_id: None,
                        session_id: None,
                        include_lifecycle_states: None,
                        include_review_states: None,
                        limit: remaining as u32,
                    },
                    limit,
                )
                .await?;
            }
        } else {
            self.append_memory_evidence_query_results(
                &mut chunks,
                MemoryEvidenceQuery {
                    workspace_id: session.workspace_id.clone(),
                    scope: MemoryEvidenceRetrievalScope::Session,
                    goal_id: None,
                    session_id: Some(session.session_id.clone()),
                    include_lifecycle_states: None,
                    include_review_states: None,
                    limit: limit as u32,
                },
                limit,
            )
            .await?;
        }
        Ok(chunks)
    }

    async fn append_memory_evidence_query_results(
        &self,
        chunks: &mut Vec<MemoryEvidenceChunk>,
        query: MemoryEvidenceQuery,
        limit: usize,
    ) -> Result<()> {
        for chunk in self.memory_store.list_memory_evidence(query).await? {
            if chunks
                .iter()
                .any(|existing| existing.chunk_id == chunk.chunk_id)
            {
                continue;
            }
            chunks.push(chunk);
            if chunks.len() >= limit {
                break;
            }
        }
        Ok(())
    }

    async fn collect_memory_evidence_diagnostics(
        &self,
        workspace_id: String,
        scope: MemoryEvidenceRetrievalScope,
        goal_id: Option<String>,
        session_id: Option<SessionId>,
    ) -> Result<MemoryEvidenceDiagnosticsProjection> {
        let chunks = self
            .memory_store
            .list_memory_evidence(MemoryEvidenceQuery {
                workspace_id,
                scope,
                goal_id,
                session_id,
                include_lifecycle_states: None,
                include_review_states: None,
                limit: u32::MAX,
            })
            .await?;
        let latest = chunks.first();
        let pending_review_count = chunks
            .iter()
            .filter(|chunk| {
                chunk.review_state == zen_agent_domain::MemoryEvidenceReviewState::PendingReview
            })
            .count() as u32;
        let degraded_reason = latest.and_then(|chunk| {
            if chunk.lifecycle_state != zen_agent_domain::MemoryEvidenceLifecycleState::Admitted {
                return Some(format!(
                    "latest_chunk_not_admitted lifecycle={}",
                    chunk.lifecycle_state.as_str()
                ));
            }
            if chunk.review_state != zen_agent_domain::MemoryEvidenceReviewState::Accepted {
                return Some(format!(
                    "latest_chunk_requires_review review_state={}",
                    chunk.review_state.as_str()
                ));
            }
            None
        });

        Ok(MemoryEvidenceDiagnosticsProjection {
            chunk_count: chunks.len() as u32,
            pending_review_count,
            latest_chunk_id: latest.map(|chunk| chunk.chunk_id.0.clone()),
            latest_source_kind: latest
                .map(|chunk| chunk.provenance.source_kind.as_str().to_owned()),
            latest_lifecycle_state: latest.map(|chunk| chunk.lifecycle_state.as_str().to_owned()),
            degraded_reason,
        })
    }

    pub async fn attempt_session_memory_write_for_test(
        &self,
        session_id: String,
        task_id: String,
        title: String,
        content: String,
    ) -> Result<()> {
        let session_id = SessionId(Uuid::parse_str(&session_id)?);
        let task_id = TaskId(Uuid::parse_str(&task_id)?);
        let Some(session) = self.session_store.get_session(&session_id).await? else {
            return Err(anyhow!("session not found"));
        };
        let record = MemoryRecord::new_session(
            session.workspace_id.clone(),
            session.session_id.clone(),
            Some(task_id.clone()),
            title,
            content,
            OffsetDateTime::now_utc(),
        );
        let (write_state, write_note, write_error) =
            match self.memory_store.create_memory(record).await {
                Ok(_) => (MemoryRuntimeState::Ok, "written".to_owned(), None),
                Err(error) => (
                    MemoryRuntimeState::Degraded,
                    "write_failed_non_terminal".to_owned(),
                    Some(classify_memory_error_category(&error.to_string())),
                ),
            };
        let events = self
            .runtime_event_store
            .list_session_events(&session_id)
            .await?;
        let latest_context = latest_context_payload(&events);
        let mut next_sequence_no = events.len() as i64 + 1;
        let mut note = format!(
            "memory_write={} memory_write_note={}",
            write_state.as_note_str(),
            write_note
        );
        if let Some(error_category) = write_error {
            note.push_str(" memory_write_error=");
            note.push_str(error_category.as_str());
        }
        self.append_runtime_event(
            &session_id,
            &mut next_sequence_no,
            RuntimeEventKind::ContextSignalEmitted,
            serde_json::to_string(&ContextSignalEmittedPayload {
                task_id: task_id.0.to_string(),
                pressure_state: latest_context
                    .as_ref()
                    .map(|payload| payload.pressure_state.clone())
                    .unwrap_or_else(|| "OK".to_owned()),
                used_context_units: latest_context
                    .as_ref()
                    .map(|payload| payload.used_context_units)
                    .unwrap_or(0),
                max_context_units: latest_context
                    .as_ref()
                    .map(|payload| payload.max_context_units)
                    .unwrap_or(8_000),
                note,
                pressure_source: latest_context
                    .as_ref()
                    .map(|payload| payload.pressure_source.clone())
                    .unwrap_or_else(|| "heuristic".to_owned()),
                calibration_source: latest_context
                    .as_ref()
                    .map(|payload| payload.calibration_source.clone())
                    .unwrap_or_else(|| "none".to_owned()),
                degraded_reason: latest_context
                    .as_ref()
                    .and_then(|payload| payload.degraded_reason.clone()),
                memory_recall_summary: latest_context
                    .as_ref()
                    .and_then(|payload| payload.memory_recall_summary.clone()),
                memory_recall_citations: latest_context
                    .as_ref()
                    .map(|payload| payload.memory_recall_citations.clone())
                    .unwrap_or_default(),
            })?,
        )
        .await?;
        Ok(())
    }

    pub async fn interrupt_session(&self, session_id: String) -> Result<InterruptSessionResult> {
        let session_id = SessionId(Uuid::parse_str(&session_id)?);
        let Some(mut session) = self.session_store.get_session(&session_id).await? else {
            return Err(anyhow!("session not found"));
        };
        let mut events = self
            .runtime_event_store
            .list_session_events(&session_id)
            .await?;

        if session.lifecycle_state == SessionLifecycleState::Interrupted {
            return Ok(build_interrupt_snapshot(&session, &events));
        }

        session.lifecycle_state = SessionLifecycleState::Interrupted;
        session.updated_at = OffsetDateTime::now_utc();
        let session = self.session_store.update_session(session).await?;
        let event = self
            .runtime_event_store
            .append_event(RuntimeEventRecord {
                event_id: RuntimeEventId(Uuid::new_v4()),
                session_id: session.session_id.clone(),
                sequence_no: events.len() as i64 + 1,
                event_kind: RuntimeEventKind::SessionInterrupted,
                payload_json: serde_json::to_string(&SessionInterruptedPayload {
                    reason: "operator request".to_owned(),
                })?,
                recorded_at: OffsetDateTime::now_utc(),
            })
            .await?;
        events.push(event);

        Ok(build_interrupt_snapshot(&session, &events))
    }

    pub async fn resume_session(&self, session_id: String) -> Result<ResumeSessionResult> {
        let session_id = SessionId(Uuid::parse_str(&session_id)?);
        let Some(mut session) = self.session_store.get_session(&session_id).await? else {
            return Err(anyhow!("session not found"));
        };
        let mut events = self
            .runtime_event_store
            .list_session_events(&session_id)
            .await?;

        if session.lifecycle_state == SessionLifecycleState::Idle {
            return Ok(build_interrupt_snapshot(&session, &events));
        }

        session.lifecycle_state = SessionLifecycleState::Idle;
        session.updated_at = OffsetDateTime::now_utc();
        let session = self.session_store.update_session(session).await?;
        let event = self
            .runtime_event_store
            .append_event(RuntimeEventRecord {
                event_id: RuntimeEventId(Uuid::new_v4()),
                session_id: session.session_id.clone(),
                sequence_no: events.len() as i64 + 1,
                event_kind: RuntimeEventKind::SessionResumed,
                payload_json: serde_json::to_string(&SessionResumedPayload {
                    resumed_from: SessionLifecycleState::Interrupted.as_str().to_owned(),
                })?,
                recorded_at: OffsetDateTime::now_utc(),
            })
            .await?;
        events.push(event);

        Ok(build_interrupt_snapshot(&session, &events))
    }

    pub async fn get_session_transcript(
        &self,
        session_id: String,
    ) -> Result<SessionTranscriptSnapshot> {
        let session_id = SessionId(Uuid::parse_str(&session_id)?);
        let Some(session) = self.session_store.get_session(&session_id).await? else {
            return Err(anyhow!("session not found"));
        };
        let events = self
            .runtime_event_store
            .list_session_events(&session_id)
            .await?;
        let items = project_transcript(&events)?
            .into_iter()
            .map(|item| {
                Ok(SessionTranscriptItemSnapshot {
                    sequence_no: item.sequence_no,
                    role: item.role.as_str().to_owned(),
                    text: item.text,
                    source_event_type: item.source_event_type,
                    recorded_at: item
                        .recorded_at
                        .format(&time::format_description::well_known::Rfc3339)?,
                })
            })
            .collect::<Result<Vec<_>>>()?;

        Ok(SessionTranscriptSnapshot {
            session_id: session.session_id.0.to_string(),
            items,
            runtime_event_count: events.len(),
            last_event_type: events
                .last()
                .map(|event| event.event_kind.as_str().to_owned()),
        })
    }

    pub async fn list_runtime_events_after(
        &self,
        session_id: String,
        after_sequence_no: i64,
    ) -> Result<Vec<RuntimeEventDeltaSnapshot>> {
        self.list_runtime_events_after_bounded(session_id, after_sequence_no, usize::MAX)
            .await
    }

    pub async fn list_runtime_events_after_bounded(
        &self,
        session_id: String,
        after_sequence_no: i64,
        limit: usize,
    ) -> Result<Vec<RuntimeEventDeltaSnapshot>> {
        let session_id = SessionId(Uuid::parse_str(&session_id)?);
        let session = self.session_store.get_session(&session_id).await?;
        if session.is_none() {
            return Err(anyhow!("session not found"));
        }

        let bounded_limit = limit.clamp(1, 512);

        let events = self
            .runtime_event_store
            .list_session_events_after_bounded(&session_id, after_sequence_no, bounded_limit)
            .await?;

        events
            .into_iter()
            .map(|event| {
                Ok(RuntimeEventDeltaSnapshot {
                    sequence_no: event.sequence_no,
                    event_kind: event.event_kind.as_str().to_owned(),
                    payload_json: event.payload_json,
                    recorded_at: event
                        .recorded_at
                        .format(&time::format_description::well_known::Rfc3339)?,
                })
            })
            .collect()
    }

    pub async fn get_session_budget_usage(
        &self,
        session_id: String,
    ) -> Result<BudgetUsageAppSnapshot> {
        let session_id_value = SessionId(Uuid::parse_str(&session_id)?);
        let Some(_session) = self.session_store.get_session(&session_id_value).await? else {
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
        let session = self
            .get_session(session_id.clone())
            .await?
            .ok_or_else(|| anyhow!("session not found"))?;
        let session_id_value = SessionId(Uuid::parse_str(&session_id)?);
        let session_record = self
            .session_store
            .get_session(&session_id_value)
            .await?
            .ok_or_else(|| anyhow!("session not found"))?;
        let latest_task = match session.latest_task_id.clone() {
            Some(task_id) => self.get_task(task_id).await?,
            None => None,
        };
        let latest_approval = match session.latest_approval_request_id.clone() {
            Some(approval_id) => self.get_approval_request(approval_id).await?,
            None => None,
        };
        let latest_background_job = match session.latest_background_job_id.clone() {
            Some(background_job_id) => self.get_background_job(background_job_id).await?,
            None => None,
        };
        let budget_usage = self.get_session_budget_usage(session_id.clone()).await?;
        let all_runtime_events = self
            .runtime_event_store
            .list_session_events(&session_id_value)
            .await?;
        let runtime_events = self
            .list_runtime_events_after_bounded(session_id, after_sequence_no, limit)
            .await?;
        let latest_runtime_sequence_no = all_runtime_events
            .last()
            .map(|event| event.sequence_no)
            .unwrap_or(0);
        let latest_streaming_event_type = all_runtime_events
            .last()
            .map(|event| event.event_kind.as_str().to_owned());
        let latest_thinking_delta_count = thinking_delta_count(&all_runtime_events);
        let latest_thinking_event_summary = thinking_event_summary(&all_runtime_events);
        let latest_provider_usage_summary = provider_usage_summary(&all_runtime_events);
        let latest_provider_cost_summary = provider_cost_summary(&all_runtime_events);
        let latest_context = latest_context_payload(&all_runtime_events);
        let latest_model_metadata = latest_model_call_started_payload(&all_runtime_events);
        let latest_provider_error = latest_provider_error_payload(&all_runtime_events);
        let latest_tool_outcome = latest_tool_outcome_projection(&all_runtime_events);
        let latest_policy_tool_metadata =
            latest_policy_tool_metadata_projection(&all_runtime_events);
        let latest_sandbox_tool_metadata =
            latest_sandbox_tool_metadata_projection(&all_runtime_events);
        let latest_budget_tool_metadata =
            latest_budget_tool_metadata_projection(&all_runtime_events);
        let tool_compaction_diagnostics = self
            .collect_tool_compaction_diagnostics_from_events(&all_runtime_events)
            .await
            .unwrap_or_else(|error| ToolCompactionDiagnostics {
                degraded_reason: Some(format!("tool_compaction_diagnostics_failed: {error}")),
                ..ToolCompactionDiagnostics::default()
            });
        let memory_evidence_diagnostics = self
            .collect_memory_evidence_diagnostics(
                session.workspace_id.clone(),
                MemoryEvidenceRetrievalScope::Session,
                None,
                Some(session_id_value.clone()),
            )
            .await?;
        let prompt_memory_evidence = self
            .retrieve_memory_evidence_for_prompt(&session_record, 8)
            .await?;
        let memory_evidence_prompt_summary_count = prompt_memory_evidence
            .iter()
            .filter(|chunk| chunk.is_prompt_eligible())
            .take(8)
            .count() as u32;
        let memory_evidence_source_ordering = if self
            .active_goal_for_session(&session_id_value)
            .await?
            .is_some()
        {
            "GOAL -> SESSION -> WORKSPACE".to_owned()
        } else {
            "SESSION".to_owned()
        };
        let latest_projection = self
            .context_projection_store
            .get_latest_session_projection(&session_id_value)
            .await?;
        let latest_checkpoint_diagnostics = build_latest_compaction_checkpoint_diagnostics(
            &self.context_projection_store,
            &session_id_value,
            Some(latest_runtime_sequence_no),
        )
        .await?;
        let latest_retry_attempt = latest_reactive_retry_attempt_payload(&all_runtime_events);
        let llm_compaction_diagnostics = build_llm_compaction_diagnostics(
            &self.context_projection_store,
            &session_id_value,
            &self.llm_compaction.policy,
        )
        .await?;
        let memory_recall_state = latest_context
            .as_ref()
            .and_then(|payload| parse_note_token(&payload.note, "memory_recall="))
            .map(|value| value.to_ascii_uppercase());
        let memory_recall_count = latest_context
            .as_ref()
            .and_then(|payload| {
                parse_note_token(&payload.note, "memory_recall_count=")
                    .or_else(|| parse_note_token(&payload.note, "memory="))
            })
            .and_then(|value| value.parse::<u32>().ok());
        let latest_memory_recall_summary = latest_context
            .as_ref()
            .and_then(|payload| {
                payload.memory_recall_summary.clone().or_else(|| {
                    parse_note_token(&payload.note, "memory_recall_summary=").map(str::to_owned)
                })
            })
            .map(|summary| sanitize_diagnostic_note(&summary));
        let memory_recall_citations = latest_context
            .as_ref()
            .map(|payload| sanitize_memory_recall_citations(&payload.memory_recall_citations))
            .unwrap_or_default();
        let profile_context_state = latest_context
            .as_ref()
            .and_then(|payload| parse_note_token(&payload.note, "profile_context="))
            .map(|value| value.to_ascii_uppercase());
        let profile_context_count = latest_context
            .as_ref()
            .and_then(|payload| parse_note_token(&payload.note, "profile_facts="))
            .and_then(|value| value.parse::<u32>().ok());
        let active_skill_versions = self
            .skill_registry_store
            .list_active_skill_versions()
            .await
            .unwrap_or_default();
        let active_skill_filesystem_diagnostics = collect_active_skill_filesystem_diagnostics(
            &active_skill_versions,
            &self.skill_registry_store,
            &self.extension_catalog,
        )
        .await
        .unwrap_or_default();
        let latest_active_skill_version_ids = all_runtime_events
            .iter()
            .rev()
            .filter(|event| event.event_kind == RuntimeEventKind::SkillContextAttached)
            .filter_map(|event| {
                serde_json::from_str::<SkillContextAttachedPayload>(&event.payload_json).ok()
            })
            .filter(|payload| payload.source.as_deref() == Some("lifecycle"))
            .filter_map(|payload| payload.skill_version_id)
            .fold(Vec::<String>::new(), |mut acc, version_id| {
                if !acc.iter().any(|existing| existing == &version_id) {
                    acc.push(version_id);
                }
                acc
            });
        let has_recent_skill_attachment = all_runtime_events
            .iter()
            .rev()
            .any(|event| event.event_kind == RuntimeEventKind::SkillContextAttached);
        let has_recent_skill_skip = all_runtime_events
            .iter()
            .rev()
            .any(|event| event.event_kind == RuntimeEventKind::SkillContextSkipped);
        let skill_context_state = has_recent_skill_attachment
            .then(|| "OK".to_owned())
            .or_else(|| has_recent_skill_skip.then(|| "SKIPPED".to_owned()))
            .or_else(|| {
                (!active_skill_versions.is_empty())
                    .then(|| "ACTIVE_WITHOUT_RECENT_ATTACH".to_owned())
            });
        let memory_write_state = all_runtime_events
            .iter()
            .rev()
            .filter(|event| event.event_kind == RuntimeEventKind::ContextSignalEmitted)
            .filter_map(|event| {
                serde_json::from_str::<ContextSignalEmittedPayload>(&event.payload_json).ok()
            })
            .find_map(|payload| {
                parse_note_token(&payload.note, "memory_write=")
                    .map(|value| value.to_ascii_uppercase())
            });
        let recovery_projection_state = latest_context
            .as_ref()
            .and_then(|payload| parse_projection_state(&payload.note));
        let latest_replay_rebuild_source =
            build_latest_replay_rebuild_source(recovery_projection_state.as_deref());
        let latest_recovery_path = build_latest_recovery_path(
            recovery_projection_state.as_deref(),
            memory_recall_state.as_deref(),
            memory_write_state.as_deref(),
        );
        let latest_failure_chain = build_latest_failure_chain(
            latest_provider_error.as_ref(),
            latest_tool_outcome.as_ref(),
        );
        let latest_stuck_reason = build_latest_stuck_reason(
            latest_approval.as_ref(),
            latest_task.as_ref(),
            latest_background_job.as_ref(),
        );
        let latest_experience = match self
            .experience_record_store
            .list_experience_records_for_session(&session_id_value, 1)
            .await
        {
            Ok(mut records) => records.pop(),
            Err(_) => None,
        };
        let latest_skill_candidate = match self
            .skill_candidate_store
            .list_skill_candidates(None, 1)
            .await
        {
            Ok(mut candidates) => candidates.pop(),
            Err(_) => None,
        };
        let learning_intents = self
            .experience_record_store
            .list_learning_intents(&session.workspace_id, None, 100)
            .await
            .unwrap_or_default();
        let latest_learning_intent = learning_intents.last();
        let pending_learning_intent_count = learning_intents
            .iter()
            .filter(|intent| intent.review_state == LearningIntentReviewState::PendingReview)
            .count() as u32;
        let latest_channel_thread = self
            .gateway_binding_store
            .list_thread_bindings(None)
            .await
            .unwrap_or_default()
            .into_iter()
            .find(|binding| binding.session_id == session_id_value);
        let latest_channel = match latest_channel_thread.as_ref() {
            Some(binding) => self
                .gateway_binding_store
                .get_channel(&binding.channel_id)
                .await
                .ok()
                .flatten(),
            None => None,
        };
        let latest_channel_delivery_state = self
            .gateway_binding_store
            .list_delivery_attempts(1)
            .await
            .ok()
            .and_then(|mut attempts| attempts.pop())
            .map(|attempt| attempt.state.as_str().to_owned());
        let latest_channel_prompt_evidence =
            latest_channel_prompt_evidence(&all_runtime_events, None);
        let latest_mcp_tool_invoke = latest_tool_outcome.as_ref().and_then(|tool| {
            build_mcp_tool_invoke_outcome_from_tool_output(&tool.tool_name, &tool.output_json)
        });
        let tool_diagnostics = self
            .inspect_tool_diagnostics_with_mcp_evidence(McpRuntimeDiagnosticsInput {
                latest_tool_invoke: latest_mcp_tool_invoke,
                ..McpRuntimeDiagnosticsInput::default()
            })
            .await
            .ok();
        let local_ecosystem = tool_diagnostics.as_ref().map(|tool_diagnostics| {
            build_local_ecosystem_snapshot(LocalEcosystemBuildInput {
                sources: tool_diagnostics
                    .executable_sources
                    .iter()
                    .map(|source| EcosystemSourceProjectionInput {
                        source_id: source.source_id.clone(),
                        display_name: source.display_name.clone(),
                        source_kind: source.source_kind.clone(),
                        state: source
                            .lifecycle_state
                            .clone()
                            .unwrap_or_else(|| source.state.clone()),
                        reason_code: source
                            .latest_lifecycle_reason_code
                            .clone()
                            .unwrap_or_else(|| source.reason_code.clone()),
                        trust_state: source.trust_policy_ref.clone(),
                        credential_refs: source.required_env_names.clone(),
                        lifecycle_state: source.lifecycle_state.clone(),
                        recoverable: source.recoverable,
                        rollback_posture: Some(source.rollback_posture.clone()),
                        latest_evidence: source.latest_lifecycle_reason_code.clone(),
                        next_action: source.next_action.clone(),
                    })
                    .collect(),
                tools: tool_diagnostics
                    .tools
                    .iter()
                    .map(|tool| EcosystemToolProjectionInput {
                        tool_name: tool.name.clone(),
                        source_id: tool.source.clone(),
                        model_visible: tool.model_visible,
                        reason_code: tool.visibility_reason_code.clone(),
                        requires_approval: tool.requires_approval_hint,
                        required_sandbox_capabilities: tool.required_sandbox_capabilities.clone(),
                    })
                    .collect(),
            })
        });

        Ok(SessionDiagnosticsSnapshot {
            session,
            latest_task,
            latest_approval,
            latest_background_job,
            tool_diagnostics,
            local_ecosystem,
            budget_usage,
            runtime_events,
            latest_runtime_sequence_no,
            latest_streaming_event_type,
            latest_thinking_delta_count: Some(latest_thinking_delta_count),
            latest_thinking_event_summary,
            latest_provider_usage_summary,
            latest_provider_cost_summary,
            latest_context_pressure_state: latest_context
                .as_ref()
                .map(|payload| payload.pressure_state.clone()),
            latest_context_used_units: latest_context
                .as_ref()
                .map(|payload| payload.used_context_units),
            latest_context_max_units: latest_context
                .as_ref()
                .map(|payload| payload.max_context_units),
            latest_context_pressure_source: latest_context
                .as_ref()
                .and_then(|payload| non_empty_string(payload.pressure_source.clone())),
            latest_context_calibration_source: latest_context
                .as_ref()
                .and_then(|payload| non_empty_string(payload.calibration_source.clone())),
            latest_context_degraded_reason: latest_context
                .as_ref()
                .and_then(|payload| payload.degraded_reason.clone()),
            memory_recall_state,
            memory_recall_count,
            latest_memory_recall_summary,
            memory_recall_citations,
            profile_context_state,
            profile_context_count,
            active_skill_version_count: Some(active_skill_versions.len() as u32),
            latest_active_skill_version_ids,
            latest_active_skill_content_hash: active_skill_filesystem_diagnostics.content_hash,
            latest_active_skill_filesystem_provenance_kind: active_skill_filesystem_diagnostics
                .filesystem_provenance_kind,
            latest_active_skill_filesystem_package_name: active_skill_filesystem_diagnostics
                .filesystem_package_name,
            latest_active_skill_filesystem_package_path: client_safe_relative_path(
                active_skill_filesystem_diagnostics.filesystem_package_path,
            ),
            latest_exported_skill_package_path: client_safe_relative_path(
                active_skill_filesystem_diagnostics.exported_package_path,
            ),
            skill_context_state,
            memory_write_state,
            recovery_projection_state,
            latest_compression_summary: latest_projection.map(|projection| {
                format!(
                    "{} through={}",
                    projection.compression_reason, projection.through_sequence_no
                )
            }),
            latest_checkpoint_id: latest_checkpoint_diagnostics.checkpoint_id,
            latest_checkpoint_layer: latest_checkpoint_diagnostics.layer,
            latest_checkpoint_trigger_reason: latest_checkpoint_diagnostics.trigger_reason,
            latest_checkpoint_source_sequence_start: latest_checkpoint_diagnostics
                .source_sequence_start,
            latest_checkpoint_source_sequence_end: latest_checkpoint_diagnostics
                .source_sequence_end,
            latest_checkpoint_gap: latest_checkpoint_diagnostics.checkpoint_gap,
            microcompact_available: Some(latest_checkpoint_diagnostics.microcompact_available),
            reactive_retry_available: Some(latest_retry_attempt.is_some()),
            latest_retry_attempt_id: latest_retry_attempt
                .as_ref()
                .map(|payload| payload.retry_attempt_id.clone()),
            latest_retry_state: latest_retry_attempt
                .as_ref()
                .map(|payload| payload.result_state.clone()),
            latest_retry_trigger_error: latest_retry_attempt
                .as_ref()
                .map(|payload| payload.trigger_error.clone()),
            latest_retry_input_units_before: latest_retry_attempt
                .as_ref()
                .map(|payload| payload.input_units_before),
            latest_retry_input_units_after: latest_retry_attempt
                .as_ref()
                .map(|payload| payload.input_units_after),
            llm_compaction_policy_enabled: Some(llm_compaction_diagnostics.policy_enabled),
            llm_compaction_configured_mode: Some(
                llm_compaction_diagnostics.configured_mode.clone(),
            ),
            llm_compaction_active_mode: Some(llm_compaction_diagnostics.active_mode.clone()),
            llm_compaction_breaker_state: Some(llm_compaction_diagnostics.breaker_state.clone()),
            llm_compaction_breaker_reason: llm_compaction_diagnostics.breaker_reason.clone(),
            llm_compaction_consecutive_failures: Some(
                llm_compaction_diagnostics.consecutive_failures,
            ),
            latest_llm_compaction_attempt_id: llm_compaction_diagnostics.latest_attempt_id.clone(),
            latest_llm_compaction_attempt_layer: llm_compaction_diagnostics
                .latest_attempt_layer
                .clone(),
            latest_llm_compaction_attempt_state: llm_compaction_diagnostics
                .latest_attempt_state
                .clone(),
            latest_llm_compaction_provider: llm_compaction_diagnostics
                .latest_attempt_provider
                .clone(),
            latest_llm_compaction_model: llm_compaction_diagnostics.latest_attempt_model.clone(),
            latest_llm_compaction_input_units: llm_compaction_diagnostics
                .latest_attempt_input_units,
            latest_llm_compaction_output_units: llm_compaction_diagnostics
                .latest_attempt_output_units,
            latest_llm_compaction_fallback_reason: llm_compaction_diagnostics
                .latest_attempt_fallback_reason
                .clone(),
            latest_llm_compaction_validation_failure: llm_compaction_diagnostics
                .latest_attempt_validation_failure
                .clone(),
            latest_llm_compaction_cost_micros: llm_compaction_diagnostics
                .latest_attempt_cost_micros,
            llm_compaction_deterministic_fallback_available: Some(
                llm_compaction_diagnostics.deterministic_fallback_available,
            ),
            latest_provider_error_category: latest_provider_error_payload(&all_runtime_events)
                .as_ref()
                .map(|payload| payload.category.clone()),
            latest_provider_error_message: latest_provider_error
                .as_ref()
                .map(|payload| payload.message.clone()),
            latest_provider_error_provider: latest_provider_error
                .as_ref()
                .map(|payload| payload.provider.clone()),
            latest_provider_error_model: latest_provider_error
                .as_ref()
                .map(|payload| payload.model.clone()),
            latest_provider_error_note: latest_provider_error
                .as_ref()
                .and_then(|payload| non_empty_string(payload.operator_note.clone())),
            active_provider: latest_model_metadata
                .as_ref()
                .map(|payload| payload.provider.clone()),
            active_model: latest_model_metadata
                .as_ref()
                .map(|payload| payload.model.clone()),
            active_streaming_state: latest_model_metadata
                .as_ref()
                .and_then(|payload| non_empty_string(payload.streaming_state.clone())),
            active_streaming_unsupported_reason: latest_model_metadata
                .as_ref()
                .and_then(|payload| payload.streaming_unsupported_reason.clone()),
            active_tool_calls_state: latest_model_metadata
                .as_ref()
                .and_then(|payload| non_empty_string(payload.tool_calls_state.clone())),
            active_tool_calls_unsupported_reason: latest_model_metadata
                .as_ref()
                .and_then(|payload| payload.tool_calls_unsupported_reason.clone()),
            active_max_context_units: latest_model_metadata
                .as_ref()
                .and_then(|payload| payload.max_context_units),
            latest_policy_tool_category: latest_policy_tool_metadata.category,
            latest_policy_tool_scope: latest_policy_tool_metadata.scope,
            latest_policy_tool_permission_level: latest_policy_tool_metadata.permission_level,
            latest_policy_tool_toolset: latest_policy_tool_metadata.toolset,
            latest_policy_tool_source: latest_policy_tool_metadata.source,
            latest_policy_tool_availability: latest_policy_tool_metadata.availability,
            latest_policy_requires_approval_hint: latest_policy_tool_metadata
                .requires_approval_hint,
            latest_sandbox_required_capabilities: latest_sandbox_tool_metadata
                .required_capabilities,
            latest_sandbox_tool_permission_level: latest_sandbox_tool_metadata.permission_level,
            latest_sandbox_tool_toolset: latest_sandbox_tool_metadata.toolset,
            latest_budget_tool_toolset: latest_budget_tool_metadata.toolset,
            latest_budget_tool_source: latest_budget_tool_metadata.source,
            latest_budget_default_compaction_rule: latest_budget_tool_metadata
                .default_compaction_rule,
            latest_tool_compaction_rule_id: tool_compaction_diagnostics.latest_rule_id,
            latest_tool_compaction_original_bytes: tool_compaction_diagnostics
                .latest_original_bytes,
            latest_tool_compaction_compacted_bytes: tool_compaction_diagnostics
                .latest_compacted_bytes,
            latest_tool_compaction_reason: tool_compaction_diagnostics.latest_reason,
            latest_tool_name: latest_tool_outcome
                .as_ref()
                .map(|item| item.tool_name.clone()),
            latest_tool_outcome: latest_tool_outcome
                .as_ref()
                .map(|item| item.outcome.clone()),
            latest_tool_contract_kind: latest_tool_outcome
                .as_ref()
                .and_then(|item| item.contract_kind.clone()),
            latest_tool_not_executed: latest_tool_outcome
                .as_ref()
                .and_then(|item| item.not_executed),
            latest_tool_message: latest_tool_outcome
                .as_ref()
                .and_then(|item| item.message.clone()),
            latest_failure_chain,
            latest_stuck_reason,
            latest_recovery_path,
            latest_replay_rebuild_source,
            latest_experience_id: latest_experience
                .as_ref()
                .map(|record| record.experience_id.0.to_string()),
            latest_experience_outcome: latest_experience
                .as_ref()
                .map(|record| record.outcome.as_str().to_owned()),
            latest_experience_extraction_status: latest_experience
                .as_ref()
                .map(|record| record.extraction_status.as_str().to_owned()),
            latest_experience_summary: latest_experience
                .as_ref()
                .map(|record| record.summary.clone()),
            latest_skill_candidate_id: latest_skill_candidate
                .as_ref()
                .map(|candidate| candidate.skill_candidate_id.0.to_string()),
            latest_skill_candidate_state: latest_skill_candidate
                .as_ref()
                .map(|candidate| candidate.state.as_str().to_owned()),
            latest_skill_candidate_risk_label: latest_skill_candidate
                .as_ref()
                .map(|candidate| candidate.risk_label.as_str().to_owned()),
            latest_skill_candidate_summary: latest_skill_candidate
                .as_ref()
                .map(|candidate| candidate.title.clone()),
            learning_intent_count: Some(learning_intents.len() as u32),
            pending_learning_intent_count: Some(pending_learning_intent_count),
            latest_learning_intent_kind: latest_learning_intent
                .map(|intent| intent.kind.as_str().to_owned()),
            latest_learning_intent_state: latest_learning_intent
                .map(|intent| intent.review_state.as_str().to_owned()),
            latest_learning_route_target: latest_learning_intent
                .and_then(|intent| intent.route_result.as_ref())
                .map(|route| route.target.as_str().to_owned()),
            learning_degraded_reason: latest_learning_intent
                .and_then(|intent| intent.route_result.as_ref())
                .and_then(|route| route.degraded_reason.clone()),
            memory_evidence_chunk_count: Some(memory_evidence_diagnostics.chunk_count),
            memory_evidence_pending_review_count: Some(
                memory_evidence_diagnostics.pending_review_count,
            ),
            latest_memory_evidence_chunk_id: memory_evidence_diagnostics.latest_chunk_id,
            latest_memory_evidence_source_kind: memory_evidence_diagnostics.latest_source_kind,
            latest_memory_evidence_lifecycle_state: memory_evidence_diagnostics
                .latest_lifecycle_state,
            memory_evidence_prompt_summary_count: Some(memory_evidence_prompt_summary_count),
            memory_evidence_source_ordering: Some(memory_evidence_source_ordering),
            memory_evidence_degraded_reason: memory_evidence_diagnostics.degraded_reason,
            latest_channel_message_id: latest_channel_prompt_evidence
                .as_ref()
                .map(|evidence| evidence.external_message_id.clone()),
            latest_channel_user_id: latest_channel_prompt_evidence
                .as_ref()
                .map(|evidence| evidence.external_user_id.clone()),
            latest_channel_identity_binding_id: latest_channel_prompt_evidence
                .as_ref()
                .and_then(|evidence| evidence.identity_binding_id.clone()),
            latest_channel_thread_binding_id: latest_channel_prompt_evidence
                .as_ref()
                .and_then(|evidence| evidence.thread_binding_id.clone()),
            latest_channel_attachment_skipped_reason: latest_channel_prompt_evidence
                .as_ref()
                .and_then(|evidence| evidence.attachment_skipped_reason.clone()),
            latest_channel_ingress_diagnostic_id: latest_channel_prompt_evidence
                .as_ref()
                .and_then(|evidence| evidence.ingress_diagnostic_id.clone()),
            latest_channel_source_event_id: latest_channel_prompt_evidence
                .as_ref()
                .and_then(|evidence| evidence.source_ingress_event_id.clone()),
            latest_channel_adapter_id: latest_channel.map(|channel| channel.adapter_id),
            latest_channel_thread_id: latest_channel_thread
                .map(|binding| binding.external_thread_id),
            latest_channel_delivery_state,
        })
    }

    pub async fn inspect_session_diagnostics(
        &self,
        session_id: &str,
    ) -> Result<SessionDiagnosticsSnapshot> {
        self.inspect_session(session_id.to_owned(), 0, 50).await
    }

    pub async fn inspect_aggregated_diagnostics(
        &self,
        request: AggregatedDiagnosticsRequest,
    ) -> Result<AggregatedDiagnosticsSnapshot> {
        let scope_count = request
            .session_id
            .iter()
            .filter(|value| !value.is_empty())
            .count()
            + request
                .goal_id
                .iter()
                .filter(|value| !value.is_empty())
                .count()
            + request
                .channel_adapter_id
                .iter()
                .filter(|value| !value.is_empty())
                .count();
        if scope_count != 1 {
            return Err(anyhow!(
                "exactly one of session_id, goal_id, or channel_adapter_id is required"
            ));
        }
        let limit = request.limit.clamp(1, 100);
        if let Some(session_id) = request.session_id.filter(|value| !value.is_empty()) {
            return self
                .inspect_aggregated_diagnostics_for_session(session_id, limit)
                .await;
        }
        if let Some(goal_id) = request.goal_id.filter(|value| !value.is_empty()) {
            return self
                .inspect_aggregated_diagnostics_for_goal(goal_id, limit)
                .await;
        }
        let channel_adapter_id = request
            .channel_adapter_id
            .filter(|value| !value.is_empty())
            .expect("validated channel scope");
        self.inspect_aggregated_diagnostics_for_channel(channel_adapter_id, limit)
            .await
    }

    async fn inspect_aggregated_diagnostics_for_session(
        &self,
        session_id: String,
        limit: usize,
    ) -> Result<AggregatedDiagnosticsSnapshot> {
        let diagnostics = self.inspect_session(session_id.clone(), 0, limit).await?;
        let session_id_value = SessionId(Uuid::parse_str(&session_id)?);
        let active_goal = self.active_goal_for_session(&session_id_value).await?;
        let goal_memory_links = match active_goal.as_ref() {
            Some(goal) => self
                .stewardship_store
                .list_goal_memory_links(&goal.goal_id, limit)
                .await?
                .into_iter()
                .map(build_goal_memory_link_snapshot)
                .collect::<Result<Vec<_>>>()?,
            None => Vec::new(),
        };
        let (follow_up_count, ready_follow_up_count, watch_trigger_count) =
            match active_goal.as_ref() {
                Some(goal) => {
                    let follow_ups = self
                        .stewardship_store
                        .list_follow_ups_for_goal(&goal.goal_id, limit)
                        .await?;
                    let triggers = self
                        .stewardship_store
                        .list_watch_triggers_for_goal(&goal.goal_id, limit)
                        .await?;
                    (
                        follow_ups.len() as u32,
                        follow_ups
                            .iter()
                            .filter(|follow_up| follow_up.state == FollowUpTaskState::Ready)
                            .count() as u32,
                        triggers.len() as u32,
                    )
                }
                None => (0, 0, 0),
            };
        let all_runtime_events = self
            .runtime_event_store
            .list_session_events(&session_id_value)
            .await?;
        let latest_draft = latest_draft_follow_up_resume(&all_runtime_events, None);
        let latest_autonomy_decision_kind = self
            .autonomy_store
            .list_autonomy_audit_events(&diagnostics.session.workspace_id, 1)
            .await
            .ok()
            .and_then(|mut events| events.pop())
            .and_then(|event| {
                event
                    .decision
                    .map(|decision| decision.kind.as_str().to_owned())
                    .or_else(|| Some(event.event_kind.as_str().to_owned()))
            });
        let memory_evidence_diagnostics = self
            .collect_memory_evidence_diagnostics(
                diagnostics.session.workspace_id.clone(),
                MemoryEvidenceRetrievalScope::Session,
                None,
                Some(session_id_value.clone()),
            )
            .await?;
        let schedule_intent_diagnostics = match active_goal.as_ref() {
            Some(goal) => {
                self.collect_schedule_intent_diagnostics_for_goal(&goal.goal_id, limit)
                    .await?
            }
            None => {
                self.collect_schedule_intent_diagnostics_for_workspace(
                    &diagnostics.session.workspace_id,
                    limit,
                )
                .await?
            }
        };
        let recurring_trigger_diagnostics = match active_goal.as_ref() {
            Some(goal) => {
                let triggers = self
                    .stewardship_store
                    .list_watch_triggers_for_goal(&goal.goal_id, limit)
                    .await?;
                build_recurring_trigger_diagnostics(triggers, OffsetDateTime::now_utc())?
            }
            None => build_recurring_trigger_diagnostics(Vec::new(), OffsetDateTime::now_utc())?,
        };
        let scheduled_automation_diagnostics = match active_goal.as_ref() {
            Some(goal) => {
                self.collect_scheduled_automation_diagnostics_for_goal(&goal.goal_id, limit)
                    .await?
            }
            None => build_scheduled_automation_diagnostics(Vec::new()),
        };
        let learning_intent_diagnostics =
            build_learning_intent_diagnostics_from_session(&diagnostics);
        let prompt_guard_diagnostics = build_prompt_guard_diagnostics(&all_runtime_events);
        let tool_compaction_diagnostics = self
            .collect_tool_compaction_diagnostics_from_events(&all_runtime_events)
            .await
            .unwrap_or_else(|error| ToolCompactionDiagnostics {
                degraded_reason: Some(format!("tool_compaction_diagnostics_failed: {error}")),
                ..ToolCompactionDiagnostics::default()
            });
        let mut degraded_sections = Vec::new();
        if learning_intent_diagnostics.degraded_reason.is_some() {
            degraded_sections.push("learning".to_owned());
        }
        if prompt_guard_diagnostics.degraded_reason.is_some() {
            degraded_sections.push("prompt_guard".to_owned());
        }
        if tool_compaction_diagnostics.degraded_reason.is_some() {
            degraded_sections.push("tool_compaction".to_owned());
        }
        if recurring_trigger_diagnostics.degraded_reason.is_some() {
            degraded_sections.push("recurring_triggers".to_owned());
        }
        if scheduled_automation_diagnostics.degraded_reason.is_some() {
            degraded_sections.push("scheduled_automation".to_owned());
        }
        let (tool_registered_count, tool_visible_count, tool_conflict_count, toolsets) =
            diagnostics
                .tool_diagnostics
                .as_ref()
                .map(|tool_diagnostics| {
                    (
                        tool_diagnostics.registered_tool_count,
                        tool_diagnostics.visible_tool_count,
                        tool_diagnostics.conflict_count,
                        tool_diagnostics.toolsets.clone(),
                    )
                })
                .unwrap_or((0, 0, 0, Vec::new()));

        Ok(AggregatedDiagnosticsSnapshot {
            scope_kind: "SESSION".to_owned(),
            session_id: Some(session_id),
            goal_id: active_goal.as_ref().map(|goal| goal.goal_id.0.to_string()),
            channel_adapter_id: diagnostics.latest_channel_adapter_id.clone(),
            active_goal_id: active_goal.map(|goal| goal.goal_id.0.to_string()),
            latest_task_id: diagnostics.latest_task.map(|task| task.task_id),
            latest_channel_adapter_id: diagnostics.latest_channel_adapter_id,
            latest_channel_thread_id: diagnostics.latest_channel_thread_id,
            latest_channel_message_id: diagnostics.latest_channel_message_id,
            latest_channel_delivery_state: diagnostics.latest_channel_delivery_state,
            latest_autonomy_decision_kind,
            latest_draft_status: latest_draft.as_ref().map(|draft| draft.status.clone()),
            latest_draft_task_id: latest_draft.map(|draft| draft.draft_task_id),
            follow_up_count,
            ready_follow_up_count,
            watch_trigger_count,
            goal_memory_link_count: goal_memory_links.len() as u32,
            memory_evidence_chunk_count: memory_evidence_diagnostics.chunk_count,
            memory_evidence_pending_review_count: memory_evidence_diagnostics.pending_review_count,
            latest_memory_evidence_chunk_id: memory_evidence_diagnostics.latest_chunk_id,
            latest_memory_evidence_source_kind: memory_evidence_diagnostics.latest_source_kind,
            latest_memory_evidence_lifecycle_state: memory_evidence_diagnostics
                .latest_lifecycle_state,
            memory_evidence_degraded_reason: memory_evidence_diagnostics.degraded_reason,
            learning_intent_count: learning_intent_diagnostics.count,
            pending_learning_intent_count: learning_intent_diagnostics.pending_count,
            latest_learning_intent_kind: learning_intent_diagnostics.latest_kind,
            latest_learning_intent_state: learning_intent_diagnostics.latest_state,
            latest_learning_route_target: learning_intent_diagnostics.latest_route_target,
            learning_degraded_reason: learning_intent_diagnostics.degraded_reason,
            latest_prompt_guard_verdict: prompt_guard_diagnostics.latest_verdict,
            latest_prompt_guard_reason_code: prompt_guard_diagnostics.latest_reason_code,
            latest_tool_compaction_rule_id: tool_compaction_diagnostics.latest_rule_id,
            latest_tool_compaction_original_bytes: tool_compaction_diagnostics
                .latest_original_bytes,
            latest_tool_compaction_compacted_bytes: tool_compaction_diagnostics
                .latest_compacted_bytes,
            latest_tool_compaction_reason: tool_compaction_diagnostics.latest_reason,
            tool_compaction_degraded_reason: tool_compaction_diagnostics.degraded_reason,
            tool_registered_count,
            tool_visible_count,
            tool_conflict_count,
            toolsets,
            schedule_intent_count: schedule_intent_diagnostics.count,
            pending_schedule_intent_count: schedule_intent_diagnostics.pending_count,
            latest_schedule_intent_id: schedule_intent_diagnostics.latest_id,
            latest_schedule_intent_state: schedule_intent_diagnostics.latest_state,
            latest_schedule_next_due_at: schedule_intent_diagnostics.latest_next_due_at,
            schedule_intent_degraded_reason: schedule_intent_diagnostics.degraded_reason,
            recurring_trigger_count: recurring_trigger_diagnostics.count,
            due_recurring_trigger_count: recurring_trigger_diagnostics.due_count,
            latest_recurring_trigger_id: recurring_trigger_diagnostics.latest_id,
            latest_recurring_next_due_at: recurring_trigger_diagnostics.latest_next_due_at,
            latest_recurring_last_fired_at: recurring_trigger_diagnostics.latest_last_fired_at,
            latest_scheduler_gate_policy: recurring_trigger_diagnostics.latest_gate_policy,
            latest_scheduler_gate_reason: recurring_trigger_diagnostics.latest_gate_reason,
            recurring_trigger_degraded_reason: recurring_trigger_diagnostics.degraded_reason,
            scheduled_automation_run_count: scheduled_automation_diagnostics.count,
            latest_scheduled_automation_run_id: scheduled_automation_diagnostics.latest_run_id,
            latest_scheduled_automation_state: scheduled_automation_diagnostics.latest_state,
            latest_scheduled_automation_kind: scheduled_automation_diagnostics.latest_kind,
            latest_scheduled_automation_autonomy_decision_kind: scheduled_automation_diagnostics
                .latest_autonomy_decision_kind,
            latest_scheduled_automation_delivery_attempt_id: scheduled_automation_diagnostics
                .latest_delivery_attempt_id,
            latest_scheduled_automation_tool_call_id: scheduled_automation_diagnostics
                .latest_tool_call_id,
            latest_scheduled_automation_approval_request_id: scheduled_automation_diagnostics
                .latest_approval_request_id,
            scheduled_automation_degraded_reason: scheduled_automation_diagnostics.degraded_reason,
            degraded_sections,
            goal_memory_links,
        })
    }

    async fn inspect_aggregated_diagnostics_for_goal(
        &self,
        goal_id: String,
        limit: usize,
    ) -> Result<AggregatedDiagnosticsSnapshot> {
        let goal_id_value = StewardshipGoalId(Uuid::parse_str(&goal_id)?);
        let Some(goal) = self.stewardship_store.get_goal(&goal_id_value).await? else {
            return Err(anyhow!("stewardship goal not found"));
        };
        let follow_ups = self
            .stewardship_store
            .list_follow_ups_for_goal(&goal_id_value, limit)
            .await?;
        let triggers = self
            .stewardship_store
            .list_watch_triggers_for_goal(&goal_id_value, limit)
            .await?;
        let goal_memory_links = self
            .stewardship_store
            .list_goal_memory_links(&goal_id_value, limit)
            .await?
            .into_iter()
            .map(build_goal_memory_link_snapshot)
            .collect::<Result<Vec<_>>>()?;
        let session_id = follow_ups
            .first()
            .map(|follow_up| follow_up.session_id.0.to_string());
        let goal_runtime_events = match session_id.as_ref() {
            Some(session_id) => {
                let session_id_value = SessionId(Uuid::parse_str(session_id)?);
                self.runtime_event_store
                    .list_session_events(&session_id_value)
                    .await
                    .unwrap_or_default()
            }
            None => Vec::new(),
        };
        let memory_evidence_diagnostics = self
            .collect_memory_evidence_diagnostics(
                goal.workspace_id.clone(),
                MemoryEvidenceRetrievalScope::Goal,
                Some(goal_id.clone()),
                None,
            )
            .await?;
        let schedule_intent_diagnostics = self
            .collect_schedule_intent_diagnostics_for_goal(&goal_id_value, limit)
            .await?;
        let recurring_trigger_diagnostics =
            build_recurring_trigger_diagnostics(triggers.clone(), OffsetDateTime::now_utc())?;
        let scheduled_automation_diagnostics = self
            .collect_scheduled_automation_diagnostics_for_goal(&goal_id_value, limit)
            .await?;
        let learning_intent_diagnostics = self
            .collect_learning_intent_diagnostics_for_workspace(&goal.workspace_id, limit)
            .await
            .unwrap_or_else(|error| LearningIntentDiagnostics {
                degraded_reason: Some(format!("learning_diagnostics_failed: {error}")),
                ..LearningIntentDiagnostics::default()
            });
        let prompt_guard_diagnostics = build_prompt_guard_diagnostics(&goal_runtime_events);
        let tool_compaction_diagnostics = self
            .collect_tool_compaction_diagnostics_from_events(&goal_runtime_events)
            .await
            .unwrap_or_else(|error| ToolCompactionDiagnostics {
                degraded_reason: Some(format!("tool_compaction_diagnostics_failed: {error}")),
                ..ToolCompactionDiagnostics::default()
            });
        let mut degraded_sections = Vec::new();
        if learning_intent_diagnostics.degraded_reason.is_some() {
            degraded_sections.push("learning".to_owned());
        }
        if prompt_guard_diagnostics.degraded_reason.is_some() {
            degraded_sections.push("prompt_guard".to_owned());
        }
        if tool_compaction_diagnostics.degraded_reason.is_some() {
            degraded_sections.push("tool_compaction".to_owned());
        }
        if recurring_trigger_diagnostics.degraded_reason.is_some() {
            degraded_sections.push("recurring_triggers".to_owned());
        }
        if scheduled_automation_diagnostics.degraded_reason.is_some() {
            degraded_sections.push("scheduled_automation".to_owned());
        }
        let tool_diagnostics = self.inspect_tool_diagnostics().await.ok();
        let (tool_registered_count, tool_visible_count, tool_conflict_count, toolsets) =
            tool_diagnostics
                .as_ref()
                .map(|tool_diagnostics| {
                    (
                        tool_diagnostics.registered_tool_count,
                        tool_diagnostics.visible_tool_count,
                        tool_diagnostics.conflict_count,
                        tool_diagnostics.toolsets.clone(),
                    )
                })
                .unwrap_or((0, 0, 0, Vec::new()));

        Ok(AggregatedDiagnosticsSnapshot {
            scope_kind: "GOAL".to_owned(),
            session_id,
            goal_id: Some(goal_id.clone()),
            channel_adapter_id: None,
            active_goal_id: Some(goal_id),
            latest_task_id: goal_memory_links
                .iter()
                .find(|link| link.kind == "TASK")
                .map(|link| link.source_id.clone()),
            latest_channel_adapter_id: None,
            latest_channel_thread_id: None,
            latest_channel_message_id: None,
            latest_channel_delivery_state: None,
            latest_autonomy_decision_kind: None,
            latest_draft_status: None,
            latest_draft_task_id: None,
            follow_up_count: follow_ups.len() as u32,
            ready_follow_up_count: follow_ups
                .iter()
                .filter(|follow_up| follow_up.state == FollowUpTaskState::Ready)
                .count() as u32,
            watch_trigger_count: triggers.len() as u32,
            goal_memory_link_count: goal_memory_links.len() as u32,
            memory_evidence_chunk_count: memory_evidence_diagnostics.chunk_count,
            memory_evidence_pending_review_count: memory_evidence_diagnostics.pending_review_count,
            latest_memory_evidence_chunk_id: memory_evidence_diagnostics.latest_chunk_id,
            latest_memory_evidence_source_kind: memory_evidence_diagnostics.latest_source_kind,
            latest_memory_evidence_lifecycle_state: memory_evidence_diagnostics
                .latest_lifecycle_state,
            memory_evidence_degraded_reason: memory_evidence_diagnostics.degraded_reason,
            learning_intent_count: learning_intent_diagnostics.count,
            pending_learning_intent_count: learning_intent_diagnostics.pending_count,
            latest_learning_intent_kind: learning_intent_diagnostics.latest_kind,
            latest_learning_intent_state: learning_intent_diagnostics.latest_state,
            latest_learning_route_target: learning_intent_diagnostics.latest_route_target,
            learning_degraded_reason: learning_intent_diagnostics.degraded_reason,
            latest_prompt_guard_verdict: prompt_guard_diagnostics.latest_verdict,
            latest_prompt_guard_reason_code: prompt_guard_diagnostics.latest_reason_code,
            latest_tool_compaction_rule_id: tool_compaction_diagnostics.latest_rule_id,
            latest_tool_compaction_original_bytes: tool_compaction_diagnostics
                .latest_original_bytes,
            latest_tool_compaction_compacted_bytes: tool_compaction_diagnostics
                .latest_compacted_bytes,
            latest_tool_compaction_reason: tool_compaction_diagnostics.latest_reason,
            tool_compaction_degraded_reason: tool_compaction_diagnostics.degraded_reason,
            tool_registered_count,
            tool_visible_count,
            tool_conflict_count,
            toolsets,
            schedule_intent_count: schedule_intent_diagnostics.count,
            pending_schedule_intent_count: schedule_intent_diagnostics.pending_count,
            latest_schedule_intent_id: schedule_intent_diagnostics.latest_id,
            latest_schedule_intent_state: schedule_intent_diagnostics.latest_state,
            latest_schedule_next_due_at: schedule_intent_diagnostics.latest_next_due_at,
            schedule_intent_degraded_reason: schedule_intent_diagnostics.degraded_reason,
            recurring_trigger_count: recurring_trigger_diagnostics.count,
            due_recurring_trigger_count: recurring_trigger_diagnostics.due_count,
            latest_recurring_trigger_id: recurring_trigger_diagnostics.latest_id,
            latest_recurring_next_due_at: recurring_trigger_diagnostics.latest_next_due_at,
            latest_recurring_last_fired_at: recurring_trigger_diagnostics.latest_last_fired_at,
            latest_scheduler_gate_policy: recurring_trigger_diagnostics.latest_gate_policy,
            latest_scheduler_gate_reason: recurring_trigger_diagnostics.latest_gate_reason,
            recurring_trigger_degraded_reason: recurring_trigger_diagnostics.degraded_reason,
            scheduled_automation_run_count: scheduled_automation_diagnostics.count,
            latest_scheduled_automation_run_id: scheduled_automation_diagnostics.latest_run_id,
            latest_scheduled_automation_state: scheduled_automation_diagnostics.latest_state,
            latest_scheduled_automation_kind: scheduled_automation_diagnostics.latest_kind,
            latest_scheduled_automation_autonomy_decision_kind: scheduled_automation_diagnostics
                .latest_autonomy_decision_kind,
            latest_scheduled_automation_delivery_attempt_id: scheduled_automation_diagnostics
                .latest_delivery_attempt_id,
            latest_scheduled_automation_tool_call_id: scheduled_automation_diagnostics
                .latest_tool_call_id,
            latest_scheduled_automation_approval_request_id: scheduled_automation_diagnostics
                .latest_approval_request_id,
            scheduled_automation_degraded_reason: scheduled_automation_diagnostics.degraded_reason,
            degraded_sections,
            goal_memory_links,
        })
    }

    async fn inspect_aggregated_diagnostics_for_channel(
        &self,
        channel_adapter_id: String,
        _limit: usize,
    ) -> Result<AggregatedDiagnosticsSnapshot> {
        let Some(_channel) = self
            .gateway_binding_store
            .get_channel_by_adapter_id(&channel_adapter_id)
            .await?
        else {
            return Err(anyhow!("channel not found: {channel_adapter_id}"));
        };
        let delivery_state = self
            .gateway_binding_store
            .list_delivery_attempts(1)
            .await
            .ok()
            .and_then(|mut attempts| attempts.pop())
            .map(|attempt| attempt.state.as_str().to_owned());
        let tool_diagnostics = self.inspect_tool_diagnostics().await.ok();
        let (tool_registered_count, tool_visible_count, tool_conflict_count, toolsets) =
            tool_diagnostics
                .as_ref()
                .map(|tool_diagnostics| {
                    (
                        tool_diagnostics.registered_tool_count,
                        tool_diagnostics.visible_tool_count,
                        tool_diagnostics.conflict_count,
                        tool_diagnostics.toolsets.clone(),
                    )
                })
                .unwrap_or((0, 0, 0, Vec::new()));
        Ok(AggregatedDiagnosticsSnapshot {
            scope_kind: "CHANNEL".to_owned(),
            session_id: None,
            goal_id: None,
            channel_adapter_id: Some(channel_adapter_id.clone()),
            active_goal_id: None,
            latest_task_id: None,
            latest_channel_adapter_id: Some(channel_adapter_id),
            latest_channel_thread_id: None,
            latest_channel_message_id: None,
            latest_channel_delivery_state: delivery_state,
            latest_autonomy_decision_kind: None,
            latest_draft_status: None,
            latest_draft_task_id: None,
            follow_up_count: 0,
            ready_follow_up_count: 0,
            watch_trigger_count: 0,
            goal_memory_link_count: 0,
            memory_evidence_chunk_count: 0,
            memory_evidence_pending_review_count: 0,
            latest_memory_evidence_chunk_id: None,
            latest_memory_evidence_source_kind: None,
            latest_memory_evidence_lifecycle_state: None,
            memory_evidence_degraded_reason: None,
            learning_intent_count: 0,
            pending_learning_intent_count: 0,
            latest_learning_intent_kind: None,
            latest_learning_intent_state: None,
            latest_learning_route_target: None,
            learning_degraded_reason: None,
            latest_prompt_guard_verdict: None,
            latest_prompt_guard_reason_code: None,
            latest_tool_compaction_rule_id: None,
            latest_tool_compaction_original_bytes: None,
            latest_tool_compaction_compacted_bytes: None,
            latest_tool_compaction_reason: None,
            tool_compaction_degraded_reason: None,
            tool_registered_count,
            tool_visible_count,
            tool_conflict_count,
            toolsets,
            schedule_intent_count: 0,
            pending_schedule_intent_count: 0,
            latest_schedule_intent_id: None,
            latest_schedule_intent_state: None,
            latest_schedule_next_due_at: None,
            schedule_intent_degraded_reason: None,
            recurring_trigger_count: 0,
            due_recurring_trigger_count: 0,
            latest_recurring_trigger_id: None,
            latest_recurring_next_due_at: None,
            latest_recurring_last_fired_at: None,
            latest_scheduler_gate_policy: None,
            latest_scheduler_gate_reason: None,
            recurring_trigger_degraded_reason: None,
            scheduled_automation_run_count: 0,
            latest_scheduled_automation_run_id: None,
            latest_scheduled_automation_state: None,
            latest_scheduled_automation_kind: None,
            latest_scheduled_automation_autonomy_decision_kind: None,
            latest_scheduled_automation_delivery_attempt_id: None,
            latest_scheduled_automation_tool_call_id: None,
            latest_scheduled_automation_approval_request_id: None,
            scheduled_automation_degraded_reason: None,
            degraded_sections: Vec::new(),
            goal_memory_links: Vec::new(),
        })
    }

    async fn collect_schedule_intent_diagnostics_for_workspace(
        &self,
        workspace_id: &str,
        limit: usize,
    ) -> Result<ScheduleIntentDiagnostics> {
        let intents = self
            .stewardship_store
            .list_schedule_intents(workspace_id, None, limit)
            .await?;
        build_schedule_intent_diagnostics(intents)
    }

    async fn collect_schedule_intent_diagnostics_for_goal(
        &self,
        goal_id: &StewardshipGoalId,
        limit: usize,
    ) -> Result<ScheduleIntentDiagnostics> {
        let intents = self
            .stewardship_store
            .list_schedule_intents_for_goal(goal_id, limit)
            .await?;
        build_schedule_intent_diagnostics(intents)
    }

    async fn collect_scheduled_automation_diagnostics_for_goal(
        &self,
        goal_id: &StewardshipGoalId,
        limit: usize,
    ) -> Result<ScheduledAutomationDiagnostics> {
        let runs = self
            .stewardship_store
            .list_scheduled_automation_runs_for_goal(goal_id, limit)
            .await?;
        Ok(build_scheduled_automation_diagnostics(runs))
    }

    async fn collect_learning_intent_diagnostics_for_workspace(
        &self,
        workspace_id: &str,
        limit: usize,
    ) -> Result<LearningIntentDiagnostics> {
        let intents = self
            .experience_record_store
            .list_learning_intents(workspace_id, None, limit)
            .await?;
        Ok(build_learning_intent_diagnostics(intents))
    }

    async fn collect_tool_compaction_diagnostics_from_events(
        &self,
        events: &[RuntimeEventRecord],
    ) -> Result<ToolCompactionDiagnostics> {
        let Some(latest_tool) = latest_tool_outcome_projection(events) else {
            return Ok(ToolCompactionDiagnostics::default());
        };
        let Some(projection) = self
            .context_projection_store
            .get_tool_output_projection(&latest_tool.tool_call_id)
            .await?
        else {
            return Ok(ToolCompactionDiagnostics::default());
        };
        Ok(ToolCompactionDiagnostics {
            latest_rule_id: Some(projection.evidence.rule.as_str().to_owned()),
            latest_original_bytes: Some(projection.evidence.original_byte_count as u32),
            latest_compacted_bytes: Some(projection.evidence.compacted_byte_count as u32),
            latest_reason: projection.evidence.degraded_reason.clone(),
            degraded_reason: projection.evidence.degraded_reason,
        })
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
        let Some(task) = self.task_store.get_task(source_task_id).await? else {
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
        let task_id = TaskId(Uuid::parse_str(&task_id)?);
        let Some(task) = self.task_store.get_task(&task_id).await? else {
            return Ok(None);
        };
        Ok(Some(self.build_task_runtime_snapshot(task).await?))
    }

    pub async fn list_tasks(&self) -> Result<Vec<TaskRuntimeSnapshot>> {
        let tasks = self.task_store.list_tasks().await?;
        let mut snapshots = Vec::with_capacity(tasks.len());
        for task in tasks {
            snapshots.push(self.build_task_runtime_snapshot(task).await?);
        }
        Ok(snapshots)
    }

    pub async fn list_session_tasks(&self, session_id: String) -> Result<Vec<TaskRuntimeSnapshot>> {
        let session_id = SessionId(Uuid::parse_str(&session_id)?);
        let tasks = self.task_store.list_session_tasks(&session_id).await?;
        let mut snapshots = Vec::with_capacity(tasks.len());
        for task in tasks {
            snapshots.push(self.build_task_runtime_snapshot(task).await?);
        }
        Ok(snapshots)
    }

    pub async fn list_task_events(&self, task_id: String) -> Result<Vec<TaskEventDeltaSnapshot>> {
        let task_id = TaskId(Uuid::parse_str(&task_id)?);
        let events = self.task_event_store.list_task_events(&task_id).await?;

        events
            .into_iter()
            .map(|event| {
                Ok(TaskEventDeltaSnapshot {
                    sequence_no: event.sequence_no,
                    event_kind: event.event_kind.as_str().to_owned(),
                    payload_json: event.payload_json,
                    recorded_at: event
                        .recorded_at
                        .format(&time::format_description::well_known::Rfc3339)?,
                })
            })
            .collect()
    }

    pub async fn list_task_events_after(
        &self,
        task_id: String,
        after_sequence_no: i64,
    ) -> Result<Vec<TaskEventDeltaSnapshot>> {
        let task_id = TaskId(Uuid::parse_str(&task_id)?);
        let events = self
            .task_event_store
            .list_task_events_after(&task_id, after_sequence_no)
            .await?;

        events
            .into_iter()
            .map(|event| {
                Ok(TaskEventDeltaSnapshot {
                    sequence_no: event.sequence_no,
                    event_kind: event.event_kind.as_str().to_owned(),
                    payload_json: event.payload_json,
                    recorded_at: event
                        .recorded_at
                        .format(&time::format_description::well_known::Rfc3339)?,
                })
            })
            .collect()
    }

    pub async fn inspect_task(
        &self,
        task_id: String,
        after_sequence_no: i64,
        limit: usize,
    ) -> Result<TaskDiagnosticsSnapshot> {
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
        let session_runtime_events = self
            .runtime_event_store
            .list_session_events(&session_id)
            .await?;
        let channel_prompt_evidence =
            latest_channel_prompt_evidence(&session_runtime_events, Some(&task.task_id));
        let draft_follow_up_resume =
            latest_draft_follow_up_resume(&session_runtime_events, Some(&task.task_id));
        let latest_failure_chain = build_task_latest_failure_chain(&task, &tool_calls);
        let latest_stuck_reason =
            build_latest_stuck_reason(latest_approval.as_ref(), Some(&task), None);

        Ok(TaskDiagnosticsSnapshot {
            task,
            latest_approval,
            background_jobs,
            tool_calls,
            task_events,
            channel_prompt_evidence,
            draft_follow_up_resume,
            latest_failure_chain,
            latest_stuck_reason,
            latest_recovery_path: None,
            latest_replay_rebuild_source: None,
        })
    }

    pub async fn list_task_tool_calls(&self, task_id: String) -> Result<Vec<ToolCallSnapshot>> {
        let task_id = TaskId(Uuid::parse_str(&task_id)?);
        let tool_calls = self.tool_call_store.list_task_tool_calls(&task_id).await?;
        Ok(tool_calls
            .into_iter()
            .map(build_tool_call_snapshot)
            .collect())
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
        let background_job_id = BackgroundJobId(Uuid::parse_str(&background_job_id)?);
        let job = self
            .background_job_store
            .get_background_job(&background_job_id)
            .await?;
        job.as_ref().map(build_background_job_snapshot).transpose()
    }

    pub async fn list_task_background_jobs(
        &self,
        task_id: String,
    ) -> Result<Vec<BackgroundJobSnapshot>> {
        let task_id = TaskId(Uuid::parse_str(&task_id)?);
        let jobs = self
            .background_job_store
            .list_task_background_jobs(&task_id)
            .await?;
        jobs.into_iter()
            .map(|job| build_background_job_snapshot(&job))
            .collect()
    }

    pub async fn run_due_background_jobs_once(
        &self,
        now: OffsetDateTime,
    ) -> Result<SchedulerTickResult> {
        let runnable_jobs = self
            .background_job_store
            .list_runnable_background_jobs(now, 100)
            .await?;
        let mut executed_job_count = 0;
        let mut failed_job_count = 0;

        for job in runnable_jobs {
            executed_job_count += 1;
            if self.execute_background_job(job).await? {
                failed_job_count += 1;
            }
        }

        Ok(SchedulerTickResult {
            executed_job_count,
            failed_job_count,
        })
    }

    pub async fn get_approval_request(
        &self,
        approval_request_id: String,
    ) -> Result<Option<ApprovalRequestSnapshot>> {
        let approval_request_id = ApprovalRequestId(Uuid::parse_str(&approval_request_id)?);
        let approval = self
            .approval_request_store
            .get_approval_request(&approval_request_id)
            .await?;
        Ok(approval.as_ref().map(build_approval_request_snapshot))
    }

    pub async fn remember_approval_decision_for_test(
        &self,
        pattern_key: String,
        note: String,
    ) -> Result<()> {
        self.approval_request_store
            .remember_approval_decision(RememberedApprovalDecision {
                remembered_approval_id: Uuid::new_v4().to_string(),
                profile_id: LOCAL_APPROVAL_PROFILE_ID.to_owned(),
                pattern_key,
                decision: "APPROVED".to_owned(),
                note,
                created_at: OffsetDateTime::now_utc(),
            })
            .await?;
        Ok(())
    }

    pub async fn list_remembered_approvals(
        &self,
    ) -> Result<Vec<RememberedApprovalDecisionSnapshot>> {
        let decisions = self
            .approval_request_store
            .list_remembered_approval_decisions(LOCAL_APPROVAL_PROFILE_ID)
            .await?;
        decisions
            .into_iter()
            .map(|decision| {
                Ok(RememberedApprovalDecisionSnapshot {
                    remembered_approval_id: decision.remembered_approval_id,
                    profile_id: decision.profile_id,
                    pattern_key: decision.pattern_key,
                    decision: decision.decision,
                    note: decision.note,
                    created_at: format_rfc3339(decision.created_at)?,
                })
            })
            .collect()
    }

    pub async fn revoke_remembered_approval(&self, remembered_approval_id: String) -> Result<bool> {
        self.approval_request_store
            .revoke_remembered_approval_decision(LOCAL_APPROVAL_PROFILE_ID, &remembered_approval_id)
            .await
    }

    pub async fn cancel_task(&self, task_id: String, note: String) -> Result<TaskRuntimeSnapshot> {
        let task_id = TaskId(Uuid::parse_str(&task_id)?);
        let Some(task) = self.task_store.get_task(&task_id).await? else {
            return Err(anyhow!("task not found"));
        };
        let session_id = task.session_id.clone();
        let mut task_events = self.task_event_store.list_task_events(&task_id).await?;
        let mut next_sequence_no = self
            .runtime_event_store
            .list_session_events(&session_id)
            .await?
            .len() as i64
            + 1;

        match task.lifecycle_state {
            TaskLifecycleState::Queued | TaskLifecycleState::Planned => {}
            TaskLifecycleState::WaitingApproval => {}
            TaskLifecycleState::Completed
            | TaskLifecycleState::Failed
            | TaskLifecycleState::Canceled => return Err(anyhow!("task already terminal")),
            TaskLifecycleState::Executing | TaskLifecycleState::WaitingTool => {
                return Err(anyhow!("task cannot be canceled while executing"));
            }
        }

        if task.lifecycle_state == TaskLifecycleState::Planned {
            let jobs = self
                .background_job_store
                .list_task_background_jobs(&task.task_id)
                .await?;
            for mut job in jobs {
                if job.lifecycle_state != BackgroundJobLifecycleState::Pending {
                    continue;
                }
                job.lifecycle_state = BackgroundJobLifecycleState::Canceled;
                job.last_error = Some(note.clone());
                job.updated_at = OffsetDateTime::now_utc();
                job.finished_at = Some(job.updated_at);
                self.background_job_store.update_background_job(job).await?;
            }
        }

        if task.lifecycle_state == TaskLifecycleState::WaitingApproval {
            if let Some(mut approval) = self
                .approval_request_store
                .get_latest_approval_for_task(&task.task_id)
                .await?
            {
                if approval.approval_state == ApprovalRequestState::Pending {
                    let now = OffsetDateTime::now_utc();
                    approval.approval_state = ApprovalRequestState::Denied;
                    approval.resolution_note = Some(note.clone());
                    approval.updated_at = now;
                    approval.resolved_at = Some(now);
                    let approval = self
                        .approval_request_store
                        .update_approval_request(approval)
                        .await?;
                    self.append_runtime_event(
                        &session_id,
                        &mut next_sequence_no,
                        RuntimeEventKind::ApprovalResolved,
                        serde_json::to_string(&ApprovalResolvedPayload {
                            approval_request_id: approval.approval_request_id.0.to_string(),
                            task_id: task.task_id.0.to_string(),
                            decision: approval.approval_state.as_str().to_owned(),
                            note: note.clone(),
                        })?,
                    )
                    .await?;
                }
            }
        }

        let canceled = self
            .transition_task_and_record_runtime_event(
                &session_id,
                task,
                TaskLifecycleState::Canceled,
                &format!("operator canceled: {note}"),
                &mut task_events,
                &mut next_sequence_no,
            )
            .await?;
        self.build_task_runtime_snapshot(canceled).await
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
        let approval_request_id = ApprovalRequestId(Uuid::parse_str(&approval_request_id)?);
        let Some(mut approval) = self
            .approval_request_store
            .get_approval_request(&approval_request_id)
            .await?
        else {
            return Err(anyhow!("approval request not found"));
        };
        if approval.approval_state != ApprovalRequestState::Pending {
            return Err(anyhow!("approval request already resolved"));
        }

        let Some(task) = self.task_store.get_task(&approval.task_id).await? else {
            return Err(anyhow!("task not found for approval request"));
        };
        let session_id = approval.session_id.clone();
        let next_sequence_no = self
            .runtime_event_store
            .list_session_events(&session_id)
            .await?;
        let mut next_sequence_no = next_sequence_no.len() as i64 + 1;
        let mut task_events = self
            .task_event_store
            .list_task_events(&task.task_id)
            .await?;
        let now = OffsetDateTime::now_utc();

        let normalized_decision = decision.to_ascii_lowercase();
        approval.approval_state = match normalized_decision.as_str() {
            "approve" => ApprovalRequestState::Approved,
            "deny" => ApprovalRequestState::Denied,
            _ => return Err(anyhow!("unsupported approval decision")),
        };
        approval.resolution_note = Some(note.clone());
        approval.updated_at = now;
        approval.resolved_at = Some(now);
        let approval = self
            .approval_request_store
            .update_approval_request(approval)
            .await?;

        if matches!(approval.approval_state, ApprovalRequestState::Approved)
            && options.remember_for_profile
        {
            if let Some(pattern_key) = approval.approval_pattern_key.clone() {
                self.approval_request_store
                    .remember_approval_decision(RememberedApprovalDecision {
                        remembered_approval_id: Uuid::new_v4().to_string(),
                        profile_id: LOCAL_APPROVAL_PROFILE_ID.to_owned(),
                        pattern_key,
                        decision: "APPROVED".to_owned(),
                        note: approval.resolution_note.clone().unwrap_or_default(),
                        created_at: now,
                    })
                    .await?;
            }
        }

        self.append_runtime_event(
            &session_id,
            &mut next_sequence_no,
            RuntimeEventKind::ApprovalResolved,
            serde_json::to_string(&ApprovalResolvedPayload {
                approval_request_id: approval.approval_request_id.0.to_string(),
                task_id: task.task_id.0.to_string(),
                decision: approval.approval_state.as_str().to_owned(),
                note,
            })?,
        )
        .await?;

        let task = match approval.approval_state {
            ApprovalRequestState::Approved => {
                if let Some(action) = parse_policy_tool_approval_action(&approval.requested_action)?
                {
                    let tool_name = action.tool_name.clone();
                    let input_json = action.input_json.clone();
                    let planned = self
                        .transition_task_and_record_runtime_event(
                            &session_id,
                            task,
                            TaskLifecycleState::Planned,
                            "approval granted",
                            &mut task_events,
                            &mut next_sequence_no,
                        )
                        .await?;
                    let executing = self
                        .transition_task_and_record_runtime_event(
                            &session_id,
                            planned,
                            TaskLifecycleState::Executing,
                            "resuming after approval",
                            &mut task_events,
                            &mut next_sequence_no,
                        )
                        .await?;
                    let Some(session) = self.session_store.get_session(&session_id).await? else {
                        return Err(anyhow!("session not found"));
                    };
                    let outcome = self
                        .execute_allowed_tool_request(
                            session,
                            executing,
                            &mut task_events,
                            ParsedToolPrompt {
                                requested_tool_name: tool_name.clone(),
                                input_json,
                                provider_tool_call_id: action.provider_tool_call_id.clone(),
                            },
                            PolicyDecision {
                                tool_name,
                                outcome: PolicyDecisionOutcome::Allow,
                                reason: "approval granted".to_owned(),
                                sandbox_profile_name: action.sandbox_profile_name,
                                estimated_tool_units: action.estimated_tool_units,
                                risk_reason: None,
                                approval_pattern_key: None,
                            },
                            next_sequence_no,
                        )
                        .await?;
                    if action.completion_mode == "model_turn_loop" {
                        next_sequence_no = outcome.next_sequence_no;
                        let Some(session) = self.session_store.get_session(&session_id).await?
                        else {
                            return Err(anyhow!("session not found"));
                        };
                        let prompt_context = load_or_rebuild_session_prompt_context(
                            &session.session_id,
                            &session.workspace_id,
                            &self.runtime_event_store,
                            &self.context_projection_store,
                            &ContextCompressionPolicy::for_p4_m2(),
                        )
                        .await?;
                        let (
                            memories,
                            memory_recall_state,
                            memory_recall_error,
                            memory_recall_note,
                        ) = match self
                            .memory_store
                            .list_memories_for_context(
                                &session.workspace_id,
                                Some(&session.session_id),
                            )
                            .await
                        {
                            Ok(memories) if memories.is_empty() => (
                                memories,
                                MemoryRuntimeState::Skipped.as_note_str().to_owned(),
                                None,
                                "no_memory_blocks".to_owned(),
                            ),
                            Ok(memories) => (
                                memories,
                                MemoryRuntimeState::Ok.as_note_str().to_owned(),
                                None,
                                "used".to_owned(),
                            ),
                            Err(error) => (
                                Vec::new(),
                                MemoryRuntimeState::Degraded.as_note_str().to_owned(),
                                Some(classify_memory_error_category(&error.to_string())),
                                "fallback_without_memory".to_owned(),
                            ),
                        };
                        let (profile_facts, profile_context_state, profile_context_note) =
                            match self
                                .profile_fact_store
                                .list_active_profile_facts_for_context(&session.workspace_id, 16)
                                .await
                            {
                                Ok(profile_facts) if profile_facts.is_empty() => (
                                    profile_facts,
                                    "skipped".to_owned(),
                                    "no_profile_facts".to_owned(),
                                ),
                                Ok(profile_facts) => {
                                    (profile_facts, "ok".to_owned(), "used".to_owned())
                                }
                                Err(_) => (
                                    Vec::new(),
                                    "degraded".to_owned(),
                                    "fallback_without_profile".to_owned(),
                                ),
                            };
                        let mut recovery_note = build_recovery_note(
                            &prompt_context,
                            &memory_recall_state,
                            memories.len(),
                            &memory_recall_note,
                            memory_recall_error,
                        );
                        recovery_note.push_str(" profile_context=");
                        recovery_note.push_str(&profile_context_state);
                        recovery_note.push_str(" profile_facts=");
                        recovery_note.push_str(&profile_facts.len().to_string());
                        recovery_note.push_str(" profile_context_note=");
                        recovery_note.push_str(&profile_context_note);
                        let replay_events = self
                            .build_replay_events_with_compacted_tool_outputs(
                                &prompt_context.replay_events,
                            )
                            .await?;
                        let (messages, prompt_trace) = assemble_replay_messages_with_trace(
                            &session.workspace_id,
                            &memories,
                            &[],
                            &profile_facts,
                            &[],
                            &[],
                            None,
                            CompressionPromptContext {
                                compressed_context: prompt_context.compressed_block.as_deref(),
                                checkpoint_block: prompt_context.checkpoint_block.as_deref(),
                                checkpoint_layer: prompt_context.checkpoint_layer.as_deref(),
                                checkpoint_source_range: prompt_context.checkpoint_source_range,
                            },
                            &replay_events,
                            prompt_context.compressed_block.is_some(),
                            prompt_context.through_sequence_no,
                            prompt_context.source_first_sequence_no,
                            prompt_context.source_last_sequence_no,
                            prompt_context.compression_reason.as_deref(),
                            memories.len(),
                            0,
                            replay_events.len(),
                            recovery_note,
                        )?;
                        let mut prompt_trace = prompt_trace;
                        prompt_trace.profile_context_state =
                            profile_context_state.to_ascii_uppercase();
                        self.emit_context_signal(
                            &session.session_id,
                            &mut next_sequence_no,
                            &outcome.task.task_id,
                            &prompt_trace,
                        )
                        .await?;
                        let continued = self
                            .execute_model_turn_loop(
                                session,
                                outcome.task,
                                &mut task_events,
                                messages,
                                next_sequence_no,
                                PromptExecutionMode::Normal,
                            )
                            .await?;
                        let continued_task_id = TaskId(
                            Uuid::parse_str(&continued.task_id)
                                .map_err(|error| anyhow!("invalid continued task id: {error}"))?,
                        );
                        self.task_store
                            .get_task(&continued_task_id)
                            .await?
                            .ok_or_else(|| anyhow!("continued task not found"))?
                    } else {
                        let mut next_sequence_no = outcome.next_sequence_no;
                        self.persist_assistant_turn_and_complete_task(
                            &session_id,
                            outcome.task,
                            &mut task_events,
                            &mut next_sequence_no,
                            format!("stub-tool: {}", outcome.tool_result_message.content),
                            "tool result persisted",
                            true,
                        )
                        .await?
                        .task
                    }
                } else {
                    let planned = self
                        .transition_task_and_record_runtime_event(
                            &session_id,
                            task,
                            TaskLifecycleState::Planned,
                            "approval granted",
                            &mut task_events,
                            &mut next_sequence_no,
                        )
                        .await?;
                    let executing = self
                        .transition_task_and_record_runtime_event(
                            &session_id,
                            planned,
                            TaskLifecycleState::Executing,
                            "resuming after approval",
                            &mut task_events,
                            &mut next_sequence_no,
                        )
                        .await?;
                    self.append_runtime_event(
                        &session_id,
                        &mut next_sequence_no,
                        RuntimeEventKind::AssistantTurnCompleted,
                        serde_json::to_string(&AssistantTurnCompletedPayload {
                            assistant_text: format!(
                                "stub-approval-approved: {}",
                                approval.requested_action
                            ),
                        })?,
                    )
                    .await?;
                    self.transition_task_and_record_runtime_event(
                        &session_id,
                        executing,
                        TaskLifecycleState::Completed,
                        "approval resolution persisted",
                        &mut task_events,
                        &mut next_sequence_no,
                    )
                    .await?
                }
            }
            ApprovalRequestState::Denied => {
                if let Some(action) = parse_policy_tool_approval_action(&approval.requested_action)?
                {
                    self.append_runtime_event(
                        &session_id,
                        &mut next_sequence_no,
                        RuntimeEventKind::ToolCallCompleted,
                        serde_json::to_string(&ToolCallCompletedPayload {
                            tool_call_id: format!("denied-{}", approval.approval_request_id.0),
                            task_id: task.task_id.0.to_string(),
                            tool_name: action.tool_name,
                            outcome: ToolRuntimeOutcome::Denied.as_str().to_owned(),
                            output_json: tool_runtime_contract_output_json(
                                ToolRuntimeContractKind::ApprovalDenied,
                                "approval denied",
                                "approval denied; tool not executed",
                                approval.resolution_note.clone().unwrap_or_default(),
                                true,
                            ),
                        })?,
                    )
                    .await?;
                }
                self.append_runtime_event(
                    &session_id,
                    &mut next_sequence_no,
                    RuntimeEventKind::AssistantTurnCompleted,
                    serde_json::to_string(&AssistantTurnCompletedPayload {
                        assistant_text: format!(
                            "stub-approval-denied: {}",
                            approval.requested_action
                        ),
                    })?,
                )
                .await?;
                self.transition_task_and_record_runtime_event(
                    &session_id,
                    task,
                    TaskLifecycleState::Canceled,
                    "approval denied",
                    &mut task_events,
                    &mut next_sequence_no,
                )
                .await?
            }
            ApprovalRequestState::Pending => unreachable!(),
        };

        Ok(ApprovalResponseResult {
            approval_request_id: approval.approval_request_id.0.to_string(),
            approval_state: approval.approval_state.as_str().to_owned(),
            task_id: task.task_id.0.to_string(),
            task_lifecycle_state: task.lifecycle_state.as_str().to_owned(),
        })
    }

    async fn execute_registered_tool_request(
        &self,
        session: SessionRecord,
        executing_task: TaskRecord,
        task_events: &mut Vec<TaskEventRecord>,
        tool_prompt: ParsedToolPrompt,
        sequence_start: i64,
        completion_mode: &str,
    ) -> Result<RegisteredToolCallAppOutcome> {
        let registered_tool = self
            .tool_registry
            .get_tool(&tool_prompt.requested_tool_name)
            .await?;
        let tool_metadata = tool_metadata_for_event(registered_tool.as_ref());
        let policy_decision = self
            .policy_evaluator
            .evaluate_tool_request(ToolPolicyRequest::for_tool(
                session.workspace_id.clone(),
                session.session_id.0.to_string(),
                executing_task.task_id.0.to_string(),
                tool_prompt.requested_tool_name.clone(),
                1,
            ))
            .await?;
        self.runtime_event_store
            .append_event(RuntimeEventRecord {
                event_id: RuntimeEventId(Uuid::new_v4()),
                session_id: session.session_id.clone(),
                sequence_no: sequence_start,
                event_kind: RuntimeEventKind::PolicyDecisionRecorded,
                payload_json: serde_json::to_string(&PolicyDecisionRecordedPayload {
                    task_id: executing_task.task_id.0.to_string(),
                    tool_name: tool_prompt.requested_tool_name.clone(),
                    outcome: match policy_decision.outcome {
                        PolicyDecisionOutcome::Allow => "ALLOW".to_owned(),
                        PolicyDecisionOutcome::RequireApproval => "REQUIRE_APPROVAL".to_owned(),
                        PolicyDecisionOutcome::Deny => "DENY".to_owned(),
                    },
                    reason: policy_decision.reason.clone(),
                    tool_category: tool_metadata.category.clone(),
                    tool_scope: tool_metadata.scope.clone(),
                    tool_permission_level: tool_metadata.permission_level.clone(),
                    tool_toolset: tool_metadata.toolset.clone(),
                    tool_source: tool_metadata.source.clone(),
                    tool_availability: tool_metadata.availability.clone(),
                    requires_approval_hint: tool_metadata.requires_approval_hint,
                })?,
                recorded_at: OffsetDateTime::now_utc(),
            })
            .await?;

        if matches!(policy_decision.outcome, PolicyDecisionOutcome::Deny) {
            let mut next_sequence_no = sequence_start + 1;
            self.append_non_executed_tool_outcome(
                &session.session_id,
                &mut next_sequence_no,
                &executing_task.task_id,
                tool_prompt.requested_tool_name.clone(),
                ToolRuntimeOutcome::Rejected,
                ToolRuntimeContractKind::PolicyRejected,
                "policy rejected",
                format!("policy rejected tool: {}", tool_prompt.requested_tool_name),
                policy_decision.reason.clone(),
            )
            .await?;
            let _ = self
                .transition_task_and_record_runtime_event(
                    &session.session_id,
                    executing_task,
                    TaskLifecycleState::Failed,
                    "policy rejected tool",
                    task_events,
                    &mut next_sequence_no,
                )
                .await;
            return if tool_prompt.requested_tool_name == "echo" {
                Err(anyhow!(policy_decision.reason))
            } else {
                Err(anyhow!(
                    "policy rejected tool: {}",
                    tool_prompt.requested_tool_name
                ))
            };
        }

        let Some(_tool_spec) = registered_tool else {
            let _ = self
                .transition_task(
                    executing_task,
                    TaskLifecycleState::Failed,
                    "policy allowed missing tool registration",
                    task_events,
                )
                .await;
            return Err(anyhow!(
                "registered policy allowed unsupported tool: {}",
                tool_prompt.requested_tool_name
            ));
        };

        if matches!(
            policy_decision.outcome,
            PolicyDecisionOutcome::RequireApproval
        ) {
            let pattern_key = build_approval_pattern_key(
                LOCAL_APPROVAL_PROFILE_ID,
                &tool_prompt.requested_tool_name,
                &policy_decision.sandbox_profile_name,
                &tool_prompt.input_json,
            );
            let remembered = self
                .approval_request_store
                .find_remembered_approval_decision(LOCAL_APPROVAL_PROFILE_ID, &pattern_key)
                .await?;
            if remembered.len() == 1 && remembered[0].decision == "APPROVED" {
                let mut next_sequence_no = sequence_start + 1;
                self.append_runtime_event(
                    &session.session_id,
                    &mut next_sequence_no,
                    RuntimeEventKind::ApprovalRememberedDecisionApplied,
                    serde_json::to_string(&ApprovalRememberedDecisionAppliedPayload {
                        task_id: executing_task.task_id.0.to_string(),
                        pattern_key,
                        reason: "reused exact remembered approval".to_owned(),
                    })?,
                )
                .await?;
                let outcome = self
                    .execute_allowed_tool_request(
                        session,
                        executing_task,
                        task_events,
                        tool_prompt,
                        PolicyDecision {
                            outcome: PolicyDecisionOutcome::Allow,
                            ..policy_decision
                        },
                        next_sequence_no,
                    )
                    .await?;
                return Ok(RegisteredToolCallAppOutcome::Executed(outcome));
            }
            if !remembered.is_empty() {
                let mut next_sequence_no = sequence_start + 1;
                let reason = if remembered.len() > 1 {
                    "collision"
                } else {
                    "remembered decision not approved"
                };
                self.append_runtime_event(
                    &session.session_id,
                    &mut next_sequence_no,
                    RuntimeEventKind::ApprovalRememberedDecisionRejected,
                    serde_json::to_string(&ApprovalRememberedDecisionRejectedPayload {
                        task_id: executing_task.task_id.0.to_string(),
                        pattern_key: pattern_key.clone(),
                        reason: reason.to_owned(),
                    })?,
                )
                .await?;
                let approval = self
                    .create_policy_tool_approval(
                        &session,
                        executing_task,
                        task_events,
                        &tool_prompt,
                        &policy_decision,
                        next_sequence_no,
                        completion_mode,
                    )
                    .await?;
                return Ok(RegisteredToolCallAppOutcome::WaitingApproval(approval));
            }
            let approval = self
                .create_policy_tool_approval(
                    &session,
                    executing_task,
                    task_events,
                    &tool_prompt,
                    &policy_decision,
                    sequence_start + 1,
                    completion_mode,
                )
                .await?;
            return Ok(RegisteredToolCallAppOutcome::WaitingApproval(approval));
        }

        let outcome = self
            .execute_allowed_tool_request(
                session,
                executing_task,
                task_events,
                tool_prompt,
                policy_decision,
                sequence_start + 1,
            )
            .await?;
        Ok(RegisteredToolCallAppOutcome::Executed(outcome))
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
        match self
            .execute_registered_tool_request(
                session.clone(),
                executing_task,
                &mut task_events,
                tool_prompt,
                sequence_start,
                "tool_prompt",
            )
            .await?
        {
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

    async fn create_policy_tool_approval(
        &self,
        session: &SessionRecord,
        executing_task: TaskRecord,
        task_events: &mut Vec<TaskEventRecord>,
        tool_prompt: &ParsedToolPrompt,
        policy_decision: &PolicyDecision,
        approval_sequence_no: i64,
        completion_mode: &str,
    ) -> Result<ApprovalRequestSnapshot> {
        let now = OffsetDateTime::now_utc();
        let approval = self
            .approval_request_store
            .create_approval_request(ApprovalRequestRecord {
                approval_request_id: ApprovalRequestId(Uuid::new_v4()),
                task_id: executing_task.task_id.clone(),
                session_id: session.session_id.clone(),
                requested_action: serde_json::json!({
                    "kind": "policy_tool_approval",
                    "tool_name": tool_prompt.requested_tool_name,
                    "input_json": tool_prompt.input_json,
                    "estimated_tool_units": policy_decision.estimated_tool_units,
                    "sandbox_profile_name": policy_decision.sandbox_profile_name,
                    "completion_mode": completion_mode,
                    "provider_tool_call_id": tool_prompt.provider_tool_call_id,
                })
                .to_string(),
                reason: policy_decision.reason.clone(),
                safety_context: Some(build_policy_approval_safety_context(
                    LOCAL_APPROVAL_PROFILE_ID,
                    &self.workspace_root,
                    &tool_prompt.requested_tool_name,
                    &tool_prompt.input_json,
                    policy_decision,
                )),
                approval_pattern_key: Some(build_approval_pattern_key(
                    LOCAL_APPROVAL_PROFILE_ID,
                    &tool_prompt.requested_tool_name,
                    &policy_decision.sandbox_profile_name,
                    &tool_prompt.input_json,
                )),
                operator_explanation: Some(build_operator_explanation(
                    &tool_prompt.requested_tool_name,
                    &policy_decision.sandbox_profile_name,
                )),
                approval_state: ApprovalRequestState::Pending,
                resolution_note: None,
                created_at: now,
                updated_at: now,
                resolved_at: None,
            })
            .await?;
        let mut next_sequence_no = approval_sequence_no;
        let waiting_task = self
            .transition_task_and_record_runtime_event(
                &session.session_id,
                executing_task,
                TaskLifecycleState::WaitingApproval,
                "approval requested by policy",
                task_events,
                &mut next_sequence_no,
            )
            .await?;
        self.append_runtime_event(
            &session.session_id,
            &mut next_sequence_no,
            RuntimeEventKind::ApprovalRequired,
            serde_json::to_string(&ApprovalRequiredPayload {
                approval_request_id: approval.approval_request_id.0.to_string(),
                task_id: waiting_task.task_id.0.to_string(),
                requested_action: approval.requested_action.clone(),
                reason: approval.reason.clone(),
                command: approval
                    .safety_context
                    .as_ref()
                    .and_then(|context| context.command.clone()),
                path: approval
                    .safety_context
                    .as_ref()
                    .and_then(|context| context.path.clone()),
                workspace_root: approval
                    .safety_context
                    .as_ref()
                    .and_then(|context| context.workspace_root.clone()),
                sandbox_profile_name: approval
                    .safety_context
                    .as_ref()
                    .map(|context| context.sandbox_profile_name.clone())
                    .unwrap_or_default(),
                estimated_tool_units: approval
                    .safety_context
                    .as_ref()
                    .map(|context| context.estimated_tool_units)
                    .unwrap_or_default(),
                risk_reason: approval
                    .safety_context
                    .as_ref()
                    .map(|context| context.risk_reason.clone())
                    .unwrap_or_else(|| approval.reason.clone()),
                pattern_key: approval
                    .safety_context
                    .as_ref()
                    .map(|context| context.pattern_key.clone())
                    .unwrap_or_default(),
                operator_explanation: approval
                    .safety_context
                    .as_ref()
                    .map(|context| context.operator_explanation.clone())
                    .unwrap_or_default(),
            })?,
        )
        .await?;

        Ok(build_approval_request_snapshot(&approval))
    }

    async fn execute_allowed_tool_request(
        &self,
        session: SessionRecord,
        executing_task: TaskRecord,
        task_events: &mut Vec<TaskEventRecord>,
        tool_prompt: ParsedToolPrompt,
        policy_decision: PolicyDecision,
        sequence_start: i64,
    ) -> Result<RegisteredToolExecutionOutcome> {
        let mut next_sequence_no = sequence_start;
        let consumed_before = self
            .budget_ledger
            .get_budget_usage(BudgetUsageQuery::session(&session.session_id.0.to_string()))
            .await?
            .consumed_tool_units;
        if !self
            .session_tool_budget_limit
            .allows(consumed_before, policy_decision.estimated_tool_units)
        {
            let _ = self
                .transition_task_and_record_runtime_event(
                    &session.session_id,
                    executing_task,
                    TaskLifecycleState::Failed,
                    "tool budget exceeded",
                    task_events,
                    &mut next_sequence_no,
                )
                .await;
            return Err(anyhow!("budget exceeded for session"));
        }

        let Some(tool_spec) = self
            .tool_registry
            .get_tool(&tool_prompt.requested_tool_name)
            .await?
        else {
            let _ = self
                .transition_task_and_record_runtime_event(
                    &session.session_id,
                    executing_task,
                    TaskLifecycleState::Failed,
                    "policy allowed missing tool registration",
                    task_events,
                    &mut next_sequence_no,
                )
                .await;
            return Err(anyhow!(
                "registered policy allowed unsupported tool: {}",
                tool_prompt.requested_tool_name
            ));
        };
        let tool_metadata = tool_metadata_for_event(Some(&tool_spec));

        let sandbox_profile = self
            .sandbox_profile_catalog
            .get_sandbox_profile(&policy_decision.sandbox_profile_name)
            .await?;
        self.append_runtime_event(
            &session.session_id,
            &mut next_sequence_no,
            RuntimeEventKind::SandboxProfileSelected,
            serde_json::to_string(&SandboxProfileSelectedPayload {
                task_id: executing_task.task_id.0.to_string(),
                tool_name: tool_prompt.requested_tool_name.clone(),
                sandbox_profile_name: sandbox_profile.name.clone(),
                required_sandbox_capabilities: tool_metadata.required_sandbox_capabilities.clone(),
                tool_permission_level: tool_metadata.permission_level.clone(),
                tool_toolset: tool_metadata.toolset.clone(),
            })?,
        )
        .await?;

        let now = OffsetDateTime::now_utc();
        let mut tool_call = self
            .tool_call_store
            .create_tool_call(ToolCallRecord {
                tool_call_id: ToolCallId(Uuid::new_v4()),
                task_id: executing_task.task_id.clone(),
                session_id: session.session_id.clone(),
                tool_name: tool_prompt.requested_tool_name,
                input_json: tool_prompt.input_json,
                lifecycle_state: ToolCallLifecycleState::Requested,
                output_json: None,
                created_at: now,
                updated_at: now,
            })
            .await?;
        let waiting_task = self
            .transition_task_and_record_runtime_event(
                &session.session_id,
                executing_task,
                TaskLifecycleState::WaitingTool,
                "tool requested",
                task_events,
                &mut next_sequence_no,
            )
            .await?;
        self.observe_hook_lifecycle_best_effort(HookLifecycleEvent::PreToolUse)
            .await;
        self.append_runtime_event(
            &session.session_id,
            &mut next_sequence_no,
            RuntimeEventKind::ToolCallRequested,
            serde_json::to_string(&ToolCallRequestedPayload {
                tool_call_id: tool_call.tool_call_id.0.to_string(),
                task_id: waiting_task.task_id.0.to_string(),
                tool_name: tool_call.tool_name.clone(),
            })?,
        )
        .await?;

        tool_call.lifecycle_state = ToolCallLifecycleState::Running;
        tool_call.updated_at = OffsetDateTime::now_utc();
        tool_call = self.tool_call_store.update_tool_call(tool_call).await?;
        self.append_runtime_event(
            &session.session_id,
            &mut next_sequence_no,
            RuntimeEventKind::ToolCallStarted,
            serde_json::to_string(&ToolCallStartedPayload {
                tool_call_id: tool_call.tool_call_id.0.to_string(),
                task_id: waiting_task.task_id.0.to_string(),
                tool_name: tool_call.tool_name.clone(),
            })?,
        )
        .await?;

        let execution = match self
            .tool_executor
            .execute_tool(ToolExecutionRequest {
                tool_name: tool_call.tool_name.clone(),
                input_json: tool_call.input_json.clone(),
                context: ToolExecutionContext {
                    workspace_id: session.workspace_id.clone(),
                    session_id: session.session_id.0.to_string(),
                    task_id: waiting_task.task_id.0.to_string(),
                    workspace_root: self.workspace_root.clone(),
                    sandbox_profile,
                },
                backend: Some(tool_spec.backend.clone()),
            })
            .await
        {
            Ok(execution) => execution,
            Err(error) => {
                tool_call.lifecycle_state = ToolCallLifecycleState::Failed;
                tool_call.output_json = Some(tool_failed_output_json(error.to_string()));
                tool_call.updated_at = OffsetDateTime::now_utc();
                let failed_tool_call = match self.tool_call_store.update_tool_call(tool_call).await
                {
                    Ok(record) => record,
                    Err(_) => {
                        let _ = self
                            .transition_task_and_record_runtime_event(
                                &session.session_id,
                                waiting_task,
                                TaskLifecycleState::Failed,
                                "tool execution failed",
                                task_events,
                                &mut next_sequence_no,
                            )
                            .await;
                        return Err(error);
                    }
                };
                let _ = self
                    .append_runtime_event(
                        &session.session_id,
                        &mut next_sequence_no,
                        RuntimeEventKind::ToolCallCompleted,
                        serde_json::to_string(&ToolCallCompletedPayload {
                            tool_call_id: failed_tool_call.tool_call_id.0.to_string(),
                            task_id: waiting_task.task_id.0.to_string(),
                            tool_name: failed_tool_call.tool_name.clone(),
                            outcome: ToolRuntimeOutcome::Failed.as_str().to_owned(),
                            output_json: failed_tool_call.output_json.clone().unwrap_or_default(),
                        })
                        .unwrap_or_else(|_| "{\"error\":\"serialization failed\"}".to_owned()),
                    )
                    .await;
                self.observe_hook_lifecycle_best_effort(HookLifecycleEvent::PostToolUse)
                    .await;
                let _ = self
                    .transition_task_and_record_runtime_event(
                        &session.session_id,
                        waiting_task,
                        TaskLifecycleState::Failed,
                        "tool execution failed",
                        task_events,
                        &mut next_sequence_no,
                    )
                    .await;
                return Err(error);
            }
        };

        if let Some(error_message) =
            tool_execution_failure_message(&tool_call.tool_name, &execution)
        {
            tool_call.lifecycle_state = ToolCallLifecycleState::Failed;
            tool_call.output_json = Some(tool_failed_output_json_with_evidence(
                error_message.clone(),
                &execution.output_json,
            ));
            tool_call.updated_at = OffsetDateTime::now_utc();
            let failed_tool_call = self.tool_call_store.update_tool_call(tool_call).await?;
            self.append_runtime_event(
                &session.session_id,
                &mut next_sequence_no,
                RuntimeEventKind::ToolCallCompleted,
                serde_json::to_string(&ToolCallCompletedPayload {
                    tool_call_id: failed_tool_call.tool_call_id.0.to_string(),
                    task_id: waiting_task.task_id.0.to_string(),
                    tool_name: failed_tool_call.tool_name.clone(),
                    outcome: ToolRuntimeOutcome::Failed.as_str().to_owned(),
                    output_json: failed_tool_call.output_json.clone().unwrap_or_default(),
                })?,
            )
            .await?;
            self.observe_hook_lifecycle_best_effort(HookLifecycleEvent::PostToolUse)
                .await;
            let _ = self
                .transition_task_and_record_runtime_event(
                    &session.session_id,
                    waiting_task,
                    TaskLifecycleState::Failed,
                    "tool execution failed",
                    task_events,
                    &mut next_sequence_no,
                )
                .await;
            return Err(anyhow::anyhow!(error_message));
        }

        tool_call.lifecycle_state = ToolCallLifecycleState::Succeeded;
        tool_call.output_json = Some(execution.output_json.clone());
        tool_call.updated_at = OffsetDateTime::now_utc();
        let tool_call = self.tool_call_store.update_tool_call(tool_call).await?;
        self.append_runtime_event(
            &session.session_id,
            &mut next_sequence_no,
            RuntimeEventKind::ToolCallCompleted,
            serde_json::to_string(&ToolCallCompletedPayload {
                tool_call_id: tool_call.tool_call_id.0.to_string(),
                task_id: waiting_task.task_id.0.to_string(),
                tool_name: tool_call.tool_name.clone(),
                outcome: tool_call.lifecycle_state.as_str().to_owned(),
                output_json: execution.output_json.clone(),
            })?,
        )
        .await?;
        self.observe_hook_lifecycle_best_effort(HookLifecycleEvent::PostToolUse)
            .await;

        let charge = BudgetChargeRecord {
            budget_charge_id: BudgetChargeId(Uuid::new_v4()),
            workspace_id: session.workspace_id.clone(),
            session_id: session.session_id.0.to_string(),
            task_id: waiting_task.task_id.0.to_string(),
            tool_name: tool_call.tool_name.clone(),
            tool_units: policy_decision.estimated_tool_units,
            created_at: OffsetDateTime::now_utc(),
        };
        self.budget_ledger.record_budget_charge(charge).await?;
        self.append_runtime_event(
            &session.session_id,
            &mut next_sequence_no,
            RuntimeEventKind::BudgetCharged,
            serde_json::to_string(&BudgetChargedPayload {
                task_id: waiting_task.task_id.0.to_string(),
                tool_name: tool_call.tool_name.clone(),
                tool_units: policy_decision.estimated_tool_units,
                consumed_tool_units: consumed_before + policy_decision.estimated_tool_units,
                tool_toolset: tool_metadata.toolset.clone(),
                tool_source: tool_metadata.source.clone(),
                default_compaction_rule: tool_metadata.default_compaction_rule.clone(),
            })?,
        )
        .await?;

        let waiting_task_id = waiting_task.task_id.clone();
        let executing_task = self
            .transition_task_and_record_runtime_event(
                &session.session_id,
                waiting_task,
                TaskLifecycleState::Executing,
                "tool execution finished",
                task_events,
                &mut next_sequence_no,
            )
            .await?;
        let compacted_output_json = self
            .compact_tool_output_for_replay(
                &session,
                &waiting_task_id,
                &tool_call,
                &execution.output_json,
            )
            .await?;
        Ok(RegisteredToolExecutionOutcome {
            task: executing_task,
            tool_result_message: ModelMessage::tool(
                tool_prompt
                    .provider_tool_call_id
                    .unwrap_or_else(|| tool_call.tool_call_id.0.to_string()),
                Some(tool_call.tool_name.clone()),
                compacted_output_json,
            ),
            next_sequence_no,
        })
    }

    async fn execute_approval_prompt(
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
                serde_json::to_string(&ApprovalRequiredPayload {
                    approval_request_id: approval.approval_request_id.0.to_string(),
                    task_id: waiting_task.task_id.0.to_string(),
                    requested_action: approval.requested_action.clone(),
                    reason: approval.reason.clone(),
                    command: None,
                    path: None,
                    workspace_root: None,
                    sandbox_profile_name: String::new(),
                    estimated_tool_units: 0,
                    risk_reason: approval.reason.clone(),
                    pattern_key: String::new(),
                    operator_explanation: String::new(),
                })?,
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

    async fn register_background_prompt(
        &self,
        session: SessionRecord,
        planned_task: TaskRecord,
        job_type: String,
        payload_json: String,
        sequence_start: i64,
    ) -> Result<SubmitPromptResult> {
        let now = OffsetDateTime::now_utc();
        // Arm the job only after the scheduled runtime event is persisted, so the
        // service scheduler cannot pick it up before the session event log records
        // that the job was registered.
        let background_job = self
            .background_job_store
            .create_background_job(BackgroundJobRecord {
                background_job_id: BackgroundJobId(Uuid::new_v4()),
                task_id: planned_task.task_id.clone(),
                session_id: session.session_id.clone(),
                job_type,
                payload_json,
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
        let scheduled_event = self
            .runtime_event_store
            .append_event(RuntimeEventRecord {
                event_id: RuntimeEventId(Uuid::new_v4()),
                session_id: session.session_id.clone(),
                sequence_no: sequence_start,
                event_kind: RuntimeEventKind::BackgroundJobScheduled,
                payload_json: serde_json::to_string(&BackgroundJobScheduledPayload {
                    background_job_id: background_job.background_job_id.0.to_string(),
                    task_id: planned_task.task_id.0.to_string(),
                    job_type: background_job.job_type.clone(),
                    due_at: format_rfc3339(background_job.due_at)?,
                })?,
                recorded_at: now,
            })
            .await?;
        let mut armed_background_job = background_job.clone();
        armed_background_job.due_at = now;
        armed_background_job.updated_at = now;
        let armed_background_job = self
            .background_job_store
            .update_background_job(armed_background_job)
            .await?;
        Ok(SubmitPromptResult {
            session_id: session.session_id.0.to_string(),
            lifecycle_state: session.lifecycle_state.as_str().to_owned(),
            workspace_id: session.workspace_id,
            assistant_text: String::new(),
            runtime_event_count: sequence_start as usize,
            last_event_type: Some(scheduled_event.event_kind.as_str().to_owned()),
            task_id: planned_task.task_id.0.to_string(),
            task_lifecycle_state: planned_task.lifecycle_state.as_str().to_owned(),
            approval_request_id: None,
            approval_request_state: None,
            background_job_id: Some(armed_background_job.background_job_id.0.to_string()),
            background_job_state: Some(armed_background_job.lifecycle_state.as_str().to_owned()),
        })
    }

    async fn execute_background_job(&self, job: BackgroundJobRecord) -> Result<bool> {
        let Some(task) = self.task_store.get_task(&job.task_id).await? else {
            return Err(anyhow!("task not found for background job"));
        };

        let mut task_events = self
            .task_event_store
            .list_task_events(&task.task_id)
            .await?;
        let mut next_sequence_no = self
            .runtime_event_store
            .list_session_events(&job.session_id)
            .await?
            .len() as i64
            + 1;

        let mut running_job = job;
        running_job.lifecycle_state = BackgroundJobLifecycleState::Running;
        running_job.updated_at = OffsetDateTime::now_utc();
        running_job.started_at = Some(running_job.updated_at);
        let running_job = self
            .background_job_store
            .update_background_job(running_job)
            .await?;
        self.append_runtime_event(
            &running_job.session_id,
            &mut next_sequence_no,
            RuntimeEventKind::BackgroundJobStarted,
            serde_json::to_string(&BackgroundJobStartedPayload {
                background_job_id: running_job.background_job_id.0.to_string(),
                task_id: running_job.task_id.0.to_string(),
                job_type: running_job.job_type.clone(),
            })?,
        )
        .await?;

        let executing_task = self
            .transition_task_and_record_runtime_event(
                &running_job.session_id,
                task,
                TaskLifecycleState::Executing,
                "background job started",
                &mut task_events,
                &mut next_sequence_no,
            )
            .await?;

        let failed = match execute_deterministic_background_job(&running_job) {
            Ok((assistant_text, output_json)) => {
                self.append_runtime_event(
                    &running_job.session_id,
                    &mut next_sequence_no,
                    RuntimeEventKind::AssistantTurnCompleted,
                    serde_json::to_string(&AssistantTurnCompletedPayload { assistant_text })?,
                )
                .await?;

                self.transition_task_and_record_runtime_event(
                    &running_job.session_id,
                    executing_task,
                    TaskLifecycleState::Completed,
                    "background job completed",
                    &mut task_events,
                    &mut next_sequence_no,
                )
                .await?;

                let mut succeeded_job = running_job;
                succeeded_job.lifecycle_state = BackgroundJobLifecycleState::Succeeded;
                succeeded_job.output_json = Some(output_json.clone());
                succeeded_job.last_error = None;
                succeeded_job.updated_at = OffsetDateTime::now_utc();
                succeeded_job.finished_at = Some(succeeded_job.updated_at);
                let succeeded_job = self
                    .background_job_store
                    .update_background_job(succeeded_job)
                    .await?;

                self.append_runtime_event(
                    &succeeded_job.session_id,
                    &mut next_sequence_no,
                    RuntimeEventKind::BackgroundJobCompleted,
                    serde_json::to_string(&BackgroundJobCompletedPayload {
                        background_job_id: succeeded_job.background_job_id.0.to_string(),
                        outcome: succeeded_job.lifecycle_state.as_str().to_owned(),
                        output_json,
                    })?,
                )
                .await?;
                false
            }
            Err(error) => {
                let error_message = error.to_string();
                self.transition_task_and_record_runtime_event(
                    &running_job.session_id,
                    executing_task,
                    TaskLifecycleState::Failed,
                    "background job failed",
                    &mut task_events,
                    &mut next_sequence_no,
                )
                .await?;

                let mut failed_job = running_job;
                failed_job.lifecycle_state = BackgroundJobLifecycleState::Failed;
                failed_job.last_error = Some(error_message.clone());
                failed_job.output_json = None;
                failed_job.updated_at = OffsetDateTime::now_utc();
                failed_job.finished_at = Some(failed_job.updated_at);
                let failed_job = self
                    .background_job_store
                    .update_background_job(failed_job)
                    .await?;

                self.append_runtime_event(
                    &failed_job.session_id,
                    &mut next_sequence_no,
                    RuntimeEventKind::BackgroundJobCompleted,
                    serde_json::to_string(&BackgroundJobCompletedPayload {
                        background_job_id: failed_job.background_job_id.0.to_string(),
                        outcome: failed_job.lifecycle_state.as_str().to_owned(),
                        output_json: json!({ "error": error_message }).to_string(),
                    })?,
                )
                .await?;
                true
            }
        };

        Ok(failed)
    }

    async fn build_task_runtime_snapshot(&self, task: TaskRecord) -> Result<TaskRuntimeSnapshot> {
        let events = self
            .task_event_store
            .list_task_events(&task.task_id)
            .await?;
        let latest_approval = self
            .approval_request_store
            .get_latest_approval_for_task(&task.task_id)
            .await?;
        let latest_background_job = self
            .background_job_store
            .list_task_background_jobs(&task.task_id)
            .await?
            .into_iter()
            .last();
        Ok(build_task_snapshot(
            &task,
            &events,
            latest_approval.as_ref(),
            latest_background_job.as_ref(),
        ))
    }

    async fn transition_task(
        &self,
        task: TaskRecord,
        next: TaskLifecycleState,
        reason: &str,
        task_events: &mut Vec<TaskEventRecord>,
    ) -> Result<TaskRecord> {
        if !task.lifecycle_state.can_transition_to(next.clone()) {
            return Err(anyhow!("invalid task transition"));
        }

        let previous = task.lifecycle_state.as_str().to_owned();
        let mut updated = task;
        updated.lifecycle_state = next.clone();
        updated.updated_at = OffsetDateTime::now_utc();
        let updated = self.task_store.update_task(updated).await?;
        let event = self
            .task_event_store
            .append_task_event(TaskEventRecord {
                event_id: TaskEventId(Uuid::new_v4()),
                task_id: updated.task_id.clone(),
                sequence_no: task_events.len() as i64 + 1,
                event_kind: TaskEventKind::TaskTransitioned,
                payload_json: serde_json::to_string(&TaskTransitionedPayload {
                    from_state: previous,
                    to_state: next.as_str().to_owned(),
                    reason: reason.to_owned(),
                })?,
                recorded_at: OffsetDateTime::now_utc(),
            })
            .await?;
        task_events.push(event);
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

fn build_session_snapshot(
    session: &SessionRecord,
    events: &[RuntimeEventRecord],
    latest_task: Option<&TaskRecord>,
    latest_approval: Option<&ApprovalRequestRecord>,
    latest_background_job: Option<&BackgroundJobRecord>,
) -> SessionRuntimeSnapshot {
    SessionRuntimeSnapshot {
        session_id: session.session_id.0.to_string(),
        lifecycle_state: session.lifecycle_state.as_str().to_owned(),
        workspace_id: session.workspace_id.clone(),
        runtime_event_count: events.len(),
        last_event_type: events
            .last()
            .map(|event| event.event_kind.as_str().to_owned()),
        latest_task_id: latest_task.map(|task| task.task_id.0.to_string()),
        latest_task_lifecycle_state: latest_task
            .map(|task| task.lifecycle_state.as_str().to_owned()),
        latest_approval_request_id: latest_approval
            .map(|approval| approval.approval_request_id.0.to_string()),
        latest_approval_request_state: latest_approval
            .map(|approval| approval.approval_state.as_str().to_owned()),
        latest_background_job_id: latest_background_job
            .map(|background_job| background_job.background_job_id.0.to_string()),
        latest_background_job_state: latest_background_job
            .map(|background_job| background_job.lifecycle_state.as_str().to_owned()),
    }
}

fn build_channel_snapshot(channel: Channel) -> ChannelSnapshot {
    ChannelSnapshot {
        adapter_id: channel.adapter_id,
        kind: channel.kind.as_str().to_owned(),
        state: channel.state.as_str().to_owned(),
        risk_class: channel.risk_class.as_str().to_owned(),
        capabilities: channel
            .capabilities
            .into_iter()
            .map(|capability| capability.as_str().to_owned())
            .collect(),
    }
}

fn build_channel_thread_binding_snapshot(
    binding: ChannelThreadBinding,
    adapter_id: String,
) -> ChannelThreadBindingSnapshot {
    ChannelThreadBindingSnapshot {
        thread_binding_id: binding.thread_binding_id.0.to_string(),
        adapter_id,
        external_thread_id: binding.external_thread_id,
        session_id: binding.session_id.0.to_string(),
        state: binding.state.as_str().to_owned(),
    }
}

fn build_channel_binding_decision_snapshot(
    decision: ChannelBindingDecision,
    adapter_id: String,
) -> Result<ChannelBindingDecisionSnapshot> {
    Ok(ChannelBindingDecisionSnapshot {
        binding_decision_id: decision.binding_decision_id.0.to_string(),
        adapter_id,
        external_user_id: decision.external_user_id,
        external_thread_id: decision.external_thread_id,
        decision_kind: decision.decision_kind.as_str().to_owned(),
        reason: decision.reason,
        operator_id: decision.operator_id,
        created_at: format_rfc3339(decision.created_at)?,
    })
}

fn build_channel_ingress_diagnostic_snapshot(
    diagnostic: ChannelIngressDiagnostic,
    adapter_id: String,
    binding_state: String,
) -> Result<ChannelIngressDiagnosticSnapshot> {
    Ok(ChannelIngressDiagnosticSnapshot {
        ingress_diagnostic_id: diagnostic.ingress_diagnostic_id.0.to_string(),
        adapter_id,
        external_message_id: diagnostic.external_message_id,
        external_thread_id: diagnostic.external_thread_id,
        external_user_id: diagnostic.external_user_id,
        binding_state,
        duplicate_reason: diagnostic.duplicate_reason,
        out_of_order_reason: diagnostic.out_of_order_reason,
        attachment_skipped_reason: diagnostic.attachment_skipped_reason,
        payload_hash: diagnostic.payload_hash,
        cursor: diagnostic.cursor,
        received_at: format_rfc3339(diagnostic.received_at)?,
        normalized_at: format_rfc3339(diagnostic.normalized_at)?,
        binding_decision_id: diagnostic.binding_decision_id.map(|id| id.0.to_string()),
    })
}

fn build_memory_snapshot(memory: MemoryRecord) -> MemorySnapshot {
    MemorySnapshot {
        memory_id: memory.memory_id.0.to_string(),
        scope: memory.scope.as_str().to_owned(),
        workspace_id: memory.workspace_id,
        session_id: memory.session_id.map(|id| id.0.to_string()),
        source_task_id: memory.source_task_id.map(|id| id.0.to_string()),
        title: memory.title,
        content: memory.content,
    }
}

fn build_memory_evidence_snapshot(chunk: MemoryEvidenceChunk) -> MemoryEvidenceSnapshot {
    MemoryEvidenceSnapshot {
        chunk_id: chunk.chunk_id.0,
        workspace_id: chunk.workspace_id,
        normalized_content: chunk.normalized_content,
        chunk_index: chunk.chunk_index,
        score: chunk.score,
        lifecycle_state: chunk.lifecycle_state.as_str().to_owned(),
        review_state: chunk.review_state.as_str().to_owned(),
        source_kind: chunk.provenance.source_kind.as_str().to_owned(),
        source_identity: chunk.provenance.source_identity,
        source_session_id: chunk
            .provenance
            .source_session_id
            .map(|id| id.0.to_string()),
        source_task_id: chunk.provenance.source_task_id.map(|id| id.0.to_string()),
        source_goal_id: chunk.provenance.source_goal_id,
    }
}

fn build_schedule_intent_snapshot(intent: ScheduleIntent) -> Result<ScheduleIntentSnapshot> {
    build_schedule_intent_snapshot_with_trigger_state(intent, false)
}

fn build_schedule_intent_snapshot_with_trigger_state(
    intent: ScheduleIntent,
    watch_trigger_created: bool,
) -> Result<ScheduleIntentSnapshot> {
    Ok(ScheduleIntentSnapshot {
        schedule_intent_id: intent.schedule_intent_id.0.to_string(),
        workspace_id: intent.workspace_id,
        goal_id: intent
            .goal_id
            .map(|goal_id| goal_id.0.to_string())
            .unwrap_or_default(),
        goal_proposal: intent.goal_proposal,
        action_summary: intent.action_summary,
        recurrence_kind: intent.recurrence.kind().to_owned(),
        recurrence_summary: intent.recurrence.summary(),
        timezone: intent.timezone,
        next_due_at: format_rfc3339(intent.next_due_at)?,
        target_action: intent.target_action.as_str().to_owned(),
        target_channel_id: intent.target_channel_id.unwrap_or_default(),
        allowed_tools: intent.allowed_tools,
        required_autonomy_level: intent.required_autonomy_level.as_str().to_owned(),
        source_text: intent.source_text,
        prompt_guard_verdict: intent.prompt_guard_verdict,
        state: intent.state.as_str().to_owned(),
        review_state: intent.review_state.as_str().to_owned(),
        review_note: intent.review_note,
        blocked_reason: intent.blocked_reason,
        cancel_reason: intent.cancel_reason,
        watch_trigger_created,
        created_at: format_rfc3339(intent.created_at)?,
        updated_at: format_rfc3339(intent.updated_at)?,
    })
}

fn build_schedule_intent_diagnostics(
    intents: Vec<ScheduleIntent>,
) -> Result<ScheduleIntentDiagnostics> {
    let pending_count = intents
        .iter()
        .filter(|intent| {
            matches!(
                intent.state.as_str(),
                "PENDING_REVIEW" | "REVIEW_NEEDED" | "CLARIFICATION_NEEDED"
            )
        })
        .count() as u32;
    let latest = intents.first();
    Ok(ScheduleIntentDiagnostics {
        count: intents.len() as u32,
        pending_count,
        latest_id: latest.map(|intent| intent.schedule_intent_id.0.to_string()),
        latest_state: latest.map(|intent| intent.state.as_str().to_owned()),
        latest_next_due_at: latest
            .map(|intent| format_rfc3339(intent.next_due_at))
            .transpose()?,
        degraded_reason: latest.and_then(|intent| {
            if !intent.blocked_reason.trim().is_empty() {
                Some(intent.blocked_reason.clone())
            } else if !intent.review_note.trim().is_empty()
                && intent.state.as_str() != "PENDING_REVIEW"
            {
                Some(intent.review_note.clone())
            } else {
                None
            }
        }),
    })
}

fn build_recurring_trigger_diagnostics(
    triggers: Vec<WatchTrigger>,
    now: OffsetDateTime,
) -> Result<RecurringTriggerDiagnostics> {
    let recurring = triggers
        .into_iter()
        .filter(|trigger| trigger.is_recurring())
        .collect::<Vec<_>>();
    let due_count = recurring
        .iter()
        .filter(|trigger| {
            trigger.state == WatchTriggerState::Active
                && trigger.due_at.is_some_and(|due_at| due_at <= now)
        })
        .count() as u32;
    let latest = recurring.first();
    Ok(RecurringTriggerDiagnostics {
        count: recurring.len() as u32,
        due_count,
        latest_id: latest.map(|trigger| trigger.watch_trigger_id.0.to_string()),
        latest_next_due_at: latest
            .and_then(|trigger| trigger.next_due_at)
            .map(format_rfc3339)
            .transpose()?,
        latest_last_fired_at: latest
            .and_then(|trigger| trigger.last_fired_at)
            .map(format_rfc3339)
            .transpose()?,
        latest_gate_policy: latest.map(|trigger| trigger.scheduler_gate_policy.as_str().to_owned()),
        latest_gate_reason: latest.and_then(|trigger| {
            trigger
                .scheduler_gate_reason
                .as_ref()
                .map(|reason| reason.as_str().to_owned())
        }),
        degraded_reason: latest.and_then(|trigger| {
            if !trigger.degraded_reason.trim().is_empty() {
                Some(trigger.degraded_reason.clone())
            } else if trigger.scheduler_gate_policy == SchedulerGatePolicy::Paused {
                Some("scheduler gate paused".to_owned())
            } else if trigger.scheduler_gate_policy == SchedulerGatePolicy::Throttled {
                Some("scheduler gate throttled".to_owned())
            } else {
                None
            }
        }),
    })
}

fn build_scheduled_automation_diagnostics(
    runs: Vec<ScheduledAutomationRun>,
) -> ScheduledAutomationDiagnostics {
    let latest = runs.first();
    ScheduledAutomationDiagnostics {
        count: runs.len() as u32,
        latest_run_id: latest.map(|run| run.scheduled_automation_run_id.0.to_string()),
        latest_state: latest.map(|run| run.state.as_str().to_owned()),
        latest_kind: latest.map(|run| run.kind.as_str().to_owned()),
        latest_autonomy_decision_kind: latest.map(|run| run.autonomy_decision_kind.clone()),
        latest_delivery_attempt_id: latest.and_then(|run| run.delivery_attempt_id.clone()),
        latest_tool_call_id: latest.and_then(|run| run.tool_call_id.clone()),
        latest_approval_request_id: latest.and_then(|run| run.approval_request_id.clone()),
        degraded_reason: latest.and_then(|run| {
            if !run.degraded_reason.trim().is_empty() {
                Some(run.degraded_reason.clone())
            } else if !run.blocked_reason.trim().is_empty() {
                Some(run.blocked_reason.clone())
            } else if matches!(
                run.state,
                ScheduledAutomationRunState::Blocked | ScheduledAutomationRunState::Degraded
            ) {
                Some(format!(
                    "scheduled automation {}",
                    run.state.as_str().to_ascii_lowercase()
                ))
            } else {
                None
            }
        }),
    }
}

fn build_learning_intent_diagnostics_from_session(
    snapshot: &SessionDiagnosticsSnapshot,
) -> LearningIntentDiagnostics {
    LearningIntentDiagnostics {
        count: snapshot.learning_intent_count.unwrap_or_default(),
        pending_count: snapshot.pending_learning_intent_count.unwrap_or_default(),
        latest_kind: snapshot.latest_learning_intent_kind.clone(),
        latest_state: snapshot.latest_learning_intent_state.clone(),
        latest_route_target: snapshot.latest_learning_route_target.clone(),
        degraded_reason: snapshot.learning_degraded_reason.clone(),
    }
}

fn build_learning_intent_diagnostics(intents: Vec<LearningIntent>) -> LearningIntentDiagnostics {
    let latest = intents.last();
    LearningIntentDiagnostics {
        count: intents.len() as u32,
        pending_count: intents
            .iter()
            .filter(|intent| intent.review_state == LearningIntentReviewState::PendingReview)
            .count() as u32,
        latest_kind: latest.map(|intent| intent.kind.as_str().to_owned()),
        latest_state: latest.map(|intent| intent.review_state.as_str().to_owned()),
        latest_route_target: latest.and_then(|intent| {
            intent
                .route_result
                .as_ref()
                .map(|route| route.target.as_str().to_owned())
        }),
        degraded_reason: latest.and_then(|intent| {
            intent
                .route_result
                .as_ref()
                .and_then(|route| route.degraded_reason.clone())
        }),
    }
}

fn build_prompt_guard_diagnostics(events: &[RuntimeEventRecord]) -> PromptGuardDiagnostics {
    events
        .iter()
        .rev()
        .find(|event| event.event_kind == RuntimeEventKind::PromptGuardVerdictRecorded)
        .and_then(|event| {
            serde_json::from_str::<PromptGuardVerdictRecordedPayload>(&event.payload_json).ok()
        })
        .map(|payload| PromptGuardDiagnostics {
            latest_verdict: Some(payload.outcome),
            latest_reason_code: Some(payload.reason_code),
            degraded_reason: None,
        })
        .unwrap_or_default()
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

fn build_interrupt_snapshot(
    session: &SessionRecord,
    events: &[RuntimeEventRecord],
) -> InterruptSessionResult {
    InterruptSessionResult {
        session_id: session.session_id.0.to_string(),
        lifecycle_state: session.lifecycle_state.as_str().to_owned(),
        workspace_id: session.workspace_id.clone(),
        runtime_event_count: events.len(),
        last_event_type: events
            .last()
            .map(|event| event.event_kind.as_str().to_owned()),
    }
}

fn build_task_snapshot(
    task: &TaskRecord,
    events: &[TaskEventRecord],
    latest_approval: Option<&ApprovalRequestRecord>,
    latest_background_job: Option<&BackgroundJobRecord>,
) -> TaskRuntimeSnapshot {
    TaskRuntimeSnapshot {
        task_id: task.task_id.0.to_string(),
        session_id: task.session_id.0.to_string(),
        lifecycle_state: task.lifecycle_state.as_str().to_owned(),
        workspace_id: task.workspace_id.clone(),
        input_text: task.input_text.clone(),
        task_event_count: events.len(),
        last_event_type: events
            .last()
            .map(|event| event.event_kind.as_str().to_owned()),
        latest_approval_request_id: latest_approval
            .map(|approval| approval.approval_request_id.0.to_string()),
        latest_approval_request_state: latest_approval
            .map(|approval| approval.approval_state.as_str().to_owned()),
        latest_background_job_id: latest_background_job
            .map(|job| job.background_job_id.0.to_string()),
        latest_background_job_state: latest_background_job
            .map(|job| job.lifecycle_state.as_str().to_owned()),
    }
}

fn autonomy_rank(level: &AutonomyLevel) -> u8 {
    match level {
        AutonomyLevel::ObserveOnly => 0,
        AutonomyLevel::DraftOnly => 1,
        AutonomyLevel::AskBeforeAction => 2,
        AutonomyLevel::ScopedAutoAction => 3,
    }
}

fn detect_attachment_skipped_reason(attachments_json: &str) -> Option<String> {
    let attachments = serde_json::from_str::<serde_json::Value>(attachments_json).ok()?;
    let array = attachments.as_array()?;
    for attachment in array {
        let content_type = attachment
            .get("content_type")
            .and_then(|value| value.as_str())
            .unwrap_or("");
        if matches!(
            content_type,
            "application/octet-stream" | "image/png" | "image/jpeg"
        ) {
            return Some(format!("unsupported attachment: {content_type}"));
        }
    }
    None
}

fn derive_binding_state(
    identity_binding: Option<&ChannelIdentityBinding>,
    thread_binding: Option<&ChannelThreadBinding>,
) -> String {
    if matches!(
        thread_binding.map(|binding| &binding.state),
        Some(ChannelThreadBindingState::Rejected)
    ) || matches!(
        identity_binding.map(|binding| &binding.state),
        Some(ChannelIdentityBindingState::Rejected)
    ) {
        return "REJECTED".to_owned();
    }
    if matches!(
        thread_binding.map(|binding| &binding.state),
        Some(ChannelThreadBindingState::Active)
    ) && matches!(
        identity_binding.map(|binding| &binding.state),
        Some(ChannelIdentityBindingState::Active)
    ) {
        return "ACTIVE".to_owned();
    }
    if identity_binding.is_some() || thread_binding.is_some() {
        return "REVIEW_NEEDED".to_owned();
    }
    "UNBOUND".to_owned()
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

fn sanitize_memory_recall_citations(
    citations: &[MemoryRecallCitationPayload],
) -> Vec<MemoryRecallCitationPayload> {
    citations
        .iter()
        .map(|citation| MemoryRecallCitationPayload {
            memory_id: sanitize_diagnostic_note(&citation.memory_id),
            scope: sanitize_diagnostic_note(&citation.scope),
            score: citation.score,
            reason: sanitize_diagnostic_note(&citation.reason),
            matched_terms: citation
                .matched_terms
                .iter()
                .map(|term| sanitize_diagnostic_note(term))
                .collect(),
            title: sanitize_diagnostic_note(&citation.title),
            updated_at: sanitize_diagnostic_note(&citation.updated_at),
            degraded_reason: citation
                .degraded_reason
                .as_ref()
                .map(|reason| sanitize_diagnostic_note(reason)),
        })
        .collect()
}

fn normalize_provider_error(error: &anyhow::Error) -> zen_agent_domain::NormalizedProviderError {
    if let Some(normalized) = error.downcast_ref::<zen_agent_domain::NormalizedProviderError>() {
        return normalized.clone();
    }

    let message = error.to_string();
    if message.contains("missing api key env value") {
        zen_agent_domain::NormalizedProviderError::auth_missing(
            message.rsplit(' ').next().unwrap_or("OPENAI_API_KEY"),
        )
    } else if message.contains("provider auth:") {
        zen_agent_domain::NormalizedProviderError::auth_rejected(401)
    } else if message.contains("provider timeout:") {
        zen_agent_domain::NormalizedProviderError::timeout(message)
    } else if message.contains("provider http:") {
        zen_agent_domain::NormalizedProviderError::http_error(message)
    } else if message.contains("provider schema mismatch:") {
        zen_agent_domain::NormalizedProviderError::schema_mismatch(message)
    } else if message.contains("unsupported provider capability") {
        zen_agent_domain::NormalizedProviderError::unsupported_capability(message)
    } else if zen_agent_domain::NormalizedProviderError::is_prompt_too_long_message(&message) {
        zen_agent_domain::NormalizedProviderError::prompt_too_long(message)
    } else {
        zen_agent_domain::NormalizedProviderError::unknown(message)
    }
}

fn latest_context_payload(events: &[RuntimeEventRecord]) -> Option<ContextSignalEmittedPayload> {
    events
        .iter()
        .rev()
        .find(|event| event.event_kind == RuntimeEventKind::ContextSignalEmitted)
        .and_then(|event| {
            serde_json::from_str::<ContextSignalEmittedPayload>(&event.payload_json).ok()
        })
}

fn latest_model_call_started_payload(
    events: &[RuntimeEventRecord],
) -> Option<ModelCallStartedPayload> {
    events
        .iter()
        .rev()
        .find(|event| event.event_kind == RuntimeEventKind::ModelCallStarted)
        .and_then(|event| serde_json::from_str::<ModelCallStartedPayload>(&event.payload_json).ok())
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

fn thinking_delta_count(events: &[RuntimeEventRecord]) -> u32 {
    events
        .iter()
        .filter(|event| event.event_kind == RuntimeEventKind::AssistantThinkingDelta)
        .count() as u32
}

fn thinking_event_summary(events: &[RuntimeEventRecord]) -> Option<String> {
    let count = thinking_delta_count(events);
    if count == 0 {
        return None;
    }
    let latest_index = events.iter().rev().find_map(|event| {
        if event.event_kind != RuntimeEventKind::AssistantThinkingDelta {
            return None;
        }
        serde_json::from_str::<AssistantThinkingDeltaPayload>(&event.payload_json)
            .ok()
            .map(|payload| payload.delta_index)
    });
    Some(format!(
        "thinking_deltas={count} latest_delta_index={}",
        latest_index.unwrap_or_default()
    ))
}

fn provider_usage_summary(events: &[RuntimeEventRecord]) -> Option<String> {
    latest_provider_usage_payload(events).map(|payload| {
        format!(
            "{}/{} input={} output={} total={}",
            payload.provider,
            payload.model,
            option_u32_label(payload.input_tokens),
            option_u32_label(payload.output_tokens),
            option_u32_label(payload.total_tokens)
        )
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

fn provider_cost_summary(events: &[RuntimeEventRecord]) -> Option<String> {
    events.iter().rev().find_map(|event| {
        if event.event_kind != RuntimeEventKind::ProviderCostEstimated {
            return None;
        }
        let payload: ProviderCostEstimatedPayload =
            serde_json::from_str(&event.payload_json).ok()?;
        Some(format!(
            "{}/{} state={} currency={} total_microunits={} reason={}",
            payload.provider,
            payload.model,
            payload.state,
            if payload.currency.is_empty() {
                "unknown"
            } else {
                payload.currency.as_str()
            },
            option_u64_label(payload.total_microunits),
            payload.reason
        ))
    })
}

fn option_u32_label(value: Option<u32>) -> String {
    value
        .map(|value| value.to_string())
        .unwrap_or_else(|| "unknown".to_owned())
}

fn option_u64_label(value: Option<u64>) -> String {
    value
        .map(|value| value.to_string())
        .unwrap_or_else(|| "unknown".to_owned())
}

fn latest_channel_prompt_evidence(
    events: &[RuntimeEventRecord],
    task_id: Option<&str>,
) -> Option<ChannelPromptEvidenceSnapshot> {
    events.iter().rev().find_map(|event| {
        if event.event_kind != RuntimeEventKind::ChannelPromptEvidenceRecorded {
            return None;
        }
        let payload: ChannelPromptEvidenceRecordedPayload =
            serde_json::from_str(&event.payload_json).ok()?;
        if task_id.is_some_and(|expected| payload.task_id != expected) {
            return None;
        }
        Some(ChannelPromptEvidenceSnapshot {
            task_id: payload.task_id,
            adapter_id: payload.adapter_id,
            channel_kind: payload.channel_kind,
            risk_class: payload.risk_class,
            external_message_id: payload.external_message_id,
            external_thread_id: payload.external_thread_id,
            external_user_id: payload.external_user_id,
            identity_binding_id: payload.identity_binding_id,
            thread_binding_id: payload.thread_binding_id,
            binding_state: payload.binding_state,
            attachment_skipped_reason: payload.attachment_skipped_reason,
            ingress_diagnostic_id: payload.ingress_diagnostic_id,
            source_ingress_event_id: payload.source_ingress_event_id,
        })
    })
}

fn latest_draft_follow_up_resume(
    events: &[RuntimeEventRecord],
    draft_task_id: Option<&str>,
) -> Option<DraftFollowUpResumeSnapshot> {
    events
        .iter()
        .rev()
        .find_map(|event| match event.event_kind {
            RuntimeEventKind::DraftFollowUpResumeCreated => {
                let payload: DraftFollowUpResumeCreatedPayload =
                    serde_json::from_str(&event.payload_json).ok()?;
                if draft_task_id.is_some_and(|expected| payload.draft_task_id != expected) {
                    return None;
                }
                Some(DraftFollowUpResumeSnapshot {
                    follow_up_task_id: payload.follow_up_task_id,
                    goal_id: payload.goal_id,
                    source_session_id: payload.source_session_id,
                    draft_task_id: payload.draft_task_id,
                    status: "DRAFT_CREATED".to_owned(),
                    autonomy_decision_kind: payload.autonomy_decision_kind,
                    blocked_reason: String::new(),
                    delegation_scope_id: payload.delegation_scope_id.unwrap_or_default(),
                    channel_adapter_id: payload.channel_adapter_id.unwrap_or_default(),
                    external_thread_id: payload.external_thread_id.unwrap_or_default(),
                    source_channel_message_id: payload
                        .source_channel_message_id
                        .unwrap_or_default(),
                    trigger_evidence: payload.trigger_evidence,
                })
            }
            _ => None,
        })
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

fn build_latest_failure_chain(
    provider_error: Option<&ProviderErrorClassifiedPayload>,
    latest_tool: Option<&LatestToolOutcomeProjection>,
) -> Option<String> {
    let provider_segment = provider_error.map(|error| {
        let note = non_empty_string(error.operator_note.clone())
            .map(|note| format!(" note={note}"))
            .unwrap_or_default();
        format!(
            "provider_error: {} provider={} model={}{}",
            error.category, error.provider, error.model, note
        )
    });
    let tool_segment = latest_tool
        .filter(|tool| {
            tool.outcome.eq_ignore_ascii_case("FAILED")
                || tool.contract_kind.as_deref() == Some("tool_failed")
        })
        .map(format_latest_tool_failure_segment);

    match (provider_segment, tool_segment) {
        (Some(provider), Some(tool)) => Some(format!("latest_failure_chain: {provider} -> {tool}")),
        (Some(provider), None) => Some(format!("latest_failure_chain: {provider}")),
        (None, Some(tool)) => Some(format!("latest_failure_chain: {tool}")),
        (None, None) => None,
    }
}

fn format_latest_tool_failure_segment(tool: &LatestToolOutcomeProjection) -> String {
    let contract = tool
        .contract_kind
        .as_deref()
        .map(|kind| format!(" contract={kind}"))
        .unwrap_or_default();
    format!(
        "latest tool: {} outcome={}{}",
        tool.tool_name, tool.outcome, contract
    )
}

fn build_task_latest_failure_chain(
    task: &TaskRuntimeSnapshot,
    tool_calls: &[ToolCallSnapshot],
) -> Option<String> {
    tool_calls
        .iter()
        .rev()
        .find(|call| call.lifecycle_state == "FAILED")
        .map(|call| {
            format!(
                "latest_failure_chain: latest tool: {} outcome=FAILED",
                call.tool_name
            )
        })
        .or_else(|| {
            (task.lifecycle_state == "FAILED")
                .then(|| "latest_failure_chain: task_state=FAILED".to_owned())
        })
}

fn build_latest_stuck_reason(
    latest_approval: Option<&ApprovalRequestSnapshot>,
    latest_task: Option<&TaskRuntimeSnapshot>,
    latest_background_job: Option<&BackgroundJobSnapshot>,
) -> Option<String> {
    if let Some(approval) = latest_approval.filter(|approval| approval.approval_state == "PENDING")
    {
        return Some(format!(
            "latest_stuck_reason: waiting_approval approval_state={}",
            approval.approval_state
        ));
    }
    if let Some(job) = latest_background_job
        .filter(|job| matches!(job.lifecycle_state.as_str(), "SCHEDULED" | "RUNNING"))
    {
        return Some(format!(
            "latest_stuck_reason: background_job job_state={}",
            job.lifecycle_state
        ));
    }
    latest_task.and_then(|task| match task.lifecycle_state.as_str() {
        "CANCELED" => Some("latest_stuck_reason: task_state=CANCELED".to_owned()),
        _ => None,
    })
}

fn build_latest_recovery_path(
    recovery_projection_state: Option<&str>,
    memory_recall_state: Option<&str>,
    memory_write_state: Option<&str>,
) -> Option<String> {
    if let Some(projection) = recovery_projection_state {
        let memory = memory_recall_state.unwrap_or("UNKNOWN");
        return Some(format!(
            "latest_recovery_path: projection={projection} memory_recall={memory}"
        ));
    }
    memory_write_state
        .filter(|state| *state == "DEGRADED")
        .map(|state| format!("latest_recovery_path: memory_write={state}"))
}

fn build_latest_replay_rebuild_source(recovery_projection_state: Option<&str>) -> Option<String> {
    recovery_projection_state
        .map(|state| format!("latest_replay_rebuild_source: projection={state}"))
}

fn latest_policy_tool_metadata_projection(
    events: &[RuntimeEventRecord],
) -> LatestPolicyToolMetadataProjection {
    events
        .iter()
        .rev()
        .find(|event| event.event_kind == RuntimeEventKind::PolicyDecisionRecorded)
        .and_then(|event| serde_json::from_str::<serde_json::Value>(&event.payload_json).ok())
        .map(|payload| LatestPolicyToolMetadataProjection {
            category: payload["tool_category"].as_str().map(str::to_owned),
            scope: payload["tool_scope"].as_str().map(str::to_owned),
            permission_level: payload["tool_permission_level"].as_str().map(str::to_owned),
            toolset: payload["tool_toolset"].as_str().map(str::to_owned),
            source: payload["tool_source"].as_str().map(str::to_owned),
            availability: payload["tool_availability"].as_str().map(str::to_owned),
            requires_approval_hint: payload["requires_approval_hint"].as_bool(),
        })
        .unwrap_or_default()
}

fn latest_sandbox_tool_metadata_projection(
    events: &[RuntimeEventRecord],
) -> LatestSandboxToolMetadataProjection {
    events
        .iter()
        .rev()
        .find(|event| event.event_kind == RuntimeEventKind::SandboxProfileSelected)
        .and_then(|event| serde_json::from_str::<serde_json::Value>(&event.payload_json).ok())
        .map(|payload| LatestSandboxToolMetadataProjection {
            required_capabilities: payload["required_sandbox_capabilities"]
                .as_array()
                .map(|values| {
                    values
                        .iter()
                        .filter_map(|value| value.as_str().map(str::to_owned))
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default(),
            permission_level: payload["tool_permission_level"].as_str().map(str::to_owned),
            toolset: payload["tool_toolset"].as_str().map(str::to_owned),
        })
        .unwrap_or_default()
}

fn latest_budget_tool_metadata_projection(
    events: &[RuntimeEventRecord],
) -> LatestBudgetToolMetadataProjection {
    events
        .iter()
        .rev()
        .find(|event| event.event_kind == RuntimeEventKind::BudgetCharged)
        .and_then(|event| serde_json::from_str::<serde_json::Value>(&event.payload_json).ok())
        .map(|payload| LatestBudgetToolMetadataProjection {
            toolset: payload["tool_toolset"].as_str().map(str::to_owned),
            source: payload["tool_source"].as_str().map(str::to_owned),
            default_compaction_rule: payload["default_compaction_rule"]
                .as_str()
                .map(str::to_owned),
        })
        .unwrap_or_default()
}

fn parse_note_token<'a>(note: &'a str, key: &str) -> Option<&'a str> {
    note.split_whitespace()
        .find_map(|part| part.strip_prefix(key))
        .map(|value| value.trim_end_matches(';'))
}

fn parse_projection_state(note: &str) -> Option<String> {
    parse_note_token(note, "projection=").map(|value| value.to_ascii_uppercase())
}

fn non_empty_string(value: String) -> Option<String> {
    if value.is_empty() {
        None
    } else {
        Some(value)
    }
}

async fn apply_delivery_failure<G: ChannelStorePort>(
    gateway_binding_store: &G,
    in_progress: DeliveryAttempt,
    message: String,
    now: OffsetDateTime,
    result: &mut ChannelDeliveryTickResult,
) -> Result<()> {
    let max_attempts = in_progress.max_attempts;
    if in_progress.retry_count + 1 < max_attempts {
        let _ = gateway_binding_store
            .update_delivery_attempt(in_progress.retry_scheduled(message, now, now))
            .await?;
        result.retry_scheduled += 1;
    } else {
        let _ = gateway_binding_store
            .update_delivery_attempt(in_progress.degraded(
                format!(
                    "retry exhausted after {} attempts: {}",
                    max_attempts, message
                ),
                now,
            ))
            .await?;
        result.degraded += 1;
    }
    Ok(())
}

async fn mark_feishu_degraded<G: ChannelStorePort>(
    gateway_binding_store: &G,
    in_progress: DeliveryAttempt,
    reason_code: FeishuChannelReasonCode,
    now: OffsetDateTime,
    result: &mut ChannelDeliveryTickResult,
) -> Result<()> {
    let _ = gateway_binding_store
        .update_delivery_attempt(in_progress.degraded(reason_code.as_str(), now))
        .await?;
    result.degraded += 1;
    Ok(())
}

fn build_channel_adapter(
    adapter_id: &str,
    kind: &ChannelKind,
) -> Box<dyn ChannelAdapterPort + Send + Sync> {
    match kind {
        ChannelKind::Feishu => Box::new(FeishuChannelAdapter::new(adapter_id)),
        ChannelKind::Email => Box::new(EmailChannelAdapter::new(adapter_id)),
    }
}

fn build_channel_transport(
    adapter_id: &str,
    kind: &ChannelKind,
) -> Result<Box<dyn ChannelTransportPort + Send + Sync>> {
    match kind {
        ChannelKind::Email => Ok(Box::new(EmailChannelAdapter::new(adapter_id))),
        ChannelKind::Feishu => Err(anyhow!(
            "transport pilot not enabled for channel: {adapter_id}"
        )),
    }
}

fn is_terminal_task_state(state: &TaskLifecycleState) -> bool {
    matches!(
        state,
        TaskLifecycleState::Completed | TaskLifecycleState::Failed | TaskLifecycleState::Canceled
    )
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
