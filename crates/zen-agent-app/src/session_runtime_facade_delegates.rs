// M4 compatibility facade: thin RuntimeArchitecture delegates for SessionRuntimeAppService.
use super::*;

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

    pub async fn list_mcp_servers_for_operator(&self) -> Result<Vec<McpServerOperatorSnapshot>> {
        self.runtime_architecture
            .list_mcp_servers_for_operator()
            .await
    }

    pub async fn inspect_mcp_server_for_operator(
        &self,
        server_id: impl AsRef<str>,
    ) -> Result<McpServerOperatorSnapshot> {
        self.runtime_architecture
            .inspect_mcp_server_for_operator(server_id.as_ref())
            .await
    }

    pub async fn enable_mcp_server_for_operator(
        &self,
        server_id: impl AsRef<str>,
    ) -> Result<McpServerOperatorSnapshot> {
        self.runtime_architecture
            .enable_mcp_server_for_operator(server_id.as_ref())
            .await
    }

    pub async fn disable_mcp_server_for_operator(
        &self,
        server_id: impl AsRef<str>,
        disabled_reason: Option<String>,
    ) -> Result<McpServerOperatorSnapshot> {
        self.runtime_architecture
            .disable_mcp_server_for_operator(server_id.as_ref(), disabled_reason)
            .await
    }

    pub async fn check_mcp_server_for_operator(
        &self,
        server_id: impl AsRef<str>,
    ) -> Result<McpServerCheckEvidence> {
        self.runtime_architecture
            .check_mcp_server_for_operator(server_id.as_ref())
            .await
    }

    pub async fn list_tool_registry_conflicts(
        &self,
    ) -> Result<Vec<zen_agent_ports::ToolRegistryConflict>> {
        self.runtime_architecture
            .list_tool_registry_conflicts()
            .await
    }

    pub async fn start_session(&self) -> Result<SessionRuntimeSnapshot> {
        self.runtime_architecture.start_session().await
    }

    pub async fn get_session(&self, session_id: String) -> Result<Option<SessionRuntimeSnapshot>> {
        self.runtime_architecture.get_session(session_id).await
    }

    pub async fn get_readiness(&self, request: ReadinessRequest) -> Result<ReadinessSnapshot> {
        self.runtime_architecture.get_readiness(request).await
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
            .execute_scheduled_automation_runs(self.runtime_architecture_ref(), request)
            .await
    }

    pub async fn list_scheduled_automation_runs_for_goal(
        &self,
        goal_id: String,
        limit: usize,
    ) -> Result<Vec<ScheduledAutomationRunSnapshot>> {
        self.runtime_architecture
            .list_scheduled_automation_runs_for_goal(goal_id, limit)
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
            .draft_resume_follow_up(self.runtime_architecture_ref(), request)
            .await
    }

    pub async fn list_ready_follow_ups(&self, limit: usize) -> Result<Vec<FollowUpTaskSnapshot>> {
        self.runtime_architecture.list_ready_follow_ups(limit).await
    }

    pub async fn link_task_to_goal_memory(
        &self,
        goal_id: &str,
        task_id: &str,
        source_description: String,
    ) -> Result<GoalMemoryLinkSnapshot> {
        self.runtime_architecture
            .link_task_to_goal_memory(goal_id, task_id, source_description)
            .await
    }

    pub async fn link_experience_to_goal_memory(
        &self,
        goal_id: &str,
        experience_id: &str,
        source_description: String,
    ) -> Result<GoalMemoryLinkSnapshot> {
        self.runtime_architecture
            .link_experience_to_goal_memory(goal_id, experience_id, source_description)
            .await
    }

    pub async fn link_memory_evidence_chunk_to_goal_memory(
        &self,
        goal_id: &str,
        chunk_id: &str,
    ) -> Result<GoalMemoryLinkSnapshot> {
        self.runtime_architecture
            .link_memory_evidence_chunk_to_goal_memory(goal_id, chunk_id)
            .await
    }

    pub async fn link_profile_fact_to_goal_memory(
        &self,
        goal_id: &str,
        profile_fact_id: &str,
        source_description: String,
    ) -> Result<GoalMemoryLinkSnapshot> {
        self.runtime_architecture
            .link_profile_fact_to_goal_memory(goal_id, profile_fact_id, source_description)
            .await
    }

    pub async fn link_skill_version_to_goal_memory(
        &self,
        goal_id: &str,
        skill_version_id: &str,
        source_description: String,
    ) -> Result<GoalMemoryLinkSnapshot> {
        self.runtime_architecture
            .link_skill_version_to_goal_memory(goal_id, skill_version_id, source_description)
            .await
    }

    pub async fn list_goal_memory_links(
        &self,
        goal_id: &str,
        limit: usize,
    ) -> Result<Vec<GoalMemoryLinkSnapshot>> {
        self.runtime_architecture
            .list_goal_memory_links(goal_id, limit)
            .await
    }

    pub async fn submit_prompt(
        &self,
        session_id: String,
        prompt_text: String,
    ) -> Result<SubmitPromptResult> {
        self.runtime_architecture
            .submit_prompt(self.runtime_architecture_ref(), session_id, prompt_text)
            .await
    }

    pub async fn submit_prompt_with_skills(
        &self,
        session_id: String,
        prompt_text: String,
        skill_names: Vec<String>,
    ) -> Result<SubmitPromptResult> {
        self.runtime_architecture
            .submit_prompt_with_skills(
                self.runtime_architecture_ref(),
                session_id,
                prompt_text,
                skill_names,
            )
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
        self.runtime_architecture
            .submit_gateway_prompt(gateway_name, external_thread_id, prompt_text, skill_names)
            .await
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
        self.channel()
            .poll_channel_transport(adapter_id, cursor, limit)
            .await
    }

    pub async fn submit_channel_ingress(
        &self,
        request: ChannelIngressRequest,
    ) -> Result<ChannelIngressResult> {
        self.channel().submit_channel_ingress(request).await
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
        use crate::channel::service::ChannelIngressPromptSubmitRunner;
        use crate::channel::workflow::feishu_callback as feishu_callback_workflow;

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
                ChannelIngressPromptSubmitRunner::execute_channel_ingress_prompt_submit(
                    self.runtime_architecture_ref(),
                    prepared,
                )
                .await?,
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

    pub async fn build_prompt_context_snapshot_for_test(
        &self,
        session_id: String,
        prompt_text: &str,
    ) -> Result<PromptContextSnapshot> {
        self.runtime_architecture
            .build_prompt_context_snapshot_for_test(session_id, prompt_text)
            .await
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
            .inspect_aggregated_diagnostics(self.runtime_architecture_ref(), request)
            .await
    }

    pub async fn get_experience_record_for_task(
        &self,
        task_id: String,
    ) -> Result<Option<ExperienceRecordSnapshot>> {
        self.runtime_architecture
            .get_experience_record_for_task(task_id)
            .await
    }

    pub async fn list_experience_records_for_session(
        &self,
        session_id: String,
        limit: usize,
    ) -> Result<Vec<ExperienceRecordSnapshot>> {
        self.runtime_architecture
            .list_experience_records_for_session(session_id, limit)
            .await
    }

    pub async fn list_learning_intents(
        &self,
        workspace_id: String,
        state: Option<String>,
        limit: usize,
    ) -> Result<Vec<LearningIntentSnapshot>> {
        self.runtime_architecture
            .list_learning_intents(workspace_id, state, limit)
            .await
    }

    pub async fn get_learning_intent(
        &self,
        learning_intent_id: String,
    ) -> Result<Option<LearningIntentSnapshot>> {
        self.runtime_architecture
            .get_learning_intent(learning_intent_id)
            .await
    }

    pub async fn review_learning_intent(
        &self,
        learning_intent_id: String,
        decision: String,
        reviewed_by: String,
        review_note: String,
    ) -> Result<Option<LearningIntentSnapshot>> {
        self.runtime_architecture
            .review_learning_intent(learning_intent_id, decision, reviewed_by, review_note)
            .await
    }

    pub async fn route_learning_intent(
        &self,
        learning_intent_id: String,
        operator_id: String,
        route_note: String,
    ) -> Result<Option<LearningIntentSnapshot>> {
        self.runtime_architecture
            .route_learning_intent(learning_intent_id, operator_id, route_note)
            .await
    }

    pub async fn list_profile_facts(
        &self,
        state: Option<String>,
        limit: usize,
    ) -> Result<Vec<ProfileFactSnapshot>> {
        self.runtime_architecture
            .list_profile_facts(state, limit)
            .await
    }

    pub async fn get_profile_fact(
        &self,
        profile_fact_id: String,
    ) -> Result<Option<ProfileFactSnapshot>> {
        self.runtime_architecture
            .get_profile_fact(profile_fact_id)
            .await
    }

    pub async fn explain_profile_fact(&self, profile_fact_id: String) -> Result<Option<String>> {
        self.runtime_architecture
            .explain_profile_fact(profile_fact_id)
            .await
    }

    pub async fn disable_profile_fact(
        &self,
        profile_fact_id: String,
        reason: String,
    ) -> Result<Option<ProfileFactSnapshot>> {
        self.runtime_architecture
            .disable_profile_fact(profile_fact_id, reason)
            .await
    }

    pub async fn reset_profile_facts(&self) -> Result<u64> {
        self.runtime_architecture.reset_profile_facts().await
    }

    pub async fn list_skill_candidates(
        &self,
        state: Option<String>,
        limit: usize,
    ) -> Result<Vec<SkillCandidateSnapshot>> {
        self.runtime_architecture
            .list_skill_candidates(state, limit)
            .await
    }

    pub async fn get_skill_candidate(
        &self,
        skill_candidate_id: String,
    ) -> Result<Option<SkillCandidateSnapshot>> {
        self.runtime_architecture
            .get_skill_candidate(skill_candidate_id)
            .await
    }

    pub async fn accept_skill_candidate(
        &self,
        skill_candidate_id: String,
        operator_note: String,
    ) -> Result<Option<SkillCandidateSnapshot>> {
        self.runtime_architecture
            .accept_skill_candidate(skill_candidate_id, operator_note)
            .await
    }

    pub async fn reject_skill_candidate(
        &self,
        skill_candidate_id: String,
        operator_note: String,
    ) -> Result<Option<SkillCandidateSnapshot>> {
        self.runtime_architecture
            .reject_skill_candidate(skill_candidate_id, operator_note)
            .await
    }

    pub async fn archive_skill_candidate(
        &self,
        skill_candidate_id: String,
        operator_note: String,
    ) -> Result<Option<SkillCandidateSnapshot>> {
        self.runtime_architecture
            .archive_skill_candidate(skill_candidate_id, operator_note)
            .await
    }

    pub async fn import_skill_candidate(
        &self,
        skill_candidate_id: String,
        operator_note: String,
    ) -> Result<Option<SkillRegistryEntrySnapshot>> {
        self.runtime_architecture
            .import_skill_candidate(skill_candidate_id, operator_note)
            .await
    }

    pub async fn import_filesystem_skill_package(
        &self,
        skill_name: String,
        operator_note: String,
    ) -> Result<Option<SkillRegistryEntrySnapshot>> {
        self.runtime_architecture
            .import_filesystem_skill_package(skill_name, operator_note)
            .await
    }

    pub async fn list_skill_registry_entries(
        &self,
        state: Option<String>,
        limit: usize,
    ) -> Result<Vec<SkillRegistryEntrySnapshot>> {
        self.runtime_architecture
            .list_skill_registry_entries(state, limit)
            .await
    }

    pub async fn get_skill_registry_entry(
        &self,
        skill_registry_entry_id: String,
    ) -> Result<Option<SkillRegistryEntrySnapshot>> {
        self.runtime_architecture
            .get_skill_registry_entry(skill_registry_entry_id)
            .await
    }

    pub async fn activate_skill_version(
        &self,
        skill_registry_entry_id: String,
        skill_version_id: String,
    ) -> Result<Option<SkillRegistryEntrySnapshot>> {
        self.runtime_architecture
            .activate_skill_version(skill_registry_entry_id, skill_version_id)
            .await
    }

    pub async fn disable_skill_registry_entry(
        &self,
        skill_registry_entry_id: String,
    ) -> Result<Option<SkillRegistryEntrySnapshot>> {
        self.runtime_architecture
            .disable_skill_registry_entry(skill_registry_entry_id)
            .await
    }

    pub async fn retire_skill_registry_entry(
        &self,
        skill_registry_entry_id: String,
    ) -> Result<Option<SkillRegistryEntrySnapshot>> {
        self.runtime_architecture
            .retire_skill_registry_entry(skill_registry_entry_id)
            .await
    }

    pub async fn rollback_skill_registry_entry(
        &self,
        skill_registry_entry_id: String,
        target_skill_version_id: String,
    ) -> Result<Option<SkillRegistryEntrySnapshot>> {
        self.runtime_architecture
            .rollback_skill_registry_entry(skill_registry_entry_id, target_skill_version_id)
            .await
    }

    pub async fn export_active_skill_version(
        &self,
        skill_registry_entry_id: String,
        target_package_dir: Option<String>,
        overwrite: bool,
        operator_note: String,
    ) -> Result<Option<SkillPackageExportSnapshot>> {
        self.runtime_architecture
            .export_active_skill_version(
                skill_registry_entry_id,
                target_package_dir,
                overwrite,
                operator_note,
            )
            .await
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
        self.runtime_architecture
            .get_tool_output_projection(&tool_call_id)
            .await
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
        if crate::task::service::is_terminal_task_state(&task.lifecycle_state) {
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
        ApprovedToolContinuationService::continue_after_approved_tool(
            self.runtime_architecture_ref(),
            resolution,
        )
        .await
    }

    pub(crate) async fn observe_terminal_approval_task(&self, task: TaskRecord) -> Result<()> {
        if crate::task::service::is_terminal_task_state(&task.lifecycle_state) {
            self.runtime_architecture
                .fire_task_outcome_watch_triggers(
                    &task.task_id,
                    &task.lifecycle_state,
                    OffsetDateTime::now_utc(),
                )
                .await?;
            let _ = self
                .runtime_architecture
                .project_terminal_experience_for_task(&task)
                .await;
        }
        Ok(())
    }
}
