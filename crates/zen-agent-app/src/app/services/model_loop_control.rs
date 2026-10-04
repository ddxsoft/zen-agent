use anyhow::{anyhow, Result};
use async_trait::async_trait;
use zen_agent_domain::{TaskEventRecord, TaskRecord};

pub(crate) const MAX_MODEL_TOOL_TURNS: usize = 8;

pub(crate) struct ModelLoopExhaustedInput {
    pub turn_context: crate::session::cancellation::TurnExecutionContext,
    pub executing_task: TaskRecord,
    pub max_model_tool_turns: usize,
}

#[async_trait]
pub(crate) trait ModelLoopControlRuntimePort: Sync {
    async fn transition_task_failed_with_runtime_effects(
        &self,
        executing_task: TaskRecord,
        reason: &str,
        task_events: &mut Vec<TaskEventRecord>,
    ) -> Result<TaskRecord>;

    async fn persist_failed_turn_terminal(
        &self,
        turn_context: &crate::session::cancellation::TurnExecutionContext,
        previous_state: &str,
        failed_task: &TaskRecord,
        reason: &str,
    ) -> Result<()>;
}

pub(crate) struct ModelLoopControlService;

impl ModelLoopControlService {
    pub(crate) async fn fail_incomplete_final_answer<R>(
        runtime: &R,
        turn_context: &crate::session::cancellation::TurnExecutionContext,
        executing_task: TaskRecord,
        task_events: &mut Vec<TaskEventRecord>,
    ) -> Result<()>
    where
        R: ModelLoopControlRuntimePort + ?Sized,
    {
        if !turn_context
            .try_claim_terminal(crate::session::cancellation::TurnTerminalOutcome::Failed)
        {
            return Err(anyhow!("turn.terminal_lost"));
        }
        const REASON: &str = "model final answer incomplete after repair";
        if let Err(error) =
            Self::fail_model_loop_task(runtime, turn_context, executing_task, REASON, task_events)
                .await
        {
            turn_context.quarantine();
            return Err(error);
        }
        Err(anyhow!(REASON))
    }

    pub(crate) async fn fail_exhausted_model_tool_loop<R>(
        runtime: &R,
        input: ModelLoopExhaustedInput,
        task_events: &mut Vec<TaskEventRecord>,
    ) -> Result<()>
    where
        R: ModelLoopControlRuntimePort + ?Sized,
    {
        let ModelLoopExhaustedInput {
            turn_context,
            executing_task,
            max_model_tool_turns,
        } = input;
        if !turn_context
            .try_claim_terminal(crate::session::cancellation::TurnTerminalOutcome::Failed)
        {
            return Err(anyhow!("turn.terminal_lost"));
        }
        let reason = ModelLoopControlOrchestrator::exhausted_reason();
        if let Err(error) =
            Self::fail_model_loop_task(runtime, &turn_context, executing_task, reason, task_events)
                .await
        {
            turn_context.quarantine();
            return Err(error);
        }
        Err(ModelLoopControlOrchestrator::exhausted_error(
            max_model_tool_turns,
        ))
    }

    pub(crate) async fn fail_model_loop_task<R>(
        runtime: &R,
        turn_context: &crate::session::cancellation::TurnExecutionContext,
        executing_task: TaskRecord,
        reason: &'static str,
        task_events: &mut Vec<TaskEventRecord>,
    ) -> Result<()>
    where
        R: ModelLoopControlRuntimePort + ?Sized,
    {
        let previous_state = executing_task.lifecycle_state.as_str().to_owned();
        let failed = runtime
            .transition_task_failed_with_runtime_effects(executing_task, reason, task_events)
            .await?;
        runtime
            .persist_failed_turn_terminal(turn_context, &previous_state, &failed, reason)
            .await
    }
}

pub(crate) struct ModelLoopControlOrchestrator;

impl ModelLoopControlOrchestrator {
    pub(crate) const fn exhausted_reason() -> &'static str {
        "model tool loop exhausted"
    }

    pub(crate) fn exhausted_error(max_model_tool_turns: usize) -> anyhow::Error {
        let max_model_tool_turns = if max_model_tool_turns == 0 {
            MAX_MODEL_TOOL_TURNS
        } else {
            max_model_tool_turns
        };
        anyhow!("model tool loop exhausted after {max_model_tool_turns} iterations")
    }
}
