#[allow(unused_imports)]
use super::*;

#[allow(dead_code)]
impl RuntimeArchitecture {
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

    pub(super) async fn append_daily_skill_evidence(
        &self,
        session_id: &SessionId,
        records: Vec<crate::SkillDiscoveryEvidenceRecord>,
    ) -> Result<(), crate::SkillUsageError> {
        if records.is_empty() {
            return Ok(());
        }
        let summary = self
            .repos
            .core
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
        if !execution.evidence.is_empty() {
            let summary = self
                .repos
                .core
                .runtime_events
                .summarize_session_events(&execution.session_id)
                .await
                .map_err(|_| {
                    crate::SkillPreviewServiceError::new(
                        crate::SkillPreviewServiceErrorKind::Unavailable,
                        "skill.preview.evidence_read_unavailable",
                    )
                })?;
            let mut next_sequence_no = summary.last_sequence_no.unwrap_or(0).saturating_add(1);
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

    pub(super) async fn append_session_skill_mutation_evidence(
        &self,
        execution: crate::extensions::session_skill_attachment::SessionSkillMutationExecution,
    ) -> Result<crate::SessionSkillMutationSnapshot, crate::SessionSkillAttachmentServiceError>
    {
        if !execution.evidence.is_empty() {
            let summary = self
                .repos
                .core
                .runtime_events
                .summarize_session_events(&execution.session_id)
                .await
                .map_err(|_| {
                    crate::SessionSkillAttachmentServiceError::new(
                        crate::SessionSkillAttachmentServiceErrorKind::Unavailable,
                        "skill.session.evidence_read_unavailable",
                    )
                })?;
            let mut next_sequence_no = summary.last_sequence_no.unwrap_or(0).saturating_add(1);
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
        self.services
            .session_skill_state
            .read_persisted_state(&session_id)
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

    pub(super) async fn refresh_mcp_authorization_before_guarded_request(
        &self,
        server_id: &str,
    ) -> anyhow::Result<Option<crate::mcp::authorization::McpAuthorizationRefreshOperatorResult>>
    {
        let Some(config) = self
            .options
            .mcp_operator_config_catalog_shared
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .configs
            .iter()
            .find(|config| config.server_id == server_id)
            .cloned()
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

    pub(crate) async fn inspect_task(
        &self,
        task_id: String,
        after_sequence_no: i64,
        limit: usize,
    ) -> anyhow::Result<TaskDiagnosticsSnapshot> {
        anyhow::ensure!(
            !self.options.team_enforced
                && self.options.team_feishu.is_none()
                && self.options.session_workspace.is_none(),
            "team.resource.not_found"
        );
        let id = zen_agent_domain::TaskId(Uuid::parse_str(&task_id)?);
        let record = self
            .repos
            .core
            .tasks
            .get_local_task_for_diagnostics(&id)
            .await?
            .filter(|record| record.task_id == id)
            .ok_or_else(|| anyhow!("team.resource.not_found"))?;
        let session_id = record.session_id.clone();
        let task = self
            .task_service()
            .queries()
            .build_runtime_snapshot(record)
            .await?;
        let latest_approval = match task.latest_approval_request_id.clone() {
            Some(approval_id) => {
                self.task_service()
                    .get_approval_request(approval_id)
                    .await?
            }
            None => None,
        };
        let background_jobs = self
            .task_service()
            .list_task_background_jobs(task_id.clone())
            .await?;
        let tool_calls = self
            .tool_service()
            .list_task_tool_calls(task_id.clone())
            .await?;
        let task_events = self
            .task_service()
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

    pub(crate) async fn resolve_approval_response(
        &self,
        input: crate::app::core_types::ApprovalResponseResolutionInput,
    ) -> anyhow::Result<crate::app::services::task::PreparedApproval> {
        let (session_id, turn_id, recoverable_task) = self
            .services
            .task
            .approval_turn_binding(&input.approval_request_id)
            .await?;
        let claim = self.turn_cancellations.claim_approval_turn(
            crate::session::cancellation::TurnKey {
                session_id: session_id.0.to_string(),
                turn_id,
            },
            recoverable_task.map(|id| id.0.to_string()),
        )?;
        let turn_context = claim.as_ref().map(|claim| claim.context.clone());
        if let Some(context) = turn_context
            .as_ref()
            .filter(|turn| turn.active_interaction_claim().is_some())
        {
            context.wait_quiescent().await;
            context.checkpoint()?;
            anyhow::ensure!(
                context.active_interaction_claim().is_none(),
                "interaction.lease_lost"
            );
        }
        let mut prepared = self
            .services
            .task
            .resolve_approval_response(input, turn_context)
            .await?;
        prepared.claim = claim;
        Ok(prepared)
    }

    #[allow(dead_code)]
    pub(crate) async fn load_prompt_context(
        &self,
        input: PromptContextSourceRequest,
    ) -> anyhow::Result<PromptContextSourceData> {
        self.services.turn.load_prompt_context(input).await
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

    pub(super) async fn refresh_mcp_authorization_before_tool_request(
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
}
