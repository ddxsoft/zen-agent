#[allow(unused_imports)]
use super::*;
use crate::session::workflow::llm_compaction_integration::LlmCompactionSummarizer;

pub(super) enum PromptAssemblyMode {
    Submit { allow_auxiliary_model_calls: bool },
    ReadOnly,
}

impl RuntimeArchitecture {
    pub(super) async fn record_submit_skill_context(
        &self,
        session: &SessionRecord,
        planned_task: &TaskRecord,
        skill_resolution: &SkillAttachmentResolution,
        next_sequence_no: &mut i64,
        selected_slots: Option<&[usize]>,
    ) -> anyhow::Result<()> {
        for skipped in submit_skips(skill_resolution, selected_slots.is_some()) {
            self.repos
                .core
                .runtime_events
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
                    recorded_at: time::OffsetDateTime::now_utc(),
                })
                .await?;
            *next_sequence_no += 1;
            self.services
                .extensions
                .record_turn_skill_feedback(
                    session,
                    &planned_task.task_id,
                    &skipped.skill_name,
                    skipped.skill_version_id.as_deref(),
                    Some(&skipped.reason_code),
                )
                .await;
        }

        let Some(selected_slots) = selected_slots else {
            return Ok(());
        };
        for (slot, attachment) in skill_resolution.attached.iter().enumerate() {
            let selected = selected_slots.binary_search(&slot).is_ok();
            self.repos
                .core
                .runtime_events
                .append_event(RuntimeEventRecord {
                    event_id: RuntimeEventId(Uuid::new_v4()),
                    session_id: session.session_id.clone(),
                    sequence_no: *next_sequence_no,
                    event_kind: if selected {
                        RuntimeEventKind::SkillContextAttached
                    } else {
                        RuntimeEventKind::SkillContextSkipped
                    },
                    payload_json: if selected {
                        serde_json::to_string(
                            &PromptExecutionWorkflow::skill_context_attached_payload(
                                planned_task.task_id.0.to_string(),
                                attachment,
                            ),
                        )?
                    } else {
                        serde_json::to_string(
                            &PromptExecutionWorkflow::skill_context_budget_skipped_payload(
                                planned_task.task_id.0.to_string(),
                                attachment,
                            ),
                        )?
                    },
                    recorded_at: time::OffsetDateTime::now_utc(),
                })
                .await?;
            *next_sequence_no += 1;
            self.services
                .extensions
                .record_turn_skill_feedback(
                    session,
                    &planned_task.task_id,
                    &attachment.skill_name,
                    attachment.skill_version_id.as_deref(),
                    (!selected).then_some("context_budget"),
                )
                .await;
            if selected && attachment.source == "lifecycle" {
                if let (Some(goal), Some(skill_version_id)) = (
                    self.stewardship_service()
                        .active_goal_for_session(&session.session_id)
                        .await?,
                    attachment.skill_version_id.as_ref(),
                ) {
                    let skill_version_uuid = Uuid::parse_str(skill_version_id)?;
                    self.stewardship_service()
                        .record_goal_memory_link(
                            goal.goal_id,
                            GoalMemoryLinkKind::SkillVersion,
                            skill_version_uuid.to_string(),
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
        }

        Ok(())
    }

    pub(super) async fn build_prompt_context_snapshot_from_loaded_context(
        &self,
        session: &SessionRecord,
        prompt_context: SessionPromptContext,
        prompt_text: &str,
        skill_resolution: &SkillAttachmentResolution,
        channel_evidence: Option<ChannelPromptEvidenceSnapshot>,
        pressure_input: PromptPressureInput,
        knowledge_deadline: time::OffsetDateTime,
        knowledge_cancellation: tokio_util::sync::CancellationToken,
        allow_auxiliary_model_calls: bool,
    ) -> anyhow::Result<crate::session::context_service::PromptContextSnapshot> {
        let skill_blocks = skill_resolution
            .attached
            .iter()
            .map(|attachment| attachment.blocks.clone())
            .collect();
        self.build_prompt_context_snapshot_from_parts(
            session,
            prompt_context,
            prompt_text,
            Some(skill_blocks),
            channel_evidence,
            pressure_input,
            knowledge_deadline,
            knowledge_cancellation,
            allow_auxiliary_model_calls,
        )
        .await
    }

    pub(super) async fn build_prompt_context_snapshot_from_parts(
        &self,
        session: &SessionRecord,
        mut prompt_context: SessionPromptContext,
        prompt_text: &str,
        skill_blocks: Option<Vec<Vec<SkillContextBlock>>>,
        channel_evidence: Option<ChannelPromptEvidenceSnapshot>,
        pressure_input: PromptPressureInput,
        knowledge_deadline: time::OffsetDateTime,
        knowledge_cancellation: tokio_util::sync::CancellationToken,
        allow_auxiliary_model_calls: bool,
    ) -> anyhow::Result<crate::session::context_service::PromptContextSnapshot> {
        let active_goal_id = self
            .stewardship_service()
            .active_goal_for_session(&session.session_id)
            .await?
            .map(|goal| goal.goal_id.0.to_string());
        let prompt_context_source_result = self
            .load_prompt_context(PromptContextSourceRequest {
                owner_id: session.owner_id,
                knowledge_deadline,
                knowledge_cancellation: knowledge_cancellation.clone(),
                workspace_id: session.workspace_id.clone(),
                session_id: session.session_id.0.to_string(),
                active_goal_id,
                prompt_text: prompt_text.to_owned(),
            })
            .await;
        anyhow::ensure!(!knowledge_cancellation.is_cancelled(), "turn.cancelled");
        let allow_auxiliary_model_calls = allow_auxiliary_model_calls
            && prompt_context_source_result
                .as_ref()
                .is_ok_and(|sources| sources.knowledge.required_blocker.is_none());
        if allow_auxiliary_model_calls {
            self.apply_optional_llm_compaction_to_prompt_context(session, &mut prompt_context)
                .await?;
        }
        self.assemble_prompt_context_snapshot(
            session,
            prompt_context,
            prompt_text,
            skill_blocks,
            channel_evidence,
            pressure_input,
            prompt_context_source_result,
            PromptAssemblyMode::Submit {
                allow_auxiliary_model_calls,
            },
        )
        .await
    }

    pub(super) async fn assemble_prompt_context_snapshot(
        &self,
        session: &SessionRecord,
        prompt_context: SessionPromptContext,
        prompt_text: &str,
        skill_blocks: Option<Vec<Vec<SkillContextBlock>>>,
        channel_evidence: Option<ChannelPromptEvidenceSnapshot>,
        pressure_input: PromptPressureInput,
        prompt_context_source_result: anyhow::Result<PromptContextSourceData>,
        mode: PromptAssemblyMode,
    ) -> anyhow::Result<crate::session::context_service::PromptContextSnapshot> {
        let (prompt_context_sources, profile_context_state, profile_context_note) =
            match prompt_context_source_result {
                Ok(prompt_context_sources)
                    if prompt_context_sources
                        .profile_context_degraded_reason
                        .is_some() =>
                {
                    let note = prompt_context_sources
                        .profile_context_degraded_reason
                        .clone()
                        .unwrap_or_else(|| "fallback_without_profile".to_owned());
                    (prompt_context_sources, "degraded".to_owned(), note)
                }
                Ok(prompt_context_sources) if prompt_context_sources.profile_facts.is_empty() => (
                    prompt_context_sources,
                    "skipped".to_owned(),
                    "no_profile_facts".to_owned(),
                ),
                Ok(prompt_context_sources) => {
                    (prompt_context_sources, "ok".to_owned(), "used".to_owned())
                }
                Err(error)
                    if error.is::<crate::app::services::knowledge::KnowledgeServiceError>() =>
                {
                    return Err(error);
                }
                Err(_) => (
                    Default::default(),
                    "degraded".to_owned(),
                    "fallback_without_profile".to_owned(),
                ),
            };
        let mut memories = prompt_context_sources.memories;
        let working_memories = prompt_context_sources.working_memories;
        let working_memory_state = prompt_context_sources.working_memory_state;
        let working_memory_selected_count = prompt_context_sources.working_memory_selected_count;
        let working_memory_rendered_chars = prompt_context_sources.working_memory_rendered_chars;
        let working_memory_note = prompt_context_sources.working_memory_note;
        let tool_rule_memories = prompt_context_sources.tool_rule_memories;
        let tool_rule_projection_state = prompt_context_sources.tool_rule_projection_state;
        let tool_rule_projection_count = prompt_context_sources.tool_rule_projection_count;
        let tool_rule_projection_rendered_chars =
            prompt_context_sources.tool_rule_projection_rendered_chars;
        let tool_rule_projection_truncated = prompt_context_sources.tool_rule_projection_truncated;
        let tool_rule_projection_note = prompt_context_sources.tool_rule_projection_note;
        if !tool_rule_memories.is_empty() {
            let projected_ids = tool_rule_memories
                .iter()
                .map(|memory| memory.memory_id.clone())
                .collect::<std::collections::HashSet<_>>();
            memories.retain(|memory| !projected_ids.contains(&memory.memory_id));
        }
        let memory_recall_state = prompt_context_sources.memory_recall_state;
        let memory_recall_error = prompt_context_sources.memory_recall_error;
        let memory_recall_note = prompt_context_sources.memory_recall_note;
        let memory_recall_summary = prompt_context_sources.memory_recall_summary;
        let memory_recall_citations = prompt_context_sources.memory_recall_citations;
        let memory_recall_adapter_path = prompt_context_sources.memory_recall_adapter_path;
        let memory_recall_candidate_count = prompt_context_sources.memory_recall_candidate_count;
        let memory_recall_scored_count = prompt_context_sources.memory_recall_scored_count;
        let memory_recall_post_min_score_count =
            prompt_context_sources.memory_recall_post_min_score_count;
        let memory_recall_selected_count = prompt_context_sources.memory_recall_selected_count;
        let memory_recall_zero_match_bucket =
            prompt_context_sources.memory_recall_zero_match_bucket;
        let memory_recall_degraded_reason = prompt_context_sources.memory_recall_degraded_reason;
        let memory_recall_top_result_breakdown =
            prompt_context_sources.memory_recall_top_result_breakdown;
        let memory_recall_vector_readiness_state =
            prompt_context_sources.memory_recall_vector_readiness_state;
        let memory_recall_vector_policy_state =
            prompt_context_sources.memory_recall_vector_policy_state;
        let memory_recall_vector_degraded_reason =
            prompt_context_sources.memory_recall_vector_degraded_reason;
        let memory_recall_vector_candidate_count =
            prompt_context_sources.memory_recall_vector_candidate_count;
        let memory_recall_hybrid_selected_count =
            prompt_context_sources.memory_recall_hybrid_selected_count;
        let memory_recall_index_state = prompt_context_sources.memory_recall_index_state;
        let profile_facts = prompt_context_sources.profile_facts;
        // Approval reconstruction supplies precisely the previously dispatched
        // attachments. Revalidate their shared cap and keep every one together.
        let mut context_budget_policy = self.options.context_budget_policy.clone();
        if skill_blocks.is_some() && matches!(mode, PromptAssemblyMode::ReadOnly) {
            let budgets = &mut context_budget_policy.section_budgets;
            if let Some(skill) = budgets
                .iter_mut()
                .rev()
                .find(|budget| budget.kind == "skill")
            {
                skill.priority = zen_agent_domain::ContextSectionPriority::Critical;
            } else {
                budgets.push(zen_agent_domain::ContextSectionBudget {
                    kind: "skill".into(),
                    priority: zen_agent_domain::ContextSectionPriority::Critical,
                    max_rendered_bytes: None,
                    max_context_units: None,
                });
            }
        }
        let skill_blocks = skill_blocks.unwrap_or(prompt_context_sources.skill_blocks);
        let visible_tools = self.services.tool.list_visible_tools_for_model().await?;
        let skill_index = self
            .services
            .extensions
            .load_skill_index_entries_with_tools_for_session(session, &visible_tools)
            .await;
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
        recovery_note.push_str(" working_memory=");
        recovery_note.push_str(&working_memory_state);
        recovery_note.push_str(" working_memory_count=");
        recovery_note.push_str(
            &working_memory_selected_count
                .map(|value| value.to_string())
                .unwrap_or_else(|| "0".to_owned()),
        );
        if let Some(note) = working_memory_note.as_deref() {
            recovery_note.push_str(" working_memory_note=");
            recovery_note.push_str(note);
        }
        recovery_note.push_str(" tool_rule_projection=");
        recovery_note.push_str(&tool_rule_projection_state);
        recovery_note.push_str(" tool_rule_projection_count=");
        recovery_note.push_str(&tool_rule_projection_count.to_string());
        recovery_note.push_str(" tool_rule_projection_note=");
        recovery_note.push_str(&tool_rule_projection_note);
        let (replay_events, tool_history) = self
            .build_replay_events_with_compacted_tool_outputs(&prompt_context.replay_events)
            .await?;
        let memory_evidence_chunks = prompt_context_sources.memory_evidence;
        let mut snapshot = crate::session::context_service::build_prompt_context_snapshot(
            crate::session::context_service::PromptContextBuildInput {
                recall_evidence: prompt_context_sources.recall_evidence,
                workspace_id: &session.workspace_id,
                working_directory: &session.working_directory,
                prompt_context,
                memories,
                knowledge: prompt_context_sources.knowledge,
                working_memories,
                working_memory_state,
                working_memory_selected_count,
                working_memory_rendered_chars,
                working_memory_note,
                tool_rule_memories,
                tool_rule_projection_state,
                tool_rule_projection_count,
                tool_rule_projection_rendered_chars,
                tool_rule_projection_truncated,
                tool_rule_projection_note,
                memory_evidence_chunks,
                memory_recall_state,
                memory_recall_error,
                memory_recall_note,
                memory_recall_summary,
                memory_recall_citations,
                memory_recall_adapter_path,
                memory_recall_candidate_count,
                memory_recall_scored_count,
                memory_recall_post_min_score_count,
                memory_recall_selected_count,
                memory_recall_zero_match_bucket,
                memory_recall_degraded_reason,
                memory_recall_top_result_breakdown,
                memory_recall_vector_readiness_state,
                memory_recall_vector_policy_state,
                memory_recall_vector_degraded_reason,
                memory_recall_vector_candidate_count,
                memory_recall_hybrid_selected_count,
                memory_recall_index_state,
                profile_facts,
                profile_context_state,
                profile_context_note,
                context_budget_policy,
                skill_blocks,
                skill_index,
                channel_evidence,
                replay_events,
                tool_history,
                prompt_text,
                recovery_note,
                pressure_input,
            },
        )?;
        if snapshot.knowledge.required_blocker.is_some() {
            return Ok(snapshot);
        }
        let guard_state = self
            .context_guard_store()
            .get_context_guard_state(&session.session_id)
            .await?;
        let replay_baseline_ranges =
            crate::session::reduction::replay_baseline_ranges_from_trace(&snapshot.prompt_trace);
        let resolved_reduction_policy = self
            .resolved_context_reduction_policy_for_workspace(&session.workspace_id)
            .await?;
        let resolved_policy = &resolved_reduction_policy.policy;
        let policy_source = resolved_reduction_policy.policy_source;
        snapshot.context_planning_seed.mode = resolved_reduction_policy.context_planning_mode;
        snapshot.context_planning_seed.shadow_enabled =
            resolved_policy.global_context_planner_shadow_enabled;
        snapshot.context_planning_seed.pipeline_enabled =
            resolved_policy.composable_reduction_pipeline_enabled;
        snapshot.context_planning_seed.normalization_reason =
            resolved_reduction_policy.normalization_reason;
        snapshot.context_planning_seed.policy_source = policy_source;
        snapshot.prompt_trace.context_policy_source = policy_source.canonical_name().to_owned();
        let transcript_model_label = resolved_policy.transcript_summarizer_model.clone();
        let allow_auxiliary_model_calls = matches!(
            mode,
            PromptAssemblyMode::Submit {
                allow_auxiliary_model_calls: true
            }
        );
        let transcript_summarizer = allow_auxiliary_model_calls.then(|| {
            Arc::new(OwnedChatModelLlmCompactionSummarizer::for_owner(
                self.adapters.chat_model.clone(),
                session.owner_id,
            )) as Arc<dyn LlmCompactionSummarizer>
        });
        snapshot.prompt_trace.attempt_baseline =
            Some(crate::session::context_attempt::AttemptBaseline::capture(
                &session.session_id,
                &snapshot.session_prompt_context,
                &snapshot.messages,
                Some(prompt_text),
                resolved_policy,
            ));
        let applied_reduction = crate::session::reduction::reduce_submit_prompt_messages(
            snapshot.messages,
            &mut snapshot.prompt_trace,
            resolved_reduction_policy.policy,
            session.session_id.clone(),
            session.workspace_id.clone(),
            guard_state,
            replay_baseline_ranges,
            snapshot.replay_events.clone(),
            matches!(mode, PromptAssemblyMode::Submit { .. })
                .then(|| self.repos.memory_and_context.context_projections.clone()),
            transcript_summarizer,
            self.options.llm_compaction_breaker_policy.clone(),
            Some("chat_model".to_owned()),
            transcript_model_label,
        )
        .await?;
        snapshot.messages = applied_reduction.messages;
        // Previews and resumed turns reuse frozen history. Only submissions
        // may advance the frontier or store another checkpoint.
        if let PromptAssemblyMode::Submit { .. } = mode {
            if let Some(guard_state) = applied_reduction.guard_state_update {
                self.context_guard_store()
                    .upsert_context_guard_state(guard_state)
                    .await?;
            }
            if let Some(checkpoint) = applied_reduction.checkpoint_update {
                self.context_projection_store()
                    .insert_compaction_checkpoint(checkpoint)
                    .await?;
            }
            self.apply_submit_frontier_rollout(&mut snapshot, allow_auxiliary_model_calls)
                .await?;
        }
        snapshot.context_planning_seed =
            crate::session::context_planning::candidate::refresh_seed_for_messages(
                &snapshot.context_planning_seed,
                &snapshot.messages,
                &crate::session::context_planning::estimator::CharFallbackContextUnitEstimator,
            );
        Ok(snapshot)
    }

    pub(super) async fn transition_task_and_record_runtime_event(
        &self,
        session_id: &SessionId,
        task: TaskRecord,
        next: TaskLifecycleState,
        reason: &str,
        task_events: &mut Vec<TaskEventRecord>,
        next_sequence_no: &mut i64,
    ) -> anyhow::Result<TaskRecord> {
        let previous = task.lifecycle_state.as_str().to_owned();
        let updated = self
            .transition_task_record_with_runtime_effects(task, next, reason, task_events)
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
                time::OffsetDateTime::now_utc(),
            )
            .await?;
        }
        Ok(updated)
    }

    pub(super) async fn create_prompt_approval_request(
        &self,
        session: SessionRecord,
        sequence_start: i64,
        prompt_text: String,
        executing_task: TaskRecord,
        mut task_events: Vec<TaskEventRecord>,
        requested_action: String,
        _approval_source: zen_agent_domain::ApprovalSource,
        ingress: crate::session::api::TrustedIngressContext,
    ) -> anyhow::Result<SubmitPromptResult> {
        let scoped = self
            .options()
            .scoped_approval_handoff
            .clone()
            .ok_or_else(|| anyhow::anyhow!("approval.authority_unavailable"))?;
        let mut next_sequence_no = sequence_start;
        let now = time::OffsetDateTime::now_utc();
        let snapshot = scoped
            .admit_prompt(&session, &executing_task, &requested_action, &ingress, now)
            .await?;
        let record = scoped
            .get_scoped_request(&snapshot.approval_request_id)
            .await?
            .ok_or_else(|| anyhow::anyhow!("approval.prompt.request_missing"))?;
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
        // The record identifies the request as `approval.prompt`; surface the
        // operator-facing action text the user is confirming.
        let mut event =
            crate::app::scoped_approval_handoff::scoped_approval_required_projection(&record);
        event.requested_action = requested_action.clone();
        event.reason = format!("approval required for prompt: {prompt_text}");
        event.operator_explanation = requested_action.clone();
        let approval_event = self
            .append_runtime_event(
                &session.session_id,
                &mut next_sequence_no,
                RuntimeEventKind::ApprovalRequired,
                serde_json::to_string(&event)?,
            )
            .await?;
        Ok(SubmitPromptResult {
            session_id: session.session_id.0.to_string(),
            turn_id: waiting_task.turn_id.clone(),
            lifecycle_state: session.lifecycle_state.as_str().to_owned(),
            workspace_id: session.workspace_id,
            assistant_text: String::new(),
            runtime_event_count: (next_sequence_no - 1) as usize,
            last_event_type: Some(approval_event.event_kind.as_str().to_owned()),
            task_id: waiting_task.task_id.0.to_string(),
            task_lifecycle_state: waiting_task.lifecycle_state.as_str().to_owned(),
            approval_request_id: Some(record.request_id.to_string()),
            approval_request_state: Some(snapshot.approval_state),
            background_job_id: None,
            background_job_state: None,
        })
    }

    pub(super) async fn execute_tool_prompt(
        &self,
        session: SessionRecord,
        sequence_start: i64,
        executing_task: TaskRecord,
        mut task_events: Vec<TaskEventRecord>,
        tool_prompt: ParsedToolPrompt,
        approval_source: zen_agent_domain::ApprovalSource,
    ) -> anyhow::Result<SubmitPromptResult> {
        let turn_id = executing_task.turn_id.clone();
        let turn_context = self
            .turn_cancellations
            .context(&session.session_id.0.to_string(), &executing_task.turn_id)?
            .ok_or_else(|| anyhow!("turn.context_not_found"))?;
        let mut outcome = self
            .execute_tool_call(
                self,
                ExecuteToolCallInput {
                    turn_context: turn_context.clone(),
                    session: session.clone(),
                    task: executing_task,
                    tool_call: ModelToolCall {
                        tool_call_id: Uuid::new_v4().to_string(),
                        tool_name: tool_prompt.requested_tool_name,
                        arguments_json: tool_prompt.input_json,
                    },
                    sequence_start,
                    completion_mode: "tool_prompt".to_owned(),
                    approval_source,
                    visible_tool_names: None,
                    provider_callable_tool_names: None,
                },
            )
            .await?;
        if let RegisteredToolCallAppOutcome::Executed(executed) = &mut outcome {
            self.compact_executed_tool_outcome_for_replay(&session, executed)
                .await?;
            self.apply_recommended_tool_transition_for_model(&session.session_id, executed)
                .await?;
        }
        match &outcome {
            RegisteredToolCallAppOutcome::Executed(executed) => {
                task_events = self
                    .task_service()
                    .list_task_event_records(&executed.task.task_id)
                    .await?;
            }
            RegisteredToolCallAppOutcome::WaitingApproval(_) => {}
        }
        match outcome {
            RegisteredToolCallAppOutcome::WaitingApproval(approval) => Ok(SubmitPromptResult {
                session_id: session.session_id.0.to_string(),
                turn_id: turn_id.clone(),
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
                let completed =
                    ModelAssistantCompletionService::complete_final_assistant_model_turn(
                        self,
                        FinalAssistantCompletionInput::stub_tool_completion(
                            turn_context,
                            session.clone(),
                            outcome.task,
                            format!("stub-tool: {}", outcome.tool_result_message.content),
                        ),
                        &mut task_events,
                        &mut next_sequence_no,
                    )
                    .await?;

                Ok(SubmitPromptResult {
                    session_id: session.session_id.0.to_string(),
                    turn_id,
                    lifecycle_state: session.lifecycle_state.as_str().to_owned(),
                    workspace_id: session.workspace_id,
                    assistant_text: completed.assistant_text,
                    runtime_event_count: completed.runtime_event_count,
                    last_event_type: completed.last_event_type,
                    task_id: completed.task_id,
                    task_lifecycle_state: completed.task_lifecycle_state,
                    approval_request_id: None,
                    approval_request_state: None,
                    background_job_id: None,
                    background_job_state: None,
                })
            }
        }
    }

    pub(super) fn prompt_pressure_input(
        &self,
        session: &SessionRecord,
        events: &[RuntimeEventRecord],
        projection_through_sequence_no: Option<i64>,
    ) -> PromptPressureInput {
        let metadata = self.adapters.chat_model.capability_metadata();
        let latest_usage = latest_provider_usage_record(events);
        let policy_digest =
            crate::session::workflow::context_pressure::digest_context_budget_policy(
                &self.options.context_budget_policy,
            );
        PromptPressureInput {
            workspace_id: Some(session.workspace_id.clone()),
            session_id: Some(session.session_id.0.to_string()),
            provider: Some(metadata.provider.clone()),
            model: Some(metadata.model.clone()),
            policy_digest: Some(policy_digest),
            section_schema_revision: 1,
            provider_calibration_mode: self.options.context_budget_policy.provider_calibration_mode,
            provider_max_context_units: metadata.max_context_units,
            latest_usage_provider: latest_usage
                .as_ref()
                .map(|record| record.payload.provider.clone()),
            latest_usage_model: latest_usage
                .as_ref()
                .map(|record| record.payload.model.clone()),
            latest_usage_policy_digest: latest_usage
                .as_ref()
                .and_then(|record| record.payload.policy_digest.clone()),
            latest_usage_section_schema_revision: latest_usage
                .as_ref()
                .and_then(|record| record.payload.section_schema_revision),
            latest_usage_total_tokens: latest_usage
                .as_ref()
                .and_then(|record| record.payload.input_tokens.or(record.payload.total_tokens)),
            latest_usage_recorded_at_unix_secs: latest_usage
                .as_ref()
                .map(|record| record.recorded_at_unix_secs),
            latest_usage_recorded_sequence_no: latest_usage
                .as_ref()
                .and_then(|record| nonnegative_sequence_no(record.sequence_no)),
            projection_through_sequence_no: projection_through_sequence_no
                .and_then(nonnegative_sequence_no),
            workspace_override: self.options.context_budget_policy_override.clone(),
            unsafe_allow_exceed_provider_window: false,
        }
    }

    pub(super) async fn emit_context_signal(
        &self,
        session_id: &SessionId,
        next_sequence_no: &mut i64,
        task_id: &TaskId,
        trace: &PromptAssemblyTrace,
    ) -> anyhow::Result<()> {
        self.append_context_signal_with_shadow_evidence(
            session_id,
            next_sequence_no,
            PromptExecutionWorkflow::context_signal_emitted_payload(task_id.0.to_string(), trace),
        )
        .await?;
        self.append_reduction_metric_sample_from_trace(session_id, task_id, trace)
            .await?;
        Ok(())
    }

    pub(crate) async fn append_reduction_metric_sample_from_trace(
        &self,
        session_id: &SessionId,
        task_id: &TaskId,
        trace: &PromptAssemblyTrace,
    ) -> anyhow::Result<()> {
        let Some(session) = self.session_service().get_record(session_id).await? else {
            return Ok(());
        };
        let (resolved_policy, policy_digest) = self
            .resolved_context_reduction_policy_with_digest_for_workspace(&session.workspace_id)
            .await?;
        let metadata = self.adapters.chat_model.capability_metadata();
        let Some(sample) = build_reduction_metric_sample(
            session.workspace_id.clone(),
            session.session_id.0.to_string(),
            Some(task_id.0.to_string()),
            resolved_policy.policy_source,
            policy_digest,
            metadata.provider,
            metadata.model,
            metadata
                .max_context_units
                .unwrap_or(trace.max_context_units),
            trace,
        ) else {
            return Ok(());
        };
        let sample = self
            .annotate_tool_llm_reduction_metric_sample(session_id, sample)
            .await?;
        self.reduction_metrics_store()
            .append_reduction_invocation_metric_sample(sample)
            .await
    }

    pub(super) async fn annotate_tool_llm_reduction_metric_sample(
        &self,
        session_id: &SessionId,
        mut sample: zen_agent_domain::ReductionInvocationMetricSample,
    ) -> anyhow::Result<zen_agent_domain::ReductionInvocationMetricSample> {
        if sample.reduction_stage
            != zen_agent_domain::CONTEXT_REDUCTION_STAGE_TOOL_PROJECTION_RELOAD
        {
            return Ok(sample);
        }
        let latest_attempt = self
            .repos
            .memory_and_context
            .context_projections
            .get_latest_llm_compaction_attempt(session_id)
            .await?;
        if latest_attempt
            .as_ref()
            .is_some_and(|attempt| attempt.layer == CompressionLayer::ToolOutputCompaction)
        {
            sample.reduction_stage =
                zen_agent_domain::CONTEXT_REDUCTION_STAGE_TOOL_LLM_SUMMARIZER.to_owned();
        }
        Ok(sample)
    }

    pub(super) async fn record_provider_usage_and_cost(
        &self,
        session_id: &SessionId,
        task_id: &str,
        next_sequence_no: &mut i64,
        metadata: &ChatModelCapabilityMetadata,
        attempt: &zen_agent_ports::ModelAttemptContext,
        calibration_estimate: &zen_agent_domain::ProviderUsageEstimateEvidence,
        input_tokens: Option<u32>,
        output_tokens: Option<u32>,
        total_tokens: Option<u32>,
    ) -> anyhow::Result<()> {
        let policy = CalibrationPolicyV1::v0192_m3_selected();
        let actual = input_tokens.map(|actual_input_tokens| ProviderUsageActualEvidence {
            provider_id: metadata.provider.clone(),
            model_id: metadata.model.clone(),
            invocation_id: calibration_estimate.invocation_id.clone(),
            actual_input_tokens,
        });
        let prepared = prepare_calibration_usage(&policy, calibration_estimate, actual);
        let (calibration, calibration_state, calibration_observation_id) = match &prepared {
            CalibrationUsagePreparation::MissingUsage => {
                (None, "missing_actual_input_tokens".to_owned(), None)
            }
            CalibrationUsagePreparation::Rejected { reason } => {
                (None, format!("invalid_{}", reason.canonical_name()), None)
            }
            CalibrationUsagePreparation::Valid {
                observation_id,
                observation,
            } => (
                Some(zen_agent_domain::ProviderUsageCalibrationRecord {
                    provider_id: observation.key.provider_id.clone(),
                    model_id: observation.key.model_id.clone(),
                    estimator_revision: observation.key.estimator_revision,
                    invocation_id: observation.invocation_id.clone(),
                    estimated_input_units: observation.estimated_input_units,
                    actual_input_tokens: observation.actual_input_tokens,
                    observed_ratio_millis: observation.observed_ratio_millis,
                }),
                "valid_same_invocation".to_owned(),
                Some(observation_id.clone()),
            ),
        };
        // The immutable provider truth is authoritative: never mutate calibration
        // state unless this append has succeeded.
        self.append_runtime_event(
            session_id,
            next_sequence_no,
            RuntimeEventKind::ProviderUsageRecorded,
            crate::session::context_attempt::encode_route(
                &PromptExecutionWorkflow::provider_usage_recorded_payload(
                    task_id.to_owned(),
                    metadata,
                    Some(
                        crate::session::workflow::context_pressure::digest_context_budget_policy(
                            &self.options.context_budget_policy,
                        ),
                    ),
                    Some(1),
                    calibration_estimate,
                    calibration,
                    calibration_state,
                    calibration_observation_id.clone(),
                    input_tokens,
                    output_tokens,
                    total_tokens,
                ),
                attempt,
            )?,
        )
        .await?;

        if let CalibrationObservationOutcome::Degraded { reason } = observe_prepared_calibration(
            self.service_ports.calibration.as_ref(),
            &policy,
            &prepared,
            time::OffsetDateTime::now_utc(),
        )
        .await
        {
            if let Some(observation_id) = calibration_observation_id {
                // Provider success remains successful when calibration persistence
                // is unavailable; diagnostics are intentionally best effort.
                let _ = self
                    .append_runtime_event(
                        session_id,
                        next_sequence_no,
                        RuntimeEventKind::CalibrationObservationDegraded,
                        serde_json::to_string(&CalibrationObservationDegradedPayload {
                            task_id: task_id.to_owned(),
                            provider: metadata.provider.clone(),
                            model: metadata.model.clone(),
                            estimator_revision: calibration_estimate.estimator_revision,
                            observation_id,
                            reason,
                        })?,
                    )
                    .await;
            }
        }

        let cost = self
            .options
            .provider_cost_estimator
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
}

fn submit_skips(
    skill_resolution: &SkillAttachmentResolution,
    final_dispatch: bool,
) -> impl Iterator<Item = &crate::session::workflow::skill_attachment::SkippedSkillAttachment> {
    // Admission owns skips. The later model pass only records the budget decision for attachments.
    skill_resolution
        .skipped
        .iter()
        .filter(move |_| !final_dispatch)
}

#[test]
fn stage_regression_inactive_skip_recorded_once_per_submit() {
    let mut resolution = SkillAttachmentResolution::default();
    resolution.skipped.push(
        crate::session::workflow::skill_context::stage_inactive_skipped(
            "review",
            "session_confirmed",
        ),
    );
    assert_eq!(submit_skips(&resolution, false).count(), 1);
    assert_eq!(submit_skips(&resolution, true).count(), 0);
}
