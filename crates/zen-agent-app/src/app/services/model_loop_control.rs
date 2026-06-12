use anyhow::{anyhow, Result};
use async_trait::async_trait;
use zen_agent_domain::{TaskEventRecord, TaskRecord};

pub(crate) const MAX_MODEL_TOOL_TURNS: usize = 4;

pub(crate) struct ModelLoopExhaustedInput {
    pub executing_task: TaskRecord,
}

#[async_trait(?Send)]
pub(crate) trait ModelLoopControlRuntimePort {
    async fn fail_model_loop_task(
        &self,
        executing_task: TaskRecord,
        reason: &'static str,
        task_events: &mut Vec<TaskEventRecord>,
    );
}

pub(crate) struct ModelLoopControlService;

impl ModelLoopControlService {
    pub(crate) async fn fail_exhausted_model_tool_loop<R>(
        runtime: &R,
        input: ModelLoopExhaustedInput,
        task_events: &mut Vec<TaskEventRecord>,
    ) -> Result<()>
    where
        R: ModelLoopControlRuntimePort,
    {
        let ModelLoopExhaustedInput { executing_task } = input;
        let reason = ModelLoopControlOrchestrator::exhausted_reason();
        runtime
            .fail_model_loop_task(executing_task, reason, task_events)
            .await;
        Err(ModelLoopControlOrchestrator::exhausted_error())
    }
}

pub(crate) struct ModelLoopControlOrchestrator;

impl ModelLoopControlOrchestrator {
    pub(crate) const fn exhausted_reason() -> &'static str {
        "model tool loop exhausted"
    }

    pub(crate) fn exhausted_error() -> anyhow::Error {
        anyhow!("model tool loop exhausted after {MAX_MODEL_TOOL_TURNS} iterations")
    }
}
