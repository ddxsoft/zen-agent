use std::sync::Arc;

use anyhow::{anyhow, Result};
use async_trait::async_trait;
use zen_agent_domain::{SessionId, TaskRecord};

use super::super::contracts::{
    ApprovalCommands, ModelTurnGateway, PromptContextSources, RuntimeSideEffects,
    SessionRuntimeReader, TaskCommands, ToolRuntime,
};
use crate::app::core_types::{
    ApprovedToolContinuationInput, ExecuteToolCallInput, RegisteredToolCallAppOutcome,
    RegisteredToolExecutionOutcome, RegisteredToolExecutionResult, ToolCallExecutionOutcome,
    ToolCallFailureOutcome, ToolTaskTransitionIntent,
};

#[derive(Clone)]
pub(crate) struct PromptExecutionEngineDeps {
    pub sessions: Arc<dyn SessionRuntimeReader>,
    pub tasks: Arc<dyn TaskCommands>,
    pub approvals: Arc<dyn ApprovalCommands>,
    pub tools: Arc<dyn ToolRuntime>,
    pub turns: Arc<dyn ModelTurnGateway>,
    pub context_sources: Arc<dyn PromptContextSources>,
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
            &self.deps.side_effects,
        );
        7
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
