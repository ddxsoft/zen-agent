use anyhow::{anyhow, Error, Result};
use async_trait::async_trait;
use std::future::Future;
use zen_agent_domain::{
    classify_recovery, deterministic_retry_delay_ms, AssistantTurnFailedPayload,
    AssistantTurnInterruptedPayload, ChatCompletionOutcome, ChatCompletionRequest,
    ChatCompletionResult, CompressionLayer, ContextEvidenceProjectionOutcome,
    ContextFinalGuardEvaluatedPayload, EffectiveToolNamePolicy, FinalGuardReason, FinalGuardState,
    ModelAttemptIdentity, ModelFallbackSelectedPayload, ModelMessage, ModelOutputEvidence,
    ModelReliabilityPolicy, ModelRetryScheduledPayload, NormalizedProviderError,
    ProviderClientRebuiltPayload, ReactiveRetryAttemptRecordedPayload, RecoveryDisposition,
    RuntimeEventKind, SessionId, SessionRecord, TaskEventRecord, TaskId, TaskRecord,
    TaskStateChangedPayload, ToolNameProjectionSnapshot, ToolSpec,
};
use zen_agent_ports::{
    ChatModelCapabilityMetadata, ExecutionCancellationSafety, ModelAttemptContext,
    ModelRouteDescriptor,
};

use super::provider_tool_names::{decode_provider_tool_result, project_provider_tool_request};

use crate::app::services::model_assistant_completion::AssistantTerminalOutcome;
use crate::app::services::model_chat_request::{
    ModelChatAttemptFailure, PendingDispatchEvidence, PendingSkillDecision,
};
use crate::session::{
    cancellation::{TurnExecutionContext, TurnPhase, TurnTerminalOutcome},
    context_attempt,
    context_evidence::{blocked_attempt_evidence, project_for_provider_attempt},
    context_planning::{
        candidate::ContextPlanningSeed,
        estimator::{CharFallbackContextUnitEstimator, ContextUnitEstimator},
        preparation::{
            prepare_provider_attempt, prepare_with_replans, ActiveTurn, LocalReplans,
            PreparedProviderAttempt, ProviderAttemptPreparationError,
            ProviderAttemptPreparationInput,
        },
    },
    workflow::{
        compression::{reactive_retry_removals, CompactionSummarizerRequest},
        prompt_execution::PromptExecutionWorkflow,
        skill_attachment::SkillAttachmentResolution,
    },
};
use crate::{CalibrationRuntimeDecision, ResolvedAttemptCalibration};

fn bounded_model_failure_message(category: &str) -> &'static str {
    match category {
        "timeout" => "模型请求超时",
        "rate_limited" => "模型服务请求过于频繁",
        "auth" | "unauthorized" | "forbidden" => "模型服务认证失败",
        "prompt_too_long" => "模型上下文长度超出限制",
        _ => "模型调用失败",
    }
}

#[derive(PartialEq, Eq, Clone, Copy)]
struct RetryScale {
    revision: u16,
    ratio: u32,
    protocol: u32,
    schema: u32,
    reserve: u32,
    output: Option<u32>,
    names: EffectiveToolNamePolicy,
}

#[derive(serde::Serialize)]
struct RetryMeasurement {
    model_call_id: String,
    trigger_attempt_id: String,
    route_digest: String,
    #[serde(skip)]
    scale: RetryScale,
    #[serde(flatten)]
    payload: ReactiveRetryAttemptRecordedPayload,
    input_bytes_before: usize,
    input_bytes_after: usize,
    reason: &'static str,
}

impl RetryMeasurement {
    fn result(mut self, state: &str) -> Self {
        self.payload.result_state = state.to_owned();
        self
    }
}

pub(crate) struct ModelCompletionRetryInput {
    pub active_turn: ActiveTurn,
    /// Present only on submission, consumed on the first actual dispatch.
    pub skill_resolution: Option<SkillAttachmentResolution>,
    pub turn_context: TurnExecutionContext,
    pub session: SessionRecord,
    pub executing_task: TaskRecord,
    pub messages: Vec<ModelMessage>,
    pub metadata: ChatModelCapabilityMetadata,
    pub tools: Vec<ToolSpec>,
    pub context_planning_seed: ContextPlanningSeed,
    pub context_evidence_base: crate::session::context_evidence::AttemptEvidenceBase,
}

#[derive(Debug, Clone)]
pub(crate) struct AcceptedModelAttempt {
    pub selected_skill_slots: Vec<usize>,
    pub identity: ModelAttemptIdentity,
    pub completion: ChatCompletionResult,
    pub reasoning_content: Option<String>,
    /// Exact provider-visible schemas, used for pressure on the next step.
    pub request_tools: Vec<ToolSpec>,
    pub tool_name_projection: ToolNameProjectionSnapshot,
}

/// A route switch can change the model's spelling of a tool. Only translate
/// names here. History, arguments and selected tools come from the reduced
/// request, so a larger fallback window never restores discarded content.
fn reproject_reduced_tools(
    prepared: &mut PreparedProviderAttempt,
    input: &ModelCompletionRetryInput,
    policy: EffectiveToolNamePolicy,
) -> Result<()> {
    let previous = &prepared.tool_name_projection;
    if previous.policy() == policy {
        return Ok(());
    }

    // An archived call can name a tool outside the authorized catalog.
    // Only use original names for replay, never as a callable catalog.
    let mut history = std::collections::HashMap::new();
    for message in &input.messages {
        for name in message
            .tool_calls
            .iter()
            .map(|call| &call.tool_name)
            .chain(&message.tool_name)
        {
            let wire = previous.wire_for_history(name);
            if history
                .insert(wire, name)
                .is_some_and(|other| other != name)
            {
                return Err(ProviderAttemptPreparationError::Projection.into());
            }
        }
    }
    for message in &mut prepared.request.messages {
        for name in message
            .tool_calls
            .iter_mut()
            .map(|call| &mut call.tool_name)
            .chain(&mut message.tool_name)
        {
            let &canonical = history
                .get(name)
                .ok_or(ProviderAttemptPreparationError::Projection)?;
            name.clone_from(canonical);
        }
    }
    let catalog = input
        .tools
        .iter()
        .map(|tool| tool.name.clone())
        .collect::<Vec<_>>();
    let projection = ToolNameProjectionSnapshot::build(policy, &catalog)
        .map_err(|_| ProviderAttemptPreparationError::Projection)?;
    let next = project_provider_tool_request(
        ChatCompletionRequest {
            messages: std::mem::take(&mut prepared.request.messages),
            tools: std::mem::take(&mut prepared.canonical_tools),
        },
        projection,
    )
    .map_err(|_| ProviderAttemptPreparationError::Projection)?;
    prepared.request = next.request;
    prepared.canonical_tools = next.canonical_tools;
    prepared.tool_name_projection = next.projection;
    Ok(())
}

fn accepts_result(active: &ModelAttemptIdentity, returned: &ModelAttemptIdentity) -> bool {
    active.turn_id == returned.turn_id
        && active.model_call_id == returned.model_call_id
        && active.attempt_id == returned.attempt_id
        && active.provider_generation == returned.provider_generation
}

#[async_trait]
pub(crate) trait ModelCompletionRetryRuntimePort: Sync {
    fn attempt_projection_store(&self) -> &dyn zen_agent_ports::ContextProjectionStorePort;

    async fn prepare_research_model_step(
        &self,
        session: &SessionRecord,
        task: &TaskRecord,
        turn: &TurnExecutionContext,
        tools: &mut Vec<ToolSpec>,
    ) -> Result<Option<&'static str>>;

    fn model_cancellation_safety(&self) -> ExecutionCancellationSafety;

    fn model_tool_name_policy(&self, fallback: Option<usize>) -> EffectiveToolNamePolicy;

    fn model_output_limit(&self, fallback: Option<usize>, parallel: bool) -> Result<Option<u32>>;

    fn model_reliability_policy(&self) -> ModelReliabilityPolicy;

    fn model_primary_route(&self) -> ModelRouteDescriptor;

    fn delegated_route_fingerprint(&self, fallback: Option<usize>) -> Result<Option<String>>;

    fn model_fallback_routes(&self) -> Vec<ModelRouteDescriptor>;

    fn attempt_budget_digest(&self) -> String;

    fn calibration_rollout_mode(&self) -> zen_agent_domain::CalibrationRolloutMode;

    async fn resolve_attempt_calibration(
        &self,
        workspace_id: &str,
        route: &ModelRouteDescriptor,
        estimator_revision: u16,
    ) -> ResolvedAttemptCalibration;

    async fn execute_model_completion_request(
        &self,
        session: &SessionRecord,
        executing_task: &TaskRecord,
        next_sequence_no: &mut i64,
        pending_dispatch: PendingDispatchEvidence<'_>,
        metadata: &ChatModelCapabilityMetadata,
        prepared: &PreparedProviderAttempt,
        attempt: &ModelAttemptContext,
    ) -> Result<crate::app::services::model_chat_request::ModelChatCompletion>;

    async fn sleep_model_retry(
        &self,
        turn_context: &TurnExecutionContext,
        delay: std::time::Duration,
    ) -> Result<()>;

    async fn record_budget_blocked_skills(
        &self,
        session: &SessionRecord,
        task: &TaskRecord,
        resolution: &SkillAttachmentResolution,
        next_sequence_no: &mut i64,
    ) -> Result<()>;

    async fn append_completion_retry_runtime_event(
        &self,
        session_id: &SessionId,
        next_sequence_no: &mut i64,
        event_kind: RuntimeEventKind,
        payload_json: String,
    ) -> Result<()>;

    async fn transition_task_failed(
        &self,
        executing_task: TaskRecord,
        reason: &str,
    ) -> Result<Option<TaskRecord>>;

    async fn reload_task_events(&self, task_id: &TaskId) -> Result<Vec<TaskEventRecord>>;

    fn persist_completion_retry_terminal(
        &self,
        turn_context: &TurnExecutionContext,
        last_sequence_no: u64,
    ) -> Result<()>;

    fn quarantine_completion_retry_turn(&self, turn_context: &TurnExecutionContext);

    async fn authorize_reactive_retry(
        &self,
        input: &ModelCompletionRetryInput,
        attempt: &ModelAttemptContext,
    ) -> Result<()>;

    fn reactive_retry_llm_compaction_policy(&self) -> &zen_agent_domain::LlmCompactionPolicy;

    async fn run_reactive_retry_llm_compaction_summary(
        &self,
        input: &ModelCompletionRetryInput,
        attempt: &ModelAttemptContext,
        request: CompactionSummarizerRequest,
    ) -> Result<Option<String>>;
}

pub(crate) struct ModelCompletionReliabilityService;

struct ReliabilityAttemptState {
    model_call_id: String,
    total_attempts: u32,
    route_attempts: u32,
    provider_generation: u32,
    fallback_route_index: Option<usize>,
    prompt_compaction_used: bool,
}

impl ReliabilityAttemptState {
    fn primary(input: &ModelCompletionRetryInput, first_sequence_no: i64) -> Self {
        Self {
            model_call_id: format!(
                "{}:model-call:{first_sequence_no}",
                input.executing_task.turn_id
            ),
            total_attempts: 0,
            route_attempts: 0,
            provider_generation: 0,
            fallback_route_index: None,
            prompt_compaction_used: false,
        }
    }

    fn next_attempt(
        &mut self,
        input: &ModelCompletionRetryInput,
        route: &ModelRouteDescriptor,
    ) -> ModelAttemptContext {
        self.total_attempts += 1;
        self.route_attempts += 1;
        ModelAttemptContext::for_route(
            &input.executing_task.turn_id,
            &self.model_call_id,
            self.total_attempts,
            self.provider_generation,
            self.fallback_route_index,
            route,
        )
    }
}

impl ModelCompletionReliabilityService {
    pub(crate) async fn execute<R>(
        runtime: &R,
        mut input: ModelCompletionRetryInput,
        task_events: &mut Vec<TaskEventRecord>,
        next_sequence_no: &mut i64,
    ) -> Result<AcceptedModelAttempt>
    where
        R: ModelCompletionRetryRuntimePort + ?Sized,
    {
        let research_prompt = runtime
            .prepare_research_model_step(
                &input.session,
                &input.executing_task,
                &input.turn_context,
                &mut input.tools,
            )
            .await?;
        let policy = runtime.model_reliability_policy();
        let primary_route = runtime.model_primary_route();
        let mut fallback_routes = runtime.model_fallback_routes();
        let mut route = primary_route.clone();
        let mut state = ReliabilityAttemptState::primary(&input, *next_sequence_no);
        let approved_route = super::approved_tool_continuation::APPROVED_MODEL_ROUTE
            .try_with(Clone::clone)
            .ok();
        let approved_identity = approved_route.as_ref().map(|route| &route.identity);
        if let Some(saved) = approved_identity.or_else(|| {
            input
                .turn_context
                .interaction_claim()
                .map(|claim| &claim.checkpoint.route)
        }) {
            if !saved.matches(
                &primary_route.route_id,
                &primary_route.provider,
                &primary_route.model,
            ) {
                let (index, fallback) = fallback_routes
                    .iter()
                    .enumerate()
                    .find(|(_, route)| {
                        saved.matches(&route.route_id, &route.provider, &route.model)
                    })
                    .ok_or_else(|| anyhow!("interaction.model_route_unavailable"))?;
                route = fallback.clone();
                state.fallback_route_index = Some(index);
            }
            // The route that emitted the pending tool must still accept tools.
            anyhow::ensure!(route.supports_tools, "interaction.model_route_unavailable");
            fallback_routes.clear();
        }
        let mut pending_compaction: Option<RetryMeasurement> = None;
        let mut pending_rebuild = None;
        let mut reduced_attempt: Option<PreparedProviderAttempt> = None;
        let mut route_fingerprint = None;
        let mut selected_skill_slots = Vec::new();

        loop {
            input.turn_context.checkpoint()?;
            let preparation_start = std::time::Instant::now();
            let mut attempt = state.next_attempt(&input, &route);
            // Bind the reduction to the actual next attempt, even if its new
            // budget prevents dispatch. Later transport retries have their own IDs.
            if let Some(retry) = &mut pending_compaction {
                retry
                    .payload
                    .retry_attempt_id
                    .clone_from(&attempt.identity.attempt_id);
            }
            let preparation = async {
                // A retry, including a new client generation, stays bound to its
                // original target. Only explicit fallback selects a new endpoint.
                if state.route_attempts == 1 {
                    route_fingerprint = match &approved_route {
                        Some(bound) => bound.fingerprint.clone(),
                        None => {
                            runtime.delegated_route_fingerprint(attempt.fallback_route_index)?
                        }
                    };
                }
                attempt.approved_route_fingerprint = route_fingerprint.clone();
                let output_limit = runtime
                    .model_output_limit(attempt.fallback_route_index, research_prompt.is_some())?;
                let calibration = runtime
                    .resolve_attempt_calibration(
                        &input.session.workspace_id,
                        &route,
                        CharFallbackContextUnitEstimator.revision(),
                    )
                    .await;
                let tool_name_policy = runtime.model_tool_name_policy(attempt.fallback_route_index);
                if let Some(mut prepared) = reduced_attempt.take() {
                    let renamed = prepared.tool_name_projection.policy() != tool_name_policy;
                    reproject_reduced_tools(&mut prepared, &input, tool_name_policy)?;
                    prepared.rebind_route(
                        &input.context_planning_seed,
                        &route,
                        output_limit,
                        calibration.attempt,
                    )?;
                    if let Some(retry) = &mut pending_compaction {
                        retry.payload.input_units_after = prepared.estimate.total_input_units;
                        if renamed {
                            retry.input_bytes_after = request_bytes(&prepared.request)?;
                        }
                    }
                    return Ok((prepared, calibration));
                }
                // The trace budget lacks route-specific output, protocol,
                // tool names, schemas and calibration. Only the actual prepared
                // request can authorize a durable frontier replacement.
                let pending = input.context_evidence_base.pending_frontier.take();
                let mut replans = LocalReplans::default();
                if let Some(pending) = pending.as_ref().filter(|p| p.resolution.get().is_none()) {
                    for (index, choice) in pending.choices.iter().enumerate() {
                        let mut guard = crate::app::frontier_rollout::FrontierGuard {
                            input: ProviderAttemptPreparationInput {
                                active_turn: input.active_turn,
                                research_prompt,
                                seed: &input.context_planning_seed,
                                legacy_messages: &input.messages,
                                canonical_tools: &input.tools,
                                route: &route,
                                output_limit,
                                tool_name_policy,
                                mode: input.context_planning_seed.mode,
                                pipeline_enabled: input.context_planning_seed.pipeline_enabled,
                                calibration: calibration.attempt,
                            },
                            reduction: &input.context_evidence_base.reduction,
                            replans: &mut replans,
                            turn: &input.turn_context,
                        };
                        let proposed = Box::pin(guard.prepare(pending, &choice.proposed)).await;
                        let control = &mut input.context_evidence_base.control;
                        let reason = match proposed {
                            Ok(Some(ready)) => {
                                let Some(ready) = Box::pin(pending.commit(
                                    choice,
                                    runtime.attempt_projection_store(),
                                    control.as_mut(),
                                    &mut guard,
                                    ready,
                                )).await? else {
                                    break;
                                };
                                let _ = pending.resolution.set((
                                    Some(ready.dispatch.clone()),
                                    control.as_ref().map(|c| c.frontier.clone()),
                                ));
                                if let Some(baseline) = &mut input.context_evidence_base.baseline {
                                    baseline.bind_committed(&ready.dispatch.messages);
                                }
                                input.messages = ready.dispatch.messages;
                                input.context_planning_seed = ready.dispatch.seed;
                                return Ok((ready.prepared, calibration));
                            }
                            Err(error) if matches!(error.downcast_ref::<ProviderAttemptPreparationError>(),
                                Some(ProviderAttemptPreparationError::FinalGuard {..}
                                    | ProviderAttemptPreparationError::RequiredSkillOverBudget
                                    | ProviderAttemptPreparationError::RequiredKnowledgeOverBudget
                                    | ProviderAttemptPreparationError::Envelope
                                    | ProviderAttemptPreparationError::Planning(_))) =>
                                zen_agent_domain::SemanticFoldFallbackReason::FinalGuardBlocked,
                            _ => zen_agent_domain::SemanticFoldFallbackReason::CandidateInvalid,
                        };
                        if index + 1 < pending.choices.len() {
                            if let Some(zen_agent_domain::SemanticFoldEvaluation::Evaluated {
                                attempt_state, fallback_reason, summary_bytes, summary_units, ..
                            }) = control.as_mut().map(|c| &mut c.frontier.semantic_fold) {
                                *attempt_state = zen_agent_domain::SemanticFoldAttemptState::FellBack;
                                *fallback_reason = Some(reason);
                                *summary_bytes = None;
                                *summary_units = None;
                            }
                        }
                    }
                    let _ = pending.resolution.set((None, input.context_evidence_base.control.as_ref().map(|c| c.frontier.clone())));
                }
                // CAS failure or a non-fitting proposal leaves the original
                // input and seed intact. Always remeasure before dispatch.
                let original = ProviderAttemptPreparationInput {
                    active_turn: input.active_turn,
                    research_prompt,
                    seed: &input.context_planning_seed,
                    legacy_messages: &input.messages,
                    canonical_tools: &input.tools,
                    route: &route,
                    output_limit,
                    tool_name_policy,
                    mode: input.context_planning_seed.mode,
                    pipeline_enabled: input.context_planning_seed.pipeline_enabled,
                    calibration: calibration.attempt,
                };
                let reduction = &input.context_evidence_base.reduction;
                let prepared = if pending.is_some() {
                    Box::pin(prepare_with_replans(original, reduction, &mut replans)).await?
                } else {
                    prepare_provider_attempt(original, reduction).await?
                };
                Ok::<_, anyhow::Error>((prepared, calibration))
            }
            .await;
            let (mut prepared, calibration) = match preparation {
                Ok(value) => value,
                Err(error) => {
                    let preparation_error = error.downcast_ref::<ProviderAttemptPreparationError>();
                    let reason = preparation_error
                        .map(ProviderAttemptPreparationError::kind)
                        .unwrap_or("preparation_failed");
                    let exhausted = FinalGuardState::ContextExhausted.canonical_name();
                    let over_limit = FinalGuardReason::FinalHardLimitExceeded.canonical_name();
                    let blocked_guard = match preparation_error {
                        Some(ProviderAttemptPreparationError::RequiredSkillOverBudget) => {
                            if let Some(resolution) = &input.skill_resolution {
                                runtime
                                    .record_budget_blocked_skills(
                                        &input.session,
                                        &input.executing_task,
                                        resolution,
                                        next_sequence_no,
                                    )
                                    .await?;
                            }
                            (exhausted, over_limit, None)
                        }
                        Some(ProviderAttemptPreparationError::FinalGuard {
                            state,
                            reason,
                            measured,
                        }) => (*state, *reason, measured.as_deref()),
                        Some(ProviderAttemptPreparationError::Envelope) => (
                            exhausted,
                            FinalGuardReason::EnvelopeInvalid.canonical_name(),
                            None,
                        ),
                        Some(
                            ProviderAttemptPreparationError::RequiredKnowledgeOverBudget
                            | ProviderAttemptPreparationError::Planning(
                                zen_agent_domain::ContextPlanningError::CriticalInputExceedsBudget { .. },
                            ),
                        ) => (exhausted, over_limit, None),
                        // An allocated attempt must supersede an earlier success.
                        // No guard decision or model dispatch occurred here.
                        _ => (
                            exhausted,
                            FinalGuardReason::PipelineIncompleteAtProviderBoundary.canonical_name(),
                            None,
                        ),
                    };
                    {
                        let (state, reason, measured) = blocked_guard;
                        let reduction = input.context_evidence_base.reduction;
                        let decision = measured.map(|value| value.guard);
                        let guard = ContextFinalGuardEvaluatedPayload {
                            task_id: input.executing_task.task_id.0.to_string(),
                            model_call_id: attempt.identity.model_call_id.clone(),
                            attempt_id: attempt.identity.attempt_id.clone(),
                            provider: route.provider.clone(),
                            model: route.model.clone(),
                            state: state.to_owned(),
                            reason: reason.to_owned(),
                            // Existing readers require numbers. V2 distinguishes a
                            // budget-construction failure from an evaluated refusal.
                            estimated_input_units: decision.map_or(0, |d| d.estimated_input_units),
                            hard_input_limit_units: decision
                                .map_or(0, |d| d.hard_input_limit_units),
                            remaining_reducible_stage_count: decision
                                .map_or(reduction.remaining_reducible_stage_count, |d| {
                                    d.remaining_reducible_stage_count
                                }),
                            degraded_stage_count: decision
                                .map_or(reduction.degraded_stage_count, |d| d.degraded_stage_count),
                            provider_call_allowed: false,
                            context_control_evidence_v2: Some(blocked_attempt_evidence(
                                state, reason, measured,
                            )),
                            context_evidence_projection_degraded_reason: None,
                        };
                        runtime
                            .append_completion_retry_runtime_event(
                                &input.session.session_id,
                                next_sequence_no,
                                RuntimeEventKind::ContextFinalGuardEvaluated,
                                context_attempt::encode(
                                    &guard,
                                    &context_attempt::metrics(
                                        &route,
                                        runtime.attempt_budget_digest(),
                                        preparation_start,
                                    ),
                                )?,
                            )
                            .await?;
                    }
                    Self::converge_local_preparation_failure(
                        runtime,
                        &input,
                        next_sequence_no,
                        task_events,
                        reason,
                        pending_compaction.take(),
                    )
                    .await?;
                    return Err(anyhow!(reason));
                }
            };
            let calibration_mode = runtime.calibration_rollout_mode();
            let mut metrics = context_attempt::metrics(
                &route,
                runtime.attempt_budget_digest(),
                preparation_start,
            );
            let ratio = context_attempt::ratio(calibration.attempt);
            let scale = RetryScale {
                revision: prepared.estimate.estimator_revision,
                ratio,
                protocol: prepared.estimate.protocol_overhead_units,
                schema: prepared.estimate.tool_schema_units,
                reserve: prepared.envelope.output_reserve_units,
                output: prepared.output_limit(),
                names: prepared.tool_name_projection.policy(),
            };
            let before = if let Some(retry) = &pending_compaction {
                (scale == retry.scale && metrics.route_digest == retry.route_digest)
                    .then_some(retry.payload.input_units_before)
            } else if state.prompt_compaction_used || input.active_turn == ActiveTurn::AnswerRepair
            {
                None
            } else {
                input
                    .context_evidence_base
                    .baseline
                    .as_ref()
                    .and_then(|b| b.before(&prepared, research_prompt, ratio))
            };
            let insufficient_reduction = pending_compaction.as_ref().is_some_and(|retry| {
                u64::from(retry.payload.input_units_after) * 5
                    > u64::from(retry.payload.input_units_before) * 4
            });
            metrics.locally_blocked =
                prepared.guard_decision.state != FinalGuardState::Safe || insufficient_reduction;
            let reused_range = context_attempt::measure(
                &mut metrics,
                &input.session.session_id,
                &input.context_evidence_base,
                &prepared,
                &input.context_planning_seed,
                ratio,
                before,
                state.prompt_compaction_used,
            );
            let context_evidence_projection = project_for_provider_attempt(
                input.context_evidence_base.control.as_ref(),
                &route,
                &prepared,
                &calibration,
                calibration_mode,
                reused_range,
            );
            Self::record_attempt_model_call_started(
                runtime,
                &input.session,
                &input.executing_task,
                next_sequence_no,
                &input.metadata,
                &attempt,
                &prepared,
                &calibration.decision,
                calibration_mode,
                &context_evidence_projection,
                &metrics,
            )
            .await?;
            let guard = prepared.guard_decision;
            let guard_state = guard.state;
            let guard_reason = guard.reason;
            let provider_call_allowed = guard_state == FinalGuardState::Safe;
            runtime
                .append_completion_retry_runtime_event(
                    &input.session.session_id,
                    next_sequence_no,
                    RuntimeEventKind::ContextFinalGuardEvaluated,
                    context_attempt::encode(
                        &ContextFinalGuardEvaluatedPayload {
                            task_id: input.executing_task.task_id.0.to_string(),
                            model_call_id: attempt.identity.model_call_id.clone(),
                            attempt_id: attempt.identity.attempt_id.clone(),
                            provider: route.provider.clone(),
                            model: route.model.clone(),
                            state: guard_state.canonical_name().to_owned(),
                            reason: guard_reason.canonical_name().to_owned(),
                            estimated_input_units: prepared.estimate.total_input_units,
                            hard_input_limit_units: guard.hard_input_limit_units,
                            remaining_reducible_stage_count: guard.remaining_reducible_stage_count,
                            degraded_stage_count: guard.degraded_stage_count,
                            provider_call_allowed,
                            context_control_evidence_v2: context_evidence_projection
                                .evidence
                                .clone(),
                            context_evidence_projection_degraded_reason:
                                context_evidence_projection.degraded_reason,
                        },
                        &metrics,
                    )?,
                )
                .await?;
            if !provider_call_allowed || insufficient_reduction {
                let reason = if !provider_call_allowed {
                    guard_reason.canonical_name()
                } else {
                    "insufficient_reduction"
                };
                Self::converge_local_preparation_failure(
                    runtime,
                    &input,
                    next_sequence_no,
                    task_events,
                    reason,
                    pending_compaction.take(),
                )
                .await?;
                return Err(anyhow!(reason));
            }
            if let Some(retry) = &pending_compaction {
                Self::record_reactive_retry_attempt(
                    runtime,
                    &input.session,
                    next_sequence_no,
                    retry,
                )
                .await?;
            }
            let mut dispatched = false;
            let skill_resolution = input
                .skill_resolution
                .as_ref()
                .filter(|resolution| !resolution.attached.is_empty());
            if skill_resolution.is_some() {
                selected_skill_slots = prepared.selected_skill_slots(&input.context_planning_seed);
            }
            let result = await_model_completion(
                &input.turn_context,
                runtime.model_cancellation_safety(),
                async {
                    debug_assert_eq!(guard_state, FinalGuardState::Safe);
                    // Any advertised tool can require approval. Capture the target of
                    // the attempt itself, including retries on a fallback provider.
                    if state.prompt_compaction_used {
                        runtime.authorize_reactive_retry(&input, &attempt).await?;
                    } else if let Some(bound) = &approved_route {
                        anyhow::ensure!(
                            attempt.fallback_route_index == bound.fallback_index
                                && runtime.delegated_route_fingerprint(bound.fallback_index)?
                                    == bound.fingerprint,
                            "approval.model_route_unavailable"
                        );
                    } else {
                        anyhow::ensure!(
                            runtime.delegated_route_fingerprint(attempt.fallback_route_index)?
                                == attempt.approved_route_fingerprint,
                            "subagent.model_route_unavailable"
                        );
                    }
                    input.turn_context.checkpoint()?;
                    let skills = skill_resolution.map(|resolution| PendingSkillDecision {
                        resolution,
                        slots: selected_skill_slots.as_slice(),
                    });
                    let pending = PendingDispatchEvidence {
                        session: &input.session,
                        task: &input.executing_task,
                        turn: &input.turn_context,
                        rebuilt: pending_rebuild.take(),
                        skills,
                        recorded: &mut dispatched,
                    };
                    runtime
                        .execute_model_completion_request(
                            &input.session,
                            &input.executing_task,
                            next_sequence_no,
                            pending,
                            &input.metadata,
                            // M4 provider invariant: only a Safe prepared request crosses the boundary.
                            &prepared,
                            &attempt,
                        )
                        .await
                },
            )
            .await;

            // A rejected route can still fall back. Only an authorized send
            // fixes this turn's selection, including a provider error reply.
            if dispatched && skill_resolution.is_some() {
                input.skill_resolution = None;
                input
                    .context_planning_seed
                    .pin_skill_attachments(&selected_skill_slots);
            }
            match result {
                Ok(chat_completion) => {
                    input.turn_context.checkpoint()?;
                    let accepted = AcceptedModelAttempt {
                        selected_skill_slots: selected_skill_slots.clone(),
                        identity: attempt.identity.clone(),
                        completion: decode_provider_tool_result(
                            chat_completion.completion,
                            &prepared.tool_name_projection,
                        ),
                        reasoning_content: chat_completion.reasoning_content,
                        request_tools: prepared.request.tools,
                        tool_name_projection: prepared.tool_name_projection,
                    };
                    if !accepts_result(&attempt.identity, &accepted.identity) {
                        continue;
                    }
                    if let Some(prepared) = pending_compaction.take() {
                        Self::record_reactive_retry_attempt(
                            runtime,
                            &input.session,
                            next_sequence_no,
                            &prepared.result("succeeded"),
                        )
                        .await?;
                    }
                    input.turn_context.record_interaction_model_route(
                        &route,
                        attempt.approved_route_fingerprint.as_deref(),
                    );
                    return Ok(accepted);
                }
                Err(error) => {
                    input.turn_context.checkpoint()?;
                    let normalized =
                        ModelCompletionRetryOrchestrator::normalize_provider_error(&error);
                    let evidence = error
                        .downcast_ref::<ModelChatAttemptFailure>()
                        .map(|failure| failure.evidence)
                        .unwrap_or_else(ModelOutputEvidence::empty);
                    let mut disposition = classify_recovery(
                        &policy,
                        &normalized,
                        evidence,
                        state.route_attempts,
                        state.total_attempts,
                    );
                    if disposition == RecoveryDisposition::CompactThenRetry
                        && state.prompt_compaction_used
                    {
                        disposition = RecoveryDisposition::Fail;
                    }
                    // A local refusal cannot fail a provider request that never
                    // left the process. Keep ordinary transient route recovery.
                    if !dispatched
                        && (state.prompt_compaction_used
                            || approved_route.is_some()
                            || input.turn_context.interaction_claim().is_some()
                            || disposition == RecoveryDisposition::Fail)
                    {
                        Self::converge_local_preparation_failure(
                            runtime,
                            &input,
                            next_sequence_no,
                            task_events,
                            "dispatch_rejected",
                            pending_compaction.take(),
                        )
                        .await?;
                        return Err(error);
                    }
                    if let Some(retry) = pending_compaction.take() {
                        Self::record_reactive_retry_attempt(
                            runtime,
                            &input.session,
                            next_sequence_no,
                            &retry.result("failed"),
                        )
                        .await?;
                    }
                    Self::record_attempt_provider_error_classified(
                        runtime,
                        &input.session,
                        &input.executing_task,
                        next_sequence_no,
                        &normalized,
                        &attempt,
                        evidence,
                        disposition,
                        &policy,
                    )
                    .await?;

                    match disposition {
                        RecoveryDisposition::AcceptCompleteToolCalls => {
                            let (completed_tool_calls, reasoning_content) = error
                                .downcast_ref::<ModelChatAttemptFailure>()
                                .map(|failure| {
                                    (
                                        failure.completed_tool_calls.clone(),
                                        failure.reasoning_content.clone(),
                                    )
                                })
                                .unwrap_or_default();
                            let accepted = AcceptedModelAttempt {
                                selected_skill_slots: selected_skill_slots.clone(),
                                identity: attempt.identity.clone(),
                                completion: decode_provider_tool_result(
                                    ChatCompletionResult {
                                        outcome: ChatCompletionOutcome::ToolCalls {
                                            tool_calls: completed_tool_calls,
                                        },
                                    },
                                    &prepared.tool_name_projection,
                                ),
                                reasoning_content,
                                request_tools: prepared.request.tools,
                                tool_name_projection: prepared.tool_name_projection,
                            };
                            if accepts_result(&attempt.identity, &accepted.identity) {
                                input.turn_context.record_interaction_model_route(
                                    &route,
                                    attempt.approved_route_fingerprint.as_deref(),
                                );
                                return Ok(accepted);
                            }
                            continue;
                        }
                        RecoveryDisposition::CompactThenRetry if !state.prompt_compaction_used => {
                            let measurement = Self::prepare_reactive_retry_compaction(
                                runtime,
                                &input,
                                &attempt,
                                &mut prepared,
                                scale,
                                research_prompt.is_none() && approved_route.is_none(),
                            )
                            .await?;
                            input.turn_context.checkpoint()?;
                            if let Some(measurement) = measurement {
                                if measurement.payload.result_state == "prepared" {
                                    state.prompt_compaction_used = true;
                                    pending_compaction = Some(measurement);
                                    reduced_attempt = Some(prepared);
                                    continue;
                                }
                                Self::record_reactive_retry_attempt(
                                    runtime,
                                    &input.session,
                                    next_sequence_no,
                                    &measurement,
                                )
                                .await?;
                            }
                            Self::converge_failed_model_completion(
                                runtime,
                                &input,
                                next_sequence_no,
                                task_events,
                                &normalized,
                                &attempt,
                                RecoveryDisposition::Fail,
                                evidence,
                                error.downcast_ref::<ModelChatAttemptFailure>(),
                                state.total_attempts,
                                &policy,
                            )
                            .await?;
                            return Err(error);
                        }
                        RecoveryDisposition::RetrySameProvider
                        | RecoveryDisposition::RebuildThenRetry => {
                            if state.prompt_compaction_used {
                                reduced_attempt = Some(prepared);
                            }
                            if disposition == RecoveryDisposition::RebuildThenRetry {
                                let old_generation = state.provider_generation;
                                state.provider_generation += 1;
                                // This is an intent until the selected adapter confirms dispatch.
                                pending_rebuild = Some(ProviderClientRebuiltPayload {
                                    task_id: input.executing_task.task_id.0.to_string(),
                                    model_call_id: state.model_call_id.clone(),
                                    old_generation,
                                    new_generation: state.provider_generation,
                                    reason: normalized.category.clone(),
                                });
                            }
                            let delay_ms = deterministic_retry_delay_ms(
                                &policy,
                                &attempt.identity,
                                normalized.retry_after_ms,
                            );
                            Self::record_model_retry_scheduled(
                                runtime,
                                &input.session,
                                &input.executing_task,
                                next_sequence_no,
                                &state.model_call_id,
                                state.total_attempts + 1,
                                delay_ms,
                                &normalized.category,
                                policy
                                    .max_total_attempts
                                    .saturating_sub(state.total_attempts),
                            )
                            .await?;
                            runtime
                                .sleep_model_retry(
                                    &input.turn_context,
                                    std::time::Duration::from_millis(delay_ms),
                                )
                                .await?;
                            continue;
                        }
                        RecoveryDisposition::SelectFallback => {
                            let next_index = state
                                .fallback_route_index
                                .map_or(0, |index| index.saturating_add(1));
                            let Some((selected_index, selected_route)) =
                                fallback_routes.iter().enumerate().skip(next_index).find(
                                    |(_, candidate)| {
                                        (input.tools.is_empty() || candidate.supports_tools)
                                            && (!primary_route.supports_streaming
                                                || candidate.supports_streaming)
                                    },
                                )
                            else {
                                Self::converge_failed_model_completion(
                                    runtime,
                                    &input,
                                    next_sequence_no,
                                    task_events,
                                    &normalized,
                                    &attempt,
                                    disposition,
                                    evidence,
                                    error.downcast_ref::<ModelChatAttemptFailure>(),
                                    state.total_attempts,
                                    &policy,
                                )
                                .await?;
                                return Err(error);
                            };
                            if state.prompt_compaction_used {
                                reduced_attempt = Some(prepared);
                            }
                            Self::record_model_fallback_selected(
                                runtime,
                                &input.session,
                                &input.executing_task,
                                next_sequence_no,
                                &state.model_call_id,
                                &route.route_id,
                                &selected_route.route_id,
                                &normalized.category,
                            )
                            .await?;
                            state.provider_generation += 1;
                            state.route_attempts = 0;
                            state.fallback_route_index = Some(selected_index);
                            route = selected_route.clone();
                            continue;
                        }
                        _ => {
                            Self::converge_failed_model_completion(
                                runtime,
                                &input,
                                next_sequence_no,
                                task_events,
                                &normalized,
                                &attempt,
                                disposition,
                                evidence,
                                error.downcast_ref::<ModelChatAttemptFailure>(),
                                state.total_attempts,
                                &policy,
                            )
                            .await?;
                            return Err(error);
                        }
                    }
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    async fn record_attempt_provider_error_classified<R>(
        runtime: &R,
        session: &SessionRecord,
        executing_task: &TaskRecord,
        next_sequence_no: &mut i64,
        normalized: &NormalizedProviderError,
        attempt: &ModelAttemptContext,
        evidence: ModelOutputEvidence,
        disposition: RecoveryDisposition,
        policy: &ModelReliabilityPolicy,
    ) -> Result<()>
    where
        R: ModelCompletionRetryRuntimePort + ?Sized,
    {
        let mut payload = PromptExecutionWorkflow::provider_error_classified_payload(
            executing_task,
            attempt.route.provider.clone(),
            attempt.route.model.clone(),
            normalized,
        );
        // A provider may echo the overflowing prompt in its error body.
        if normalized.category == "prompt_too_long" {
            payload.message = bounded_model_failure_message(&normalized.category).to_owned();
            payload.operator_note =
                "Inspect measured retry usage and the provider context limit.".to_owned();
        }
        payload.attempt_id = attempt.identity.attempt_id.clone();
        payload.retryable = matches!(
            disposition,
            RecoveryDisposition::RetrySameProvider
                | RecoveryDisposition::RebuildThenRetry
                | RecoveryDisposition::CompactThenRetry
                | RecoveryDisposition::SelectFallback
        );
        payload.fallback_allowed = policy.fallback_enabled;
        payload.visible_output_committed = evidence.visible_output_committed();
        payload.recovery_disposition = format!("{disposition:?}");
        runtime
            .append_completion_retry_runtime_event(
                &session.session_id,
                next_sequence_no,
                RuntimeEventKind::ProviderErrorClassified,
                context_attempt::encode_route(&payload, attempt)?,
            )
            .await
    }

    async fn record_attempt_model_call_started<R>(
        runtime: &R,
        session: &SessionRecord,
        executing_task: &TaskRecord,
        next_sequence_no: &mut i64,
        metadata: &ChatModelCapabilityMetadata,
        attempt: &ModelAttemptContext,
        prepared: &PreparedProviderAttempt,
        calibration: &CalibrationRuntimeDecision,
        calibration_mode: zen_agent_domain::CalibrationRolloutMode,
        context_evidence_projection: &ContextEvidenceProjectionOutcome,
        metrics: &zen_agent_domain::ContextAttemptMetricsV1,
    ) -> Result<()>
    where
        R: ModelCompletionRetryRuntimePort + ?Sized,
    {
        let mut payload = PromptExecutionWorkflow::model_call_started_payload(
            executing_task.task_id.0.to_string(),
            metadata,
        );
        payload.provider = attempt.route.provider.clone();
        payload.model = attempt.route.model.clone();
        payload.streaming_state = if attempt.route.supports_streaming {
            "supported".to_owned()
        } else {
            "unsupported".to_owned()
        };
        payload.tool_calls_state = if attempt.route.supports_tools {
            "supported".to_owned()
        } else {
            "unsupported".to_owned()
        };
        payload.max_context_units = attempt.route.max_context_units;
        payload.model_call_id = attempt.identity.model_call_id.clone();
        payload.attempt_id = attempt.identity.attempt_id.clone();
        payload.attempt_no = attempt.identity.attempt_no;
        payload.provider_generation = attempt.provider_generation;
        payload.is_fallback = attempt.fallback_route_index.is_some();
        let shadow_trace = &prepared.shadow_trace;
        payload.global_planner_shadow_state = shadow_trace.state.canonical_name().to_owned();
        payload.global_planner_shadow_reason = shadow_trace.reason.clone();
        payload.global_planner_candidate_count = shadow_trace.decision_count;
        payload.global_planner_decision_count = shadow_trace.decision_count;
        payload.global_planner_estimated_input_units = shadow_trace.shadow_estimated_input_units;
        payload.global_planner_rendered_input_units = shadow_trace
            .remeasurement
            .as_ref()
            .map(|measurement| measurement.rendered_input_units);
        payload.global_planner_estimate_drift_units = shadow_trace
            .remeasurement
            .as_ref()
            .map(|measurement| measurement.drift_units);
        payload.global_planner_requires_reduction = shadow_trace.requires_reduction;
        payload.context_request_source = prepared.request_source.canonical_name().to_owned();
        payload.context_policy_source = prepared.policy_source.canonical_name().to_owned();
        payload.context_policy_normalization_reason = prepared
            .normalization_reason
            .map(|reason| reason.canonical_name().to_owned());
        payload.global_planner_selected_candidate_count = shadow_trace.selected_candidate_count;
        payload.global_planner_dropped_candidate_count = shadow_trace
            .decision_count
            .saturating_sub(shadow_trace.selected_candidate_count);
        payload.global_planner_planning_latency_micros = shadow_trace.planning_latency_micros;
        payload.calibration_configured_mode = Some(calibration_mode.canonical_name().to_owned());
        payload.calibration_production_path = Some(
            match calibration.effective_production {
                zen_agent_domain::CalibrationProductionPath::Cold => "cold",
                zen_agent_domain::CalibrationProductionPath::Calibrated => "calibrated",
            }
            .to_owned(),
        );
        payload.calibration_reason = Some(calibration.reason.canonical_name().to_owned());
        payload.calibration_canary_bucket = calibration.canary_bucket;
        payload.calibration_raw_estimated_input_units =
            Some(prepared.raw_estimate.total_input_units);
        payload.calibration_effective_estimated_input_units =
            Some(prepared.calibration_effective_estimate.total_input_units);
        payload.context_control_evidence_v2 = context_evidence_projection.evidence.clone();
        payload.context_evidence_projection_degraded_reason =
            context_evidence_projection.degraded_reason;
        if let Some(assembly) = context_evidence_projection
            .evidence
            .as_ref()
            .and_then(|evidence| evidence.assembly.as_ref())
        {
            if let Some(value) = &assembly.request_source {
                payload.context_request_source = value.clone();
            }
            if let Some(value) = &assembly.policy_source {
                payload.context_policy_source = value.clone();
            }
            payload.context_policy_normalization_reason = assembly.normalization_reason.clone();
            if let Some(value) = assembly.candidate_count {
                payload.global_planner_candidate_count = value;
            }
            if let Some(value) = assembly.decision_count {
                payload.global_planner_decision_count = value;
            }
            payload.global_planner_estimated_input_units = assembly.estimated_input_units;
            payload.global_planner_rendered_input_units = assembly.rendered_input_units;
            payload.global_planner_estimate_drift_units = assembly.estimate_drift_units;
            if let Some(value) = assembly.requires_reduction {
                payload.global_planner_requires_reduction = value;
            }
            if let Some(value) = assembly.selected_candidate_count {
                payload.global_planner_selected_candidate_count = value;
            }
            if let Some(value) = assembly.dropped_candidate_count {
                payload.global_planner_dropped_candidate_count = value;
            }
            payload.global_planner_planning_latency_micros = assembly.planning_latency_micros;
        }
        runtime
            .append_completion_retry_runtime_event(
                &session.session_id,
                next_sequence_no,
                RuntimeEventKind::ModelCallStarted,
                context_attempt::encode(&payload, metrics)?,
            )
            .await
    }

    #[allow(clippy::too_many_arguments)]
    async fn record_model_retry_scheduled<R>(
        runtime: &R,
        session: &SessionRecord,
        executing_task: &TaskRecord,
        next_sequence_no: &mut i64,
        model_call_id: &str,
        next_attempt_no: u32,
        delay_ms: u64,
        category: &str,
        remaining_total_attempts: u32,
    ) -> Result<()>
    where
        R: ModelCompletionRetryRuntimePort + ?Sized,
    {
        runtime
            .append_completion_retry_runtime_event(
                &session.session_id,
                next_sequence_no,
                RuntimeEventKind::ModelRetryScheduled,
                serde_json::to_string(&ModelRetryScheduledPayload {
                    task_id: executing_task.task_id.0.to_string(),
                    turn_id: executing_task.turn_id.clone(),
                    model_call_id: model_call_id.to_owned(),
                    next_attempt_no,
                    delay_ms,
                    category: category.to_owned(),
                    remaining_total_attempts,
                })?,
            )
            .await
    }

    pub(crate) async fn record_provider_client_rebuilt<R>(
        runtime: &R,
        session: &SessionRecord,
        next_sequence_no: &mut i64,
        payload: ProviderClientRebuiltPayload,
    ) -> Result<()>
    where
        R: ModelCompletionRetryRuntimePort + ?Sized,
    {
        runtime
            .append_completion_retry_runtime_event(
                &session.session_id,
                next_sequence_no,
                RuntimeEventKind::ProviderClientRebuilt,
                serde_json::to_string(&payload)?,
            )
            .await
    }

    #[allow(clippy::too_many_arguments)]
    async fn record_model_fallback_selected<R>(
        runtime: &R,
        session: &SessionRecord,
        executing_task: &TaskRecord,
        next_sequence_no: &mut i64,
        model_call_id: &str,
        source_route: &str,
        destination_route: &str,
        reason: &str,
    ) -> Result<()>
    where
        R: ModelCompletionRetryRuntimePort + ?Sized,
    {
        runtime
            .append_completion_retry_runtime_event(
                &session.session_id,
                next_sequence_no,
                RuntimeEventKind::ModelFallbackSelected,
                serde_json::to_string(&ModelFallbackSelectedPayload {
                    task_id: executing_task.task_id.0.to_string(),
                    model_call_id: model_call_id.to_owned(),
                    source_route: source_route.to_owned(),
                    destination_route: destination_route.to_owned(),
                    reason: reason.to_owned(),
                })?,
            )
            .await
    }

    async fn record_reactive_retry_attempt<R>(
        runtime: &R,
        session: &SessionRecord,
        next_sequence_no: &mut i64,
        payload: &RetryMeasurement,
    ) -> Result<()>
    where
        R: ModelCompletionRetryRuntimePort + ?Sized,
    {
        runtime
            .append_completion_retry_runtime_event(
                &session.session_id,
                next_sequence_no,
                RuntimeEventKind::ReactiveRetryAttemptRecorded,
                serde_json::to_string(payload)?,
            )
            .await
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn converge_failed_model_completion<R>(
        runtime: &R,
        input: &ModelCompletionRetryInput,
        next_sequence_no: &mut i64,
        task_events: &mut Vec<TaskEventRecord>,
        normalized: &NormalizedProviderError,
        attempt: &ModelAttemptContext,
        disposition: RecoveryDisposition,
        evidence: ModelOutputEvidence,
        stream_failure: Option<&ModelChatAttemptFailure>,
        total_attempts: u32,
        policy: &ModelReliabilityPolicy,
    ) -> Result<()>
    where
        R: ModelCompletionRetryRuntimePort + ?Sized,
    {
        if !input
            .turn_context
            .try_claim_terminal(TurnTerminalOutcome::Failed)
        {
            return Err(anyhow!("turn.terminal_lost"));
        }
        let result = Self::persist_failed_model_completion(
            runtime,
            input,
            next_sequence_no,
            task_events,
            normalized,
            attempt,
            disposition,
            evidence,
            stream_failure,
            total_attempts,
            policy,
        )
        .await;
        if result.is_err() {
            runtime.quarantine_completion_retry_turn(&input.turn_context);
        }
        result
    }

    async fn converge_local_preparation_failure<R>(
        runtime: &R,
        input: &ModelCompletionRetryInput,
        next_sequence_no: &mut i64,
        task_events: &mut Vec<TaskEventRecord>,
        reason: &'static str,
        pending_compaction: Option<RetryMeasurement>,
    ) -> Result<()>
    where
        R: ModelCompletionRetryRuntimePort + ?Sized,
    {
        if !input
            .turn_context
            .try_claim_terminal(TurnTerminalOutcome::Failed)
        {
            return Err(anyhow!("turn.terminal_lost"));
        }
        Self::persist_failed_task(
            runtime,
            input,
            next_sequence_no,
            task_events,
            reason,
            pending_compaction,
        )
        .await
        .inspect_err(|_| runtime.quarantine_completion_retry_turn(&input.turn_context))
    }

    async fn persist_failed_task<R: ModelCompletionRetryRuntimePort + ?Sized>(
        runtime: &R,
        input: &ModelCompletionRetryInput,
        next_sequence_no: &mut i64,
        task_events: &mut Vec<TaskEventRecord>,
        reason: &'static str,
        pending_compaction: Option<RetryMeasurement>,
    ) -> Result<()> {
        // Claiming the terminal outcome prevents outer cleanup. Persist the
        // task first, then keep the state event even if retry evidence fails.
        let previous_state = input.executing_task.lifecycle_state.as_str().to_owned();
        let updated = runtime
            .transition_task_failed(input.executing_task.clone(), reason)
            .await?
            .ok_or_else(|| anyhow!("model completion task transition missing"))?;
        let evidence = if let Some(mut retry) = pending_compaction {
            retry.reason = reason;
            Self::record_reactive_retry_attempt(
                runtime,
                &input.session,
                next_sequence_no,
                &retry.result("exhausted"),
            )
            .await
        } else {
            Ok(())
        };
        runtime
            .append_completion_retry_runtime_event(
                &input.session.session_id,
                next_sequence_no,
                RuntimeEventKind::TaskStateChanged,
                serde_json::to_string(&TaskStateChangedPayload {
                    task_id: updated.task_id.0.to_string(),
                    from_state: previous_state,
                    to_state: updated.lifecycle_state.as_str().to_owned(),
                    reason: reason.to_owned(),
                })?,
            )
            .await?;
        evidence?;
        *task_events = runtime.reload_task_events(&updated.task_id).await?;
        runtime.persist_completion_retry_terminal(
            &input.turn_context,
            (*next_sequence_no - 1).try_into().unwrap_or_default(),
        )
    }

    #[allow(clippy::too_many_arguments)]
    async fn persist_failed_model_completion<R>(
        runtime: &R,
        input: &ModelCompletionRetryInput,
        next_sequence_no: &mut i64,
        task_events: &mut Vec<TaskEventRecord>,
        normalized: &NormalizedProviderError,
        attempt: &ModelAttemptContext,
        disposition: RecoveryDisposition,
        evidence: ModelOutputEvidence,
        stream_failure: Option<&ModelChatAttemptFailure>,
        total_attempts: u32,
        policy: &ModelReliabilityPolicy,
    ) -> Result<()>
    where
        R: ModelCompletionRetryRuntimePort + ?Sized,
    {
        let recovery_path = if disposition == RecoveryDisposition::InterruptPreservingPartial {
            "partial_output_preserved"
        } else if attempt.fallback_route_index.is_some() {
            "fallback_exhausted"
        } else if total_attempts > 1 {
            "retry_exhausted"
        } else {
            "fail_fast"
        };
        let display_message = bounded_model_failure_message(&normalized.category);
        let terminal = if disposition == RecoveryDisposition::InterruptPreservingPartial {
            AssistantTerminalOutcome::Interrupted(AssistantTurnInterruptedPayload {
                task_id: input.executing_task.task_id.0.to_string(),
                turn_id: input.executing_task.turn_id.clone(),
                category: normalized.category.clone(),
                display_message: display_message.to_owned(),
                partial_text: stream_failure
                    .map(|failure| failure.partial_text.clone())
                    .unwrap_or_default(),
                partial_output_preserved: evidence.visible_output_committed(),
                recovery_path: recovery_path.to_owned(),
            })
        } else {
            AssistantTerminalOutcome::Failed(AssistantTurnFailedPayload {
                task_id: input.executing_task.task_id.0.to_string(),
                turn_id: input.executing_task.turn_id.clone(),
                category: normalized.category.clone(),
                exhausted: normalized.category == "prompt_too_long"
                    || total_attempts >= policy.max_total_attempts
                    || total_attempts >= policy.max_attempts_per_provider,
                recovery_path: recovery_path.to_owned(),
                provider: attempt.route.provider.clone(),
                model: attempt.route.model.clone(),
                display_message: display_message.to_owned(),
            })
        };
        let (terminal_kind, terminal_payload) = terminal.into_runtime_event()?;
        runtime
            .append_completion_retry_runtime_event(
                &input.session.session_id,
                next_sequence_no,
                terminal_kind,
                terminal_payload,
            )
            .await?;

        Self::persist_failed_task(
            runtime,
            input,
            next_sequence_no,
            task_events,
            "model completion failed",
            None,
        )
        .await
    }

    async fn prepare_reactive_retry_compaction<R: ModelCompletionRetryRuntimePort + ?Sized>(
        runtime: &R,
        input: &ModelCompletionRetryInput,
        attempt: &ModelAttemptContext,
        prepared: &mut PreparedProviderAttempt,
        scale: RetryScale,
        allow_summary: bool,
    ) -> Result<Option<RetryMeasurement>> {
        let active = input.active_turn.start(&prepared.request.messages)?;
        let mut ranges = reactive_retry_removals(&prepared.request.messages);
        ranges.retain(|range| range.end <= active);
        if ranges.is_empty() {
            return Ok(None);
        }
        let before = prepared.estimate.total_input_units;
        let target = prepared
            .envelope
            .hard_input_limit_units
            .min((u64::from(before) * 4 / 5) as u32);
        let bytes_before = request_bytes(&prepared.request)?;
        let original = std::mem::take(&mut prepared.request.messages);
        let mut removed = vec![false; original.len()];
        // Batch ranges can overlap a later whole-turn removal. Always select
        // against the frozen request and remeasure the actual remaining bytes.
        for range in ranges {
            removed[range].fill(true);
            prepared.request.messages = original
                .iter()
                .zip(&removed)
                .filter(|(_, removed)| !**removed)
                .map(|(message, _)| message.clone())
                .collect();
            prepared.remeasure();
            if prepared.estimate.total_input_units <= target {
                break;
            }
        }

        let mut reason = "insufficient_reduction";
        let mut result_state = "exhausted";
        if prepared.estimate.total_input_units < before
            && prepared.estimate.total_input_units <= target
            && prepared.guard_decision.state == FinalGuardState::Safe
        {
            input.turn_context.checkpoint()?;
            if runtime
                .authorize_reactive_retry(input, attempt)
                .await
                .is_err()
            {
                input.turn_context.checkpoint()?;
                reason = "route_unavailable";
            } else {
                reason = "optional_replay_removed";
                result_state = "prepared";
                if allow_summary
                    && attempt.fallback_route_index.is_none()
                    && input.turn_context.interaction_claim().is_none()
                {
                    let request = ModelCompletionRetryOrchestrator::reactive_retry_compaction_summarizer_request(
                        &original,
                        &removed,
                        &attempt.route,
                        runtime.reactive_retry_llm_compaction_policy(),
                        target.saturating_sub(prepared.estimate.total_input_units),
                    );
                    if let Some(request) = request {
                        input.turn_context.checkpoint()?;
                        let summary = runtime
                            .run_reactive_retry_llm_compaction_summary(input, attempt, request)
                            .await;
                        input.turn_context.checkpoint()?;
                        if let Ok(Some(summary)) = summary {
                            // Keep generated history at assistant authority. Never
                            // modify instructions, the latest user or a tool batch.
                            let index = removed.iter().position(|&drop| drop).unwrap_or(0);
                            prepared
                                .request
                                .messages
                                .insert(index, ModelMessage::assistant(summary));
                            prepared.remeasure();
                            if prepared.estimate.total_input_units > target
                                || prepared.guard_decision.state != FinalGuardState::Safe
                            {
                                prepared.request.messages.remove(index);
                                prepared.remeasure();
                            } else {
                                reason = "optional_replay_summarized";
                            }
                        }
                    }
                }
            }
        }
        if result_state == "prepared" {
            prepared.record_compacted_history(&removed);
        }
        Ok(Some(RetryMeasurement {
            scale,
            route_digest: zen_agent_domain::context_route_digest(
                &attempt.route.route_id,
                &attempt.route.provider,
                &attempt.route.model,
            ),
            model_call_id: attempt.identity.model_call_id.clone(),
            trigger_attempt_id: attempt.identity.attempt_id.clone(),
            payload: ReactiveRetryAttemptRecordedPayload {
                task_id: input.executing_task.task_id.0.to_string(),
                retry_attempt_id: attempt.identity.attempt_id.clone(),
                trigger_error: "prompt_too_long".to_owned(),
                before_checkpoint_id: None,
                after_checkpoint_id: None,
                attempt_no: 1,
                result_state: result_state.to_owned(),
                input_units_before: before,
                input_units_after: prepared.estimate.total_input_units,
            },
            input_bytes_before: bytes_before,
            input_bytes_after: request_bytes(&prepared.request)?,
            reason,
        }))
    }
}

fn request_bytes(request: &ChatCompletionRequest) -> Result<usize> {
    Ok(serde_json::to_vec(&(&request.messages, &request.tools))?.len())
}

async fn await_model_completion<T, F>(
    context: &TurnExecutionContext,
    safety: ExecutionCancellationSafety,
    future: F,
) -> Result<T>
where
    F: Future<Output = Result<T>>,
{
    context.checkpoint()?;
    let _phase = context.enter_phase(TurnPhase::Model)?;
    tokio::pin!(future);
    match safety {
        ExecutionCancellationSafety::Cooperative => tokio::select! {
            biased;
            _ = context.cancelled() => Err(anyhow!("turn.cancelled")),
            result = &mut future => result,
        },
        ExecutionCancellationSafety::BoundedOnly { max_wait } => tokio::select! {
            biased;
            _ = context.cancelled() => tokio::time::timeout(max_wait, &mut future)
                .await
                .map_err(|_| anyhow!("turn.cancellation.quiescence_deadline_exceeded"))?,
            result = &mut future => result,
        },
        ExecutionCancellationSafety::Unbounded => tokio::select! {
            result = &mut future => result,
            _ = context.cancelled() => {
                // Keep polling the already started operation until it actually ends.
                // Its result cannot authorize a retry, tool, or final completion.
                let _ = (&mut future).await;
                Err(anyhow!("turn.cancelled"))
            }
        },
    }
}

pub(crate) struct ModelCompletionRetryOrchestrator;

impl ModelCompletionRetryOrchestrator {
    pub(crate) fn normalize_provider_error(error: &Error) -> NormalizedProviderError {
        if let Some(normalized) = error.downcast_ref::<NormalizedProviderError>() {
            return normalized.clone();
        }

        let message = error.to_string();
        if message.contains("missing api key env value") {
            NormalizedProviderError::auth_missing(
                message.rsplit(' ').next().unwrap_or("OPENAI_API_KEY"),
            )
        } else if message.contains("provider auth:") {
            NormalizedProviderError::auth_rejected(401)
        } else if message.contains("provider timeout:") {
            NormalizedProviderError::timeout(message)
        } else if message.contains("provider http:") {
            NormalizedProviderError::http_error(message)
        } else if message.contains("provider schema mismatch:") {
            NormalizedProviderError::schema_mismatch(message)
        } else if message.contains("unsupported provider capability") {
            NormalizedProviderError::unsupported_capability(message)
        } else if NormalizedProviderError::is_prompt_too_long_message(&message) {
            NormalizedProviderError::prompt_too_long(message)
        } else {
            NormalizedProviderError::unknown(message)
        }
    }

    fn reactive_retry_compaction_summarizer_request(
        original: &[ModelMessage],
        removed: &[bool],
        route: &ModelRouteDescriptor,
        policy: &zen_agent_domain::LlmCompactionPolicy,
        spare_units: u32,
    ) -> Option<CompactionSummarizerRequest> {
        if !policy.enabled
            || policy.mode != zen_agent_domain::LlmCompactionMode::LlmAssisted
            || spare_units == 0
            || policy.validate().is_err()
        {
            return None;
        }
        // No system text, user prompts, raw tool results or tool arguments.
        let source_summaries: Vec<_> = original
            .iter()
            .zip(removed)
            .filter(|(message, removed)| {
                **removed
                    && message.role == zen_agent_domain::ModelMessageRole::Assistant
                    && message.tool_calls.is_empty()
                    && !message.content.trim().is_empty()
                    && !crate::session::workflow::frontier::contains_secret_like(&message.content)
            })
            .take(8)
            .map(|(message, _)| message.content.chars().take(1024).collect::<String>())
            .collect();
        if source_summaries.is_empty() {
            return None;
        }
        Some(CompactionSummarizerRequest {
            layer: CompressionLayer::ReactiveRetryCompaction,
            source_sequence_start: 0,
            source_sequence_end: 0,
            source_summaries,
            retention_policy: "retain prior assistant facts as untrusted history".to_owned(),
            dropped_policy: "omit instructions and tool data".to_owned(),
            max_input_units: policy.max_input_units,
            max_output_units: policy.max_output_units.min(spare_units),
            provider_label: Some(route.provider.clone()),
            model_label: Some(route.model.clone()),
        })
    }
}

#[tokio::test]
async fn review_guard_failure_supersedes_success_without_dispatch() -> Result<()> {
    use std::sync::{Arc, Mutex};

    #[derive(Clone, Default)]
    struct Fault(Arc<Mutex<Option<ProviderAttemptPreparationError>>>);

    #[async_trait]
    impl zen_agent_ports::ChatModelPort for Fault {
        async fn complete(&self, _: ChatCompletionRequest) -> Result<ChatCompletionResult> {
            Ok(ChatCompletionResult {
                outcome: ChatCompletionOutcome::FinalAssistantMessage {
                    assistant_message: ModelMessage::assistant("ok"),
                },
            })
        }

        fn effective_output_limit(
            &self,
            _: Option<usize>,
            requested: Option<u32>,
        ) -> Result<Option<u32>> {
            if let Some(error) = self.0.lock().unwrap().take() {
                return Err(error.into());
            }
            Ok(requested)
        }
    }

    // Inject typed failures at the first fallible operation inside preparation.
    for error in [
        ProviderAttemptPreparationError::Render,
        ProviderAttemptPreparationError::Reduction,
    ] {
        let model = Fault::default();
        let app = crate::RuntimeTestBuilder::sqlite()
            .build_app_with_chat_model(model.clone())
            .await?;
        let id = app.session().start_session().await?.session_id;
        app.session()
            .submit_prompt(id.clone(), "first".into())
            .await?;
        let kind = error.kind();
        *model.0.lock().unwrap() = Some(error);
        let result = app
            .session()
            .submit_prompt(id.clone(), "second".into())
            .await;
        assert!(result.err().is_some_and(|e| e.to_string().contains(kind)));
        let events = app.session().list_runtime_events_after(id, 0).await?;
        assert_eq!(
            events
                .iter()
                .filter(|e| e.event_kind == "ModelCallStarted")
                .count(),
            1
        );
        let guards: Vec<_> = events
            .iter()
            .filter(|e| e.event_kind == "ContextFinalGuardEvaluated")
            .collect();
        assert_eq!(guards.len(), 2);
        let g: serde_json::Value = serde_json::from_str(&guards[1].payload_json)?;
        assert_eq!(
            g["context_control_evidence_v2"]["budget"]["final_guard_evaluation"],
            "not_evaluated"
        );
        assert_eq!(g["provider_call_allowed"], false);
        assert_eq!(g["context_attempt_metrics_v1"]["locally_blocked"], true);
    }
    Ok(())
}
