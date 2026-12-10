use zen_agent_domain::LlmCompactionPolicy;
use zen_agent_ports::ChatModelPort;

use crate::{
    app::composition::{RuntimeArchitecture, TaskGraphRuntimeStore},
    autonomy::service::AutonomyAppService,
    channel::service::ChannelAppService,
    extensions::service::ExtensionsAppService,
    learning::service::LearningAppService,
    mcp::authorization::McpAuthorizationAppService,
    memory::service::MemoryAppService,
    scheduler::{SchedulerRuntimeConfig, SchedulerTickSummary, SchedulerWorkerKind},
    session::service::{SessionAppService, SessionEventWatchRunner},
    stewardship::service::StewardshipAppService,
    task::service::{BackgroundSchedulerRunner, TaskAppService, TaskEventWatchRunner},
};

#[derive(Clone, Debug)]
pub struct ZenAgentApp {
    architecture: RuntimeArchitecture,
}

impl ZenAgentApp {
    pub async fn execution_todo(
        &self,
        session: &zen_agent_domain::SessionId,
        owner: zen_agent_domain::UserId,
    ) -> anyhow::Result<Option<zen_agent_domain::ExecutionTodo>> {
        self.architecture.execution_todo(session, owner).await
    }

    pub async fn pending_turn_interaction(&self, session: &zen_agent_domain::SessionId, owner: zen_agent_domain::UserId) -> anyhow::Result<Option<zen_agent_domain::TurnInteraction>> {
        self.architecture.pending_turn_interaction(session, owner).await
    }

    pub async fn resolve_turn_interaction(&self, session: &zen_agent_domain::SessionId, owner: zen_agent_domain::UserId, id: &zen_agent_domain::InteractionId, revision: u64, decision: zen_agent_domain::InteractionDecision) -> anyhow::Result<()> {
        self.architecture.resolve_turn_interaction(session, owner, id, revision, decision).await
    }

    pub async fn resume_one_turn_interaction(&self) -> anyhow::Result<bool> {
        self.architecture.resume_one_turn_interaction().await
    }
    pub fn team_policy_summary(&self) -> Option<zen_agent_domain::TeamPolicySummary> {
        self.architecture.team_policy_summary()
    }
    pub async fn maintain_approval_cards(&self, now: time::OffsetDateTime) -> anyhow::Result<()> {
        if let Some(cards) = &self.architecture.options().approval_cards {
            cards.maintain(now).await?;
        }
        Ok(())
    }
    pub async fn close_mcp_process_sessions(&self) -> anyhow::Result<()> {
        if let Some(bridge) = &self.architecture.options().sandbox_process_bridge {
            bridge.shutdown_mcp_sessions().await?;
        }
        Ok(())
    }
    pub(crate) fn from_architecture(architecture: RuntimeArchitecture) -> Self {
        Self { architecture }
    }

    pub(crate) fn architecture(&self) -> &RuntimeArchitecture {
        &self.architecture
    }

    pub(crate) fn architecture_mut(&mut self) -> &mut RuntimeArchitecture {
        &mut self.architecture
    }

    pub fn tool_execution_gate(
        &self,
    ) -> Option<std::sync::Arc<zen_agent_adapters::mobile_access::execution::ToolExecutionGate>>
    {
        self.architecture
            .options()
            .result_admission
            .as_ref()
            .map(|c| c.execution_gate.clone())
    }

    pub fn readonly_tools(&self) -> crate::mobile_access::dispatch::ReadonlyDispatcher {
        self.architecture.readonly_tools()
    }

    /// Enables or disables read-only Plan Mode for a specific session.
    pub async fn set_session_plan_mode(&self, session_id: &zen_agent_domain::SessionId, enabled: bool) -> anyhow::Result<()> {
        self.architecture.set_plan_mode(session_id, enabled).await
    }

    /// Returns whether read-only Plan Mode is currently active for a session.
    pub async fn is_session_plan_mode(&self, session_id: &zen_agent_domain::SessionId) -> anyhow::Result<bool> {
        self.architecture.plan_mode(session_id).await
    }

    pub fn plan_mode_registry(&self) -> std::sync::Arc<crate::app::tool_hooks::PlanModeRegistry> {
        self.architecture.options().plan_mode.clone()
    }

    pub fn session(&self) -> SessionAppService<'_, dyn ChatModelPort + '_> {
        SessionAppService::new(
            self.architecture(),
            self.architecture().session_service(),
            self.architecture(),
            self.architecture.skill_attachment_policy_source(),
            self.architecture.chat_model(),
        )
    }

    pub fn session_event_watch_runner(&self) -> SessionEventWatchRunner {
        self.architecture().session_event_watch_runner()
    }

    pub fn session_skill_maintenance_runner(&self) -> crate::SessionSkillMaintenanceRunner {
        self.architecture().session_skill_maintenance_runner()
    }

    pub fn session_skill_metrics_inspector(&self) -> crate::SessionSkillMetricsInspector {
        self.architecture().session_skill_metrics_inspector()
    }

    pub fn task_event_watch_runner(&self) -> TaskEventWatchRunner {
        self.architecture().task_event_watch_runner()
    }

    pub fn background_scheduler_runner(&self) -> BackgroundSchedulerRunner {
        self.architecture().background_scheduler_runner()
    }

    pub async fn run_scheduler_worker_once(
        &self,
        kind: SchedulerWorkerKind,
        runtime: &SchedulerRuntimeConfig,
        now: time::OffsetDateTime,
    ) -> anyhow::Result<SchedulerTickSummary> {
        runtime.validate()?;
        if !runtime.enabled {
            return Ok(SchedulerTickSummary::default());
        }
        match kind {
            SchedulerWorkerKind::Maintenance => {
                self.run_maintenance_worker(runtime, now, None).await
            }
            SchedulerWorkerKind::BackgroundJob => {
                self.architecture()
                    .task_service()
                    .run_configured_background_jobs_once(
                        &format!("{}:background-job", runtime.holder_id),
                        &runtime.background_jobs,
                        &runtime.retry,
                        now,
                    )
                    .await
            }
            SchedulerWorkerKind::StewardshipTrigger => {
                if !runtime.stewardship_enabled || !runtime.stewardship_triggers.enabled {
                    return Ok(SchedulerTickSummary::default());
                }
                let tick = self
                    .architecture()
                    .stewardship_service()
                    .evaluate_follow_up_triggers(now, runtime.stewardship_triggers.batch_limit)
                    .await?;
                Ok(SchedulerTickSummary {
                    inspected_count: tick.fired_trigger_count + tick.skipped_trigger_count,
                    reserved_count: tick.ready_follow_up_count,
                    executed_count: tick.fired_trigger_count,
                    failed_count: tick.degraded_trigger_count,
                    ..Default::default()
                })
            }
            SchedulerWorkerKind::ScheduledAutomation => {
                if !runtime.stewardship_enabled || !runtime.scheduled_automations.enabled {
                    return Ok(SchedulerTickSummary::default());
                }
                let tick = self
                    .architecture()
                    .stewardship_service()
                    .execute_configured_scheduled_automation_runs(
                        self.architecture(),
                        None,
                        format!("{}:scheduled-automation", runtime.holder_id),
                        now,
                        runtime.scheduled_automations.clone(),
                        runtime.retry.clone(),
                    )
                    .await?;
                Ok(SchedulerTickSummary {
                    claimed_count: tick.claimed_count,
                    executed_count: tick.observed_count
                        + tick.draft_created_count
                        + tick.approval_created_count
                        + tick.delivery_queued_count
                        + tick.tool_executed_count
                        + tick.blocked_count
                        + tick.degraded_count,
                    failed_count: tick.dead_lettered_count + tick.recovery_required_count,
                    retry_scheduled_count: tick.retry_scheduled_count,
                    dead_lettered_count: tick.dead_lettered_count,
                    recovery_required_count: tick.recovery_required_count,
                    stale_fence_count: tick.stale_fence_count,
                    inspected_count: tick.inspected_count,
                    ..Default::default()
                })
            }
        }
    }

    pub fn task(&self) -> TaskAppService<'_, dyn TaskGraphRuntimeStore + '_> {
        TaskAppService::new(
            self.architecture(),
            self.architecture().task_service(),
            self.architecture().tool_service(),
            self.architecture().task_graph_store(),
            self.architecture(),
            self.architecture(),
        )
    }

    pub fn memory(&self) -> MemoryAppService<'_> {
        MemoryAppService::new(self.architecture().memory_service())
    }

    pub fn learning(&self) -> LearningAppService<'_> {
        LearningAppService::new(self.architecture().learning_service())
    }

    pub fn channel(&self) -> ChannelAppService<'_> {
        ChannelAppService::new(
            self.architecture().channel_service(),
            self.architecture(),
            self.architecture(),
        )
    }

    pub fn stewardship(&self) -> StewardshipAppService<'_> {
        StewardshipAppService::new(
            self.architecture().stewardship_service(),
            self.architecture(),
            self.architecture(),
            self.architecture(),
        )
    }

    pub fn autonomy(&self) -> AutonomyAppService<'_> {
        AutonomyAppService::new(self.architecture().autonomy_service())
    }

    pub fn extensions(&self) -> ExtensionsAppService<'_> {
        ExtensionsAppService::new(
            self.architecture().extensions_service(),
            self.architecture(),
        )
    }

    pub fn mcp_authorization(&self) -> McpAuthorizationAppService<'_> {
        McpAuthorizationAppService::new(self.architecture())
    }

    pub fn diagnostics(&self) -> DiagnosticsAppService<'_> {
        DiagnosticsAppService {
            runtime: self.architecture(),
        }
    }

    pub async fn list_knowledge_backends_for_operator(
        &self,
    ) -> Result<crate::KnowledgeListSnapshot, crate::KnowledgeServiceError> {
        self.architecture()
            .knowledge_service()
            .list_for_operator()
            .await
    }

    pub async fn inspect_knowledge_backend_for_operator(
        &self,
        backend_id: impl Into<String>,
    ) -> Result<crate::KnowledgeBackendOperatorSnapshot, crate::KnowledgeServiceError> {
        self.architecture()
            .knowledge_service()
            .inspect_for_operator(backend_id.into())
            .await
    }

    pub async fn check_knowledge_backend_for_operator(
        &self,
        backend_id: impl Into<String>,
    ) -> Result<crate::KnowledgeCheckSnapshot, crate::KnowledgeServiceError> {
        self.architecture()
            .knowledge_service()
            .check_for_operator(backend_id.into())
            .await
    }

    pub async fn search_knowledge_for_operator(
        &self,
        request: crate::KnowledgeOperatorSearchRequest,
    ) -> Result<crate::KnowledgeSearchResponse, crate::KnowledgeServiceError> {
        self.architecture()
            .knowledge_service()
            .search_for_operator(request)
            .await
    }

    pub async fn knowledge_readiness_for_operator(
        &self,
        now: time::OffsetDateTime,
    ) -> Result<crate::KnowledgeReadinessSnapshot, crate::KnowledgeServiceError> {
        self.architecture()
            .knowledge_service()
            .readiness_for_operator(now)
            .await
    }

    pub fn runtime_options_for_test(&self) -> crate::RuntimeOptionsSnapshot {
        self.architecture().options().snapshot()
    }

    pub(crate) fn maintenance_available(&self) -> bool {
        self.architecture().options().maintenance.is_some()
    }

    pub(crate) async fn run_maintenance_worker(
        &self,
        runtime: &SchedulerRuntimeConfig,
        now: time::OffsetDateTime,
        stop: Option<tokio::sync::watch::Receiver<bool>>,
    ) -> anyhow::Result<SchedulerTickSummary> {
        runtime.validate()?;
        if !runtime.enabled || !runtime.maintenance.enabled {
            return Ok(SchedulerTickSummary::default());
        }
        let service = self
            .architecture()
            .options()
            .maintenance
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("maintenance.backend_unavailable"))?;
        service.run_once(runtime, now, stop).await
    }

    pub async fn resolve_frontier_runtime_policy_for_workspace(
        &self,
        workspace_id: &str,
    ) -> anyhow::Result<zen_agent_domain::ResolvedFrontierRuntimePolicy> {
        anyhow::ensure!(
            !workspace_id.trim().is_empty(),
            "workspace id must not be empty"
        );
        crate::app::frontier_rollout::resolve_frontier_runtime_policy(
            self.architecture().options(),
            self.architecture().frontier_runtime_policy_store(),
            workspace_id,
        )
        .await
    }

    pub async fn upsert_workspace_frontier_runtime_policy_override(
        &self,
        workspace_id: String,
        override_policy: zen_agent_domain::FrontierRuntimePolicyOverride,
        rollback_owner_note: String,
    ) -> anyhow::Result<zen_agent_ports::WorkspaceFrontierRuntimePolicyOverrideRecord> {
        anyhow::ensure!(
            !workspace_id.trim().is_empty(),
            "workspace id must not be empty"
        );
        anyhow::ensure!(
            !rollback_owner_note.trim().is_empty(),
            "rollback owner note must not be empty"
        );
        self.architecture()
            .frontier_runtime_policy_store()
            .upsert_workspace_frontier_runtime_policy_override(
                workspace_id,
                override_policy,
                rollback_owner_note,
                time::OffsetDateTime::now_utc(),
            )
            .await
    }

    pub async fn get_workspace_frontier_runtime_policy_override(
        &self,
        workspace_id: &str,
    ) -> anyhow::Result<Option<zen_agent_ports::WorkspaceFrontierRuntimePolicyEnvelope>> {
        anyhow::ensure!(
            !workspace_id.trim().is_empty(),
            "workspace id must not be empty"
        );
        self.architecture()
            .frontier_runtime_policy_store()
            .get_workspace_frontier_runtime_policy_override(workspace_id)
            .await
    }

    pub async fn clear_workspace_frontier_runtime_policy_override(
        &self,
        workspace_id: &str,
    ) -> anyhow::Result<()> {
        anyhow::ensure!(
            !workspace_id.trim().is_empty(),
            "workspace id must not be empty"
        );
        self.architecture()
            .frontier_runtime_policy_store()
            .clear_workspace_frontier_runtime_policy_override(workspace_id)
            .await
    }

    pub fn assess_frontier_development_promotion(
        &self,
        input: zen_agent_domain::FrontierDevelopmentPromotionInput,
    ) -> zen_agent_domain::FrontierDevelopmentPromotionVerdict {
        input.assess()
    }

    pub fn runtime_service_names_for_test(&self) -> Vec<&'static str> {
        self.architecture().service_names()
    }

    pub fn runtime_architecture_snapshot_for_test(&self) -> crate::RuntimeArchitectureSnapshot {
        self.architecture().snapshot()
    }

    pub async fn get_session_skill_usage_for_test(
        &self,
        request: crate::GetSessionSkillUsageRequest,
    ) -> Result<crate::SessionSkillUsageSnapshot, crate::SkillUsageError> {
        self.architecture()
            .extensions_service()
            .get_session_skill_usage(request)
            .await
    }
    pub async fn prepare_skill_use_for_test(
        &self,
        request: crate::PrepareSkillUseRequest,
    ) -> Result<crate::SkillUseReviewSnapshot, crate::SkillUsageError> {
        self.architecture().prepare_skill_use(request).await
    }
    pub async fn confirm_skill_use_for_test(
        &self,
        request: crate::ConfirmSkillUseRequest,
    ) -> Result<crate::SkillUseMutationSnapshot, crate::SkillUsageError> {
        self.architecture().confirm_skill_use(request).await
    }
    pub async fn preview_skill_for_session_for_test(
        &self,
        request: crate::PreviewSkillForSessionRequest,
    ) -> Result<crate::SkillPreviewSnapshot, crate::SkillPreviewServiceError> {
        self.architecture().preview_skill_for_session(request).await
    }

    pub async fn resolve_skill_attachment_proposal_for_test(
        &self,
        request: crate::ResolveSkillAttachmentProposalRequest,
    ) -> Result<crate::SessionSkillMutationSnapshot, crate::SessionSkillAttachmentServiceError>
    {
        self.architecture()
            .resolve_skill_attachment_proposal(request)
            .await
    }

    pub async fn attach_session_skill_direct_for_test(
        &self,
        request: crate::AttachSessionSkillDirectRequest,
    ) -> Result<crate::SessionSkillMutationSnapshot, crate::SessionSkillAttachmentServiceError>
    {
        self.architecture()
            .attach_session_skill_direct(request)
            .await
    }

    pub async fn detach_session_skill_for_test(
        &self,
        request: crate::DetachSessionSkillRequest,
    ) -> Result<crate::SessionSkillMutationSnapshot, crate::SessionSkillAttachmentServiceError>
    {
        self.architecture().detach_session_skill(request).await
    }

    pub async fn get_session_skill_state_for_test(
        &self,
        request: crate::GetSessionSkillStateRequest,
    ) -> Result<crate::SessionSkillStateSnapshot, crate::SessionSkillAttachmentServiceError> {
        self.architecture()
            .extensions_service()
            .get_session_skill_state(request)
            .await
    }

    pub async fn recommend_skills_for_session_for_test(
        &self,
        session_id: String,
        query_text: String,
        limit: u32,
    ) -> anyhow::Result<crate::SkillRecommendationSnapshot> {
        self.architecture()
            .recommend_skills_for_session_for_test(crate::SessionSkillRecommendationRequest {
                session_id: zen_agent_domain::SessionId(uuid::Uuid::parse_str(&session_id)?),
                query_text,
                limit,
            })
            .await
    }

    pub async fn session_skill_state_for_test(
        &self,
        session_id: String,
    ) -> anyhow::Result<Option<zen_agent_domain::SessionSkillState>> {
        let session_id = zen_agent_domain::SessionId(uuid::Uuid::parse_str(&session_id)?);
        self.architecture()
            .session_skill_state_for_test(session_id)
            .await
    }

    pub fn with_llm_compaction_policy_for_test(mut self, policy: LlmCompactionPolicy) -> Self {
        self.architecture_mut()
            .update_options(|options| options.llm_compaction_policy = policy);
        self
    }

    pub async fn upsert_context_guard_state_for_test(
        &self,
        state: zen_agent_domain::ContextGuardState,
    ) -> anyhow::Result<zen_agent_domain::ContextGuardState> {
        self.architecture()
            .context_guard_store()
            .upsert_context_guard_state(state)
            .await
    }

    pub async fn get_context_guard_state_for_test(
        &self,
        session_id: zen_agent_domain::SessionId,
    ) -> anyhow::Result<Option<zen_agent_domain::ContextGuardState>> {
        self.architecture()
            .context_guard_store()
            .get_context_guard_state(&session_id)
            .await
    }

    pub async fn upsert_workspace_reduction_policy_override_for_test(
        &self,
        workspace_id: String,
        override_policy: zen_agent_domain::ContextReductionPolicyOverride,
    ) -> anyhow::Result<()> {
        self.architecture()
            .workspace_reduction_policy_store()
            .upsert_workspace_reduction_policy_override(
                workspace_id,
                override_policy,
                "test".to_owned(),
                time::OffsetDateTime::now_utc(),
            )
            .await?;
        Ok(())
    }

    pub async fn get_workspace_reduction_policy_override_for_test(
        &self,
        workspace_id: &str,
    ) -> anyhow::Result<Option<zen_agent_ports::WorkspaceReductionPolicyOverrideRecord>> {
        self.architecture()
            .workspace_reduction_policy_store()
            .get_workspace_reduction_policy_override(workspace_id)
            .await
    }

    pub async fn append_reduction_metric_sample_for_test(
        &self,
        sample: zen_agent_domain::ReductionInvocationMetricSample,
    ) -> anyhow::Result<()> {
        self.architecture()
            .reduction_metrics_store()
            .append_reduction_invocation_metric_sample(sample)
            .await
    }

    pub async fn get_readiness(
        &self,
        request: crate::ReadinessRequest,
    ) -> anyhow::Result<crate::ReadinessSnapshot> {
        self.architecture().get_readiness(request).await
    }

    pub async fn read_mcp_resource_for_test(
        &self,
        request: crate::ReadMcpResourceRequest,
    ) -> anyhow::Result<crate::McpResourceReadSnapshot> {
        self.architecture()
            .read_mcp_resource_for_test(request)
            .await
    }

    pub async fn list_registered_tools(
        &self,
        query: zen_agent_ports::ToolSpecQuery,
    ) -> anyhow::Result<Vec<zen_agent_domain::ToolSpec>> {
        self.architecture()
            .tool_service()
            .list_registered_tools(query)
            .await
    }

    pub async fn list_visible_tools_for_model(
        &self,
    ) -> anyhow::Result<Vec<zen_agent_domain::ToolSpec>> {
        self.architecture()
            .tool_service()
            .list_visible_tools_for_model()
            .await
    }

    pub async fn list_tool_registry_conflicts(
        &self,
    ) -> anyhow::Result<Vec<zen_agent_ports::ToolRegistryConflict>> {
        self.architecture()
            .tool_service()
            .list_registry_conflicts()
            .await
    }

    pub async fn list_tool_output_projections_for_test(
        &self,
        session_id: String,
    ) -> anyhow::Result<Vec<zen_agent_domain::ToolOutputContextProjectionRecord>> {
        let events = self
            .session()
            .list_runtime_events_after(session_id, 0)
            .await?;
        let mut projections = Vec::new();
        for event in events {
            if event.event_kind != "ToolCallCompleted" {
                continue;
            }
            let payload: zen_agent_domain::ToolCallCompletedPayload =
                serde_json::from_str(&event.payload_json)?;
            if let Some(projection) = self
                .architecture()
                .get_tool_output_projection(&payload.tool_call_id)
                .await?
            {
                projections.push(projection);
            }
        }
        Ok(projections)
    }
}

pub struct DiagnosticsAppService<'a> {
    runtime: &'a RuntimeArchitecture,
}

impl DiagnosticsAppService<'_> {
    pub async fn inspect_tool_diagnostics(
        &self,
    ) -> anyhow::Result<crate::task::snapshot::ToolDiagnosticsSnapshot> {
        self.runtime.inspect_tool_diagnostics().await
    }

    pub async fn check_mcp_server_for_operator(
        &self,
        server_id: &str,
    ) -> anyhow::Result<zen_agent_domain::McpServerCheckEvidence> {
        self.runtime.check_mcp_server_for_operator(server_id).await
    }

    pub async fn inspect_aggregated_diagnostics(
        &self,
        request: crate::AggregatedDiagnosticsRequest,
    ) -> anyhow::Result<crate::AggregatedDiagnosticsSnapshot> {
        self.runtime
            .inspect_aggregated_diagnostics(self.runtime, request)
            .await
    }

    pub async fn inspect_workspace_reduction_metrics(
        &self,
        workspace_id: String,
        start_unix_secs: i64,
        end_unix_secs: i64,
    ) -> anyhow::Result<Vec<zen_agent_domain::ReductionMetricsRollup>> {
        self.runtime
            .reduction_metrics_store()
            .list_reduction_metrics_rollups_for_workspace(
                workspace_id,
                zen_agent_domain::ReductionMetricsWindow {
                    start_unix_secs,
                    end_unix_secs,
                },
            )
            .await
    }

    pub async fn inspect_workspace_reduction_metrics_for_test(
        &self,
        workspace_id: String,
        start_unix_secs: i64,
        end_unix_secs: i64,
    ) -> anyhow::Result<Vec<zen_agent_domain::ReductionMetricsRollup>> {
        self.inspect_workspace_reduction_metrics(workspace_id, start_unix_secs, end_unix_secs)
            .await
    }

    pub async fn record_canary_promotion_assessment(
        &self,
        input: zen_agent_domain::CanaryPromotionAssessmentInput,
    ) -> anyhow::Result<zen_agent_domain::CanaryPromotionRecord> {
        validate_canary_promotion_assessment_input(&input)?;
        let baseline = self
            .runtime
            .reduction_metrics_store()
            .get_reduction_metrics_rollup(input.baseline_key.clone(), input.baseline_window)
            .await?;
        let canary = self
            .runtime
            .reduction_metrics_store()
            .get_reduction_metrics_rollup(input.canary_key.clone(), input.canary_window)
            .await?;
        let record = zen_agent_domain::CanaryPromotionRecord::assess(
            uuid::Uuid::new_v4().to_string(),
            baseline,
            canary,
            input.rollback_owner,
            input.operator_note,
            input.intent,
            time::OffsetDateTime::now_utc().unix_timestamp(),
        );
        self.runtime
            .canary_promotion_store()
            .append_canary_promotion_record(record.clone())
            .await?;
        Ok(record)
    }

    pub async fn get_canary_promotion_assessment(
        &self,
        record_id: String,
    ) -> anyhow::Result<Option<zen_agent_domain::CanaryPromotionRecord>> {
        self.runtime
            .canary_promotion_store()
            .get_canary_promotion_record(record_id)
            .await
    }

    pub async fn list_canary_promotion_assessments(
        &self,
        workspace_id: String,
        limit: usize,
    ) -> anyhow::Result<Vec<zen_agent_domain::CanaryPromotionRecord>> {
        if workspace_id.trim().is_empty() {
            anyhow::bail!("workspace_id is required");
        }
        self.runtime
            .canary_promotion_store()
            .list_canary_promotion_records_for_workspace(workspace_id, limit)
            .await
    }
}

fn validate_canary_promotion_assessment_input(
    input: &zen_agent_domain::CanaryPromotionAssessmentInput,
) -> anyhow::Result<()> {
    if input.workspace_id.trim().is_empty() {
        anyhow::bail!("workspace_id is required");
    }
    if input.rollback_owner.trim().is_empty() {
        anyhow::bail!("rollback_owner is required");
    }
    if input
        .operator_note
        .as_ref()
        .is_some_and(|note| note.len() > 1_024)
    {
        anyhow::bail!("operator_note exceeds 1024 bytes");
    }
    for (name, window) in [
        ("baseline_window", &input.baseline_window),
        ("canary_window", &input.canary_window),
    ] {
        if window.start_unix_secs >= window.end_unix_secs {
            anyhow::bail!("{name} must have start before end");
        }
    }
    if input.baseline_key.workspace_id != input.workspace_id
        || input.canary_key.workspace_id != input.workspace_id
    {
        anyhow::bail!("rollup keys must match workspace_id");
    }
    Ok(())
}
