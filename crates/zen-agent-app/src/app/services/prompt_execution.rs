use std::sync::Arc;

use anyhow::{anyhow, Result};
use async_trait::async_trait;
use uuid::Uuid;
use zen_agent_domain::{
    RuntimeEventKind, SessionId, SessionLifecycleState, TaskLifecycleState, TaskRecord,
};

use super::super::contracts::{
    ApprovalCommands, ModelTurnGateway, PromptContextSources, PromptSubmitExecutor,
    RuntimeEventJournal, RuntimeSideEffects, SessionRuntimeReader, TaskCommands, ToolRuntime,
};
use crate::app::core_types::{
    ApprovedToolContinuationInput, ExecuteToolCallInput, LifecycleSkillAttachmentSideEffect,
    PreparedBackgroundPromptSubmit, PreparedInlinePromptSubmit, PreparedModelCompletionAttempt,
    PreparedModelCompletionContinuation, PreparedModelCompletionInput, PreparedModelPromptSubmit,
    PreparedPromptGuardInput, PreparedPromptSubmit, PreparedTaskSubmitBranch,
    RegisteredToolCallAppOutcome, RegisteredToolExecutionOutcome, RegisteredToolExecutionResult,
    TaskTransitionInput, ToolCallExecutionOutcome, ToolCallFailureOutcome,
    ToolTaskTransitionIntent,
};
use crate::session::workflow::prompt_execution::PromptExecutionWorkflow;

#[derive(Clone)]
pub(crate) struct PromptExecutionEngineDeps {
    pub sessions: Arc<dyn SessionRuntimeReader>,
    pub tasks: Arc<dyn TaskCommands>,
    pub approvals: Arc<dyn ApprovalCommands>,
    pub tools: Arc<dyn ToolRuntime>,
    pub turns: Arc<dyn ModelTurnGateway>,
    pub context_sources: Arc<dyn PromptContextSources>,
    pub journal: Arc<dyn RuntimeEventJournal>,
    pub side_effects: Arc<dyn RuntimeSideEffects>,
}

#[derive(Clone)]
pub(crate) struct PromptExecutionEngine {
    deps: PromptExecutionEngineDeps,
}

impl PromptExecutionEngine {
    pub(crate) fn new(deps: PromptExecutionEngineDeps) -> Self {
        Self { deps }
    }

    pub(crate) const fn service_name(&self) -> &'static str {
        "prompt_execution"
    }

    pub(crate) fn dependency_count(&self) -> usize {
        let _ = (
            &self.deps.sessions,
            &self.deps.tasks,
            &self.deps.approvals,
            &self.deps.tools,
            &self.deps.turns,
            &self.deps.context_sources,
            &self.deps.journal,
            &self.deps.side_effects,
        );
        8
    }

    pub(crate) async fn execute_submit(
        &self,
        executor: &dyn PromptSubmitExecutor,
        session_id: String,
        prompt_text: String,
    ) -> Result<crate::session::api::SubmitPromptResult> {
        self.execute_submit_with_skills(executor, session_id, prompt_text, Vec::new())
            .await
    }

    pub(crate) async fn execute_submit_with_skills(
        &self,
        executor: &dyn PromptSubmitExecutor,
        session_id: String,
        prompt_text: String,
        skill_names: Vec<String>,
    ) -> Result<crate::session::api::SubmitPromptResult> {
        let session_id = SessionId(Uuid::parse_str(&session_id)?);
        let Some(session) = self.deps.sessions.get_session(&session_id).await? else {
            return Err(anyhow!("session not found"));
        };
        if session.lifecycle_state == SessionLifecycleState::Interrupted {
            return Err(anyhow!("session interrupted"));
        }
        let skill_resolution = executor
            .resolve_submit_skill_attachments(&session, &skill_names)
            .await?;
        let prompt_context = executor.load_submit_prompt_context(&session).await?;
        let planned_task = self
            .deps
            .tasks
            .create_prompt_task(&session, prompt_text.clone())
            .await?
            .task;
        let mut next_sequence_no = prompt_context.latest_sequence_no + 1;
        self.deps
            .journal
            .append(
                &session.session_id,
                &mut next_sequence_no,
                RuntimeEventKind::UserPromptSubmitted,
                serde_json::to_string(&PromptExecutionWorkflow::user_prompt_submitted_payload(
                    prompt_text.clone(),
                ))?,
            )
            .await?;
        self.deps.side_effects.on_user_prompt_submitted().await;
        executor.observe_user_prompt_submitted().await;
        let guard = executor
            .evaluate_prepared_submit_guard(PreparedPromptGuardInput {
                session: session.clone(),
                prompt_text: prompt_text.clone(),
                planned_task,
                next_sequence_no,
            })
            .await?;
        next_sequence_no = guard.next_sequence_no;
        let planned_task = guard.planned_task;
        for skipped in &skill_resolution.skipped {
            self.deps
                .journal
                .append(
                    &session.session_id,
                    &mut next_sequence_no,
                    RuntimeEventKind::SkillContextSkipped,
                    serde_json::to_string(
                        &PromptExecutionWorkflow::skill_context_skipped_payload(
                            planned_task.task_id.0.to_string(),
                            skipped,
                        ),
                    )?,
                )
                .await?;
        }
        for attachment in &skill_resolution.attached {
            self.deps
                .journal
                .append(
                    &session.session_id,
                    &mut next_sequence_no,
                    RuntimeEventKind::SkillContextAttached,
                    serde_json::to_string(
                        &PromptExecutionWorkflow::skill_context_attached_payload(
                            planned_task.task_id.0.to_string(),
                            attachment,
                        ),
                    )?,
                )
                .await?;
            if attachment.source == "lifecycle" {
                executor
                    .record_lifecycle_skill_attachment(LifecycleSkillAttachmentSideEffect {
                        session: session.clone(),
                        attachment: attachment.clone(),
                    })
                    .await?;
            }
        }
        self.execute_prepared_task_submit(
            executor,
            PreparedPromptSubmit {
                session,
                prompt_text,
                skill_resolution,
                prompt_context,
                planned_task,
                next_sequence_no,
                channel_evidence_snapshot: None,
                prompt_mode: crate::app::core_types::PromptExecutionMode::Normal,
            },
        )
        .await
    }

    async fn execute_prepared_task_submit(
        &self,
        executor: &dyn PromptSubmitExecutor,
        input: PreparedPromptSubmit,
    ) -> Result<crate::session::api::SubmitPromptResult> {
        let branch = executor.resolve_prepared_submit_branch(&input).await?;
        match branch {
            PreparedTaskSubmitBranch::Background {
                job_type,
                payload_json,
            } => {
                executor
                    .execute_background_prompt_branch(PreparedBackgroundPromptSubmit {
                        session: input.session,
                        planned_task: input.planned_task,
                        job_type,
                        payload_json,
                        next_sequence_no: input.next_sequence_no,
                    })
                    .await
            }
            PreparedTaskSubmitBranch::Tool { tool_prompt } => {
                let inline = self.prepare_inline_submit(input).await?;
                executor
                    .execute_tool_prompt_branch(inline, tool_prompt)
                    .await
            }
            PreparedTaskSubmitBranch::RetiredToolAlias => {
                let inline = self.prepare_inline_submit(input).await?;
                executor.fail_retired_tool_alias(inline).await
            }
            PreparedTaskSubmitBranch::Approval { requested_action } => {
                let inline = self.prepare_inline_submit(input).await?;
                executor
                    .execute_approval_prompt_branch(inline, requested_action)
                    .await
            }
            PreparedTaskSubmitBranch::Model => {
                let inline = self.prepare_inline_submit(input).await?;
                self.execute_model_prompt_branch(executor, inline).await
            }
        }
    }

    async fn execute_model_prompt_branch(
        &self,
        executor: &dyn PromptSubmitExecutor,
        inline: PreparedInlinePromptSubmit,
    ) -> Result<crate::session::api::SubmitPromptResult> {
        let prepared = executor.prepare_model_prompt(inline).await?;
        let mut next_sequence_no = prepared.inline.next_sequence_no;
        executor
            .emit_model_context_signal(&prepared, &mut next_sequence_no)
            .await?;
        executor
            .append_inline_execution_started(&prepared, &mut next_sequence_no)
            .await?;
        let inline = prepared.inline;
        self.execute_model_turn_loop(
            executor,
            PreparedModelPromptSubmit {
                session: inline.session,
                executing_task: inline.executing_task,
                messages: prepared.messages,
                next_sequence_no,
                prompt_mode: inline.prompt_mode,
            },
        )
        .await
    }

    async fn execute_model_turn_loop(
        &self,
        executor: &dyn PromptSubmitExecutor,
        input: PreparedModelPromptSubmit,
    ) -> Result<crate::session::api::SubmitPromptResult> {
        let started = executor.prepare_model_call_start(input).await?;
        let mut next_sequence_no = started.input.next_sequence_no;
        self.deps
            .journal
            .append(
                &started.input.session.session_id,
                &mut next_sequence_no,
                RuntimeEventKind::ModelCallStarted,
                serde_json::to_string(&PromptExecutionWorkflow::model_call_started_payload(
                    started.input.executing_task.task_id.0.to_string(),
                    &started.metadata,
                ))?,
            )
            .await?;
        let visible_tools = self
            .deps
            .tools
            .visible_tools(started.input.prompt_mode)
            .await?;
        if visible_tools.would_be_visible_without_model_capability_count > 0
            && !started.model_supports_tools
        {
            return executor
                .handle_unsupported_model_tools(started, next_sequence_no)
                .await;
        }
        let input = PreparedModelCompletionInput {
            session: started.input.session,
            executing_task: started.input.executing_task,
            messages: started.input.messages,
            next_sequence_no,
            prompt_mode: started.input.prompt_mode,
            metadata: started.metadata,
            tools: visible_tools.visible_tools,
        };
        let attempt = executor
            .execute_model_completion_with_reactive_retry(PreparedModelCompletionAttempt {
                session: input.session.clone(),
                executing_task: input.executing_task.clone(),
                messages: input.messages.clone(),
                next_sequence_no: input.next_sequence_no,
                metadata: input.metadata,
                tools: input.tools,
            })
            .await?;
        executor
            .continue_model_completion_after_attempt(PreparedModelCompletionContinuation {
                session: input.session,
                executing_task: input.executing_task,
                messages: input.messages,
                next_sequence_no: attempt.next_sequence_no,
                prompt_mode: input.prompt_mode,
                initial_completion: attempt.completion,
            })
            .await
    }

    async fn prepare_inline_submit(
        &self,
        input: PreparedPromptSubmit,
    ) -> Result<PreparedInlinePromptSubmit> {
        let executing_task = self
            .deps
            .tasks
            .transition(TaskTransitionInput {
                task: input.planned_task,
                next: TaskLifecycleState::Executing,
                reason: "starting inline execution".to_owned(),
            })
            .await?
            .task;
        Ok(PreparedInlinePromptSubmit {
            session: input.session,
            prompt_text: input.prompt_text,
            skill_resolution: input.skill_resolution,
            prompt_context: input.prompt_context,
            executing_task,
            next_sequence_no: input.next_sequence_no,
            channel_evidence_snapshot: input.channel_evidence_snapshot,
            prompt_mode: input.prompt_mode,
        })
    }

    pub(crate) async fn execute_tool_call(
        &self,
        input: ExecuteToolCallInput,
    ) -> Result<RegisteredToolCallAppOutcome> {
        let mut outcome = match self.deps.tools.execute(input).await? {
            ToolCallExecutionOutcome::Completed(outcome) => outcome,
            ToolCallExecutionOutcome::Failed(failure) => {
                return self.apply_tool_failure(failure).await
            }
        };
        if let RegisteredToolCallAppOutcome::Executed(executed) = &mut outcome {
            self.apply_pending_tool_transitions(executed).await?;
        }
        Ok(outcome)
    }

    pub(crate) async fn execute_approved_tool_call(
        &self,
        input: ApprovedToolContinuationInput,
    ) -> Result<RegisteredToolExecutionOutcome> {
        let mut outcome = match self.deps.tools.execute_approved(input).await? {
            RegisteredToolExecutionResult::Executed(outcome) => outcome,
            RegisteredToolExecutionResult::Failed(failure) => {
                return self.apply_tool_failure(failure).await;
            }
        };
        self.apply_pending_tool_transitions(&mut outcome).await?;
        Ok(outcome)
    }

    pub(crate) async fn apply_recommended_tool_transition(
        &self,
        session_id: &SessionId,
        outcome: &mut RegisteredToolExecutionOutcome,
    ) -> Result<()> {
        let Some(recommendation) = outcome.recommended_task_transition.take() else {
            return Ok(());
        };
        let transition = self
            .deps
            .tasks
            .apply_runtime_transition(
                session_id,
                outcome.task.clone(),
                recommendation.next,
                recommendation.reason,
                outcome.next_sequence_no,
            )
            .await?;
        outcome.task = transition.task;
        outcome.next_sequence_no = transition.next_sequence_no;
        Ok(())
    }

    async fn apply_pending_tool_transitions(
        &self,
        outcome: &mut RegisteredToolExecutionOutcome,
    ) -> Result<()> {
        let transitions = std::mem::take(&mut outcome.pending_task_transitions);
        for intent in transitions {
            let task = self.apply_tool_transition_intent(intent).await?;
            outcome.task = task;
        }
        Ok(())
    }

    async fn apply_tool_failure<T>(&self, failure: ToolCallFailureOutcome) -> Result<T> {
        for intent in failure.pending_task_transitions {
            self.apply_tool_transition_intent(intent).await?;
        }
        Err(anyhow!(failure.message))
    }

    async fn apply_tool_transition_intent(
        &self,
        intent: ToolTaskTransitionIntent,
    ) -> Result<TaskRecord> {
        match intent {
            ToolTaskTransitionIntent::MarkToolRequested {
                session_id,
                task,
                next_sequence_no,
            } => Ok(self
                .deps
                .tasks
                .mark_tool_requested_with_runtime_event(&session_id, task, next_sequence_no)
                .await?
                .task),
            ToolTaskTransitionIntent::MarkToolRequestedWithoutRuntimeEvent { task } => {
                Ok(self.deps.tasks.mark_tool_requested(task).await?.task)
            }
            ToolTaskTransitionIntent::MarkToolFailed {
                session_id,
                task,
                reason,
                next_sequence_no,
            } => Ok(self
                .deps
                .tasks
                .mark_tool_failed(&session_id, task, reason, next_sequence_no)
                .await?
                .task),
            ToolTaskTransitionIntent::MarkTaskFailed { task, reason } => {
                Ok(self.deps.tasks.mark_task_failed(task, reason).await?.task)
            }
        }
    }
}

#[derive(Clone, Default)]
pub(crate) struct NoopRuntimeSideEffects;

#[async_trait]
impl RuntimeSideEffects for NoopRuntimeSideEffects {
    async fn on_user_prompt_submitted(&self) {}

    async fn on_compaction_checkpoint(&self) {}

    async fn on_post_tool_use(&self) {}

    async fn on_assistant_turn_completed(&self) {}

    async fn on_task_terminal(&self, _task: &TaskRecord) -> Result<()> {
        Ok(())
    }

    async fn on_prompt_completed(&self) {}
}
