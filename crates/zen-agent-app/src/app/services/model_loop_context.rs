use anyhow::Result;
use async_trait::async_trait;
use zen_agent_domain::{ModelMessage, RuntimeEventRecord, SessionRecord, TaskRecord};

use crate::session::workflow::submit_prompt::{
    build_prompt_pressure_trace_for_messages, PromptAssemblyTrace, PromptPressureInput,
};

pub(crate) struct ModelLoopContextSignalInput {
    pub session: SessionRecord,
    pub executing_task: TaskRecord,
    pub messages: Vec<ModelMessage>,
}

#[async_trait(?Send)]
pub(crate) trait ModelLoopContextRuntimePort {
    async fn load_model_loop_events(
        &self,
        session: &SessionRecord,
    ) -> Result<Vec<RuntimeEventRecord>>;

    fn model_loop_pressure_input(&self, events: &[RuntimeEventRecord]) -> PromptPressureInput;

    async fn emit_model_loop_context_signal(
        &self,
        session: &SessionRecord,
        executing_task: &TaskRecord,
        next_sequence_no: &mut i64,
        trace: &PromptAssemblyTrace,
    ) -> Result<()>;
}

pub(crate) struct ModelLoopContextService;

impl ModelLoopContextService {
    pub(crate) async fn emit_repeated_model_loop_context_signal<R>(
        runtime: &R,
        input: ModelLoopContextSignalInput,
        next_sequence_no: &mut i64,
    ) -> Result<()>
    where
        R: ModelLoopContextRuntimePort,
    {
        let ModelLoopContextSignalInput {
            session,
            executing_task,
            messages,
        } = input;
        let events = runtime.load_model_loop_events(&session).await?;
        let pressure_input = runtime.model_loop_pressure_input(&events);
        let trace =
            ModelLoopContextOrchestrator::build_repeated_context_trace(&messages, pressure_input);
        runtime
            .emit_model_loop_context_signal(&session, &executing_task, next_sequence_no, &trace)
            .await
    }
}

pub(crate) struct ModelLoopContextOrchestrator;

impl ModelLoopContextOrchestrator {
    pub(crate) fn build_repeated_context_trace(
        messages: &[ModelMessage],
        pressure_input: PromptPressureInput,
    ) -> PromptAssemblyTrace {
        build_prompt_pressure_trace_for_messages(messages, pressure_input)
    }
}
