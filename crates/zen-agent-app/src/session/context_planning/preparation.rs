use std::{error::Error as StdError, fmt, time::Instant};

use anyhow::Result;
use async_trait::async_trait;
use zen_agent_domain::{
    ChatCompletionRequest, ContextBudgetEnvelope, ContextPlanningError,
    ContextPlanningPolicyNormalizationReason, ContextPlanningRuntimeMode, ContextPolicySource,
    EffectiveToolNamePolicy, FinalGuardState, GlobalBudgetPlanInput, ModelMessage,
    PromptAssemblyPlan, ToolNameProjectionSnapshot, ToolSpec,
};
use zen_agent_ports::ModelRouteDescriptor;

use super::{
    candidate::{
        active_tool_schema_names, candidate_from_system_note, candidates_from_tools,
        refresh_seed_for_messages, ContextPlanningSeed,
    },
    envelope::resolve_provider_request_envelope,
    estimator::{
        calibrate_optional_candidate_units, CalibratedContextUnitEstimator,
        CharFallbackContextUnitEstimator, ContextUnitEstimate, ContextUnitEstimator,
    },
    planner::plan_context,
    renderer::{remeasure_context_plan, render_context_plan},
    trace::ContextPlanningShadowTrace,
};
use crate::{
    app::services::provider_tool_names::prepare_provider_tool_request,
    session::reduction::{evaluate_final_hard_limit, guard::FinalGuardDecision, FinalGuardInput},
    AttemptCalibration,
};

pub(crate) const TOOL_USE_EXACT_NAME_NOTE: &str =
    "Tool function names must match the provided tools list exactly. \
Do not call toolset or namespace prefixes as tool names (example: do not call `native`; \
call a full name such as `native_fs_list__<digest>` if listed). Do not invent names. \
The runtime will not auto-rename tool calls.";

pub(crate) struct ProviderAttemptPreparationInput<'a> {
    pub seed: &'a ContextPlanningSeed,
    pub legacy_messages: &'a [ModelMessage],
    pub canonical_tools: &'a [ToolSpec],
    pub route: &'a ModelRouteDescriptor,
    pub tool_name_policy: EffectiveToolNamePolicy,
    pub mode: ContextPlanningRuntimeMode,
    pub pipeline_enabled: bool,
    pub calibration: AttemptCalibration,
}

#[async_trait]
pub(crate) trait ProviderAttemptReductionPort: Sync {
    async fn reduce_planned_attempt(
        &self,
        plan: &PromptAssemblyPlan,
        request: ChatCompletionRequest,
        envelope: &ContextBudgetEnvelope,
    ) -> Result<ProviderAttemptReductionResult>;
}

pub(crate) struct ProviderAttemptReductionResult {
    pub request: ChatCompletionRequest,
    pub remaining_reducible_stage_count: u32,
    pub degraded_stage_count: u32,
}

pub(crate) struct PreparedProviderAttempt {
    pub request: ChatCompletionRequest,
    pub canonical_tools: Vec<ToolSpec>,
    pub tool_name_projection: ToolNameProjectionSnapshot,
    pub request_source: ContextPlanningRuntimeMode,
    pub policy_source: ContextPolicySource,
    pub normalization_reason: Option<ContextPlanningPolicyNormalizationReason>,
    pub shadow_trace: ContextPlanningShadowTrace,
    pub estimate: ContextUnitEstimate,
    pub raw_estimate: ContextUnitEstimate,
    pub calibration_effective_estimate: ContextUnitEstimate,
    pub envelope: ContextBudgetEnvelope,
    pub guard_decision: FinalGuardDecision,
}

#[derive(Debug)]
pub(crate) enum ProviderAttemptPreparationError {
    Projection,
    Envelope,
    Planning(ContextPlanningError),
    Render,
    Reduction,
    FinalGuard {
        state: &'static str,
        reason: &'static str,
    },
}

impl ProviderAttemptPreparationError {
    pub(crate) fn kind(&self) -> &'static str {
        match self {
            Self::Projection => "projection_failed",
            Self::Envelope => "envelope_invalid",
            Self::Planning(ContextPlanningError::CriticalInputExceedsBudget { .. }) => {
                "critical_input_exceeds_budget"
            }
            Self::Planning(_) => "planning_failed",
            Self::Render => "render_failed",
            Self::Reduction => "reduction_failed",
            Self::FinalGuard { .. } => "final_guard_blocked",
        }
    }
}

impl fmt::Display for ProviderAttemptPreparationError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::FinalGuard { state, reason } => {
                write!(formatter, "{}:{state}:{reason}", self.kind())
            }
            Self::Planning(ContextPlanningError::CriticalInputExceedsBudget {
                required_units,
                candidate_capacity_units,
            }) => write!(
                formatter,
                "{}:required_units={required_units}:candidate_capacity_units={candidate_capacity_units}",
                self.kind()
            ),
            _ => formatter.write_str(self.kind()),
        }
    }
}

impl StdError for ProviderAttemptPreparationError {}

pub(crate) fn build_legacy_model_request(
    messages: &[ModelMessage],
    tools: &[ToolSpec],
) -> ChatCompletionRequest {
    let mut request_messages = messages.to_vec();
    if !tools.is_empty()
        && !request_messages
            .iter()
            .any(|message| message.content.contains(TOOL_USE_EXACT_NAME_NOTE))
    {
        request_messages.insert(0, ModelMessage::system(TOOL_USE_EXACT_NAME_NOTE));
    }
    ChatCompletionRequest {
        messages: request_messages,
        tools: tools.to_vec(),
    }
}

fn provider_seed(
    seed: &ContextPlanningSeed,
    legacy_messages: &[ModelMessage],
    provider_request: &ChatCompletionRequest,
    estimator: &dyn ContextUnitEstimator,
) -> std::result::Result<ContextPlanningSeed, ProviderAttemptPreparationError> {
    let note_was_inserted = provider_request.messages.len()
        == legacy_messages.len().saturating_add(1)
        && provider_request
            .messages
            .first()
            .is_some_and(|message| message.content == TOOL_USE_EXACT_NAME_NOTE);
    let mut provider_visible_tail = provider_request.messages.clone();
    if note_was_inserted {
        provider_visible_tail.remove(0);
    }
    let mut refreshed = refresh_seed_for_messages(seed, &provider_visible_tail, estimator);
    if note_was_inserted {
        refreshed.candidates.push(candidate_from_system_note(
            TOOL_USE_EXACT_NAME_NOTE,
            estimator,
        ));
    }
    refreshed.candidates.extend(
        candidates_from_tools(
            &provider_request.tools,
            estimator,
            &active_tool_schema_names(&provider_visible_tail),
        )
        .map_err(|_| ProviderAttemptPreparationError::Projection)?,
    );
    Ok(refreshed)
}

pub(crate) fn compute_context_planning_shadow(
    seed: &ContextPlanningSeed,
    legacy_messages: &[ModelMessage],
    route: &ModelRouteDescriptor,
    legacy_request: &ChatCompletionRequest,
) -> ContextPlanningShadowTrace {
    let estimator = CharFallbackContextUnitEstimator;
    let legacy_estimate = estimator.estimate_request(legacy_request, 128);
    let seed = match provider_seed(seed, legacy_messages, legacy_request, &estimator) {
        Ok(seed) => seed,
        Err(_) => {
            return ContextPlanningShadowTrace::render_failed(legacy_estimate.total_input_units)
        }
    };
    let envelope = match resolve_provider_request_envelope(&seed, route, legacy_request, &estimator)
    {
        Ok(envelope) => envelope,
        Err(error) => {
            return ContextPlanningShadowTrace::envelope_invalid(
                legacy_estimate.total_input_units,
                &error,
            )
        }
    };
    let all_candidate_ids = seed
        .candidates
        .iter()
        .map(|candidate| candidate.id.clone())
        .collect::<Vec<_>>();
    let planning_started = Instant::now();
    let plan = match plan_context(GlobalBudgetPlanInput {
        envelope: envelope.clone(),
        candidates: seed.candidates,
    }) {
        Ok(plan) => plan,
        Err(error) => {
            return ContextPlanningShadowTrace::planner_rejected(
                legacy_estimate.total_input_units,
                &error,
            )
        }
    };
    let request = match render_context_plan(&plan, &seed.tail_messages, &legacy_request.tools) {
        Ok(request) => request,
        Err(_) => {
            return ContextPlanningShadowTrace::render_failed(legacy_estimate.total_input_units)
        }
    };
    let remeasurement = remeasure_context_plan(&plan, &request, &envelope, &estimator);
    let mut trace = ContextPlanningShadowTrace::planned(
        plan,
        remeasurement,
        &request,
        legacy_request,
        legacy_estimate.total_input_units,
        &all_candidate_ids,
        &envelope,
    );
    trace.planning_latency_micros = Some(
        u64::try_from(planning_started.elapsed().as_micros())
            .unwrap_or(u64::MAX)
            .max(1),
    );
    trace
}

pub(crate) async fn prepare_provider_attempt(
    input: ProviderAttemptPreparationInput<'_>,
    reduction: &dyn ProviderAttemptReductionPort,
) -> Result<PreparedProviderAttempt> {
    let raw_estimator = CharFallbackContextUnitEstimator;
    let effective_ratio_millis = match input.calibration {
        AttemptCalibration::Cold { .. } => None,
        AttemptCalibration::Shadow {
            effective_ratio_millis,
        }
        | AttemptCalibration::Production {
            effective_ratio_millis,
        } => Some(effective_ratio_millis),
    };
    let calibrated_estimator = effective_ratio_millis
        .map(|ratio| CalibratedContextUnitEstimator::new(raw_estimator, ratio));
    let production_calibration = matches!(input.calibration, AttemptCalibration::Production { .. });
    let estimator: &dyn ContextUnitEstimator = if production_calibration {
        calibrated_estimator
            .as_ref()
            .expect("production calibration has a ratio")
    } else {
        &raw_estimator
    };
    let unprojected = build_legacy_model_request(input.legacy_messages, input.canonical_tools);
    let projected = prepare_provider_tool_request(unprojected, input.tool_name_policy)
        .map_err(|_| ProviderAttemptPreparationError::Projection)?;
    let legacy_request = projected.request;
    let legacy_estimate = raw_estimator.estimate_request(&legacy_request, 128);
    let seed = provider_seed(
        input.seed,
        input.legacy_messages,
        &legacy_request,
        &raw_estimator,
    )?;
    let envelope =
        resolve_provider_request_envelope(&seed, input.route, &legacy_request, &raw_estimator)
            .map_err(|_| ProviderAttemptPreparationError::Envelope)?;

    let mut planning_candidates = seed.candidates.clone();
    if production_calibration {
        let ratio = effective_ratio_millis.expect("production calibration ratio");
        for candidate in &mut planning_candidates {
            candidate.estimated_units = calibrate_optional_candidate_units(
                candidate.estimated_units,
                candidate.required,
                ratio,
            );
        }
    }

    let all_candidate_ids = seed
        .candidates
        .iter()
        .map(|candidate| candidate.id.clone())
        .collect::<Vec<_>>();
    let planning_started = Instant::now();
    let plan_result = plan_context(GlobalBudgetPlanInput {
        envelope: envelope.clone(),
        candidates: planning_candidates,
    });
    let (request, shadow_trace, remaining_reducible_stage_count, degraded_stage_count) = match input
        .mode
    {
        ContextPlanningRuntimeMode::Legacy => (
            legacy_request,
            ContextPlanningShadowTrace::disabled(legacy_estimate.total_input_units),
            0,
            0,
        ),
        ContextPlanningRuntimeMode::Shadow => {
            let shadow_trace = compute_context_planning_shadow(
                input.seed,
                input.legacy_messages,
                input.route,
                &legacy_request,
            );
            (legacy_request, shadow_trace, 0, 0)
        }
        ContextPlanningRuntimeMode::Planned => {
            let plan = plan_result.map_err(ProviderAttemptPreparationError::Planning)?;
            let request = render_context_plan(&plan, &seed.tail_messages, &legacy_request.tools)
                .map_err(|_| ProviderAttemptPreparationError::Render)?;
            let shadow_remeasurement =
                remeasure_context_plan(&plan, &request, &envelope, estimator);
            let mut shadow_trace = ContextPlanningShadowTrace::planned(
                plan.clone(),
                shadow_remeasurement,
                &request,
                &legacy_request,
                legacy_estimate.total_input_units,
                &all_candidate_ids,
                &envelope,
            );
            shadow_trace.planning_latency_micros = Some(
                u64::try_from(planning_started.elapsed().as_micros())
                    .unwrap_or(u64::MAX)
                    .max(1),
            );
            if input.pipeline_enabled {
                let reduced = reduction
                    .reduce_planned_attempt(&plan, request, &envelope)
                    .await
                    .map_err(|_| ProviderAttemptPreparationError::Reduction)?;
                (
                    reduced.request,
                    shadow_trace,
                    reduced.remaining_reducible_stage_count,
                    reduced.degraded_stage_count,
                )
            } else {
                (request, shadow_trace, 0, 0)
            }
        }
    };

    let raw_estimate = raw_estimator.estimate_request(&request, envelope.protocol_overhead_units);
    let estimate = estimator.estimate_request(&request, envelope.protocol_overhead_units);
    let calibration_effective_estimate = calibrated_estimator
        .as_ref()
        .map(|estimator| estimator.estimate_request(&request, envelope.protocol_overhead_units))
        .unwrap_or(estimate);
    let guard_decision = evaluate_final_hard_limit(FinalGuardInput {
        estimate: &estimate,
        envelope: &envelope,
        remaining_reducible_stage_count,
        degraded_stage_count,
    });
    if guard_decision.state != FinalGuardState::Safe {
        return Err(ProviderAttemptPreparationError::FinalGuard {
            state: guard_decision.state.canonical_name(),
            reason: guard_decision.reason.canonical_name(),
        }
        .into());
    }

    Ok(PreparedProviderAttempt {
        request,
        canonical_tools: projected.canonical_tools,
        tool_name_projection: projected.projection,
        request_source: input.mode,
        policy_source: input.seed.policy_source,
        normalization_reason: input.seed.normalization_reason,
        shadow_trace,
        estimate,
        raw_estimate,
        calibration_effective_estimate,
        envelope,
        guard_decision,
    })
}
