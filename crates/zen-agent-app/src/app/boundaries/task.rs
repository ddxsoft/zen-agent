use anyhow::anyhow;
use async_trait::async_trait;
use uuid::Uuid;
use zen_agent_core::ContextCompressionPolicy;
use zen_agent_domain::{
    ActorContext, ModelToolCall, SessionId, SessionRecord, TaskEventRecord, TaskId,
    TaskLifecycleState, TaskRecord,
};

use crate::{
    app::{
        core_types::{
            ApprovalResponseResolution, ApprovalResponseResolutionInput,
            ApprovedToolContinuationInput, RegisteredToolCallAppOutcome,
            RegisteredToolExecutionOutcome, RegisteredToolExecutionResult,
        },
        services::{
            approved_tool_continuation::{
                ApprovedToolContinuationRuntimePort, ApprovedToolContinuationService,
                ApprovedToolContinuationTaskOutcome, ApprovedToolModelLoopReplay, ApprovedTurn,
                TurnJournal, APPROVED_MODEL_ROUTE,
            },
            model_assistant_completion::{
                FinalAssistantCompletionInput, ModelAssistantCompletionService,
            },
            model_tool_call::ModelToolCallRuntimePort,
            model_turn_loop::{ModelTurnLoopInput, ModelTurnLoopService},
        },
    },
    session::{
        cancellation::{TurnExecutionContext, TurnTerminalOutcome},
        context_service::PromptContextSnapshot,
        workflow::{
            replay::load_legacy_session_prompt_context_read_only,
            submit_prompt::PromptAssemblyTrace,
        },
    },
    task::{
        api::ApprovalResponseResult,
        graph_service::TaskGraphService,
        service::{ApprovedToolContinuationRunner, TaskAppRuntimePort, TaskTerminalObserver},
        snapshot::{TaskDiagnosticsSnapshot, TaskRuntimeSnapshot},
    },
};

use super::RuntimeArchitecture;

#[async_trait]
impl TaskAppRuntimePort for RuntimeArchitecture {
    fn approval_turns(&self) -> &crate::session::cancellation::TurnCancellationRegistry {
        self.turn_cancellations.as_ref()
    }

    async fn cancel_local_graph_subagent(
        &self,
        parent: &TaskId,
        child: &TaskId,
    ) -> anyhow::Result<()> {
        let store = self
            .options()
            .subagent_runs
            .as_ref()
            .ok_or_else(|| anyhow!("subagent.not_found_or_forbidden"))?;
        let task = self
            .task_store()
            .get_task(parent)
            .await?
            .ok_or_else(|| anyhow!("subagent.not_found_or_forbidden"))?;
        let scope = zen_agent_ports::DelegationParent {
            task_id: task.task_id,
            session_id: task.session_id,
            turn_id: Uuid::parse_str(&task.turn_id)
                .map_err(|_| anyhow!("subagent.not_found_or_forbidden"))?,
            owner_id: zen_agent_domain::UserId::local_single_user().0,
        };
        store
            .cancel_subagent(&scope, child, time::OffsetDateTime::now_utc())
            .await?;
        Ok(())
    }

    async fn create_legacy_delegated_task_plan(
        &self,
        parent_task_id: String,
        goal: String,
        requested_toolsets: Vec<String>,
        requested_sandbox_capabilities: Vec<String>,
        requested_budget_cap_units: u32,
        requested_approval_posture: String,
        operator_reason: String,
    ) -> anyhow::Result<crate::task::snapshot::DelegatedTaskPlanSnapshot> {
        TaskGraphService::new(self.task_graph_store())
            .create_legacy_delegated_task_plan(
                parent_task_id,
                goal,
                requested_toolsets,
                requested_sandbox_capabilities,
                requested_budget_cap_units,
                requested_approval_posture,
                operator_reason,
            )
            .await
    }

    async fn inspect_task_graph_diagnostics(
        &self,
        task_id: String,
    ) -> anyhow::Result<crate::task::snapshot::TaskGraphDiagnosticsSnapshot> {
        TaskGraphService::new(self.task_graph_store())
            .inspect_task_graph_diagnostics(task_id)
            .await
    }

    async fn record_task_graph_edge_with_policy_for_test(
        &self,
        parent_task_id: String,
        child_task_id: String,
        operator_reason: String,
        propagation_policy: zen_agent_domain::TaskGraphPropagationPolicy,
    ) -> anyhow::Result<()> {
        TaskGraphService::new(self.task_graph_store())
            .record_task_graph_edge_with_policy_for_test(
                parent_task_id,
                child_task_id,
                operator_reason,
                propagation_policy,
            )
            .await
    }

    async fn set_task_lifecycle_for_test(
        &self,
        task_id: String,
        lifecycle_state: zen_agent_domain::TaskLifecycleState,
    ) -> anyhow::Result<TaskRuntimeSnapshot> {
        TaskGraphService::new(self.task_graph_store())
            .set_task_lifecycle_for_test(task_id, lifecycle_state)
            .await
    }

    async fn inspect_task(
        &self,
        task_id: String,
        after_sequence_no: i64,
        limit: usize,
    ) -> anyhow::Result<TaskDiagnosticsSnapshot> {
        RuntimeArchitecture::inspect_task(self, task_id, after_sequence_no, limit).await
    }

    async fn get_tool_output_projection(
        &self,
        tool_call_id: String,
    ) -> anyhow::Result<Option<zen_agent_domain::ToolOutputContextProjectionRecord>> {
        RuntimeArchitecture::get_tool_output_projection(self, &tool_call_id).await
    }

    async fn resolve_approval_response(
        &self,
        input: ApprovalResponseResolutionInput,
    ) -> anyhow::Result<crate::app::services::task::PreparedApproval> {
        RuntimeArchitecture::resolve_approval_response(self, input).await
    }
}

#[async_trait]
impl ApprovedToolContinuationRuntimePort for RuntimeArchitecture {
    async fn prepare_approved_tool_continuation(
        &self,
        resolution: ApprovalResponseResolution,
    ) -> anyhow::Result<crate::app::core_types::ApprovedToolContinuationPreparation> {
        self.task_service()
            .prepare_approved_tool_continuation(resolution)
            .await
    }

    async fn load_approved_tool_session(
        &self,
        session_id: &SessionId,
        task: &TaskRecord,
        actor: Option<&ActorContext>,
    ) -> anyhow::Result<SessionRecord> {
        anyhow::ensure!(
            &task.session_id == session_id && (!self.options.team_enforced || actor.is_some()),
            "team.execution.denied"
        );
        let sessions = &self.repos.core.sessions;
        sessions.authorize_execution(task, actor).await?;
        let session = match actor {
            Some(actor) => {
                sessions
                    .get_session_for_owner(&actor.user_id(), session_id)
                    .await?
            }
            None => sessions.get_session(session_id).await?,
        }
        .ok_or_else(|| anyhow!("team.execution.denied"))?;
        anyhow::ensure!(
            session.session_id == task.session_id
                && session.workspace_id == task.workspace_id
                && match actor {
                    Some(actor) => session.owner_id == actor.user_id(),
                    None => session.owner_id == zen_agent_domain::UserId::local_single_user(),
                },
            "team.execution.scope_mismatch"
        );
        Ok(session)
    }

    async fn execute_approved_tool_call(
        &self,
        input: ApprovedToolContinuationInput,
    ) -> anyhow::Result<RegisteredToolCallAppOutcome> {
        let turn_context = input.turn_context.clone();
        let fallback_task = input.task.clone();
        let mut outcome = match self.execute_approved_tool_runtime_call(input).await? {
            RegisteredToolExecutionResult::Executed(outcome) => outcome,
            RegisteredToolExecutionResult::WaitingApproval(approval) => {
                return Ok(RegisteredToolCallAppOutcome::WaitingApproval(approval));
            }
            RegisteredToolExecutionResult::Failed(failure) => {
                self.apply_foreground_tool_failure_with_terminal(
                    failure,
                    turn_context,
                    fallback_task,
                )
                .await?;
                unreachable!("foreground tool failure always returns an error")
            }
        };
        self.apply_pending_model_tool_transitions(&mut outcome)
            .await?;
        Ok(RegisteredToolCallAppOutcome::Executed(outcome))
    }

    async fn compact_approved_tool_outcome_for_replay(
        &self,
        session: &SessionRecord,
        outcome: &mut RegisteredToolExecutionOutcome,
    ) -> anyhow::Result<()> {
        self.compact_executed_tool_outcome_for_replay(session, outcome)
            .await
    }

    async fn apply_approved_tool_transition(
        &self,
        session_id: &SessionId,
        outcome: &mut RegisteredToolExecutionOutcome,
    ) -> anyhow::Result<()> {
        self.apply_recommended_tool_transition_for_model(session_id, outcome)
            .await
    }

    async fn list_approved_tool_task_events(
        &self,
        task: &TaskRecord,
    ) -> anyhow::Result<Vec<TaskEventRecord>> {
        self.task_service()
            .list_task_event_records(&task.task_id)
            .await
    }

    async fn continue_approved_tool_model_loop(
        &self,
        replay: ApprovedToolModelLoopReplay,
        next_sequence_no: i64,
        task_events: &mut Vec<TaskEventRecord>,
    ) -> anyhow::Result<TaskRecord> {
        let turn_context = self
            .turn_cancellations
            .context(
                &replay.session.session_id.0.to_string(),
                &replay.executing_task.turn_id,
            )?
            .ok_or_else(|| anyhow!("turn.context_not_found"))?;
        let context_planning_seed = replay.context_planning_seed;
        let context_evidence_base = replay.context_evidence_base;
        self.chat_model().validate_resume_route().await?;
        turn_context.checkpoint()?;
        // Team access can change while replay reads sources and assembles the prompt.
        self.repos
            .core
            .sessions
            .authorize_execution(&replay.executing_task, turn_context.actor())
            .await?;
        let continued = APPROVED_MODEL_ROUTE
            .scope(
                replay.route,
                ModelTurnLoopService::execute_model_turn_loop(
                    self,
                    ModelTurnLoopInput {
                        turn_context,
                        session: replay.session,
                        executing_task: replay.executing_task,
                        messages: replay.messages,
                        next_sequence_no,
                        prompt_mode: crate::app::core_types::PromptExecutionMode::Normal,
                        initial_completion: None,
                        approval_source: replay.approval_source,
                        max_model_tool_turns: replay.remaining_model_steps,
                        context_planning_seed,
                        context_evidence_base,
                        unknown_or_invisible_reject_count: replay.unknown_or_invisible_reject_count,
                    },
                    task_events,
                ),
            )
            .await?;
        let continued_task_id = TaskId(
            Uuid::parse_str(&continued.task_id)
                .map_err(|error| anyhow!("invalid continued task id: {error}"))?,
        );
        self.task_service()
            .get_task_record(&continued_task_id)
            .await?
            .ok_or_else(|| anyhow!("continued task not found"))
    }

    async fn complete_stub_tool_result(
        &self,
        session: SessionRecord,
        outcome: RegisteredToolExecutionOutcome,
        task_events: &mut Vec<TaskEventRecord>,
    ) -> anyhow::Result<ApprovedToolContinuationTaskOutcome> {
        let mut next_sequence_no = outcome.next_sequence_no;
        let turn_context = self
            .turn_cancellations
            .context(&session.session_id.0.to_string(), &outcome.task.turn_id)?
            .ok_or_else(|| anyhow!("turn.context_not_found"))?;
        let completed = ModelAssistantCompletionService::complete_final_assistant_model_turn(
            self,
            FinalAssistantCompletionInput::stub_tool_completion(
                turn_context,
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

    async fn preflight_approved_turn(
        &self,
        session: &SessionRecord,
        resolution: &ApprovalResponseResolution,
        turn: &TurnExecutionContext,
        approved: ModelToolCall,
    ) -> anyhow::Result<ApprovedTurn> {
        let task = &resolution.task;
        let record = self
            .options()
            .scoped_approval_handoff
            .as_ref()
            .ok_or_else(|| anyhow!("approval.scoped_authority_unavailable"))?
            .get_scoped_request(&resolution.approval_request_id)
            .await?
            .ok_or_else(|| anyhow!("approval.request.conflict"))?;
        anyhow::ensure!(
            record.session_id == session.session_id
                && record.task_id == task.task_id
                && record.turn_id == task.turn_id
                && record.tool_call_id == resolution.tool_call_id
                && matches!(
                    record.state,
                    zen_agent_domain::ApprovalRequestLifecycle::Consumed
                        | zen_agent_domain::ApprovalRequestLifecycle::Approved
                ),
            "approval.correlation.mismatch"
        );
        let store = &*self.repos.core.runtime_events;
        let journal = TurnJournal::load(store, session, resolution, &approved).await?;
        let scope = journal.route_scope(turn, session)?;
        let mut plan = zen_agent_ports::with_model_route_scope(scope, async {
            let plan = journal.preflight(
                self.chat_model(),
                turn,
                task,
                session,
                self.options()
                    .max_model_tool_turns
                    .unwrap_or(crate::app::services::model_loop_control::MAX_MODEL_TOOL_TURNS),
                approved,
            )?;
            self.chat_model().validate_resume_route().await?;
            Ok::<_, anyhow::Error>(plan)
        })
        .await?;
        turn.checkpoint()?;
        if record.origin == zen_agent_domain::ExecutionOrigin::Channel {
            self.require_approved_channel(session, task).await?;
        }
        journal.validate_prompt(store, task).await?;
        if plan.needs_restore() {
            let active = store
                .list_session_events_after(&session.session_id, plan.prompt_sequence)
                .await?;
            let (_, history) = self
                .build_replay_events_with_compacted_tool_outputs(&active)
                .await?;
            let records = self
                .repos
                .core
                .tool_calls
                .list_task_tool_calls(&task.task_id)
                .await?;
            journal.restore(&active, history, records, &mut plan, task)?;
        }
        journal.verify(&mut plan)?;
        self.repos
            .core
            .sessions
            .authorize_execution(task, turn.actor())
            .await?;
        Ok(plan)
    }

    async fn load_approved_tool_prompt_context(
        &self,
        session: &SessionRecord,
        task: &TaskRecord,
        turn: &TurnExecutionContext,
        prompt_sequence: i64,
    ) -> anyhow::Result<PromptContextSnapshot> {
        // Rebuild only pre-turn history. Never checkpoint a partial live turn
        // or include its summary in addition to the verified exchange.
        let mut prior = load_legacy_session_prompt_context_read_only(
            &session.session_id,
            &session.workspace_id,
            &*self.repos.core.runtime_events,
            &*self.repos.memory_and_context.context_projections,
            &ContextCompressionPolicy::for_p4_m2(),
        )
        .await?;
        if prior
            .through_sequence_no
            .is_some_and(|seq| seq >= prompt_sequence)
        {
            prior.replay_events = self
                .repos
                .core
                .runtime_events
                .list_session_events(&session.session_id)
                .await?;
            prior.compressed_block = None;
            prior.through_sequence_no = None;
            prior.used_persisted_projection = false;
            prior.projection_source = "none".to_owned();
            prior.source_first_sequence_no = None;
            prior.source_last_sequence_no = None;
            prior.source_event_count = 0;
            prior.compression_reason = None;
        }
        prior
            .replay_events
            .retain(|event| event.sequence_no < prompt_sequence);
        prior.latest_sequence_no = prompt_sequence.saturating_sub(1);
        if prior
            .checkpoint_source_range
            .is_some_and(|(_, last)| last >= prompt_sequence)
        {
            prior.checkpoint_block = None;
            prior.checkpoint_layer = None;
            prior.checkpoint_source_range = None;
        }
        self.build_approved_tool_prompt_snapshot(session, task, prior, turn)
            .await
    }

    async fn emit_approved_tool_context_signal(
        &self,
        session: &SessionRecord,
        executing_task: &TaskRecord,
        next_sequence_no: &mut i64,
        trace: &PromptAssemblyTrace,
    ) -> anyhow::Result<()> {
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
impl ApprovedToolContinuationRunner for RuntimeArchitecture {
    async fn continue_approved_tool_response(
        &self,
        resolution: ApprovalResponseResolution,
    ) -> anyhow::Result<ApprovalResponseResult> {
        let turn = resolution
            .turn_context
            .clone()
            .ok_or_else(|| anyhow!("turn.terminal_lost"))?;
        let task = resolution.task.clone();
        let continuation =
            ApprovedToolContinuationService::continue_after_approved_tool(self, resolution);
        let result = if let Some(claim) = turn.interaction_claim() {
            let scope = zen_agent_ports::ModelRouteScope {
                session_id: Some(task.session_id.0.to_string()),
                project_id: claim
                    .checkpoint
                    .project_id
                    .map(|project| project.0.to_string()),
                profile_id: claim.checkpoint.route.profile_id.clone(),
            };
            zen_agent_ports::with_model_route_scope(scope, continuation).await
        } else {
            continuation.await
        };
        // Consumption is final. A failed preflight or source refresh must not
        // leave an active turn which can no longer be approved or retried.
        if result.is_err()
            && !turn.has_terminal_winner()
            && !turn.is_cancelled()
            && turn.session_id() == task.session_id.0.to_string()
            && turn.task_id() == task.task_id.0.to_string()
            && turn.turn_id() == task.turn_id
        {
            if let Some(current) =
                self.task_store()
                    .get_task(&task.task_id)
                    .await?
                    .filter(|current| {
                        current.session_id == task.session_id
                            && current.turn_id == task.turn_id
                            && current
                                .lifecycle_state
                                .can_transition_to(TaskLifecycleState::Failed)
                    })
            {
                if turn.try_claim_terminal(TurnTerminalOutcome::Failed) {
                    self.fail_model_tool_calls_task(
                        &turn,
                        current,
                        "approval.resume_failed",
                        &mut Vec::new(),
                    )
                    .await
                    .inspect_err(|_| turn.quarantine())?;
                }
            }
        }
        result
    }
}

#[async_trait]
impl TaskTerminalObserver for RuntimeArchitecture {
    async fn observe_terminal_approval_task(&self, task: TaskRecord) -> anyhow::Result<()> {
        if super::super::is_terminal_task_state(&task.lifecycle_state) {
            self.fire_task_outcome_watch_triggers(
                &task.task_id,
                &task.lifecycle_state,
                time::OffsetDateTime::now_utc(),
            )
            .await?;
            let _ = self
                .learning_service()
                .project_terminal_experience_for_task(&task)
                .await;
        }
        Ok(())
    }
}
