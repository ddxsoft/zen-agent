#[allow(unused_imports)]
use super::*;

#[allow(dead_code)]
impl RuntimeArchitecture {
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
        let app = crate::app::runtime::ZenAgentApp::from_architecture(self.clone());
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
                    .tool_service()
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
