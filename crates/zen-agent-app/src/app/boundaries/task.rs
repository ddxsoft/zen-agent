use anyhow::anyhow;
use async_trait::async_trait;
use uuid::Uuid;
use zen_agent_core::ContextCompressionPolicy;
use zen_agent_domain::{
    ContextBudgetPolicy, MemoryRecord, MemoryRuntimeState, ProfileFact, RuntimeEventRecord,
    SessionId, SessionRecord, TaskEventRecord, TaskId, TaskRecord,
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
                ApprovedToolContinuationTaskOutcome, ApprovedToolMemoryContext,
                ApprovedToolModelLoopReplay, ApprovedToolProfileContext,
            },
            model_assistant_completion::{
                FinalAssistantCompletionInput, ModelAssistantCompletionService,
            },
            model_turn_loop::{ModelTurnLoopInput, ModelTurnLoopService},
        },
    },
    session::workflow::{
        replay::{load_or_rebuild_session_prompt_context, SessionPromptContext},
        submit_prompt::{PromptAssemblyTrace, PromptPressureInput},
    },
    task::{
        api::{ApprovalResponseResult, SchedulerTickResult},
        graph_service::TaskGraphService,
        service::{ApprovedToolContinuationRunner, TaskAppRuntimePort, TaskTerminalObserver},
        snapshot::{
            ApprovalRequestSnapshot, BackgroundJobSnapshot, RememberedApprovalDecisionSnapshot,
            TaskDiagnosticsSnapshot, TaskEventDeltaSnapshot, TaskRuntimeSnapshot, ToolCallSnapshot,
        },
    },
};

use super::RuntimeArchitecture;

#[async_trait]
impl TaskAppRuntimePort for RuntimeArchitecture {
    async fn get_task(&self, task_id: String) -> anyhow::Result<Option<TaskRuntimeSnapshot>> {
        self.task_service().get_task(task_id).await
    }

    async fn list_tasks(&self) -> anyhow::Result<Vec<TaskRuntimeSnapshot>> {
        self.task_service().list_tasks().await
    }

    async fn create_delegated_task_plan_for_test(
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
            .create_delegated_task_plan_for_test(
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

    async fn list_session_tasks(
        &self,
        session_id: String,
    ) -> anyhow::Result<Vec<TaskRuntimeSnapshot>> {
        self.task_service().list_session_tasks(session_id).await
    }

    async fn list_task_events(
        &self,
        task_id: String,
    ) -> anyhow::Result<Vec<TaskEventDeltaSnapshot>> {
        self.task_service().list_task_events(task_id).await
    }

    async fn list_task_events_after(
        &self,
        task_id: String,
        after_sequence_no: i64,
    ) -> anyhow::Result<Vec<TaskEventDeltaSnapshot>> {
        self.task_service()
            .list_task_events_after(task_id, after_sequence_no)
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

    async fn list_task_tool_calls(&self, task_id: String) -> anyhow::Result<Vec<ToolCallSnapshot>> {
        self.tool_service().list_task_tool_calls(task_id).await
    }

    async fn get_tool_output_projection(
        &self,
        tool_call_id: String,
    ) -> anyhow::Result<Option<zen_agent_domain::ToolOutputContextProjectionRecord>> {
        RuntimeArchitecture::get_tool_output_projection(self, &tool_call_id).await
    }

    async fn get_background_job(
        &self,
        background_job_id: String,
    ) -> anyhow::Result<Option<BackgroundJobSnapshot>> {
        self.task_service().get_background_job(background_job_id).await
    }

    async fn list_task_background_jobs(
        &self,
        task_id: String,
    ) -> anyhow::Result<Vec<BackgroundJobSnapshot>> {
        self.task_service().list_task_background_jobs(task_id).await
    }

    async fn run_due_background_jobs_once(
        &self,
        now: time::OffsetDateTime,
    ) -> anyhow::Result<SchedulerTickResult> {
        self.task_service().run_due_background_jobs_once(now).await
    }

    async fn enqueue_memory_archivist_for_test(
        &self,
        session_id: String,
        workspace_id: String,
    ) -> anyhow::Result<BackgroundJobSnapshot> {
        self.task_service()
            .enqueue_memory_archivist_for_test(session_id, workspace_id)
            .await
    }

    async fn get_approval_request(
        &self,
        approval_request_id: String,
    ) -> anyhow::Result<Option<ApprovalRequestSnapshot>> {
        self.task_service()
            .get_approval_request(approval_request_id)
            .await
    }

    async fn get_approval_decision_summary(
        &self,
        approval_request_id: String,
        actor: zen_agent_domain::ActorContext,
    ) -> anyhow::Result<crate::ApprovalDecisionSummary> {
        self.task_service()
            .get_approval_decision_summary(approval_request_id, actor)
            .await
    }

    async fn remember_approval_decision_for_test(
        &self,
        pattern_key: String,
        note: String,
    ) -> anyhow::Result<()> {
        RuntimeArchitecture::remember_approval_decision_for_test(self, pattern_key, note).await
    }

    async fn list_remembered_approvals(
        &self,
    ) -> anyhow::Result<Vec<RememberedApprovalDecisionSnapshot>> {
        self.task_service().list_remembered_approvals().await
    }

    async fn revoke_remembered_approval(
        &self,
        remembered_approval_id: String,
    ) -> anyhow::Result<bool> {
        self.task_service()
            .revoke_remembered_approval(remembered_approval_id)
            .await
    }

    async fn cancel_task_for_owner(
        &self,
        owner: zen_agent_domain::UserId,
        task_id: String,
        note: String,
    ) -> anyhow::Result<TaskRuntimeSnapshot> {
        self.task_service()
            .cancel_task_for_owner(owner, task_id, note)
            .await
    }
    async fn cancel_task(
        &self,
        task_id: String,
        note: String,
    ) -> anyhow::Result<TaskRuntimeSnapshot> {
        self.task_service().cancel_task(task_id, note).await
    }

    async fn resolve_approval_response(
        &self,
        input: ApprovalResponseResolutionInput,
    ) -> anyhow::Result<ApprovalResponseResolution> {
        RuntimeArchitecture::resolve_approval_response(self, input).await
    }

    async fn complete_resolved_approval_without_tool_continuation(
        &self,
        resolution: ApprovalResponseResolution,
    ) -> anyhow::Result<TaskRecord> {
        self.task_service()
            .complete_resolved_approval_without_tool_continuation(resolution)
            .await
    }

    async fn expire_pending_approvals(
        &self,
        input: crate::task::api::ExpirePendingApprovalsInput,
    ) -> anyhow::Result<crate::task::api::ApprovalExpirySweepResult> {
        self.task_service().expire_pending_approvals(input).await
    }

    async fn reconcile_fail_closed_approvals(
        &self,
        input: crate::task::api::ExpirePendingApprovalsInput,
    ) -> anyhow::Result<crate::task::api::ApprovalExpirySweepResult> {
        self.task_service()
            .reconcile_fail_closed_approvals(input)
            .await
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
    ) -> anyhow::Result<SessionRecord> {
        self.handles
            .sessions
            .get_session(session_id)
            .await?
            .ok_or_else(|| anyhow!("session not found"))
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
        let context_planning_seed =
            crate::session::context_planning::candidate::disabled_seed_for_messages(
                &replay.messages,
                &crate::session::context_planning::estimator::CharFallbackContextUnitEstimator,
            );
        let context_evidence_base = replay.context_evidence_base;
        let continued = ModelTurnLoopService::execute_model_turn_loop(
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
                max_model_tool_turns: self
                    .options()
                    .max_model_tool_turns
                    .unwrap_or(crate::app::services::model_loop_control::MAX_MODEL_TOOL_TURNS),
                context_planning_seed,
                context_evidence_base,
            },
            task_events,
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

    async fn load_approved_tool_prompt_context(
        &self,
        session: &SessionRecord,
    ) -> anyhow::Result<SessionPromptContext> {
        load_or_rebuild_session_prompt_context(
            &session.session_id,
            &session.workspace_id,
            &*self.handles.runtime_events,
            &*self.handles.context_projections,
            &ContextCompressionPolicy::for_p4_m2(),
        )
        .await
    }

    async fn load_approved_tool_memory_context(
        &self,
        session: &SessionRecord,
    ) -> ApprovedToolMemoryContext {
        match self
            .handles
            .memories
            .list_memories_for_context(&session.workspace_id, Some(&session.session_id))
            .await
        {
            Ok(memories) if memories.is_empty() => ApprovedToolMemoryContext {
                memories,
                recall_state: MemoryRuntimeState::Skipped.as_note_str().to_owned(),
                recall_error: None,
                recall_note: "no_memory_blocks".to_owned(),
            },
            Ok(memories) => ApprovedToolMemoryContext {
                memories,
                recall_state: MemoryRuntimeState::Ok.as_note_str().to_owned(),
                recall_error: None,
                recall_note: "used".to_owned(),
            },
            Err(error) => ApprovedToolMemoryContext {
                memories: Vec::<MemoryRecord>::new(),
                recall_state: MemoryRuntimeState::Degraded.as_note_str().to_owned(),
                recall_error: Some(super::super::classify_memory_error_category(
                    &error.to_string(),
                )),
                recall_note: "fallback_without_memory".to_owned(),
            },
        }
    }

    async fn load_approved_tool_profile_context(
        &self,
        session: &SessionRecord,
    ) -> ApprovedToolProfileContext {
        match self
            .handles
            .profiles
            .list_active_profile_facts_for_context(&session.workspace_id, 16)
            .await
        {
            Ok(profile_facts) if profile_facts.is_empty() => ApprovedToolProfileContext {
                profile_facts,
                context_state: "skipped".to_owned(),
                context_note: "no_profile_facts".to_owned(),
            },
            Ok(profile_facts) => ApprovedToolProfileContext {
                profile_facts,
                context_state: "ok".to_owned(),
                context_note: "used".to_owned(),
            },
            Err(_) => ApprovedToolProfileContext {
                profile_facts: Vec::<ProfileFact>::new(),
                context_state: "degraded".to_owned(),
                context_note: "fallback_without_profile".to_owned(),
            },
        }
    }

    async fn build_approved_tool_replay_events(
        &self,
        prompt_context: &SessionPromptContext,
    ) -> anyhow::Result<Vec<RuntimeEventRecord>> {
        self.build_replay_events_with_compacted_tool_outputs(&prompt_context.replay_events)
            .await
    }

    fn approved_tool_context_budget_policy(&self) -> ContextBudgetPolicy {
        self.options.context_budget_policy.clone()
    }

    fn approved_tool_pressure_input(
        &self,
        session: &SessionRecord,
        replay_events: &[RuntimeEventRecord],
    ) -> PromptPressureInput {
        RuntimeArchitecture::prompt_pressure_input(self, session, replay_events, None)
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
        ApprovedToolContinuationService::continue_after_approved_tool(self, resolution).await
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
