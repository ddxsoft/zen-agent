mod app;
mod autonomy;
mod channel;
mod compatibility;
pub mod ecosystem;
mod extensions;
mod external_source_trust;
mod hook;
mod learning;
mod mcp;
mod memory;
mod provider_check;
mod provider_profile;
pub mod readiness;
mod service_shell;
mod session;
mod session_runtime;
mod shared;
mod stewardship;
mod task;

use anyhow::{anyhow, Result};
use async_trait::async_trait;
use memory::workflow::retrieval::RecordingChatModel;
use std::path::PathBuf;
use std::sync::atomic::AtomicUsize;
use std::sync::atomic::{AtomicBool, Ordering};
use std::{collections::BTreeMap, sync::Arc};
use zen_agent_adapters::{
    local_plugin_executable_registry_source_from_snapshot,
    local_skill_executable_registry_source_from_snapshot, normalize_mcp_catalog,
    BuiltinPromptInjectionGuard, BuiltinToolOutputCompactor, FakeMcpResourceContent,
    FakeMcpToolOutput, FileRemoteRegistryCatalog, FilesystemSkillCatalog,
    LocalPluginExecutableToolExecutor, LocalSkillExecutableToolExecutor, McpCatalogInput,
    McpStdioClient, NativeAndLegacyToolExecutor, SqliteRuntimeStateStore,
    StaticCompatibilityCatalog, StaticExtensionCatalog, StaticPersonalPolicyEvaluator,
    StaticSandboxProfileCatalog, StaticToolRegistry, StubChatModel,
};
use zen_agent_core::bootstrap_workspace;
use zen_agent_domain::{
    AutonomyAuditEvent, AutonomyAuditEventId, AutonomyLevel, DelegationScope, DelegationScopeId,
    FollowUpTask, FollowUpTaskId, GoalMemoryLink, ManagedRuntimeConfig, ManagedRuntimeKind,
    ManagedRuntimeReasonCode, MemoryEvidenceChunk, MemoryEvidenceChunkId,
    MemoryEvidenceIngestBatch, MemoryEvidenceIngestReceipt, MemoryEvidenceLifecycleState,
    MemoryEvidenceQuery, MemoryEvidenceReviewState, MemoryEvidenceSourceLink, MemoryId,
    MemoryRecallDegradedReason, MemoryRecallQuery, MemoryRecallReason, MemoryRecallResult,
    MemoryRecord, PersonalBudgetLimit, ProfileFact, ProfileFactId, ProfileFactState,
    RuntimeResolutionEvidence, RuntimeResolutionSource, RuntimeResolutionState,
    RuntimeSideEffectMode, ScheduleIntent, ScheduleIntentId, ScheduledAutomationRun,
    StewardshipGoal, StewardshipGoalId, WatchTrigger, WatchTriggerId, WorkspaceId,
};
use zen_agent_domain::{RuntimeEventRecord, SessionId};
use zen_agent_ports::{
    AutonomyStorePort, ChatModelPort, ExtensionCatalogPort, McpClientPort, MemoryEvidenceStorePort,
    MemoryStorePort, ProfileFactStorePort, RuntimeEventStorePort, RuntimeResolveRequest,
    RuntimeResolverPort, SkillPackageStateStorePort, StewardshipStorePort,
};

pub use app::composition::{RuntimeArchitectureSnapshot, RuntimeOptionsSnapshot};
pub use app::runtime::ZenAgentApp;
pub use app::runtime_builder::{RuntimeBuilder, RuntimeDependencyConfig};
pub use app::wiring::{
    build_sqlite_zen_agent_app, build_sqlite_zen_agent_app_with_database_url,
    build_sqlite_zen_agent_app_with_database_url_and_chat_model,
    build_sqlite_zen_agent_app_with_database_url_workspace_root_and_chat_model,
    build_sqlite_zen_agent_app_with_database_url_workspace_root_chat_model_and_extension_catalog,
    build_sqlite_zen_agent_app_with_session_tool_budget,
    build_sqlite_zen_agent_app_with_workspace_root, ConfiguredSqliteZenAgentApp,
    ConfiguredSqliteZenAgentAppWithCatalog, SqliteZenAgentApp,
};
pub use autonomy::api::{AutonomyDecisionRequest, GrantDelegationScopeRequest};
pub use autonomy::snapshot::{
    AutonomyAuditEventSnapshot, AutonomyDecisionSnapshot, AutonomyLevelSnapshot,
    DelegationScopeSnapshot,
};
pub use channel::api::{
    ChannelBindingReviewRequest, ChannelIngressRequest, ChannelIngressResult,
    FeishuCallbackIngressRequest, FeishuCallbackIngressResult, FeishuTransportCheckRequest,
    GatewaySubmitPromptResult,
};
pub use channel::snapshot::{
    ChannelBindingDecisionSnapshot, ChannelDeliveryAttemptSnapshot, ChannelDeliveryTickResult,
    ChannelIdentityBindingSnapshot, ChannelIngressDiagnosticSnapshot,
    ChannelPromptEvidenceSnapshot, ChannelSnapshot, ChannelThreadBindingSnapshot,
    ChannelTransportPollSnapshot, ChannelTransportTestSnapshot, FeishuProductionConfigSnapshot,
    FeishuTransportCheckSnapshot, QueuedChannelDeliverySnapshot,
};
pub use compatibility::{
    CompatibilityAppService, CompatibilityEntrySnapshot, CompatibilityMatrixSnapshot,
};
pub use extensions::lifecycle::ExecutableSourceRollbackEvidenceRequest;
pub use extensions::snapshot::{
    ExtensionsCatalogSnapshot, GatewaySnapshot, PluginSnapshot, RemoteCatalogEntryOperatorSnapshot,
    RemoteRegistryInstallReviewSnapshot, RemoteRegistryRefreshSnapshot,
    RemoteRegistrySourceOperatorSnapshot, RemoteRegistryStagedProposalSnapshot,
    SkillPackageReadinessPackageSnapshot, SkillPackageReadinessSnapshot, SkillSnapshot,
};
pub use external_source_trust::{
    build_external_source_trust_policy_snapshot, build_trust_readiness_source,
    ExternalSourceTrustPolicySnapshot, ExternalSourceTrustRequirement,
};
pub use hook::{
    build_hook_definition_snapshot, build_hook_diagnostics_snapshot, HookAppService,
    HookDefinitionAppSnapshot, HookDiagnosticsSnapshot,
};
pub use learning::snapshot::{
    ExperienceRecordSnapshot, LearningIntentRouteResultSnapshot, LearningIntentSnapshot,
    LearningIntentSourceSnapshot, ProfileFactSnapshot, SkillCandidateContentBlockSnapshot,
    SkillCandidateSnapshot, SkillCandidateSourceSnapshot, SkillLifecycleReadinessEntrySnapshot,
    SkillLifecycleReadinessSnapshot, SkillPackageExportSnapshot, SkillRegistryEntrySnapshot,
    SkillVersionSnapshot,
};
pub use mcp::operator::{
    McpOperatorConfigCatalogInput, McpOperatorConfigErrorInput, McpOperatorConfigInput,
};
pub use mcp::resource_read::{read_mcp_resource, ReadMcpResourceRequest};
pub use mcp::snapshot::{
    McpResourceReadOutcomeSnapshot, McpResourceReadSnapshot, McpRuntimeDiagnosticsSnapshot,
    McpServerDiagnosticsSnapshot, McpToolInvokeOutcomeSnapshot,
};
pub use memory::snapshot::{MemoryEvidenceSnapshot, MemorySnapshot};
pub use provider_check::{
    run_provider_check, snapshot_from_evidence, ProviderCheckRequest, ProviderCheckRunInput,
    ProviderCheckRunOutput, ProviderCheckRunner, ProviderCheckSnapshot,
};
pub use provider_profile::{build_provider_profile_snapshot, ProviderProfileSnapshot};
pub use readiness::dependency_preparation::{
    create_dependency_preparation_proposal, inspect_dependency_preparation,
    review_dependency_preparation_proposal, run_dependency_preparation_proposal,
    DependencyPreparationRunEvidence,
};
pub use readiness::managed_runtime_bootstrap::{
    run_managed_runtime_bootstrap_workflow, ManagedRuntimeBootstrapWorkflowInput,
    ManagedRuntimeBootstrapWorkflowOutput,
};
pub use readiness::managed_runtime_cache_lifecycle::{
    apply_managed_runtime_cache_cleanup, create_managed_runtime_cache_prune_proposal,
    inspect_managed_runtime_cache_entry, list_managed_runtime_cache_entries,
    verify_managed_runtime_cache_entry, ManagedRuntimeCacheCleanupInput,
    ManagedRuntimeCacheEntryInput, ManagedRuntimeCacheLifecycleInput,
};
pub use readiness::managed_runtime_status::{
    list_managed_runtime_statuses, ManagedRuntimeLatestBootstrapSummary, ManagedRuntimeStatusInput,
    ManagedRuntimeStatusSnapshot,
};
pub use readiness::snapshot::{
    ReadinessCheckSnapshot, ReadinessRequest, ReadinessSnapshot, ReadinessSummarySnapshot,
};
pub use readiness::workflow::{
    build_basic_readiness_snapshot as build_basic_readiness_snapshot_for_test,
    build_coder_mutation_tools_readiness_check as build_coder_mutation_tools_readiness_check_for_test,
    build_credential_readiness_check as build_credential_readiness_check_for_test,
    build_external_source_trust_readiness_check as build_external_source_trust_readiness_check_for_test,
    build_feishu_channel_readiness_check as build_feishu_channel_readiness_check_for_test,
    build_hook_lifecycle_readiness_check as build_hook_lifecycle_readiness_check_for_test,
    build_invalid_mcp_server_static_readiness_input as build_invalid_mcp_server_static_readiness_input_for_test,
    build_llm_compaction_readiness_check as build_llm_compaction_readiness_check_for_test,
    build_local_executable_sources_readiness_check as build_local_executable_sources_readiness_check_for_test,
    build_local_plugin_executable_readiness_check as build_local_plugin_executable_readiness_check_for_test,
    build_managed_runtime_readiness_check as build_managed_runtime_readiness_check_for_test,
    build_mcp_server_static_readiness_input as build_mcp_server_static_readiness_input_for_test,
    build_mcp_static_readiness_check as build_mcp_static_readiness_check_for_test,
    build_path_readiness_check as build_path_readiness_check_for_test,
    build_policy_sandbox_budget_readiness_check as build_policy_sandbox_budget_readiness_check_for_test,
    build_prompt_context_readiness_check as build_prompt_context_readiness_check_for_test,
    build_provider_profile_readiness_check as build_provider_profile_readiness_check_for_test,
    build_readiness_snapshot as build_readiness_snapshot_for_test,
    build_registry_static_readiness_check,
    build_shell_readiness_check as build_shell_readiness_check_for_test,
    build_skill_executable_readiness_check as build_skill_executable_readiness_check_for_test,
    build_skill_lifecycle_readiness_check as build_skill_lifecycle_readiness_check_for_test,
    build_skill_package_catalog_readiness_check as build_skill_package_catalog_readiness_check_for_test,
    build_skill_readiness_check as build_skill_readiness_check_for_test,
    build_tool_readiness_check as build_tool_readiness_check_for_test,
    readiness_check as readiness_check_for_test, BasicReadinessInput,
    CoderToolPlaceholderReadinessInput, CoderToolReadinessInput, CredentialReadinessInput,
    CredentialReadinessReferenceInput, ExternalSourceTrustReadinessInput,
    ExternalSourceTrustReadinessSourceInput, FeishuChannelReadinessInput, HookReadinessInput,
    LlmCompactionReadinessInput, LocalExecutableSourceReadinessInput,
    LocalExecutableSourcesReadinessInput, ManagedRuntimeReadinessInput,
    McpServerStaticReadinessConfigInput, McpServerStaticReadinessErrorInput,
    McpServerStaticReadinessInput, McpStaticReadinessInput, PathReadinessInput,
    PolicySandboxBudgetReadinessInput, PromptContextReadinessInput, ProviderProfileReadinessInput,
    ReadinessBuildInput, RegistryStaticReadinessInput, RegistryStaticReadinessSourceInput,
    ShellReadinessInput, SkillLifecycleReadinessCheckInput, SkillPackageReadinessCheckInput,
    SkillReadinessInput, SkillReadinessSkip, ToolReadinessInput,
};
pub use service_shell::{
    HealthSnapshot, ServiceShellAppService, SessionShellSnapshot, VersionSnapshot,
};
pub use session::api::{InterruptSessionResult, ResumeSessionResult, SubmitPromptResult};
pub use session::context_service::PromptContextSnapshot;
pub use session::diagnostics::{
    build_latest_compaction_checkpoint_diagnostics as build_latest_compaction_checkpoint_diagnostics_for_test,
    build_llm_compaction_diagnostics as build_llm_compaction_diagnostics_for_test,
    LatestCompactionCheckpointDiagnosticsSnapshot, LlmCompactionDiagnosticsSnapshot,
};
pub use session::snapshot::{
    BudgetUsageAppSnapshot, RuntimeEventDeltaSnapshot, SessionDiagnosticsSnapshot,
    SessionRuntimeSnapshot, SessionTranscriptItemSnapshot, SessionTranscriptSnapshot,
};
pub use session::workflow::compression::{
    build_microcompact_decision as build_microcompact_decision_for_test,
    build_reactive_retry_compaction_decision as build_reactive_retry_compaction_decision_for_test,
    build_session_memory_checkpoint_decision as build_session_memory_checkpoint_decision_for_test,
    checkpoint_record_from_decision as checkpoint_record_from_decision_for_test,
    checkpoint_record_from_reactive_retry_decision as checkpoint_record_from_reactive_retry_decision_for_test,
    deterministic_compaction_summary as deterministic_compaction_summary_for_test,
    stub_llm_compaction_summary as stub_llm_compaction_summary_for_test,
    CompactionSummarizerRequest, CompactionSummarizerResult, CompressionWorkflowDecision,
    ReactiveRetryCompactionDecision,
};
pub use session::workflow::llm_compaction_breaker::{
    apply_llm_compaction_attempt as apply_llm_compaction_attempt_for_test,
    plan_llm_compaction_attempt as plan_llm_compaction_attempt_for_test,
    run_planned_llm_compaction_attempt as run_planned_llm_compaction_attempt_for_test,
    LlmCompactionAttemptDisposition, LlmCompactionAttemptPlan,
};
pub use session::workflow::llm_compaction_integration::{
    apply_llm_compaction_summary as apply_llm_compaction_summary_for_test, ApplyLlmCompactionInput,
    ApplyLlmCompactionOutput, DeterministicCompactionSummarizer, LlmCompactionSummarizer,
    StubLlmCompactionSummarizer,
};
pub use session::workflow::prompt_sanitization::sanitize_context_diagnostic_note_for_test;
pub use session::workflow::prompt_sections::{
    compose_projection_sections_for_test, compose_prompt_section_metadata_for_test,
    compose_prompt_sections_for_test, compose_prompt_source_sections_for_test,
    render_channel_prompt_evidence, PromptSectionSnapshot,
};
pub use session::workflow::replay::{load_or_rebuild_session_prompt_context, SessionPromptContext};
pub use session::workflow::submit_prompt::{
    assemble_turn_messages_with_compression_context_for_test, CompressionPromptContext,
};
pub use session_runtime::{
    ProviderCostEstimate, ProviderCostEstimateRequest, SessionRuntimeAppService,
};
pub use stewardship::api::{
    ActivateScheduleIntentRequest, ActivateScheduleIntentResult, AggregatedDiagnosticsRequest,
    CancelRecurringTriggerRequest, CreateFollowUpRequest, CreateScheduleIntentRequest,
    CreateStewardshipGoalRequest, CreateWatchTriggerRequest, DraftFollowUpResumeRequest,
    ExecuteScheduledAutomationRunsRequest, ListUpcomingSchedulesRequest,
    ManualFollowUpResumeRequest, NonTimeTriggerFireResult, PauseRecurringTriggerRequest,
    PreviewScheduleRequest, RejectScheduleIntentRequest, ResumeRecurringTriggerRequest,
};
pub use stewardship::snapshot::{
    build_scheduled_automation_run_snapshot, AggregatedDiagnosticsSnapshot,
    DraftFollowUpResumeSnapshot, FollowUpSchedulerTickResult, FollowUpTaskSnapshot,
    GoalMemoryLinkSnapshot, ParsedScheduleIntent, ScheduleIntentSnapshot,
    ScheduleRunPreviewSnapshot, ScheduledAutomationRunSnapshot, ScheduledAutomationTickResult,
    StewardshipGoalSnapshot, WatchTriggerSnapshot,
};
pub use stewardship::workflow::schedules::{
    build_schedule_run_preview_for_test, compute_next_due_after_for_test,
    parse_schedule_intent_text_for_test,
};
pub use task::api::{ApprovalResponseResult, RespondApprovalOptions, SchedulerTickResult};
pub use task::snapshot::{
    ApprovalRequestSnapshot, BackgroundJobSnapshot, DelegatedTaskPlanSnapshot,
    ExecutableSourceDiagnosticsSnapshot, RememberedApprovalDecisionSnapshot,
    TaskDiagnosticsSnapshot, TaskEventDeltaSnapshot, TaskGraphChildDiagnosticsSnapshot,
    TaskGraphDiagnosticsSnapshot, TaskGraphResumeProjectionSnapshot, TaskRuntimeSnapshot,
    ToolCallSnapshot, ToolDiagnosticsEntrySnapshot, ToolDiagnosticsSnapshot,
    ToolRegistryConflictSnapshot,
};

#[derive(Debug, Clone)]
pub struct ProjectionReadSpyRuntimeEventStore {
    inner: SqliteRuntimeStateStore,
    attempted_full_history_read: Arc<AtomicBool>,
}

impl ProjectionReadSpyRuntimeEventStore {
    fn new(inner: SqliteRuntimeStateStore) -> Self {
        Self {
            inner,
            attempted_full_history_read: Arc::new(AtomicBool::new(false)),
        }
    }
}

#[async_trait]
impl RuntimeEventStorePort for ProjectionReadSpyRuntimeEventStore {
    async fn append_event(&self, event: RuntimeEventRecord) -> Result<RuntimeEventRecord> {
        self.inner.append_event(event).await
    }

    async fn list_session_events(
        &self,
        _session_id: &SessionId,
    ) -> Result<Vec<RuntimeEventRecord>> {
        self.attempted_full_history_read
            .store(true, Ordering::SeqCst);
        Err(anyhow!(
            "full history replay blocked by projection-read test spy"
        ))
    }

    async fn list_session_events_after(
        &self,
        session_id: &SessionId,
        after_sequence_no: i64,
    ) -> Result<Vec<RuntimeEventRecord>> {
        self.inner
            .list_session_events_after(session_id, after_sequence_no)
            .await
    }

    async fn list_session_events_after_bounded(
        &self,
        session_id: &SessionId,
        after_sequence_no: i64,
        limit: usize,
    ) -> Result<Vec<RuntimeEventRecord>> {
        self.inner
            .list_session_events_after_bounded(session_id, after_sequence_no, limit)
            .await
    }
}

#[derive(Debug, Clone)]
pub struct FaultInjectingMemoryStore {
    inner: SqliteRuntimeStateStore,
    fail_recall: bool,
    fail_write: bool,
    write_attempts: Arc<AtomicUsize>,
}

impl FaultInjectingMemoryStore {
    fn recall_failing(inner: SqliteRuntimeStateStore) -> Self {
        Self {
            inner,
            fail_recall: true,
            fail_write: false,
            write_attempts: Arc::new(AtomicUsize::new(0)),
        }
    }

    fn write_failing(inner: SqliteRuntimeStateStore) -> Self {
        Self {
            inner,
            fail_recall: false,
            fail_write: true,
            write_attempts: Arc::new(AtomicUsize::new(0)),
        }
    }
}

#[async_trait]
impl MemoryStorePort for FaultInjectingMemoryStore {
    async fn create_memory(&self, memory: MemoryRecord) -> Result<MemoryRecord> {
        if self.fail_write {
            self.write_attempts.fetch_add(1, Ordering::SeqCst);
            return Err(anyhow!("memory write fault injected"));
        }
        self.inner.create_memory(memory).await
    }

    async fn update_memory(&self, memory: MemoryRecord) -> Result<MemoryRecord> {
        self.inner.update_memory(memory).await
    }

    async fn get_memory(&self, memory_id: &MemoryId) -> Result<Option<MemoryRecord>> {
        self.inner.get_memory(memory_id).await
    }

    async fn recall_memories_for_context(
        &self,
        query: MemoryRecallQuery,
    ) -> Result<Vec<MemoryRecallResult>> {
        query.validate()?;
        if self.fail_recall {
            return Err(anyhow!("memory recall fault injected"));
        }

        let records = self
            .inner
            .list_memories_for_context(&query.workspace_id, query.session_id.as_ref())
            .await?;

        Ok(records
            .into_iter()
            .take(query.limit)
            .map(|record| MemoryRecallResult {
                record,
                score: 0,
                reason: MemoryRecallReason::LegacyFallback,
                matched_terms: Vec::new(),
                degraded_reason: Some(MemoryRecallDegradedReason::ScoreUnavailable),
            })
            .collect())
    }

    async fn list_memories_for_context(
        &self,
        workspace_id: &str,
        session_id: Option<&SessionId>,
    ) -> Result<Vec<MemoryRecord>> {
        if self.fail_recall {
            return Err(anyhow!("memory recall fault injected"));
        }
        self.inner
            .list_memories_for_context(workspace_id, session_id)
            .await
    }
}

#[async_trait]
impl MemoryEvidenceStorePort for FaultInjectingMemoryStore {
    async fn ingest_memory_evidence(
        &self,
        batch: MemoryEvidenceIngestBatch,
    ) -> Result<MemoryEvidenceIngestReceipt> {
        self.inner.ingest_memory_evidence(batch).await
    }

    async fn get_memory_evidence_chunk(
        &self,
        chunk_id: &MemoryEvidenceChunkId,
    ) -> Result<Option<MemoryEvidenceChunk>> {
        self.inner.get_memory_evidence_chunk(chunk_id).await
    }

    async fn list_memory_evidence(
        &self,
        query: MemoryEvidenceQuery,
    ) -> Result<Vec<MemoryEvidenceChunk>> {
        self.inner.list_memory_evidence(query).await
    }

    async fn list_memory_evidence_source_links(
        &self,
        chunk_id: &MemoryEvidenceChunkId,
    ) -> Result<Vec<MemoryEvidenceSourceLink>> {
        self.inner.list_memory_evidence_source_links(chunk_id).await
    }

    async fn update_memory_evidence_lifecycle(
        &self,
        chunk_id: &MemoryEvidenceChunkId,
        lifecycle: MemoryEvidenceLifecycleState,
        review_state: MemoryEvidenceReviewState,
        reason: Option<String>,
    ) -> Result<Option<MemoryEvidenceChunk>> {
        self.inner
            .update_memory_evidence_lifecycle(chunk_id, lifecycle, review_state, reason)
            .await
    }
}

#[derive(Debug, Clone)]
pub struct FaultInjectingProfileFactStore {
    inner: SqliteRuntimeStateStore,
}

impl FaultInjectingProfileFactStore {
    fn recall_failing(inner: SqliteRuntimeStateStore) -> Self {
        Self { inner }
    }
}

#[derive(Debug, Clone)]
pub struct FaultInjectingAutonomyStore {
    inner: SqliteRuntimeStateStore,
}

impl FaultInjectingAutonomyStore {
    fn audit_write_failing(inner: SqliteRuntimeStateStore) -> Self {
        Self { inner }
    }
}

#[async_trait]
impl StewardshipStorePort for FaultInjectingAutonomyStore {
    async fn upsert_goal(&self, goal: StewardshipGoal) -> Result<StewardshipGoal> {
        self.inner.upsert_goal(goal).await
    }

    async fn get_goal(&self, goal_id: &StewardshipGoalId) -> Result<Option<StewardshipGoal>> {
        self.inner.get_goal(goal_id).await
    }

    async fn list_goals(&self, state: Option<&str>, limit: usize) -> Result<Vec<StewardshipGoal>> {
        self.inner.list_goals(state, limit).await
    }

    async fn upsert_follow_up(&self, follow_up: FollowUpTask) -> Result<FollowUpTask> {
        self.inner.upsert_follow_up(follow_up).await
    }

    async fn get_follow_up(
        &self,
        follow_up_task_id: &FollowUpTaskId,
    ) -> Result<Option<FollowUpTask>> {
        self.inner.get_follow_up(follow_up_task_id).await
    }

    async fn list_follow_ups_for_goal(
        &self,
        goal_id: &StewardshipGoalId,
        limit: usize,
    ) -> Result<Vec<FollowUpTask>> {
        self.inner.list_follow_ups_for_goal(goal_id, limit).await
    }

    async fn list_ready_follow_ups(&self, limit: usize) -> Result<Vec<FollowUpTask>> {
        self.inner.list_ready_follow_ups(limit).await
    }

    async fn upsert_watch_trigger(&self, trigger: WatchTrigger) -> Result<WatchTrigger> {
        self.inner.upsert_watch_trigger(trigger).await
    }

    async fn get_watch_trigger(
        &self,
        watch_trigger_id: &WatchTriggerId,
    ) -> Result<Option<WatchTrigger>> {
        self.inner.get_watch_trigger(watch_trigger_id).await
    }

    async fn list_active_watch_triggers_due_before(
        &self,
        now: time::OffsetDateTime,
        limit: usize,
    ) -> Result<Vec<WatchTrigger>> {
        self.inner
            .list_active_watch_triggers_due_before(now, limit)
            .await
    }

    async fn list_active_channel_message_watch_triggers(
        &self,
        channel_adapter_id: &str,
        external_thread_id: &str,
        limit: usize,
    ) -> Result<Vec<WatchTrigger>> {
        self.inner
            .list_active_channel_message_watch_triggers(
                channel_adapter_id,
                external_thread_id,
                limit,
            )
            .await
    }

    async fn list_active_task_outcome_watch_triggers(
        &self,
        task_id: &zen_agent_domain::TaskId,
        limit: usize,
    ) -> Result<Vec<WatchTrigger>> {
        self.inner
            .list_active_task_outcome_watch_triggers(task_id, limit)
            .await
    }

    async fn list_watch_triggers_for_goal(
        &self,
        goal_id: &StewardshipGoalId,
        limit: usize,
    ) -> Result<Vec<WatchTrigger>> {
        self.inner
            .list_watch_triggers_for_goal(goal_id, limit)
            .await
    }

    async fn upsert_schedule_intent(&self, intent: ScheduleIntent) -> Result<ScheduleIntent> {
        self.inner.upsert_schedule_intent(intent).await
    }

    async fn get_schedule_intent(
        &self,
        intent_id: &ScheduleIntentId,
    ) -> Result<Option<ScheduleIntent>> {
        self.inner.get_schedule_intent(intent_id).await
    }

    async fn list_schedule_intents(
        &self,
        workspace_id: &str,
        state: Option<&str>,
        limit: usize,
    ) -> Result<Vec<ScheduleIntent>> {
        self.inner
            .list_schedule_intents(workspace_id, state, limit)
            .await
    }

    async fn list_schedule_intents_for_goal(
        &self,
        goal_id: &StewardshipGoalId,
        limit: usize,
    ) -> Result<Vec<ScheduleIntent>> {
        self.inner
            .list_schedule_intents_for_goal(goal_id, limit)
            .await
    }

    async fn upsert_scheduled_automation_run(
        &self,
        run: ScheduledAutomationRun,
    ) -> Result<ScheduledAutomationRun> {
        self.inner.upsert_scheduled_automation_run(run).await
    }

    async fn get_scheduled_automation_run_by_dedupe_key(
        &self,
        dedupe_key: &str,
    ) -> Result<Option<ScheduledAutomationRun>> {
        self.inner
            .get_scheduled_automation_run_by_dedupe_key(dedupe_key)
            .await
    }

    async fn list_scheduled_automation_runs_for_goal(
        &self,
        goal_id: &StewardshipGoalId,
        limit: usize,
    ) -> Result<Vec<ScheduledAutomationRun>> {
        self.inner
            .list_scheduled_automation_runs_for_goal(goal_id, limit)
            .await
    }

    async fn list_scheduled_automation_candidates(
        &self,
        workspace_id: &str,
        limit: usize,
    ) -> Result<Vec<WatchTrigger>> {
        self.inner
            .list_scheduled_automation_candidates(workspace_id, limit)
            .await
    }

    async fn record_goal_memory_link(&self, link: GoalMemoryLink) -> Result<GoalMemoryLink> {
        self.inner.record_goal_memory_link(link).await
    }

    async fn list_goal_memory_links(
        &self,
        goal_id: &StewardshipGoalId,
        limit: usize,
    ) -> Result<Vec<GoalMemoryLink>> {
        self.inner.list_goal_memory_links(goal_id, limit).await
    }
}

#[async_trait]
impl AutonomyStorePort for FaultInjectingAutonomyStore {
    async fn set_workspace_autonomy_level(
        &self,
        workspace_id: &str,
        level: AutonomyLevel,
    ) -> Result<AutonomyLevel> {
        self.inner
            .set_workspace_autonomy_level(workspace_id, level)
            .await
    }

    async fn get_workspace_autonomy_level(&self, workspace_id: &str) -> Result<AutonomyLevel> {
        self.inner.get_workspace_autonomy_level(workspace_id).await
    }

    async fn upsert_delegation_scope(&self, scope: DelegationScope) -> Result<DelegationScope> {
        self.inner.upsert_delegation_scope(scope).await
    }

    async fn get_delegation_scope(
        &self,
        scope_id: &DelegationScopeId,
    ) -> Result<Option<DelegationScope>> {
        self.inner.get_delegation_scope(scope_id).await
    }

    async fn list_delegation_scopes(
        &self,
        workspace_id: &str,
        state: Option<&str>,
        limit: usize,
    ) -> Result<Vec<DelegationScope>> {
        self.inner
            .list_delegation_scopes(workspace_id, state, limit)
            .await
    }

    async fn list_active_delegations_for_goal(
        &self,
        goal_id: &StewardshipGoalId,
        now: time::OffsetDateTime,
    ) -> Result<Vec<DelegationScope>> {
        self.inner
            .list_active_delegations_for_goal(goal_id, now)
            .await
    }

    async fn record_autonomy_audit_event(
        &self,
        _event: AutonomyAuditEvent,
    ) -> Result<AutonomyAuditEvent> {
        Err(anyhow!("autonomy audit write fault injected"))
    }

    async fn get_autonomy_audit_event(
        &self,
        event_id: &AutonomyAuditEventId,
    ) -> Result<Option<AutonomyAuditEvent>> {
        self.inner.get_autonomy_audit_event(event_id).await
    }

    async fn list_autonomy_audit_events(
        &self,
        workspace_id: &str,
        limit: usize,
    ) -> Result<Vec<AutonomyAuditEvent>> {
        self.inner
            .list_autonomy_audit_events(workspace_id, limit)
            .await
    }
}

#[async_trait]
impl ProfileFactStorePort for FaultInjectingProfileFactStore {
    async fn upsert_profile_fact(&self, fact: ProfileFact) -> Result<ProfileFact> {
        self.inner.upsert_profile_fact(fact).await
    }

    async fn get_profile_fact(
        &self,
        profile_fact_id: &ProfileFactId,
    ) -> Result<Option<ProfileFact>> {
        self.inner.get_profile_fact(profile_fact_id).await
    }

    async fn get_profile_fact_by_key(&self, profile_key: &str) -> Result<Option<ProfileFact>> {
        self.inner.get_profile_fact_by_key(profile_key).await
    }

    async fn list_profile_facts(
        &self,
        state: Option<ProfileFactState>,
        limit: usize,
    ) -> Result<Vec<ProfileFact>> {
        self.inner.list_profile_facts(state, limit).await
    }

    async fn list_active_profile_facts_for_context(
        &self,
        _workspace_id: &str,
        _limit: usize,
    ) -> Result<Vec<ProfileFact>> {
        Err(anyhow!("profile recall fault injected"))
    }

    async fn disable_profile_fact(
        &self,
        profile_fact_id: &ProfileFactId,
        reason: String,
    ) -> Result<Option<ProfileFact>> {
        self.inner
            .disable_profile_fact(profile_fact_id, reason)
            .await
    }

    async fn reset_profile_facts(&self) -> Result<u64> {
        self.inner.reset_profile_facts().await
    }
}

pub type SqliteSessionRuntimeAppService = SessionRuntimeAppService<
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
    StaticToolRegistry,
    NativeAndLegacyToolExecutor,
    StubChatModel,
    StaticPersonalPolicyEvaluator,
    SqliteRuntimeStateStore,
    StaticSandboxProfileCatalog,
    StaticExtensionCatalog,
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
>;
pub type ConfiguredSqliteSessionRuntimeAppService<M> = SessionRuntimeAppService<
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
    StaticToolRegistry,
    NativeAndLegacyToolExecutor,
    M,
    StaticPersonalPolicyEvaluator,
    SqliteRuntimeStateStore,
    StaticSandboxProfileCatalog,
    StaticExtensionCatalog,
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
>;
pub type ConfiguredSqliteSessionRuntimeAppServiceWithCatalog<M, K> = SessionRuntimeAppService<
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
    StaticToolRegistry,
    NativeAndLegacyToolExecutor,
    M,
    StaticPersonalPolicyEvaluator,
    SqliteRuntimeStateStore,
    StaticSandboxProfileCatalog,
    K,
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
>;
pub type MemoryAwareTestAppService = SessionRuntimeAppService<
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
    StaticToolRegistry,
    NativeAndLegacyToolExecutor,
    RecordingChatModel,
    StaticPersonalPolicyEvaluator,
    SqliteRuntimeStateStore,
    StaticSandboxProfileCatalog,
    StaticExtensionCatalog,
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
>;
pub type ProjectionReadTestAppService = SessionRuntimeAppService<
    SqliteRuntimeStateStore,
    ProjectionReadSpyRuntimeEventStore,
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
    StaticToolRegistry,
    NativeAndLegacyToolExecutor,
    RecordingChatModel,
    StaticPersonalPolicyEvaluator,
    SqliteRuntimeStateStore,
    StaticSandboxProfileCatalog,
    StaticExtensionCatalog,
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
>;
pub type RecallFailingTestAppService = SessionRuntimeAppService<
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
    FaultInjectingMemoryStore,
    SqliteRuntimeStateStore,
    StaticToolRegistry,
    NativeAndLegacyToolExecutor,
    RecordingChatModel,
    StaticPersonalPolicyEvaluator,
    SqliteRuntimeStateStore,
    StaticSandboxProfileCatalog,
    StaticExtensionCatalog,
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
>;
pub type WriteFailingTestAppService = RecallFailingTestAppService;
pub type ProfileRecallFailingTestAppService = SessionRuntimeAppService<
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
    StaticToolRegistry,
    NativeAndLegacyToolExecutor,
    RecordingChatModel,
    StaticPersonalPolicyEvaluator,
    SqliteRuntimeStateStore,
    StaticSandboxProfileCatalog,
    StaticExtensionCatalog,
    SqliteRuntimeStateStore,
    FaultInjectingProfileFactStore,
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
>;
pub type AutonomyAuditWriteFailingTestAppService = SessionRuntimeAppService<
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
    StaticToolRegistry,
    NativeAndLegacyToolExecutor,
    RecordingChatModel,
    StaticPersonalPolicyEvaluator,
    SqliteRuntimeStateStore,
    StaticSandboxProfileCatalog,
    StaticExtensionCatalog,
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
    SqliteRuntimeStateStore,
    FaultInjectingAutonomyStore,
>;

pub async fn build_sqlite_backed_app_service() -> anyhow::Result<SqliteSessionRuntimeAppService> {
    let mut path = std::env::temp_dir();
    path.push(format!("zen-agent-app-{}.sqlite3", uuid::Uuid::new_v4()));
    let database_url = format!("sqlite://{}", path.to_string_lossy().replace('\\', "/"));
    build_sqlite_backed_app_service_with_database_url(&database_url).await
}

pub async fn build_sqlite_backed_app_service_with_database_url(
    database_url: &str,
) -> anyhow::Result<SqliteSessionRuntimeAppService> {
    build_sqlite_backed_app_service_with_database_url_workspace_root_and_chat_model(
        database_url,
        unique_temp_workspace_root("zen-agent-app-workspace"),
        StubChatModel,
    )
    .await
}

pub async fn build_sqlite_backed_app_service_with_workspace_root(
    workspace_root: PathBuf,
) -> anyhow::Result<SqliteSessionRuntimeAppService> {
    std::fs::create_dir_all(&workspace_root)?;
    let mut path = std::env::temp_dir();
    path.push(format!("zen-agent-app-{}.sqlite3", uuid::Uuid::new_v4()));
    let database_url = format!("sqlite://{}", path.to_string_lossy().replace('\\', "/"));
    build_sqlite_backed_app_service_with_database_url_workspace_root_and_chat_model(
        &database_url,
        workspace_root,
        StubChatModel,
    )
    .await
}

pub async fn build_sqlite_backed_app_service_with_database_url_workspace_root_and_chat_model<M>(
    database_url: &str,
    workspace_root: PathBuf,
    chat_model: M,
) -> anyhow::Result<ConfiguredSqliteSessionRuntimeAppService<M>>
where
    M: ChatModelPort + Clone + 'static,
{
    build_sqlite_backed_app_service_with_database_url_workspace_root_chat_model_and_extension_catalog(
        database_url,
        workspace_root,
        chat_model,
        StaticExtensionCatalog::for_p5_m1(),
    )
    .await
}

pub async fn build_sqlite_backed_app_service_with_database_url_workspace_root_chat_model_and_extension_catalog<
    M,
    K,
>(
    database_url: &str,
    workspace_root: PathBuf,
    chat_model: M,
    extension_catalog: K,
) -> anyhow::Result<ConfiguredSqliteSessionRuntimeAppServiceWithCatalog<M, K>>
where
    M: ChatModelPort + Clone + 'static,
    K: ExtensionCatalogPort + Clone + 'static,
{
    std::fs::create_dir_all(&workspace_root)?;
    let store = SqliteRuntimeStateStore::connect(database_url).await?;
    Ok(SessionRuntimeAppService::new(
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        StaticToolRegistry::for_v0_6_7_m3_with_patch_and_readonly_git(),
        NativeAndLegacyToolExecutor::for_p4_m3(),
        BuiltinPromptInjectionGuard::default(),
        BuiltinToolOutputCompactor::default(),
        chat_model,
        StaticPersonalPolicyEvaluator::for_p4_m4(),
        store.clone(),
        StaticSandboxProfileCatalog::for_p4_m4(),
        extension_catalog,
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        Arc::new(store.clone()),
        store.clone(),
        store.clone(),
        store.clone(),
        workspace_root,
        PersonalBudgetLimit::session_tool_units(16),
    )
    .with_external_source_trust_policy_store(Arc::new(store.clone())))
}

pub async fn build_sqlite_backed_app_service_with_remote_registry_fixture_for_test(
    database_url: &str,
    index_url: String,
) -> anyhow::Result<SqliteSessionRuntimeAppService> {
    let workspace_root = unique_temp_workspace_root("zen-agent-app-workspace");
    std::fs::create_dir_all(&workspace_root)?;
    let store = SqliteRuntimeStateStore::connect(database_url).await?;
    Ok(SessionRuntimeAppService::new(
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        StaticToolRegistry::for_v0_6_7_m3_with_patch_and_readonly_git(),
        NativeAndLegacyToolExecutor::for_p4_m3(),
        BuiltinPromptInjectionGuard::default(),
        BuiltinToolOutputCompactor::default(),
        StubChatModel,
        StaticPersonalPolicyEvaluator::for_p4_m4(),
        store.clone(),
        StaticSandboxProfileCatalog::for_p4_m4(),
        StaticExtensionCatalog::for_v0_7_2_m2_remote_registry_fixture(index_url)?,
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        Arc::new(store.clone()),
        store.clone(),
        store.clone(),
        store.clone(),
        workspace_root,
        PersonalBudgetLimit::session_tool_units(16),
    )
    .with_external_source_trust_policy_store(Arc::new(store.clone()))
    .with_remote_registry_catalog(Arc::new(FileRemoteRegistryCatalog::default()))
    .with_remote_registry_evidence_store(Arc::new(store.clone()))
    .with_remote_registry_review_store(Arc::new(store.clone())))
}

pub async fn build_sqlite_backed_app_service_with_mcp_sources_for_test(
    workspace_root: PathBuf,
    mcp_sources: Vec<zen_agent_adapters::ToolRegistrySource>,
) -> anyhow::Result<ConfiguredSqliteSessionRuntimeAppService<StubChatModel>> {
    std::fs::create_dir_all(&workspace_root)?;
    let db_path = std::env::temp_dir().join(format!(
        "zen-agent-mcp-registry-{}.sqlite3",
        uuid::Uuid::new_v4()
    ));
    let database_url = format!("sqlite://{}", db_path.to_string_lossy().replace('\\', "/"));
    let store = SqliteRuntimeStateStore::connect(&database_url).await?;
    Ok(SessionRuntimeAppService::new(
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        StaticToolRegistry::for_v0_6_2_m2_with_mcp_sources(mcp_sources),
        NativeAndLegacyToolExecutor::for_p4_m3(),
        BuiltinPromptInjectionGuard::default(),
        BuiltinToolOutputCompactor::default(),
        StubChatModel::default(),
        StaticPersonalPolicyEvaluator::for_p4_m4(),
        store.clone(),
        StaticSandboxProfileCatalog::for_p4_m4(),
        StaticExtensionCatalog::for_p5_m1(),
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        Arc::new(store.clone()),
        store.clone(),
        store.clone(),
        store.clone(),
        workspace_root,
        PersonalBudgetLimit::session_tool_units(16),
    )
    .with_external_source_trust_policy_store(Arc::new(store.clone())))
}

pub async fn build_sqlite_backed_app_service_with_local_plugin_executable_catalog_for_test(
) -> anyhow::Result<ConfiguredSqliteSessionRuntimeAppService<StubChatModel>> {
    build_sqlite_backed_app_service_with_plugin_executable_catalog_for_test(
        StaticExtensionCatalog::for_v0_6_6_m2_local_plugin_executable(),
        "zen-agent-plugin-registry",
    )
    .await
}

pub async fn build_sqlite_backed_app_service_with_conflicted_plugin_executable_catalog_for_test(
) -> anyhow::Result<ConfiguredSqliteSessionRuntimeAppService<StubChatModel>> {
    build_sqlite_backed_app_service_with_plugin_executable_catalog_for_test(
        StaticExtensionCatalog::for_v0_6_6_m2_conflicted_local_plugin_executable(),
        "zen-agent-plugin-conflict-registry",
    )
    .await
}

pub async fn build_sqlite_backed_app_service_with_runtime_ready_plugin_executable_catalog_for_test(
) -> anyhow::Result<ConfiguredSqliteSessionRuntimeAppService<StubChatModel>> {
    build_sqlite_backed_app_service_with_plugin_executable_catalog_for_test(
        StaticExtensionCatalog::for_v0_7_9_m1_runtime_ready_plugin_executable(),
        "zen-agent-plugin-runtime-ready-registry",
    )
    .await
}

pub async fn build_sqlite_backed_app_service_with_runtime_setup_needed_plugin_executable_catalog_for_test(
) -> anyhow::Result<ConfiguredSqliteSessionRuntimeAppService<StubChatModel>> {
    build_sqlite_backed_app_service_with_plugin_executable_catalog_for_test(
        StaticExtensionCatalog::for_v0_7_9_m1_runtime_setup_needed_plugin_executable(),
        "zen-agent-plugin-runtime-setup-needed-registry",
    )
    .await
}

pub async fn build_sqlite_backed_app_service_with_skill_executable_catalog_for_test(
) -> anyhow::Result<
    ConfiguredSqliteSessionRuntimeAppServiceWithCatalog<StubChatModel, FilesystemSkillCatalog>,
> {
    build_sqlite_backed_app_service_with_skill_executable_catalog_for_test_inner(false).await
}

pub async fn build_sqlite_backed_app_service_with_enabled_skill_executable_catalog_for_test(
) -> anyhow::Result<
    ConfiguredSqliteSessionRuntimeAppServiceWithCatalog<StubChatModel, FilesystemSkillCatalog>,
> {
    build_sqlite_backed_app_service_with_skill_executable_catalog_for_test_inner(true).await
}

pub async fn build_sqlite_backed_app_service_with_runtime_setup_needed_skill_executable_catalog_for_test(
) -> anyhow::Result<
    ConfiguredSqliteSessionRuntimeAppServiceWithCatalog<StubChatModel, FilesystemSkillCatalog>,
> {
    let workspace_root = unique_temp_workspace_root("zen-agent-runtime-skill-executable");
    let workspace_skills_dir = workspace_root.join("skills");
    let profile_skills_dir = workspace_root.join(".zen-agent").join("skills");
    let package_dir = workspace_skills_dir.join("runtime-missing");
    std::fs::create_dir_all(package_dir.join("bin"))?;
    std::fs::write(
        package_dir.join("SKILL.md"),
        r#"---
name: skill.runtime-missing
description: Runtime missing local executable skill fixture.
version: 1.0.0
category: automation
---

Use this fixture only for runtime setup-needed smoke tests.
"#,
    )?;
    std::fs::write(package_dir.join("bin").join("echo.js"), "console.log('ok')")?;
    std::fs::write(
        package_dir.join("EXECUTABLES.json"),
        serde_json::json!({
            "tools": [{
                "stable_id": "node-echo",
                "display_name": "Node Echo",
                "normalized_tool_name": "skill.runtime-missing.node_echo",
                "runtime_kind": "node",
                "script_entrypoint": "bin/echo.js",
                "args": ["--json"],
                "input_schema_version": "local_executable.input.v1",
                "output_contract_version": "local_executable.output.v1",
                "permission_level": "execute",
                "toolset": "skill.local",
                "required_sandbox_capabilities": ["local_process"],
                "requires_approval_hint": true,
                "max_result_bytes": 8192,
                "timeout_ms": 3000,
                "default_compaction_rule": "local_executable_summary",
                "concurrency_safe": true,
                "trust_policy_ref": "trust.skill.runtime-missing",
                "redaction_marker": "[REDACTED:skill.runtime-missing]"
            }]
        })
        .to_string(),
    )?;

    let extension_catalog = FilesystemSkillCatalog::new(profile_skills_dir, workspace_skills_dir)
        .with_runtime_resolver(
            Arc::new(StaticRuntimeResolverForTest {
                evidence: RuntimeResolutionEvidence {
                    runtime_kind: ManagedRuntimeKind::Node,
                    required_version: "22.x".to_owned(),
                    resolved_version: None,
                    source: RuntimeResolutionSource::Unresolved,
                    state: RuntimeResolutionState::SetupNeeded,
                    path_label: None,
                    cache_key: None,
                    checksum_state: None,
                    download_source_label: None,
                    reason_code: ManagedRuntimeReasonCode::SetupNeeded,
                    operator_hint: Some("Run explicit managed runtime bootstrap.".to_owned()),
                    side_effects: RuntimeSideEffectMode::None,
                },
            }),
            ManagedRuntimeConfig::default(),
        );
    let db_path = std::env::temp_dir().join(format!(
        "zen-agent-runtime-skill-executable-{}.sqlite3",
        uuid::Uuid::new_v4()
    ));
    let database_url = format!("sqlite://{}", db_path.to_string_lossy().replace('\\', "/"));
    let store = SqliteRuntimeStateStore::connect(&database_url).await?;
    store
        .upsert_skill_package_state(zen_agent_domain::SkillPackageStateRecord {
            workspace_id: build_bootstrap_workspace(),
            skill_name: "skill.runtime-missing".to_owned(),
            runtime_state: zen_agent_domain::SkillPackageRuntimeState::Enabled,
            disabled_reason: None,
            updated_at: time::OffsetDateTime::now_utc(),
        })
        .await?;
    let states = crate::extensions::workflow::state_records_by_skill_name(
        store
            .list_skill_package_states(&build_bootstrap_workspace())
            .await?,
    );
    let executable_sources =
        crate::extensions::workflow::overlay_skill_package_state_on_executable_sources(
            extension_catalog.list_local_executable_sources().await?,
            &states,
        );
    let registry_sources = executable_sources
        .iter()
        .filter_map(local_plugin_executable_registry_source_from_snapshot)
        .chain(
            executable_sources
                .iter()
                .filter_map(local_skill_executable_registry_source_from_snapshot),
        )
        .collect::<Vec<_>>();
    let local_skill_executor = LocalSkillExecutableToolExecutor::new(executable_sources);

    Ok(SessionRuntimeAppService::new(
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        StaticToolRegistry::for_v0_6_6_m3_with_executable_sources(registry_sources),
        NativeAndLegacyToolExecutor::for_p4_m3_with_local_skill_executor(local_skill_executor),
        BuiltinPromptInjectionGuard::default(),
        BuiltinToolOutputCompactor::default(),
        StubChatModel::default(),
        StaticPersonalPolicyEvaluator::for_p4_m4(),
        store.clone(),
        StaticSandboxProfileCatalog::for_p4_m4(),
        extension_catalog,
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        Arc::new(store.clone()),
        store.clone(),
        store.clone(),
        store.clone(),
        package_dir,
        PersonalBudgetLimit::session_tool_units(16),
    )
    .with_external_source_trust_policy_store(Arc::new(store.clone()))
    .with_executable_source_lifecycle_store(Arc::new(store.clone())))
}

#[derive(Debug, Clone)]
struct StaticRuntimeResolverForTest {
    evidence: RuntimeResolutionEvidence,
}

#[async_trait]
impl RuntimeResolverPort for StaticRuntimeResolverForTest {
    async fn resolve_runtime(
        &self,
        request: RuntimeResolveRequest,
    ) -> anyhow::Result<RuntimeResolutionEvidence> {
        debug_assert_eq!(request.kind, ManagedRuntimeKind::Node);
        Ok(self.evidence.clone())
    }
}

async fn build_sqlite_backed_app_service_with_skill_executable_catalog_for_test_inner(
    explicitly_enabled: bool,
) -> anyhow::Result<
    ConfiguredSqliteSessionRuntimeAppServiceWithCatalog<StubChatModel, FilesystemSkillCatalog>,
> {
    let workspace_root = unique_temp_workspace_root("zen-agent-skill-executable");
    let workspace_skills_dir = workspace_root.join("skills");
    let profile_skills_dir = workspace_root.join(".zen-agent").join("skills");
    let package_dir = workspace_skills_dir.join("safe-execution");
    let scripts_dir = package_dir.join("scripts");
    std::fs::create_dir_all(&scripts_dir)?;
    std::fs::write(
        package_dir.join("SKILL.md"),
        r#"---
name: skill.safe-execution
description: Safe local executable skill fixture.
version: 1.0.0
category: automation
---

Use this fixture only for bounded local executable smoke tests.
"#,
    )?;
    let command_name = if cfg!(windows) { "echo.cmd" } else { "echo.sh" };
    let command_body = if cfg!(windows) {
        "@echo off\r\necho skill executable ok\r\n"
    } else {
        "#!/bin/sh\necho skill executable ok\n"
    };
    let command_path = scripts_dir.join(command_name);
    std::fs::write(&command_path, command_body)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut permissions = std::fs::metadata(&command_path)?.permissions();
        permissions.set_mode(0o755);
        std::fs::set_permissions(&command_path, permissions)?;
    }
    std::fs::write(
        package_dir.join("EXECUTABLES.json"),
        serde_json::json!({
            "tools": [{
                "stable_id": "echo",
                "display_name": "Safe Skill Echo",
                "normalized_tool_name": "skill.safe-execution.echo",
                "command": format!("scripts/{command_name}"),
                "args": [],
                "working_dir_ref": "package_root",
                "input_schema_version": "local_executable.input.v1",
                "output_contract_version": "local_executable.output.v1",
                "permission_level": "execute",
                "toolset": "skill.local",
                "required_sandbox_capabilities": ["local_process"],
                "requires_approval_hint": true,
                "max_result_bytes": 8192,
                "timeout_ms": 3000,
                "default_compaction_rule": "local_executable_summary",
                "concurrency_safe": true,
                "required_env_names": ["SKILL_ECHO_TOKEN"],
                "required_config_keys": ["skill.echo.mode"],
                "trust_policy_ref": "trust.skill.safe-execution",
                "redaction_marker": "[REDACTED:skill.safe-execution]"
            }]
        })
        .to_string(),
    )?;

    let extension_catalog = FilesystemSkillCatalog::new(profile_skills_dir, workspace_skills_dir);
    let db_path = std::env::temp_dir().join(format!(
        "zen-agent-skill-executable-{}.sqlite3",
        uuid::Uuid::new_v4()
    ));
    let database_url = format!("sqlite://{}", db_path.to_string_lossy().replace('\\', "/"));
    let store = SqliteRuntimeStateStore::connect(&database_url).await?;
    if explicitly_enabled {
        store
            .upsert_skill_package_state(zen_agent_domain::SkillPackageStateRecord {
                workspace_id: build_bootstrap_workspace(),
                skill_name: "skill.safe-execution".to_owned(),
                runtime_state: zen_agent_domain::SkillPackageRuntimeState::Enabled,
                disabled_reason: None,
                updated_at: time::OffsetDateTime::now_utc(),
            })
            .await?;
    }
    let states = crate::extensions::workflow::state_records_by_skill_name(
        store
            .list_skill_package_states(&build_bootstrap_workspace())
            .await?,
    );
    let executable_sources =
        crate::extensions::workflow::overlay_skill_package_state_on_executable_sources(
            extension_catalog.list_local_executable_sources().await?,
            &states,
        );
    let registry_sources = executable_sources
        .iter()
        .filter_map(local_plugin_executable_registry_source_from_snapshot)
        .chain(
            executable_sources
                .iter()
                .filter_map(local_skill_executable_registry_source_from_snapshot),
        )
        .collect::<Vec<_>>();
    let local_skill_executor = LocalSkillExecutableToolExecutor::new(executable_sources);

    Ok(SessionRuntimeAppService::new(
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        StaticToolRegistry::for_v0_6_6_m3_with_executable_sources(registry_sources),
        NativeAndLegacyToolExecutor::for_p4_m3_with_local_skill_executor(local_skill_executor),
        BuiltinPromptInjectionGuard::default(),
        BuiltinToolOutputCompactor::default(),
        StubChatModel::default(),
        StaticPersonalPolicyEvaluator::for_p4_m4(),
        store.clone(),
        StaticSandboxProfileCatalog::for_p4_m4(),
        extension_catalog,
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        Arc::new(store.clone()),
        store.clone(),
        store.clone(),
        store.clone(),
        package_dir,
        PersonalBudgetLimit::session_tool_units(16),
    )
    .with_external_source_trust_policy_store(Arc::new(store.clone()))
    .with_executable_source_lifecycle_store(Arc::new(store.clone())))
}

async fn build_sqlite_backed_app_service_with_plugin_executable_catalog_for_test(
    mut extension_catalog: StaticExtensionCatalog,
    db_prefix: &str,
) -> anyhow::Result<ConfiguredSqliteSessionRuntimeAppService<StubChatModel>> {
    let workspace_root = unique_temp_workspace_root(db_prefix);
    std::fs::create_dir_all(&workspace_root)?;
    let runtime_path = prepare_plugin_runtime_fixture_files(&workspace_root)?;
    let mut executable_sources = extension_catalog.list_local_executable_sources().await?;
    for source in &mut executable_sources {
        for tool in &mut source.tools {
            if tool.entrypoint.runtime_kind.is_some()
                && tool
                    .runtime_resolution
                    .as_ref()
                    .is_some_and(|evidence| evidence.state == RuntimeResolutionState::Ready)
            {
                tool.entrypoint.resolved_runtime_executable_path =
                    Some(runtime_path.to_string_lossy().to_string());
            }
        }
    }
    extension_catalog = extension_catalog.with_local_executable_sources(executable_sources.clone());
    let db_path =
        std::env::temp_dir().join(format!("{db_prefix}-{}.sqlite3", uuid::Uuid::new_v4()));
    let database_url = format!("sqlite://{}", db_path.to_string_lossy().replace('\\', "/"));
    let store = SqliteRuntimeStateStore::connect(&database_url).await?;
    let plugin_sources = executable_sources
        .iter()
        .filter_map(local_plugin_executable_registry_source_from_snapshot)
        .collect::<Vec<_>>();
    let local_plugin_executor = LocalPluginExecutableToolExecutor::new(executable_sources);

    Ok(SessionRuntimeAppService::new(
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        StaticToolRegistry::for_v0_6_6_m2_with_plugin_sources(plugin_sources),
        NativeAndLegacyToolExecutor::for_p4_m3_with_local_plugin_executor(local_plugin_executor),
        BuiltinPromptInjectionGuard::default(),
        BuiltinToolOutputCompactor::default(),
        StubChatModel::default(),
        StaticPersonalPolicyEvaluator::for_p4_m4(),
        store.clone(),
        StaticSandboxProfileCatalog::for_p4_m4(),
        extension_catalog,
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        Arc::new(store.clone()),
        store.clone(),
        store.clone(),
        store.clone(),
        workspace_root,
        PersonalBudgetLimit::session_tool_units(16),
    )
    .with_external_source_trust_policy_store(Arc::new(store.clone()))
    .with_executable_source_lifecycle_store(Arc::new(store.clone())))
}

fn prepare_plugin_runtime_fixture_files(
    workspace_root: &std::path::Path,
) -> anyhow::Result<PathBuf> {
    let script_path = workspace_root.join("bin").join("echo.js");
    std::fs::create_dir_all(script_path.parent().expect("plugin script parent"))?;
    std::fs::write(&script_path, "console.log('plugin script fixture');")?;
    let runtime_path = workspace_root.join(if cfg!(windows) {
        "plugin-runtime.cmd"
    } else {
        "plugin-runtime.sh"
    });
    write_runtime_command_for_test(&runtime_path, "echo plugin runtime app ok")?;
    Ok(runtime_path)
}

#[cfg(windows)]
fn write_runtime_command_for_test(path: &std::path::Path, body: &str) -> anyhow::Result<()> {
    std::fs::write(path, format!("@echo off\r\n{body}\r\n"))?;
    Ok(())
}

#[cfg(not(windows))]
fn write_runtime_command_for_test(path: &std::path::Path, body: &str) -> anyhow::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::write(path, format!("#!/bin/sh\n{body}\n"))?;
    let mut permissions = std::fs::metadata(path)?.permissions();
    permissions.set_mode(0o755);
    std::fs::set_permissions(path, permissions)?;
    Ok(())
}

pub async fn build_sqlite_backed_app_service_with_fake_mcp_runtime_for_test(
    workspace_root: PathBuf,
) -> anyhow::Result<ConfiguredSqliteSessionRuntimeAppService<StubChatModel>> {
    std::fs::create_dir_all(&workspace_root)?;
    let db_path = std::env::temp_dir().join(format!(
        "zen-agent-mcp-runtime-{}.sqlite3",
        uuid::Uuid::new_v4()
    ));
    let database_url = format!("sqlite://{}", db_path.to_string_lossy().replace('\\', "/"));
    let store = SqliteRuntimeStateStore::connect(&database_url).await?;
    let tool = zen_agent_ports::McpToolDescriptor {
        name: "search_docs".to_owned(),
        description: "Search docs".to_owned(),
        input_schema_json: serde_json::json!({
            "type": "object",
            "required": ["query"],
            "properties": { "query": { "type": "string" } }
        })
        .to_string(),
        read_only: true,
    };
    let resource = zen_agent_ports::McpResourceDescriptor {
        uri: "file:///README.md".to_owned(),
        name: "Readme".to_owned(),
        content_type: Some("text/markdown".to_owned()),
    };
    let catalog = normalize_mcp_catalog(McpCatalogInput {
        server_id: "docs".to_owned(),
        display_name: "Docs".to_owned(),
        transport: "stdio".to_owned(),
        enabled: true,
        connection_state: "ready".to_owned(),
        trust_state: None,
        credential_refs: Vec::new(),
        tools: vec![tool.clone()],
        resources: vec![resource.clone()],
    })?;
    let mcp_client: Arc<dyn McpClientPort> = Arc::new(McpStdioClient::fake_for_test_with_runtime(
        "docs",
        vec![tool],
        vec![resource],
        vec![FakeMcpResourceContent {
            uri: "file:///README.md".to_owned(),
            content_json: serde_json::json!({
                "contents": [{ "uri": "file:///README.md", "text": "hello from docs" }]
            })
            .to_string(),
        }],
        vec![FakeMcpToolOutput {
            raw_tool_name: "search_docs".to_owned(),
            output_json: serde_json::json!({
                "matches": [{ "title": "Readme", "snippet": "hello from docs" }]
            })
            .to_string(),
        }],
    ));
    mcp_client
        .initialize(zen_agent_ports::McpInitializeRequest {
            server_id: "docs".to_owned(),
        })
        .await?;
    Ok(SessionRuntimeAppService::new(
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        StaticToolRegistry::for_v0_6_2_m2_with_mcp_sources(vec![catalog.source]),
        NativeAndLegacyToolExecutor::for_p4_m3_with_mcp_client(mcp_client.clone()),
        BuiltinPromptInjectionGuard::default(),
        BuiltinToolOutputCompactor::default(),
        StubChatModel::default(),
        StaticPersonalPolicyEvaluator::for_p4_m4(),
        store.clone(),
        StaticSandboxProfileCatalog::for_p4_m4(),
        StaticExtensionCatalog::for_p5_m1(),
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        Arc::new(store.clone()),
        store.clone(),
        store.clone(),
        store.clone(),
        workspace_root,
        PersonalBudgetLimit::session_tool_units(16),
    )
    .with_mcp_client(mcp_client))
}

pub async fn build_sqlite_backed_app_service_with_fake_http_mcp_runtime_for_test(
    workspace_root: PathBuf,
) -> anyhow::Result<ConfiguredSqliteSessionRuntimeAppService<StubChatModel>> {
    std::fs::create_dir_all(&workspace_root)?;
    let db_path = std::env::temp_dir().join(format!(
        "zen-agent-mcp-http-runtime-{}.sqlite3",
        uuid::Uuid::new_v4()
    ));
    let database_url = format!("sqlite://{}", db_path.to_string_lossy().replace('\\', "/"));
    let store = SqliteRuntimeStateStore::connect(&database_url).await?;
    let tool = zen_agent_ports::McpToolDescriptor {
        name: "search_docs".to_owned(),
        description: "Search docs".to_owned(),
        input_schema_json: serde_json::json!({
            "type": "object",
            "required": ["query"],
            "properties": { "query": { "type": "string" } }
        })
        .to_string(),
        read_only: true,
    };
    let catalog = normalize_mcp_catalog(McpCatalogInput {
        server_id: "docs_http".to_owned(),
        display_name: "Docs HTTP".to_owned(),
        transport: "http".to_owned(),
        enabled: true,
        connection_state: "ready".to_owned(),
        trust_state: Some("trusted".to_owned()),
        credential_refs: vec!["env:DOCS_TOKEN".to_owned()],
        tools: vec![tool.clone()],
        resources: Vec::new(),
    })?;
    let mcp_client: Arc<dyn McpClientPort> = Arc::new(McpStdioClient::fake_for_test_with_runtime(
        "docs_http",
        vec![tool],
        Vec::new(),
        Vec::new(),
        vec![FakeMcpToolOutput {
            raw_tool_name: "search_docs".to_owned(),
            output_json: serde_json::json!({
                "matches": [{ "title": "HTTP docs", "snippet": "hello from http docs" }]
            })
            .to_string(),
        }],
    ));
    mcp_client
        .initialize(zen_agent_ports::McpInitializeRequest {
            server_id: "docs_http".to_owned(),
        })
        .await?;
    Ok(SessionRuntimeAppService::new(
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        StaticToolRegistry::for_v0_6_2_m2_with_mcp_sources(vec![catalog.source]),
        NativeAndLegacyToolExecutor::for_p4_m3_with_mcp_client_and_transport_map(
            mcp_client.clone(),
            BTreeMap::from([("docs_http".to_owned(), "http".to_owned())]),
        ),
        BuiltinPromptInjectionGuard::default(),
        BuiltinToolOutputCompactor::default(),
        StubChatModel::default(),
        StaticPersonalPolicyEvaluator::for_p4_m4(),
        store.clone(),
        StaticSandboxProfileCatalog::for_p4_m4(),
        StaticExtensionCatalog::for_p5_m1(),
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        Arc::new(store.clone()),
        store.clone(),
        store.clone(),
        store.clone(),
        workspace_root,
        PersonalBudgetLimit::session_tool_units(16),
    )
    .with_mcp_client(mcp_client))
}

pub async fn build_sqlite_backed_app_service_with_mcp_operator_for_test(
    workspace_root: PathBuf,
) -> anyhow::Result<ConfiguredSqliteSessionRuntimeAppService<StubChatModel>> {
    std::fs::create_dir_all(&workspace_root)?;
    let db_path = std::env::temp_dir().join(format!(
        "zen-agent-mcp-operator-{}.sqlite3",
        uuid::Uuid::new_v4()
    ));
    let database_url = format!("sqlite://{}", db_path.to_string_lossy().replace('\\', "/"));
    let store = SqliteRuntimeStateStore::connect(&database_url).await?;
    let tool = zen_agent_ports::McpToolDescriptor {
        name: "search_docs".to_owned(),
        description: "Search docs".to_owned(),
        input_schema_json: serde_json::json!({
            "type": "object",
            "required": ["query"],
            "properties": { "query": { "type": "string" } }
        })
        .to_string(),
        read_only: true,
    };
    let resource = zen_agent_ports::McpResourceDescriptor {
        uri: "file:///README.md".to_owned(),
        name: "Readme".to_owned(),
        content_type: Some("text/markdown".to_owned()),
    };
    let mcp_client: Arc<dyn McpClientPort> = Arc::new(McpStdioClient::fake_for_test_with_runtime(
        "docs",
        vec![tool],
        vec![resource],
        vec![],
        vec![],
    ));

    Ok(SessionRuntimeAppService::new(
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        StaticToolRegistry::for_p4_m3(),
        NativeAndLegacyToolExecutor::for_p4_m3_with_mcp_client(mcp_client.clone()),
        BuiltinPromptInjectionGuard::default(),
        BuiltinToolOutputCompactor::default(),
        StubChatModel::default(),
        StaticPersonalPolicyEvaluator::for_p4_m4(),
        store.clone(),
        StaticSandboxProfileCatalog::for_p4_m4(),
        StaticExtensionCatalog::for_p5_m1(),
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        Arc::new(store.clone()),
        store.clone(),
        store.clone(),
        store.clone(),
        workspace_root,
        PersonalBudgetLimit::session_tool_units(16),
    )
    .with_mcp_client(mcp_client)
    .with_mcp_operator_store(Arc::new(store.clone()))
    .with_mcp_operator_config_catalog(McpOperatorConfigCatalogInput {
        configs: vec![McpOperatorConfigInput {
            server_id: "docs".to_owned(),
            display_name: "Docs".to_owned(),
            enabled: true,
            transport: "stdio".to_owned(),
            command: Some("fake-docs".to_owned()),
            runtime_kind: None,
            script_entrypoint: None,
            runtime_resolution: None,
            endpoint_url: None,
            args: vec!["--stdio".to_owned()],
            working_dir: None,
            env_keys: vec!["DOCS_TOKEN".to_owned()],
            credential_ref: None,
            header_ref_names: vec![],
            timeout_secs: 10,
            connect_timeout_secs: 10,
            request_timeout_secs: 10,
            max_response_bytes: 0,
            allow_localhost: false,
            startup_policy: "manual".to_owned(),
            allowed_tool_name_prefixes: vec!["mcp.docs.".to_owned()],
            allowed_resource_uri_prefixes: vec!["mcp://docs/".to_owned()],
            read_only: true,
            trust_state: Some("trusted".to_owned()),
        }],
        errors: vec![McpOperatorConfigErrorInput {
            file_name: "broken.json".to_owned(),
            reason_code: "mcp.operator.config.invalid".to_owned(),
            message: "invalid MCP config fixture".to_owned(),
        }],
    }))
}

pub async fn build_sqlite_backed_app_service_with_database_url_and_chat_model<M>(
    database_url: &str,
    chat_model: M,
) -> anyhow::Result<ConfiguredSqliteSessionRuntimeAppService<M>>
where
    M: ChatModelPort + Clone + 'static,
{
    build_sqlite_backed_app_service_with_database_url_workspace_root_and_chat_model(
        database_url,
        unique_temp_workspace_root("zen-agent-app-workspace"),
        chat_model,
    )
    .await
}

pub async fn build_sqlite_backed_app_service_with_session_tool_budget(
    max_tool_units: u32,
) -> anyhow::Result<SqliteSessionRuntimeAppService> {
    let mut path = std::env::temp_dir();
    path.push(format!(
        "zen-agent-app-budget-{}.sqlite3",
        uuid::Uuid::new_v4()
    ));
    let database_url = format!("sqlite://{}", path.to_string_lossy().replace('\\', "/"));
    let store = SqliteRuntimeStateStore::connect(&database_url).await?;
    let workspace_root = unique_temp_workspace_root("zen-agent-app-budget-workspace");
    std::fs::create_dir_all(&workspace_root)?;
    Ok(SessionRuntimeAppService::new(
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        StaticToolRegistry::for_p4_m3(),
        NativeAndLegacyToolExecutor::for_p4_m3(),
        BuiltinPromptInjectionGuard::default(),
        BuiltinToolOutputCompactor::default(),
        StubChatModel,
        StaticPersonalPolicyEvaluator::for_p4_m4(),
        store.clone(),
        StaticSandboxProfileCatalog::for_p4_m4(),
        StaticExtensionCatalog::for_p5_m1(),
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        Arc::new(store.clone()),
        store.clone(),
        store.clone(),
        store,
        workspace_root,
        PersonalBudgetLimit::session_tool_units(max_tool_units),
    ))
}

pub async fn build_memory_aware_test_service() -> anyhow::Result<MemoryAwareTestAppService> {
    let mut path = std::env::temp_dir();
    path.push(format!(
        "zen-agent-memory-aware-app-{}.sqlite3",
        uuid::Uuid::new_v4()
    ));
    let database_url = format!("sqlite://{}", path.to_string_lossy().replace('\\', "/"));
    build_memory_aware_test_service_with_database_url(&database_url).await
}

pub async fn build_memory_aware_test_service_with_database_url(
    database_url: &str,
) -> anyhow::Result<MemoryAwareTestAppService> {
    let store = SqliteRuntimeStateStore::connect(database_url).await?;
    let workspace_root = unique_temp_workspace_root("zen-agent-memory-aware-workspace");
    std::fs::create_dir_all(&workspace_root)?;

    Ok(SessionRuntimeAppService::new(
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        StaticToolRegistry::for_p4_m3(),
        NativeAndLegacyToolExecutor::for_p4_m3(),
        BuiltinPromptInjectionGuard::default(),
        BuiltinToolOutputCompactor::default(),
        RecordingChatModel::default(),
        StaticPersonalPolicyEvaluator::for_p4_m4(),
        store.clone(),
        StaticSandboxProfileCatalog::for_p4_m4(),
        StaticExtensionCatalog::for_p5_m1(),
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        Arc::new(store.clone()),
        store.clone(),
        store.clone(),
        store.clone(),
        workspace_root,
        PersonalBudgetLimit::session_tool_units(16),
    ))
}

pub async fn build_projection_read_test_service_with_database_url(
    database_url: &str,
) -> anyhow::Result<ProjectionReadTestAppService> {
    let store = SqliteRuntimeStateStore::connect(database_url).await?;
    let runtime_event_store = ProjectionReadSpyRuntimeEventStore::new(store.clone());
    let workspace_root = unique_temp_workspace_root("zen-agent-projection-read-workspace");
    std::fs::create_dir_all(&workspace_root)?;

    Ok(SessionRuntimeAppService::new(
        store.clone(),
        runtime_event_store,
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        StaticToolRegistry::for_p4_m3(),
        NativeAndLegacyToolExecutor::for_p4_m3(),
        BuiltinPromptInjectionGuard::default(),
        BuiltinToolOutputCompactor::default(),
        RecordingChatModel::default(),
        StaticPersonalPolicyEvaluator::for_p4_m4(),
        store.clone(),
        StaticSandboxProfileCatalog::for_p4_m4(),
        StaticExtensionCatalog::for_p5_m1(),
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        Arc::new(store.clone()),
        store.clone(),
        store.clone(),
        store.clone(),
        workspace_root,
        PersonalBudgetLimit::session_tool_units(16),
    ))
}

pub async fn build_memory_recall_failing_test_service(
) -> anyhow::Result<RecallFailingTestAppService> {
    let mut path = std::env::temp_dir();
    path.push(format!(
        "zen-agent-memory-recall-failing-app-{}.sqlite3",
        uuid::Uuid::new_v4()
    ));
    let database_url = format!("sqlite://{}", path.to_string_lossy().replace('\\', "/"));
    build_memory_recall_failing_test_service_with_database_url(&database_url).await
}

pub async fn build_memory_recall_failing_test_service_with_database_url(
    database_url: &str,
) -> anyhow::Result<RecallFailingTestAppService> {
    let store = SqliteRuntimeStateStore::connect(&database_url).await?;
    let workspace_root = unique_temp_workspace_root("zen-agent-memory-recall-failing-workspace");
    std::fs::create_dir_all(&workspace_root)?;
    let memory_store = FaultInjectingMemoryStore::recall_failing(store.clone());

    Ok(SessionRuntimeAppService::new(
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        memory_store,
        store.clone(),
        StaticToolRegistry::for_p4_m3(),
        NativeAndLegacyToolExecutor::for_p4_m3(),
        BuiltinPromptInjectionGuard::default(),
        BuiltinToolOutputCompactor::default(),
        RecordingChatModel::default(),
        StaticPersonalPolicyEvaluator::for_p4_m4(),
        store.clone(),
        StaticSandboxProfileCatalog::for_p4_m4(),
        StaticExtensionCatalog::for_p5_m1(),
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        Arc::new(store.clone()),
        store.clone(),
        store.clone(),
        store.clone(),
        workspace_root,
        PersonalBudgetLimit::session_tool_units(16),
    ))
}

pub async fn build_memory_write_failing_test_service() -> anyhow::Result<WriteFailingTestAppService>
{
    let mut path = std::env::temp_dir();
    path.push(format!(
        "zen-agent-memory-write-failing-app-{}.sqlite3",
        uuid::Uuid::new_v4()
    ));
    let database_url = format!("sqlite://{}", path.to_string_lossy().replace('\\', "/"));
    let store = SqliteRuntimeStateStore::connect(&database_url).await?;
    let workspace_root = unique_temp_workspace_root("zen-agent-memory-write-failing-workspace");
    std::fs::create_dir_all(&workspace_root)?;
    let memory_store = FaultInjectingMemoryStore::write_failing(store.clone());

    Ok(SessionRuntimeAppService::new(
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        memory_store,
        store.clone(),
        StaticToolRegistry::for_p4_m3(),
        NativeAndLegacyToolExecutor::for_p4_m3(),
        BuiltinPromptInjectionGuard::default(),
        BuiltinToolOutputCompactor::default(),
        RecordingChatModel::default(),
        StaticPersonalPolicyEvaluator::for_p4_m4(),
        store.clone(),
        StaticSandboxProfileCatalog::for_p4_m4(),
        StaticExtensionCatalog::for_p5_m1(),
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        Arc::new(store.clone()),
        store.clone(),
        store.clone(),
        store.clone(),
        workspace_root,
        PersonalBudgetLimit::session_tool_units(16),
    ))
}

pub async fn build_profile_recall_failing_test_service(
) -> anyhow::Result<ProfileRecallFailingTestAppService> {
    let mut path = std::env::temp_dir();
    path.push(format!(
        "zen-agent-profile-recall-failing-app-{}.sqlite3",
        uuid::Uuid::new_v4()
    ));
    let database_url = format!("sqlite://{}", path.to_string_lossy().replace('\\', "/"));
    let store = SqliteRuntimeStateStore::connect(&database_url).await?;
    let workspace_root = unique_temp_workspace_root("zen-agent-profile-recall-failing-workspace");
    std::fs::create_dir_all(&workspace_root)?;
    let profile_store = FaultInjectingProfileFactStore::recall_failing(store.clone());

    Ok(SessionRuntimeAppService::new(
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        StaticToolRegistry::for_p4_m3(),
        NativeAndLegacyToolExecutor::for_p4_m3(),
        BuiltinPromptInjectionGuard::default(),
        BuiltinToolOutputCompactor::default(),
        RecordingChatModel::default(),
        StaticPersonalPolicyEvaluator::for_p4_m4(),
        store.clone(),
        StaticSandboxProfileCatalog::for_p4_m4(),
        StaticExtensionCatalog::for_p5_m1(),
        store.clone(),
        profile_store,
        store.clone(),
        store.clone(),
        Arc::new(store.clone()),
        store.clone(),
        store.clone(),
        store.clone(),
        workspace_root,
        PersonalBudgetLimit::session_tool_units(16),
    ))
}

pub async fn build_autonomy_audit_write_failing_test_service(
) -> anyhow::Result<AutonomyAuditWriteFailingTestAppService> {
    let mut path = std::env::temp_dir();
    path.push(format!(
        "zen-agent-autonomy-audit-write-failing-app-{}.sqlite3",
        uuid::Uuid::new_v4()
    ));
    let database_url = format!("sqlite://{}", path.to_string_lossy().replace('\\', "/"));
    build_autonomy_audit_write_failing_test_service_with_database_url(&database_url).await
}

pub async fn build_autonomy_audit_write_failing_test_service_with_database_url(
    database_url: &str,
) -> anyhow::Result<AutonomyAuditWriteFailingTestAppService> {
    let store = SqliteRuntimeStateStore::connect(&database_url).await?;
    let workspace_root = unique_temp_workspace_root("zen-agent-autonomy-audit-write-failing");
    std::fs::create_dir_all(&workspace_root)?;
    let autonomy_store = FaultInjectingAutonomyStore::audit_write_failing(store.clone());

    Ok(SessionRuntimeAppService::new(
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        StaticToolRegistry::for_p4_m3(),
        NativeAndLegacyToolExecutor::for_p4_m3(),
        BuiltinPromptInjectionGuard::default(),
        BuiltinToolOutputCompactor::default(),
        RecordingChatModel::default(),
        StaticPersonalPolicyEvaluator::for_p4_m4(),
        store.clone(),
        StaticSandboxProfileCatalog::for_p4_m4(),
        StaticExtensionCatalog::for_p5_m1(),
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        Arc::new(store.clone()),
        store.clone(),
        autonomy_store.clone(),
        autonomy_store,
        workspace_root,
        PersonalBudgetLimit::session_tool_units(16),
    ))
}

fn unique_temp_workspace_root(prefix: &str) -> PathBuf {
    std::env::temp_dir().join(format!("{prefix}-{}", uuid::Uuid::new_v4()))
}

pub fn build_bootstrap_workspace() -> WorkspaceId {
    bootstrap_workspace("default")
}

pub async fn build_compatibility_snapshot_for_p5_m4() -> anyhow::Result<CompatibilityMatrixSnapshot>
{
    let service = CompatibilityAppService::new(StaticCompatibilityCatalog::for_p5_m4());
    service.list_compatibility().await
}
