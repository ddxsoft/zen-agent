use anyhow::{anyhow, Error, Result};
use async_trait::async_trait;
use std::future::Future;
use zen_agent_domain::{
    classify_recovery, deterministic_retry_delay_ms, AssistantTurnFailedPayload,
    AssistantTurnInterruptedPayload, ChatCompletionOutcome, ChatCompletionRequest,
    ChatCompletionResult, CompactionCheckpointId, CompactionCheckpointRecord, CompressionLayer,
    ContextEvidenceProjectionOutcome, ContextFinalGuardEvaluatedPayload, EffectiveToolNamePolicy,
    FinalGuardReason, FinalGuardState, ModelAttemptIdentity, ModelFallbackSelectedPayload,
    ModelMessage, ModelOutputEvidence, ModelReliabilityPolicy, ModelRetryScheduledPayload,
    NormalizedProviderError, ProviderClientRebuiltPayload, ReactiveRetryAttemptRecordedPayload,
    RecoveryDisposition, RuntimeEventKind, SessionId, SessionRecord, TaskEventRecord, TaskId,
    TaskRecord, TaskStateChangedPayload, ToolNameProjectionSnapshot, ToolSpec,
};
use zen_agent_ports::{
    ChatModelCapabilityMetadata, ExecutionCancellationSafety, ModelAttemptContext,
    ModelRouteDescriptor,
};

use super::provider_tool_names::decode_provider_tool_result;

use crate::app::services::model_assistant_completion::AssistantTerminalOutcome;
use crate::app::services::model_chat_request::ModelChatAttemptFailure;
use crate::session::{
    cancellation::{TurnExecutionContext, TurnPhase, TurnTerminalOutcome},
    context_evidence::project_for_provider_attempt,
    context_planning::{
        candidate::{refresh_seed_for_messages, ContextPlanningSeed},
        estimator::{CharFallbackContextUnitEstimator, ContextUnitEstimator},
        preparation::{
            prepare_provider_attempt, ProviderAttemptPreparationError,
            ProviderAttemptPreparationInput,
        },
        trace::ContextPlanningShadowTrace,
    },
    workflow::{
        compression::{
            prepare_reactive_retry_compaction, CompactionSummarizerRequest,
            PreparedReactiveRetryCompaction,
        },
        prompt_execution::PromptExecutionWorkflow,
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

pub(crate) struct ReactiveRetryLlmCompactionConfig {
    pub enabled: bool,
    pub max_input_units: u32,
    pub max_output_units: u32,
    pub provider_label: Option<String>,
    pub model_label: Option<String>,
}

pub(crate) struct ModelCompletionRetryInput {
    pub turn_context: TurnExecutionContext,
    pub session: SessionRecord,
    pub executing_task: TaskRecord,
    pub messages: Vec<ModelMessage>,
    pub metadata: ChatModelCapabilityMetadata,
    pub tools: Vec<ToolSpec>,
    pub context_planning_seed: ContextPlanningSeed,
    pub context_evidence_base: Option<zen_agent_domain::ContextControlEvidenceV2>,
}

#[derive(Debug, Clone)]
pub(crate) struct AcceptedModelAttempt {
    pub identity: ModelAttemptIdentity,
    pub completion: ChatCompletionResult,
    pub request_tools: Vec<ToolSpec>,
    pub tool_name_projection: ToolNameProjectionSnapshot,
}

struct AttemptPreparedRequest {
    request: ChatCompletionRequest,
    request_tools: Vec<ToolSpec>,
    tool_name_projection: ToolNameProjectionSnapshot,
    shadow_trace: ContextPlanningShadowTrace,
    estimate: u32,
    raw_estimate: u32,
    calibration_effective_estimate: u32,
    calibration: ResolvedAttemptCalibration,
    guard_state: FinalGuardState,
    guard_reason: FinalGuardReason,
    hard_input_limit_units: u32,
    remaining_reducible_stage_count: u32,
    degraded_stage_count: u32,
    context_evidence_projection: ContextEvidenceProjectionOutcome,
}

fn accepts_result(active: &ModelAttemptIdentity, returned: &ModelAttemptIdentity) -> bool {
    active.turn_id == returned.turn_id
        && active.model_call_id == returned.model_call_id
        && active.attempt_id == returned.attempt_id
        && active.provider_generation == returned.provider_generation
}

#[async_trait]
pub(crate) trait ModelCompletionRetryRuntimePort: Sync {
    async fn prepare_research_model_step(
        &self,
        _session: &SessionRecord,
        _task: &TaskRecord,
        _turn: &TurnExecutionContext,
        _tools: &mut Vec<ToolSpec>,
    ) -> Result<()> {
        Ok(())
    }

    fn model_cancellation_safety(&self) -> ExecutionCancellationSafety;

    fn model_tool_name_policy(&self) -> EffectiveToolNamePolicy;

    fn model_reliability_policy(&self) -> ModelReliabilityPolicy;

    fn model_primary_route(&self) -> ModelRouteDescriptor;

    fn delegated_route_fingerprint(&self, fallback: Option<usize>) -> Result<Option<String>>;

    fn model_fallback_routes(&self) -> Vec<ModelRouteDescriptor>;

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
        metadata: &ChatModelCapabilityMetadata,
        request: ChatCompletionRequest,
        tool_name_projection: &ToolNameProjectionSnapshot,
        attempt: &ModelAttemptContext,
    ) -> Result<ChatCompletionResult>;

    async fn sleep_model_retry(
        &self,
        turn_context: &TurnExecutionContext,
        delay: std::time::Duration,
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

    async fn latest_reactive_retry_checkpoint(
        &self,
        session: &SessionRecord,
    ) -> Option<CompactionCheckpointRecord>;

    fn reactive_retry_llm_compaction_config(&self) -> ReactiveRetryLlmCompactionConfig;

    async fn run_reactive_retry_llm_compaction_summary(
        &self,
        session: &SessionRecord,
        checkpoint_id: Option<CompactionCheckpointId>,
        deterministic_summary: String,
        summarizer_request: CompactionSummarizerRequest,
        stub_summarizer_output: String,
    ) -> Result<String>;

    async fn store_reactive_retry_checkpoint(
        &self,
        prepared_retry: &PreparedReactiveRetryCompaction,
    );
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
        runtime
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
        let mut pending_compaction: Option<PreparedReactiveRetryCompaction> = None;

        loop {
            input.turn_context.checkpoint()?;
            let mut attempt = state.next_attempt(&input, &route);
            let resolved_calibration = runtime
                .resolve_attempt_calibration(
                    &input.session.workspace_id,
                    &route,
                    CharFallbackContextUnitEstimator.revision(),
                )
                .await;
            let prepared = match prepare_provider_attempt(
                ProviderAttemptPreparationInput {
                    seed: &input.context_planning_seed,
                    legacy_messages: &input.messages,
                    canonical_tools: &input.tools,
                    route: &route,
                    tool_name_policy: runtime.model_tool_name_policy(),
                    mode: input.context_planning_seed.mode,
                    pipeline_enabled: input.context_planning_seed.pipeline_enabled,
                    calibration: resolved_calibration.attempt,
                },
                &crate::session::reduction::AppliedSubmitPromptReduction,
            )
            .await
            {
                Ok(prepared) => {
                    let context_evidence_projection = project_for_provider_attempt(
                        input.context_evidence_base.as_ref(),
                        &route,
                        &prepared,
                        &resolved_calibration,
                    );
                    AttemptPreparedRequest {
                        request: prepared.request,
                        request_tools: prepared.canonical_tools,
                        tool_name_projection: prepared.tool_name_projection,
                        shadow_trace: prepared.shadow_trace,
                        estimate: prepared.estimate.total_input_units,
                        raw_estimate: prepared.raw_estimate.total_input_units,
                        calibration_effective_estimate: prepared
                            .calibration_effective_estimate
                            .total_input_units,
                        calibration: resolved_calibration,
                        guard_state: prepared.guard_decision.state,
                        guard_reason: prepared.guard_decision.reason,
                        hard_input_limit_units: prepared.guard_decision.hard_input_limit_units,
                        remaining_reducible_stage_count: prepared
                            .guard_decision
                            .remaining_reducible_stage_count,
                        degraded_stage_count: prepared.guard_decision.degraded_stage_count,
                        context_evidence_projection,
                    }
                }
                Err(error) => {
                    let preparation_error = error.downcast_ref::<ProviderAttemptPreparationError>();
                    let reason = preparation_error
                        .map(ProviderAttemptPreparationError::kind)
                        .unwrap_or("preparation_failed");
                    let blocked_guard = match preparation_error {
                        Some(ProviderAttemptPreparationError::FinalGuard { state, reason }) => {
                            Some((*state, *reason))
                        }
                        Some(ProviderAttemptPreparationError::Envelope) => Some((
                            FinalGuardState::ContextExhausted.canonical_name(),
                            FinalGuardReason::EnvelopeInvalid.canonical_name(),
                        )),
                        _ => None,
                    };
                    if let Some((guard_state, guard_reason)) = blocked_guard {
                        runtime
                            .append_completion_retry_runtime_event(
                                &input.session.session_id,
                                next_sequence_no,
                                RuntimeEventKind::ContextFinalGuardEvaluated,
                                serde_json::to_string(&ContextFinalGuardEvaluatedPayload {
                                    task_id: input.executing_task.task_id.0.to_string(),
                                    model_call_id: attempt.identity.model_call_id.clone(),
                                    attempt_id: attempt.identity.attempt_id.clone(),
                                    provider: route.provider.clone(),
                                    model: route.model.clone(),
                                    state: guard_state.to_owned(),
                                    reason: guard_reason.to_owned(),
                                    estimated_input_units: 0,
                                    hard_input_limit_units: 0,
                                    remaining_reducible_stage_count: 0,
                                    degraded_stage_count: 0,
                                    provider_call_allowed: false,
                                    context_control_evidence_v2: None,
                                    context_evidence_projection_degraded_reason: None,
                                })?,
                            )
                            .await?;
                    }
                    Self::converge_local_preparation_failure(
                        runtime,
                        &input,
                        next_sequence_no,
                        task_events,
                        reason,
                    )
                    .await?;
                    return Err(anyhow!(reason));
                }
            };
            let shadow_trace = prepared.shadow_trace;
            Self::record_attempt_model_call_started(
                runtime,
                &input.session,
                &input.executing_task,
                next_sequence_no,
                &input.metadata,
                &attempt,
                &shadow_trace,
                &input.context_planning_seed,
                &prepared.calibration.decision,
                prepared.raw_estimate,
                prepared.calibration_effective_estimate,
                &prepared.context_evidence_projection,
            )
            .await?;
            let request_tools = prepared.request_tools;
            let tool_name_projection = prepared.tool_name_projection;
            let provider_request = prepared.request;
            let guard_state = prepared.guard_state;
            let guard_reason = prepared.guard_reason;
            let hard_input_limit_units = prepared.hard_input_limit_units;
            let remaining_reducible_stage_count = prepared.remaining_reducible_stage_count;
            let degraded_stage_count = prepared.degraded_stage_count;
            let provider_call_allowed = guard_state == FinalGuardState::Safe;
            runtime
                .append_completion_retry_runtime_event(
                    &input.session.session_id,
                    next_sequence_no,
                    RuntimeEventKind::ContextFinalGuardEvaluated,
                    serde_json::to_string(&ContextFinalGuardEvaluatedPayload {
                        task_id: input.executing_task.task_id.0.to_string(),
                        model_call_id: attempt.identity.model_call_id.clone(),
                        attempt_id: attempt.identity.attempt_id.clone(),
                        provider: route.provider.clone(),
                        model: route.model.clone(),
                        state: guard_state.canonical_name().to_owned(),
                        reason: guard_reason.canonical_name().to_owned(),
                        estimated_input_units: prepared.estimate,
                        hard_input_limit_units,
                        remaining_reducible_stage_count,
                        degraded_stage_count,
                        provider_call_allowed,
                        context_control_evidence_v2: prepared
                            .context_evidence_projection
                            .evidence
                            .clone(),
                        context_evidence_projection_degraded_reason: prepared
                            .context_evidence_projection
                            .degraded_reason,
                    })?,
                )
                .await?;
            if !provider_call_allowed {
                let reason = guard_reason.canonical_name();
                let normalized = NormalizedProviderError::prompt_too_long(reason);
                Self::converge_failed_model_completion(
                    runtime,
                    &input,
                    next_sequence_no,
                    task_events,
                    &normalized,
                    &attempt,
                    RecoveryDisposition::Fail,
                    ModelOutputEvidence::empty(),
                    None,
                    state.total_attempts,
                    &policy,
                )
                .await?;
                return Err(anyhow!(reason));
            }
            let result =
                await_model_completion(&input.turn_context, runtime.model_cancellation_safety(), async {
                    debug_assert_eq!(guard_state, FinalGuardState::Safe);
                    // Any advertised tool can require approval. Capture the target of
                    // the attempt itself, including retries on a fallback provider.
                    if let Some(bound) = &approved_route {
                        anyhow::ensure!(
                            attempt.fallback_route_index == bound.fallback_index
                                && runtime.delegated_route_fingerprint(bound.fallback_index)?
                                    == bound.fingerprint,
                            "approval.model_route_unavailable"
                        );
                        // Carry the original binding through quota and authorization
                        // awaits to the provider's final endpoint comparison.
                        attempt.approved_route_fingerprint = bound.fingerprint.clone();
                    } else if !request_tools.is_empty() {
                        attempt.approved_route_fingerprint =
                            runtime.delegated_route_fingerprint(attempt.fallback_route_index)?;
                    }
                    runtime.execute_model_completion_request(
                        &input.session,
                        &input.executing_task,
                        next_sequence_no,
                        &input.metadata,
                        // M4 provider invariant: only a Safe prepared request crosses the boundary.
                        provider_request,
                        &tool_name_projection,
                        &attempt,
                    ).await
                })
                .await;

            match result {
                Ok(completion) => {
                    input.turn_context.checkpoint()?;
                    let accepted = AcceptedModelAttempt {
                        identity: attempt.identity.clone(),
                        completion: decode_provider_tool_result(completion, &tool_name_projection),
                        request_tools,
                        tool_name_projection,
                    };
                    if !accepts_result(&attempt.identity, &accepted.identity) {
                        continue;
                    }
                    if let Some(prepared) = pending_compaction.take() {
                        Self::record_reactive_retry_attempt(
                            runtime,
                            &input.session,
                            next_sequence_no,
                            prepared.result_payload("succeeded"),
                        )
                        .await?;
                    }
                    input.turn_context.record_interaction_model_route(
                        &route, attempt.approved_route_fingerprint.as_deref(),
                    );
                    return Ok(accepted);
                }
                Err(error) => {
                    input.turn_context.checkpoint()?;
                    if let Some(prepared) = pending_compaction.take() {
                        Self::record_reactive_retry_attempt(
                            runtime,
                            &input.session,
                            next_sequence_no,
                            prepared.result_payload("failed"),
                        )
                        .await?;
                    }
                    let normalized =
                        ModelCompletionRetryOrchestrator::normalize_provider_error(&error);
                    let evidence = error
                        .downcast_ref::<ModelChatAttemptFailure>()
                        .map(|failure| failure.evidence)
                        .unwrap_or_else(ModelOutputEvidence::empty);
                    let disposition = classify_recovery(
                        &policy,
                        &normalized,
                        evidence,
                        state.route_attempts,
                        state.total_attempts,
                    );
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
                            let completed_tool_calls = error
                                .downcast_ref::<ModelChatAttemptFailure>()
                                .map(|failure| failure.completed_tool_calls.clone())
                                .unwrap_or_default();
                            let accepted = AcceptedModelAttempt {
                                identity: attempt.identity.clone(),
                                completion: ChatCompletionResult {
                                    outcome: ChatCompletionOutcome::ToolCalls {
                                        tool_calls: completed_tool_calls,
                                    },
                                },
                                request_tools,
                                tool_name_projection,
                            };
                            if accepts_result(&attempt.identity, &accepted.identity) {
                                input.turn_context.record_interaction_model_route(
                                    &route, attempt.approved_route_fingerprint.as_deref(),
                                );
                                return Ok(accepted);
                            }
                            continue;
                        }
                        RecoveryDisposition::CompactThenRetry if !state.prompt_compaction_used => {
                            let latest_checkpoint = runtime
                                .latest_reactive_retry_checkpoint(&input.session)
                                .await;
                            let mut prepared = Self::prepare_reactive_retry_compaction(
                                &input.session,
                                &input.executing_task,
                                &normalized,
                                latest_checkpoint.as_ref(),
                                &input.messages,
                            )?;
                            Self::apply_reactive_retry_compaction(
                                runtime,
                                &input.session,
                                &mut prepared,
                            )
                            .await?;
                            runtime.store_reactive_retry_checkpoint(&prepared).await;
                            Self::record_reactive_retry_attempt(
                                runtime,
                                &input.session,
                                next_sequence_no,
                                prepared.prepared_payload.clone(),
                            )
                            .await?;
                            input.messages = prepared.retry_messages.clone();
                            input.context_planning_seed = refresh_seed_for_messages(
                                &input.context_planning_seed,
                                &input.messages,
                                &CharFallbackContextUnitEstimator,
                            );
                            state.prompt_compaction_used = true;
                            pending_compaction = Some(prepared);
                            continue;
                        }
                        RecoveryDisposition::RetrySameProvider
                        | RecoveryDisposition::RebuildThenRetry => {
                            if disposition == RecoveryDisposition::RebuildThenRetry {
                                let old_generation = state.provider_generation;
                                state.provider_generation += 1;
                                Self::record_provider_client_rebuilt(
                                    runtime,
                                    &input.session,
                                    &input.executing_task,
                                    next_sequence_no,
                                    &state.model_call_id,
                                    old_generation,
                                    state.provider_generation,
                                    &normalized.category,
                                )
                                .await?;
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
                serde_json::to_string(&payload)?,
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
        shadow_trace: &ContextPlanningShadowTrace,
        planning_seed: &ContextPlanningSeed,
        calibration: &CalibrationRuntimeDecision,
        raw_estimated_input_units: u32,
        effective_estimated_input_units: u32,
        context_evidence_projection: &ContextEvidenceProjectionOutcome,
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
        payload.global_planner_shadow_state = shadow_trace.state.canonical_name().to_owned();
        payload.global_planner_shadow_reason = shadow_trace.reason.clone();
        payload.global_planner_candidate_count = shadow_trace.selected_candidate_count;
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
        payload.context_request_source = planning_seed.mode.canonical_name().to_owned();
        payload.context_policy_source = planning_seed.policy_source.canonical_name().to_owned();
        payload.context_policy_normalization_reason = planning_seed
            .normalization_reason
            .map(|reason| reason.canonical_name().to_owned());
        payload.global_planner_selected_candidate_count = shadow_trace.selected_candidate_count;
        payload.global_planner_dropped_candidate_count = shadow_trace
            .decision_count
            .saturating_sub(shadow_trace.selected_candidate_count);
        payload.global_planner_planning_latency_micros = shadow_trace.planning_latency_micros;
        payload.calibration_configured_mode = Some(
            runtime
                .calibration_rollout_mode()
                .canonical_name()
                .to_owned(),
        );
        payload.calibration_production_path = Some(
            match calibration.effective_production {
                zen_agent_domain::CalibrationProductionPath::Cold => "cold",
                zen_agent_domain::CalibrationProductionPath::Calibrated => "calibrated",
            }
            .to_owned(),
        );
        payload.calibration_reason = Some(calibration.reason.canonical_name().to_owned());
        payload.calibration_canary_bucket = calibration.canary_bucket;
        payload.calibration_raw_estimated_input_units = Some(raw_estimated_input_units);
        payload.calibration_effective_estimated_input_units = Some(effective_estimated_input_units);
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
                serde_json::to_string(&payload)?,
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

    #[allow(clippy::too_many_arguments)]
    async fn record_provider_client_rebuilt<R>(
        runtime: &R,
        session: &SessionRecord,
        executing_task: &TaskRecord,
        next_sequence_no: &mut i64,
        model_call_id: &str,
        old_generation: u32,
        new_generation: u32,
        reason: &str,
    ) -> Result<()>
    where
        R: ModelCompletionRetryRuntimePort + ?Sized,
    {
        runtime
            .append_completion_retry_runtime_event(
                &session.session_id,
                next_sequence_no,
                RuntimeEventKind::ProviderClientRebuilt,
                serde_json::to_string(&ProviderClientRebuiltPayload {
                    task_id: executing_task.task_id.0.to_string(),
                    model_call_id: model_call_id.to_owned(),
                    old_generation,
                    new_generation,
                    reason: reason.to_owned(),
                })?,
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

    pub(crate) async fn record_reactive_retry_attempt<R>(
        runtime: &R,
        session: &SessionRecord,
        next_sequence_no: &mut i64,
        payload: ReactiveRetryAttemptRecordedPayload,
    ) -> Result<()>
    where
        R: ModelCompletionRetryRuntimePort + ?Sized,
    {
        runtime
            .append_completion_retry_runtime_event(
                &session.session_id,
                next_sequence_no,
                RuntimeEventKind::ReactiveRetryAttemptRecorded,
                serde_json::to_string(&payload)?,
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
        reason: &str,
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
        let previous_state = input.executing_task.lifecycle_state.as_str().to_owned();
        let updated = runtime
            .transition_task_failed(input.executing_task.clone(), reason)
            .await?
            .ok_or_else(|| anyhow!("model completion task transition missing"))?;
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
                exhausted: total_attempts >= policy.max_total_attempts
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

        let previous_state = input.executing_task.lifecycle_state.as_str().to_owned();
        let updated = runtime
            .transition_task_failed(input.executing_task.clone(), "model completion failed")
            .await?
            .ok_or_else(|| anyhow!("model completion task transition missing"))?;
        runtime
            .append_completion_retry_runtime_event(
                &input.session.session_id,
                next_sequence_no,
                RuntimeEventKind::TaskStateChanged,
                serde_json::to_string(&TaskStateChangedPayload {
                    task_id: updated.task_id.0.to_string(),
                    from_state: previous_state,
                    to_state: updated.lifecycle_state.as_str().to_owned(),
                    reason: "model completion failed".to_owned(),
                })?,
            )
            .await?;
        *task_events = runtime.reload_task_events(&updated.task_id).await?;
        runtime.persist_completion_retry_terminal(
            &input.turn_context,
            (*next_sequence_no - 1).try_into().unwrap_or_default(),
        )
    }

    fn prepare_reactive_retry_compaction(
        session: &SessionRecord,
        executing_task: &TaskRecord,
        normalized: &NormalizedProviderError,
        latest_checkpoint: Option<&CompactionCheckpointRecord>,
        messages: &[ModelMessage],
    ) -> Result<PreparedReactiveRetryCompaction> {
        prepare_reactive_retry_compaction(
            session.session_id.clone(),
            &executing_task.task_id.0.to_string(),
            &normalized.message,
            latest_checkpoint,
            messages,
        )
    }

    pub(crate) async fn apply_reactive_retry_compaction<R>(
        runtime: &R,
        session: &SessionRecord,
        prepared_retry: &mut PreparedReactiveRetryCompaction,
    ) -> Result<()>
    where
        R: ModelCompletionRetryRuntimePort + ?Sized,
    {
        let config = runtime.reactive_retry_llm_compaction_config();
        if !config.enabled {
            return Ok(());
        }
        let deterministic_summary =
            ModelCompletionRetryOrchestrator::reactive_retry_deterministic_summary(prepared_retry);
        let source_sequence_start = prepared_retry.checkpoint.evidence.source_sequence_start;
        let source_sequence_end = prepared_retry.checkpoint.evidence.source_sequence_end;
        let summarizer_request =
            ModelCompletionRetryOrchestrator::reactive_retry_compaction_summarizer_request(
                source_sequence_start,
                source_sequence_end,
                &deterministic_summary,
                &config,
            );
        let stub_summarizer_output =
            ModelCompletionRetryOrchestrator::reactive_retry_stub_summarizer_output(
                source_sequence_start,
                source_sequence_end,
            );
        let summary_text = runtime
            .run_reactive_retry_llm_compaction_summary(
                session,
                Some(prepared_retry.checkpoint.evidence.checkpoint_id.clone()),
                deterministic_summary.clone(),
                summarizer_request,
                stub_summarizer_output,
            )
            .await?;
        prepared_retry.replace_summary_text(&deterministic_summary, &summary_text);
        Ok(())
    }
}

async fn await_model_completion<F>(
    context: &TurnExecutionContext,
    safety: ExecutionCancellationSafety,
    future: F,
) -> Result<ChatCompletionResult>
where
    F: Future<Output = Result<ChatCompletionResult>>,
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

    pub(crate) fn reactive_retry_deterministic_summary(
        prepared_retry: &PreparedReactiveRetryCompaction,
    ) -> String {
        prepared_retry
            .retry_messages
            .first()
            .and_then(|message| {
                message
                    .content
                    .split("REACTIVE RETRY COMPACTION")
                    .nth(1)
                    .map(|suffix| format!("REACTIVE RETRY COMPACTION{suffix}"))
            })
            .unwrap_or_else(|| "REACTIVE RETRY COMPACTION".to_owned())
    }

    pub(crate) fn reactive_retry_compaction_summarizer_request(
        source_sequence_start: i64,
        source_sequence_end: i64,
        deterministic_summary: &str,
        config: &ReactiveRetryLlmCompactionConfig,
    ) -> CompactionSummarizerRequest {
        CompactionSummarizerRequest {
            layer: CompressionLayer::ReactiveRetryCompaction,
            source_sequence_start,
            source_sequence_end,
            source_summaries: vec![deterministic_summary.to_owned()],
            retention_policy: "retain_checkpoint_context_for_single_retry".to_owned(),
            dropped_policy: "drop_redundant_prompt_context_for_retry".to_owned(),
            max_input_units: config.max_input_units,
            max_output_units: config.max_output_units,
            provider_label: config.provider_label.clone(),
            model_label: config.model_label.clone(),
        }
    }

    pub(crate) fn reactive_retry_stub_summarizer_output(
        source_sequence_start: i64,
        source_sequence_end: i64,
    ) -> String {
        format!(
            "LLM COMPACTION CHECKPOINT\n- layer=reactive_retry_compaction\n- source_range={}..{}\n- source=stub",
            source_sequence_start, source_sequence_end
        )
    }
}
