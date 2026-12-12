use anyhow::Result;
use async_trait::async_trait;
use std::sync::Arc;
use zen_agent_domain::{
    ContextGuardState, ContextReductionPolicy, LlmCompactionBreakerPolicy, ModelMessage,
    RuntimeEventKind, RuntimeEventRecord, SessionId, SessionRecord, TaskRecord,
    ToolCallCompletedPayload, ToolOutputContextProjectionRecord, ToolSpec,
};
use zen_agent_ports::ContextProjectionStorePort;

use crate::session::workflow::{
    llm_compaction_integration::LlmCompactionSummarizer,
    prompt_execution::PromptExecutionWorkflow,
    submit_prompt::{
        build_prompt_pressure_trace_for_messages, PromptAssemblyTrace, PromptPressureInput,
    },
};

pub(crate) struct ModelLoopContextSignalInput {
    pub session: SessionRecord,
    pub executing_task: TaskRecord,
    pub messages: Vec<ModelMessage>,
    pub request_tools: Vec<ToolSpec>,
}

#[async_trait]
pub(crate) trait ModelLoopContextRuntimePort: Sync {
    async fn allows_auxiliary_model_calls(
        &self,
        session: &SessionRecord,
        task: &TaskRecord,
    ) -> Result<bool>;
    async fn resolve_model_loop_frontier_policy(
        &self,
        workspace_id: &str,
    ) -> Result<zen_agent_domain::ResolvedFrontierRuntimePolicy>;

    async fn load_model_loop_frontier_context(
        &self,
        session: &SessionRecord,
        resolved: zen_agent_domain::ResolvedFrontierRuntimePolicy,
    ) -> Result<crate::session::workflow::replay::SessionPromptContext>;

    fn frontier_context_budget_policy(&self) -> zen_agent_domain::ContextBudgetPolicy;

    fn frontier_projection_store(&self) -> Arc<dyn ContextProjectionStorePort>;

    fn semantic_fold_runtime_dependencies(
        &self,
    ) -> crate::app::frontier_rollout::SemanticFoldRuntimeDependencies;

    async fn load_legacy_model_loop_events(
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

    async fn get_tool_output_projection(
        &self,
        tool_call_id: &str,
    ) -> Result<Option<ToolOutputContextProjectionRecord>>;

    fn transcript_llm_projection_store(&self) -> Arc<dyn ContextProjectionStorePort>;

    fn transcript_llm_summarizer(
        &self,
        owner: zen_agent_domain::UserId,
    ) -> Arc<dyn LlmCompactionSummarizer>;

    fn transcript_llm_breaker_policy(&self) -> LlmCompactionBreakerPolicy;

    fn transcript_llm_provider_label(&self) -> Option<String>;

    fn transcript_llm_model_label(&self, policy: &ContextReductionPolicy) -> Option<String>;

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

pub fn ensure_tool_loop_active_chain(
    selected_messages: &[ModelMessage],
    active_chain: &[ModelMessage],
) -> Result<()> {
    if active_chain.is_empty() {
        anyhow::bail!("tool-loop active chain must not be empty");
    }
    if selected_messages.len() < active_chain.len()
        || selected_messages[selected_messages.len() - active_chain.len()..] != *active_chain
    {
        anyhow::bail!("bounded frontier changed the protected tool-loop active chain");
    }
    Ok(())
}

#[allow(dead_code, clippy::too_many_arguments)]
pub async fn run_bounded_frontier(
    store: &dyn zen_agent_ports::ContextProjectionStorePort,
    load_context: &mut zen_agent_domain::ReplayInvocationLoadContext,
    recompute_step: &mut dyn crate::session::workflow::frontier_commit::FrontierConflictRecomputeStep,
    breaker_policy: &zen_agent_domain::FrontierStoreBreakerPolicy,
    breaker_enabled: bool,
    initial_attempt: crate::session::workflow::frontier_commit::FrontierCommitAttempt,
    candidates: &crate::session::workflow::bounded_frontier::FrontierCandidateRegistry,
    pre_frontier: &[ModelMessage],
    ephemeral: Option<&crate::session::workflow::bounded_frontier::EphemeralFrontierValidation>,
    active_chain: &[ModelMessage],
) -> Result<crate::session::workflow::bounded_frontier::SelectedFrontierMessages> {
    let decision = crate::session::workflow::bounded_frontier::run_bounded_frontier(
        store,
        load_context,
        recompute_step,
        breaker_policy,
        breaker_enabled,
        initial_attempt,
    )
    .await?;
    let selected = crate::session::workflow::bounded_frontier::select_frontier_messages(
        &decision,
        candidates,
        pre_frontier,
        ephemeral,
    )?;
    ensure_tool_loop_active_chain(&selected.messages, active_chain)?;
    Ok(selected)
}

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
            request_tools,
        } = input;
        let resolved_frontier = runtime
            .resolve_model_loop_frontier_policy(&session.workspace_id)
            .await?;
        let mut frontier_context = runtime
            .load_model_loop_frontier_context(&session, resolved_frontier)
            .await?;
        if resolved_frontier.effective_mode == zen_agent_domain::FrontierRuntimeMode::Legacy {
            frontier_context.replay_events =
                runtime.load_legacy_model_loop_events(&session).await?;
        }
        let events = frontier_context.replay_events.clone();
        let pressure_input = runtime.model_loop_pressure_input(&session, &events);
        let mut trace =
            ModelLoopContextOrchestrator::build_repeated_context_trace(&messages, pressure_input);
        trace.frontier_configured_mode = resolved_frontier.configured_mode.as_str().to_owned();
        trace.frontier_effective_mode = resolved_frontier.effective_mode.as_str().to_owned();
        trace.frontier_policy_source = resolved_frontier.source.as_str().to_owned();
        trace.frontier_resolution_reason = resolved_frontier.reason.as_str().to_owned();
        trace.frontier_selection = match resolved_frontier.effective_mode {
            zen_agent_domain::FrontierRuntimeMode::Legacy => "legacy",
            zen_agent_domain::FrontierRuntimeMode::Shadow => "shadow",
            zen_agent_domain::FrontierRuntimeMode::Bounded => "pre_frontier",
        }
        .to_owned();
        let guard_state = runtime.context_guard_state(&session.session_id).await?;
        let replay_baseline_ranges = runtime
            .latest_compaction_replay_baseline_ranges(&session.session_id)
            .await?;
        let message_tool_call_ids = messages
            .iter()
            .filter_map(|message| message.tool_call_id.as_deref().map(str::to_owned))
            .collect::<Vec<_>>();
        let mut event_tool_call_ids = events
            .iter()
            .filter_map(|event| {
                (event.event_kind == RuntimeEventKind::ToolCallCompleted)
                    .then(|| {
                        serde_json::from_str::<ToolCallCompletedPayload>(&event.payload_json).ok()
                    })?
                    .map(|payload| payload.tool_call_id)
            })
            .collect::<Vec<_>>();
        event_tool_call_ids.sort();
        event_tool_call_ids.dedup();
        let mut tool_output_projections = Vec::new();
        for tool_call_id in &message_tool_call_ids {
            if let Some(projection) = runtime.get_tool_output_projection(tool_call_id).await? {
                tool_output_projections.push(projection);
            }
        }
        for (message_tool_call_id, event_tool_call_id) in
            message_tool_call_ids.iter().zip(event_tool_call_ids.iter())
        {
            if tool_output_projections
                .iter()
                .any(|projection| projection.tool_call_id == *message_tool_call_id)
            {
                continue;
            }
            if let Some(mut projection) = runtime
                .get_tool_output_projection(event_tool_call_id)
                .await?
            {
                projection.tool_call_id = message_tool_call_id.clone();
                tool_output_projections.push(projection);
            }
        }
        let allow_auxiliary_model_calls = runtime
            .allows_auxiliary_model_calls(&session, &executing_task)
            .await?;
        let reduction_policy = runtime
            .context_reduction_policy_for_workspace(&session.workspace_id)
            .await?;
        let mut applied_reduction = crate::session::reduction::reduce_tool_loop_recheck_messages(
            messages,
            &mut trace,
            reduction_policy.clone(),
            session.session_id.clone(),
            session.workspace_id.clone(),
            guard_state,
            replay_baseline_ranges,
            events.clone(),
            tool_output_projections,
            request_tools,
            Some(runtime.transcript_llm_projection_store()),
            allow_auxiliary_model_calls.then(|| runtime.transcript_llm_summarizer(session.owner_id)),
            runtime.transcript_llm_breaker_policy(),
            runtime.transcript_llm_provider_label(),
            runtime.transcript_llm_model_label(&reduction_policy),
        )
        .await?;
        let protected_suffix_len = active_tool_chain_suffix_len(&applied_reduction.messages);
        let mut semantic = runtime.semantic_fold_runtime_dependencies();
        semantic.token_owner = Some(session.owner_id);
        semantic.config.enabled &= allow_auxiliary_model_calls;
        crate::app::frontier_rollout::apply_frontier_rollout_to_messages(
            &mut applied_reduction.messages,
            &mut trace,
            &frontier_context,
            &session.workspace_id,
            protected_suffix_len,
            &runtime.frontier_context_budget_policy(),
            runtime.frontier_projection_store().as_ref(),
            &semantic,
            &session.session_id.0.to_string(),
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

fn active_tool_chain_suffix_len(messages: &[ModelMessage]) -> usize {
    messages
        .iter()
        .rposition(|message| !message.tool_calls.is_empty())
        .map(|start| messages.len() - start)
        .unwrap_or(1)
        .min(messages.len())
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
