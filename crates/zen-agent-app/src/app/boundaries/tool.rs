use async_trait::async_trait;
use uuid::Uuid;
use zen_agent_domain::{
    ModelToolCall, RuntimeEventKind, SessionRecord, TaskEventRecord, TaskId, TaskLifecycleState,
    TaskRecord,
};

use crate::{
    app::{
        core_types::{
            ExecuteToolCallInput, RegisteredToolCallAppOutcome, ToolCallExecutionOutcome,
        },
        services::model_tool_call::{
            ApprovalResumeCheckpoint, ModelToolCallRuntimePort, ModelToolCallsOutcomeInput,
            ToolBatchCompletion,
        },
    },
    session::workflow::prompt_execution::PromptExecutionWorkflow,
};

use super::RuntimeArchitecture;

#[async_trait]
impl ModelToolCallRuntimePort for RuntimeArchitecture {
    async fn record_approval_batch_skips(
        &self,
        task: &TaskRecord,
        skipped: &[ModelToolCall],
    ) -> anyhow::Result<()> {
        use zen_agent_domain::{ToolCallId, ToolCallLifecycleState, ToolCallRecord};
        // Skipped calls have no execution event. Keep their identifiers and
        // original inputs in the task's private records for restart recovery.
        // A terminal record cannot be picked up as work or charged as a call.
        for call in skipped {
            // MCP mutation inputs are never replayable from the tool store.
            if call.tool_name.starts_with("mcp.") || call.tool_name.starts_with("mcp__") {
                continue;
            }
            let now = time::OffsetDateTime::now_utc();
            self.repos
                .core
                .tool_calls
                .create_tool_call(ToolCallRecord {
                    tool_call_id: ToolCallId(Uuid::new_v4()),
                    task_id: task.task_id.clone(),
                    session_id: task.session_id.clone(),
                    tool_name: call.tool_name.clone(),
                    input_json: call.arguments_json.clone(),
                    lifecycle_state: ToolCallLifecycleState::Denied,
                    output_json: Some(
                        serde_json::json!({
                            "status": "skipped",
                            "reason_code": "approval.batch_skipped",
                            "provider_tool_call_id": call.tool_call_id,
                        })
                        .to_string(),
                    ),
                    created_at: now,
                    updated_at: now,
                })
                .await?;
        }
        Ok(())
    }

    async fn handle_interaction_batch(
        &self,
        turn: &crate::session::cancellation::TurnExecutionContext,
        session: &SessionRecord,
        task: &TaskRecord,
        batch: &zen_agent_domain::InteractionBatch,
        messages: &[zen_agent_domain::ModelMessage],
        next_sequence_no: i64,
        approval_source: zen_agent_domain::ApprovalSource,
        remaining_model_steps: usize,
        unknown_or_invisible_reject_count: u32,
    ) -> anyhow::Result<
        std::result::Result<
            crate::session::api::SubmitPromptResult,
            zen_agent_domain::ModelMessage,
        >,
    > {
        crate::session::workflow::turn_interaction::park(
            self,
            self.repos.core.interactions.as_ref(),
            turn,
            session,
            task,
            batch.interactive_call(),
            messages,
            next_sequence_no,
            approval_source,
            remaining_model_steps,
            unknown_or_invisible_reject_count,
        )
        .await
    }

    async fn fail_model_tool_calls_task(
        &self,
        turn_context: &crate::session::cancellation::TurnExecutionContext,
        executing_task: TaskRecord,
        reason: &'static str,
        task_events: &mut Vec<TaskEventRecord>,
    ) -> anyhow::Result<()> {
        let previous_state = executing_task.lifecycle_state.as_str().to_owned();
        let failed = self
            .transition_task_record_with_runtime_effects(
                executing_task,
                TaskLifecycleState::Failed,
                reason,
                task_events,
            )
            .await?;
        self.persist_failed_turn_terminal_event(turn_context, &previous_state, &failed, reason)
            .await
    }

    async fn record_model_tool_calls_completed(
        &self,
        input: &ModelToolCallsOutcomeInput<'_>,
        next_sequence_no: &mut i64,
    ) -> anyhow::Result<()> {
        let session = &input.session;
        let (route, route_fingerprint) = input
            .turn_context
            .interaction_model_binding()
            .ok_or_else(|| anyhow::anyhow!("approval.model_route_unavailable"))?;
        let profile_id =
            zen_agent_ports::current_model_route_scope().and_then(|scope| scope.profile_id);
        if profile_id.is_some() {
            self.chat_model().validate_resume_route().await?;
        }
        let mut payload = PromptExecutionWorkflow::model_call_completed_payload(
            input.executing_task.task_id.0.to_string(),
            "TOOL_CALLS",
            0,
        );
        payload.tool_input_digests = input
            .tool_calls
            .iter()
            .map(|call| {
                crate::session::workflow::tool_history::tool_input_digest(
                    &call.tool_call_id,
                    &call.tool_name,
                    &call.arguments_json,
                )
            })
            .collect();
        self.append_runtime_event(
            &session.session_id,
            next_sequence_no,
            RuntimeEventKind::ModelCallCompleted,
            serde_json::to_string(&ToolBatchCompletion {
                completion: payload,
                approval_resume: Some(ApprovalResumeCheckpoint {
                    remaining_model_steps: input.remaining_model_steps,
                    unknown_or_invisible_reject_count: *input.unknown_or_invisible_reject_count,
                    route_id: route.route_id,
                    profile_id,
                    route_fingerprint,
                    copied_sources: Some(Self::copied_prompt_sources(
                        &input.turn_context,
                        &input.tool_calls,
                    )),
                }),
            })?,
        )
        .await?;
        Ok(())
    }

    async fn execute_spawn_batch(
        &self,
        session: &SessionRecord,
        task: &TaskRecord,
        calls: Vec<ModelToolCall>,
        visible_names: &[String],
    ) -> anyhow::Result<Vec<zen_agent_domain::ModelMessage>> {
        let turn = self
            .turn_cancellations
            .context(&session.session_id.0.to_string(), &task.turn_id)?
            .ok_or_else(|| anyhow::anyhow!("turn.context_not_found"))?;
        anyhow::ensure!(
            turn.research_resume().is_none(),
            "subagent.not_found_or_forbidden"
        );
        self.execute_subagent_spawns(session, task, &turn, calls, visible_names)
            .await
    }

    async fn execute_model_requested_tool_call(
        &self,
        session: SessionRecord,
        executing_task: TaskRecord,
        task_events: &mut Vec<TaskEventRecord>,
        tool_call: ModelToolCall,
        next_sequence_no: i64,
        approval_source: zen_agent_domain::ApprovalSource,
        visible_tool_names: Option<Vec<String>>,
        provider_callable_tool_names: Option<Vec<String>>,
    ) -> anyhow::Result<RegisteredToolCallAppOutcome> {
        let turn_context = self
            .turn_cancellations
            .context(&session.session_id.0.to_string(), &executing_task.turn_id)?
            .ok_or_else(|| anyhow::anyhow!("turn.context_not_found"))?;
        if turn_context.research_resume().is_some() {
            anyhow::ensure!(
                crate::task::subagent::resume::resume_tool(&tool_call.tool_name),
                "subagent.not_found_or_forbidden"
            );
        }
        if tool_call
            .tool_name
            .starts_with(zen_agent_domain::SUBAGENT_PARENT_TOOL_PREFIX)
        {
            return self
                .execute_subagent_model_tool(
                    &session,
                    executing_task,
                    &turn_context,
                    tool_call,
                    next_sequence_no,
                    visible_tool_names.as_deref().unwrap_or_default(),
                )
                .await;
        }
        let fallback_task = executing_task.clone();
        let mut outcome = match self
            .execute_tool_runtime_call(ExecuteToolCallInput {
                turn_context: turn_context.clone(),
                session: session.clone(),
                task: executing_task,
                tool_call,
                sequence_start: next_sequence_no,
                completion_mode: "model_turn_loop".to_owned(),
                approval_source,
                visible_tool_names,
                provider_callable_tool_names,
            })
            .await?
        {
            ToolCallExecutionOutcome::Completed(outcome) => outcome,
            ToolCallExecutionOutcome::Failed(failure) => {
                self.apply_foreground_tool_failure_with_terminal(
                    failure,
                    turn_context,
                    fallback_task,
                )
                .await?;
                unreachable!("foreground tool failure always returns an error")
            }
        };
        if let RegisteredToolCallAppOutcome::Executed(executed) = &mut outcome {
            self.apply_pending_model_tool_transitions(executed).await?;
            self.compact_executed_tool_outcome_for_replay(&session, executed)
                .await?;
            self.apply_recommended_tool_transition_for_model(&session.session_id, executed)
                .await?;
        }
        match &outcome {
            RegisteredToolCallAppOutcome::Executed(executed) => {
                *task_events = self
                    .task_service()
                    .list_task_event_records(&executed.task.task_id)
                    .await?;
            }
            RegisteredToolCallAppOutcome::WaitingApproval(approval) => {
                let task_id = TaskId(Uuid::parse_str(&approval.task_id)?);
                *task_events = self
                    .task_service()
                    .list_task_event_records(&task_id)
                    .await?;
            }
        }
        Ok(outcome)
    }

    async fn prefetch_readonly_tool_calls(
        &self,
        turn_context: &crate::session::cancellation::TurnExecutionContext,
        session: &SessionRecord,
        executing_task: &TaskRecord,
        tool_calls: &[ModelToolCall],
        visible_tool_names: Option<&[String]>,
    ) -> Vec<Option<std::result::Result<zen_agent_ports::ToolExecutionResult, String>>> {
        let tool_service = self.tool_service();
        crate::app::services::model_tool_call::run_bounded_readonly_batch(
            tool_calls.iter().cloned(),
            crate::app::services::model_tool_call::DEFAULT_READONLY_TOOL_CONCURRENCY,
            |tc| async move {
                tool_service
                    .prefetch_readonly_tool_call(
                        turn_context,
                        session,
                        executing_task,
                        &tc,
                        visible_tool_names,
                    )
                    .await
            },
        )
        .await
    }
}
