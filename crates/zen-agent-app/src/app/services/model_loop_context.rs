use anyhow::Result;
use async_trait::async_trait;
use zen_agent_domain::{
    ContextGuardState, ContextReductionPolicy, ModelMessage, RuntimeEventKind, RuntimeEventRecord,
    SessionId, SessionRecord, TaskRecord,
};

use crate::session::workflow::{
    prompt_execution::PromptExecutionWorkflow,
    submit_prompt::{
        build_prompt_pressure_trace_for_messages, PromptAssemblyTrace, PromptPressureInput,
    },
};

pub(crate) struct ModelLoopContextSignalInput {
    pub session: SessionRecord,
    pub executing_task: TaskRecord,
    pub messages: Vec<ModelMessage>,
}

#[async_trait]
pub(crate) trait ModelLoopContextRuntimePort: Sync {
    async fn load_model_loop_events(
        &self,
        session: &SessionRecord,
    ) -> Result<Vec<RuntimeEventRecord>>;

    fn model_loop_pressure_input(
        &self,
        session: &SessionRecord,
        events: &[RuntimeEventRecord],
    ) -> PromptPressureInput;

    async fn context_reduction_policy_for_workspace(
        &self,
        workspace_id: &str,
    ) -> Result<ContextReductionPolicy>;

    async fn context_guard_state(
        &self,
        session_id: &SessionId,
    ) -> Result<Option<ContextGuardState>>;

    async fn latest_compaction_replay_baseline_ranges(
        &self,
        session_id: &SessionId,
    ) -> Result<Vec<crate::session::reduction::SourceSequenceRange>>;

    async fn upsert_context_guard_state(&self, state: ContextGuardState) -> Result<()>;

    async fn insert_compaction_checkpoint(
        &self,
        checkpoint: zen_agent_domain::CompactionCheckpointRecord,
    ) -> Result<()>;

    async fn append_model_loop_context_runtime_event(
        &self,
        session_id: &SessionId,
        next_sequence_no: &mut i64,
        event_kind: RuntimeEventKind,
        payload_json: String,
    ) -> Result<()>;

    async fn append_model_loop_reduction_metric_sample(
        &self,
        session: &SessionRecord,
        executing_task: &TaskRecord,
        trace: &PromptAssemblyTrace,
    ) -> Result<()>;
}

pub(crate) struct ModelLoopContextService;

impl ModelLoopContextService {
    pub(crate) async fn emit_repeated_model_loop_context_signal<R>(
        runtime: &R,
        input: ModelLoopContextSignalInput,
        next_sequence_no: &mut i64,
    ) -> Result<crate::session::reduction::AppliedReduction>
    where
        R: ModelLoopContextRuntimePort + ?Sized,
    {
        let ModelLoopContextSignalInput {
            session,
            executing_task,
            messages,
        } = input;
        let events = runtime.load_model_loop_events(&session).await?;
        let pressure_input = runtime.model_loop_pressure_input(&session, &events);
        let mut trace =
            ModelLoopContextOrchestrator::build_repeated_context_trace(&messages, pressure_input);
        let guard_state = runtime.context_guard_state(&session.session_id).await?;
        let replay_baseline_ranges = runtime
            .latest_compaction_replay_baseline_ranges(&session.session_id)
            .await?;
        let applied_reduction = crate::session::reduction::reduce_tool_loop_recheck_messages(
            messages,
            &mut trace,
            runtime
                .context_reduction_policy_for_workspace(&session.workspace_id)
                .await?,
            session.session_id.clone(),
            session.workspace_id.clone(),
            guard_state,
            replay_baseline_ranges,
            events.clone(),
        )
        .await?;
        if let Some(ref guard_state) = applied_reduction.guard_state_update {
            runtime
                .upsert_context_guard_state(guard_state.clone())
                .await?;
        }
        if let Some(ref checkpoint) = applied_reduction.checkpoint_update {
            runtime
                .insert_compaction_checkpoint(checkpoint.clone())
                .await?;
        }
        Self::record_model_loop_context_signal(
            runtime,
            &session,
            &executing_task,
            next_sequence_no,
            &trace,
        )
        .await?;
        Ok(applied_reduction)
    }

    pub(crate) async fn record_model_loop_context_signal<R>(
        runtime: &R,
        session: &SessionRecord,
        executing_task: &TaskRecord,
        next_sequence_no: &mut i64,
        trace: &PromptAssemblyTrace,
    ) -> Result<()>
    where
        R: ModelLoopContextRuntimePort + ?Sized,
    {
        runtime
            .append_model_loop_context_runtime_event(
                &session.session_id,
                next_sequence_no,
                RuntimeEventKind::ContextSignalEmitted,
                serde_json::to_string(&PromptExecutionWorkflow::context_signal_emitted_payload(
                    executing_task.task_id.0.to_string(),
                    trace,
                ))?,
            )
            .await?;
        runtime
            .append_model_loop_reduction_metric_sample(session, executing_task, trace)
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
