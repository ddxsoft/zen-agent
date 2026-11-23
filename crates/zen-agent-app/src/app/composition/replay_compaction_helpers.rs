#[allow(unused_imports)]
use super::*;

impl RuntimeArchitecture {
    pub(super) async fn observe_hook_lifecycle_best_effort(&self, event: HookLifecycleEvent) {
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

    pub(super) async fn append_task_state_changed_event(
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

    pub(super) async fn persist_failed_turn_terminal_event(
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

    pub(super) async fn transition_task_record_with_runtime_effects(
        &self,
        task: TaskRecord,
        next: TaskLifecycleState,
        reason: &str,
        task_events: &mut Vec<TaskEventRecord>,
    ) -> anyhow::Result<TaskRecord> {
        let updated = self.transition_task_record(task, next, reason).await?;
        *task_events = self
            .repos
            .core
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

    pub(super) async fn apply_model_tool_transition_intent(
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

    pub(super) async fn apply_pending_model_tool_transitions(
        &self,
        outcome: &mut RegisteredToolExecutionOutcome,
    ) -> anyhow::Result<()> {
        let transitions = std::mem::take(&mut outcome.pending_task_transitions);
        for intent in transitions {
            outcome.task = self.apply_model_tool_transition_intent(intent).await?;
        }
        Ok(())
    }

    pub(super) async fn apply_recommended_tool_transition_for_model(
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

    pub(super) async fn apply_foreground_tool_failure_with_terminal(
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
            .adapters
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
                self.repos
                    .memory_and_context
                    .context_projections
                    .insert_tool_output_projection(projection)
                    .await?;
                let source_goal_id = self
                    .stewardship_service()
                    .active_goal_for_session(&session.session_id)
                    .await?
                    .map(|goal| goal.goal_id.0.to_string());
                let _ = self
                    .services
                    .memory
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
                self.repos
                    .memory_and_context
                    .context_projections
                    .insert_tool_output_projection(projection)
                    .await?;
                let source_goal_id = self
                    .stewardship_service()
                    .active_goal_for_session(&session.session_id)
                    .await?
                    .map(|goal| goal.goal_id.0.to_string());
                let _ = self
                    .services
                    .memory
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

    pub(super) async fn apply_optional_llm_tool_summary_for_projection(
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
            .repos
            .memory_and_context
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
            provider_label: Some(self.adapters.chat_model.provider_label()),
            model_label: reduction_policy.tool_summarizer_model.clone(),
        };
        let summarizer = ChatModelLlmCompactionSummarizer::new(self.adapters.chat_model.as_ref());
        let now = time::OffsetDateTime::now_utc();
        let output = apply_llm_compaction_summary(
            &*self.repos.memory_and_context.context_projections,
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
                provider_label: Some(self.adapters.chat_model.provider_label()),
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
            .repos
            .core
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
                .repos
                .memory_and_context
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
            .repos
            .learning_and_skills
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
        let visible_tools = self.tool_service().list_visible_tools_for_model().await?;
        let env =
            build_skill_runtime_environment_from_tools(visible_tools, &*self.adapters.extensions)
                .await?;
        let resolution = resolve_skill_attachments_with_environment(
            skill_names,
            &*self.adapters.extensions,
            &*self.repos.learning_and_skills.skill_registry,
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

    pub(super) async fn apply_optional_llm_compaction_to_prompt_context(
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
            .repos
            .memory_and_context
            .context_guard
            .get_context_guard_state(&session.session_id)
            .await?
        {
            if guard.compaction_disabled {
                return Ok(());
            }
        }
        let effective_policy = self.options.llm_compaction_policy.clone();
        let effective_model_label = Some(self.adapters.chat_model.model_label());
        if effective_policy.mode != LlmCompactionMode::LlmAssisted {
            return Ok(());
        }
        let Some(deterministic_summary) = prompt_context.checkpoint_block.clone() else {
            return Ok(());
        };
        let runtime_events = self
            .repos
            .core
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
            .repos
            .memory_and_context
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
            provider_label: Some(self.adapters.chat_model.provider_label()),
            model_label: effective_model_label.clone(),
        };
        let summarizer = ChatModelLlmCompactionSummarizer::new(self.adapters.chat_model.as_ref());
        let now = time::OffsetDateTime::now_utc();
        let output = apply_llm_compaction_summary(
            &*self.repos.memory_and_context.context_projections,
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
                provider_label: Some(self.adapters.chat_model.provider_label()),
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

    pub(super) async fn sync_context_guard_after_llm_compaction(
        &self,
        session_id: &SessionId,
        output: &crate::session::workflow::llm_compaction_integration::ApplyLlmCompactionOutput,
        reduction_policy: &ContextReductionPolicy,
        now: time::OffsetDateTime,
    ) -> anyhow::Result<()> {
        let existing = self
            .repos
            .memory_and_context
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
        self.repos
            .memory_and_context
            .context_guard
            .upsert_context_guard_state(next)
            .await?;
        Ok(())
    }

    pub(super) async fn evaluate_prompt_guard_for_task(
        &self,
        session: &SessionRecord,
        task_id: &TaskId,
        prompt_text: &str,
        source_kind: zen_agent_domain::PromptGuardSourceKind,
        next_sequence_no: &mut i64,
    ) -> anyhow::Result<zen_agent_domain::PromptGuardVerdict> {
        let verdict = self
            .adapters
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

    pub(super) async fn record_submit_evidence(
        &self,
        session: &SessionRecord,
        planned_task: &TaskRecord,
        gateway_ingress: Option<&crate::app::core_types::GatewayIngressContext>,
        channel_evidence: Option<&crate::app::core_types::ChannelPromptEvidenceInput>,
        next_sequence_no: &mut i64,
        recorded_at: time::OffsetDateTime,
    ) -> anyhow::Result<Option<ChannelPromptEvidenceSnapshot>> {
        if let Some(gateway_ingress) = gateway_ingress {
            self.repos
                .core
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
            self.repos
                .core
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
            if let Some(goal) = self
                .stewardship_service()
                .active_goal_for_session(&session.session_id)
                .await?
            {
                let source_id = channel_evidence
                    .source_ingress_event_id
                    .as_deref()
                    .map(Uuid::parse_str)
                    .transpose()?
                    .unwrap_or(planned_task.task_id.0);
                self.stewardship_service()
                    .record_goal_memory_link(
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

    pub(super) async fn record_submit_user_prompt(
        &self,
        session: &SessionRecord,
        planned_task: &TaskRecord,
        prompt_text: &str,
        memory_authority: crate::memory::workflow::archivist_source::MemoryArchivistAuthority,
        next_sequence_no: &mut i64,
        recorded_at: time::OffsetDateTime,
    ) -> anyhow::Result<()> {
        self.repos
            .core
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
}
