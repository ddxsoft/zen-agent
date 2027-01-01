use std::{error::Error as StdError, fmt, time::Instant};

use anyhow::Result;
use async_trait::async_trait;
use zen_agent_domain::{
    resolve_context_budget_envelope, ChatCompletionRequest, ContextBudgetEnvelope,
    ContextBudgetEnvelopeInput, ContextCandidate, ContextPlanningError,
    ContextPlanningPolicyNormalizationReason, ContextPlanningRuntimeMode, ContextPolicySource,
    ContextSourceKind, EffectiveToolNamePolicy, FinalGuardState, GlobalBudgetPlanInput,
    ModelMessage, ModelMessageRole, PromptAssemblyPlan, ToolNameProjectionSnapshot, ToolSpec,
};
use zen_agent_ports::ModelRouteDescriptor;

use super::{
    candidate::{
        active_tool_schema_names, candidate_from_system_note, candidates_from_tools,
        refresh_seed_for_messages, ContextPlanningSeed,
    },
    envelope::provider_request_budget_input,
    estimator::{
        CalibratedContextUnitEstimator, CharFallbackContextUnitEstimator, ContextUnitEstimate,
        ContextUnitEstimator,
    },
    planner::plan_context_with_estimator,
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

/// The app can append one synthetic User message for an answer or citation
/// repair. Its source is known to the caller, never inferred from user text.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum ActiveTurn {
    Prompt,
    AnswerRepair,
}

impl ActiveTurn {
    pub(crate) fn start(self, messages: &[ModelMessage]) -> Result<usize> {
        let mut users = messages
            .iter()
            .enumerate()
            .rev()
            .filter_map(|(i, message)| (message.role == ModelMessageRole::User).then_some(i));
        match self {
            Self::Prompt => Ok(users.next().unwrap_or(0)),
            Self::AnswerRepair => users
                .nth(1)
                .ok_or_else(|| ProviderAttemptPreparationError::Projection.into()),
        }
    }
}

pub(crate) struct ProviderAttemptPreparationInput<'a> {
    pub active_turn: ActiveTurn,
    pub research_prompt: Option<&'a str>,
    pub seed: &'a ContextPlanningSeed,
    pub legacy_messages: &'a [ModelMessage],
    pub canonical_tools: &'a [ToolSpec],
    pub route: &'a ModelRouteDescriptor,
    pub output_limit: Option<u32>,
    pub tool_name_policy: EffectiveToolNamePolicy,
    pub mode: ContextPlanningRuntimeMode,
    pub pipeline_enabled: bool,
    pub calibration: AttemptCalibration,
}

#[async_trait]
pub(crate) trait ProviderAttemptReductionPort: Sync {
    fn stage_counts(&self) -> (u32, u32) {
        (0, 0)
    }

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

/// Keep the actual limit distinct from a default or minimum reserve. Local
/// reductions use the original route, policy, estimator revision and ratio.
struct AttemptBudgetInputs {
    envelope: ContextBudgetEnvelopeInput,
    output_limit: Option<u32>,
    calibration: AttemptCalibration,
}

impl AttemptBudgetInputs {
    fn new(
        seed: &ContextPlanningSeed,
        route: &ModelRouteDescriptor,
        output_limit: Option<u32>,
        estimate: ContextUnitEstimate,
        calibration: AttemptCalibration,
    ) -> Self {
        Self {
            envelope: provider_request_budget_input(seed, route, output_limit, estimate),
            output_limit,
            calibration,
        }
    }

    fn resolve_provider_request_envelope(&self) -> Result<ContextBudgetEnvelope> {
        if self.output_limit == Some(0) {
            return Err(ProviderAttemptPreparationError::Envelope.into());
        }
        resolve_context_budget_envelope(self.envelope.clone())
            .map_err(|_| ProviderAttemptPreparationError::Envelope.into())
    }
}

pub(crate) struct PreparedProviderAttempt {
    budget: AttemptBudgetInputs,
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

fn calibration_estimator(
    calibration: AttemptCalibration,
) -> Option<CalibratedContextUnitEstimator<CharFallbackContextUnitEstimator>> {
    let ratio = match calibration {
        AttemptCalibration::Cold { .. } => return None,
        AttemptCalibration::Shadow {
            effective_ratio_millis,
        }
        | AttemptCalibration::Production {
            effective_ratio_millis,
        } => effective_ratio_millis,
    };
    Some(CalibratedContextUnitEstimator::new(
        CharFallbackContextUnitEstimator,
        ratio,
    ))
}

// Check the raw seed before either initial selection or a route change.
// A rebound request can only lose history. Its protected sections and the
// skill slots pinned at dispatch must still fit at the new route's price.
fn check_required_section_caps(
    seed: &ContextPlanningSeed,
    mode: ContextPlanningRuntimeMode,
    estimator: &dyn ContextUnitEstimator,
) -> Result<()> {
    let mut skill_text = String::new();
    let mut skill_limit = None;
    let mut skill_bytes = 0_usize;
    for block in seed.candidates.iter().filter(|block| block.required) {
        if block.source == ContextSourceKind::Skill {
            // The first retained attachment already carries the shared header.
            skill_bytes = skill_bytes.saturating_add(block.rendered_bytes);
            if block
                .max_rendered_bytes
                .is_some_and(|cap| skill_bytes > cap)
            {
                return Err(ProviderAttemptPreparationError::RequiredSkillOverBudget.into());
            }
            if let Some(limit) = block.max_units {
                skill_text.push_str(&block.content);
                skill_limit = Some(limit);
            }
            continue;
        }
        let over_unit_cap = block
            .max_units
            .is_some_and(|cap| estimator.effective_units(block.estimated_units) > cap);
        if over_unit_cap
            || block
                .max_rendered_bytes
                .is_some_and(|cap| block.rendered_bytes > cap)
        {
            match block.source {
                ContextSourceKind::Knowledge => {
                    return Err(ProviderAttemptPreparationError::RequiredKnowledgeOverBudget.into());
                }
                ContextSourceKind::SessionProjection
                    if mode == ContextPlanningRuntimeMode::Planned =>
                {
                    return Err(
                        ProviderAttemptPreparationError::protected_budget_exhausted().into(),
                    );
                }
                ContextSourceKind::System
                    if mode == ContextPlanningRuntimeMode::Planned && over_unit_cap =>
                {
                    return Err(ProviderAttemptPreparationError::Planning(
                        ContextPlanningError::InvalidRequiredCandidate {
                            candidate_id: block.id.clone(),
                            reason: zen_agent_domain::ContextDecisionReason::ExplicitUnitCap
                                .canonical_name()
                                .to_owned(),
                        },
                    )
                    .into());
                }
                _ => {}
            }
        }
    }
    if skill_limit.is_some_and(|cap| estimator.estimate_text(&skill_text) > cap) {
        return Err(ProviderAttemptPreparationError::RequiredSkillOverBudget.into());
    }
    Ok(())
}

fn planning_estimator(
    calibration: AttemptCalibration,
    calibrated: Option<&CalibratedContextUnitEstimator<CharFallbackContextUnitEstimator>>,
) -> &dyn ContextUnitEstimator {
    match (calibrated, calibration) {
        (Some(estimator), AttemptCalibration::Production { .. }) => estimator,
        _ => &CharFallbackContextUnitEstimator,
    }
}

fn final_estimates(
    raw: ContextUnitEstimate,
    calibration: AttemptCalibration,
) -> (
    ContextUnitEstimate,
    ContextUnitEstimate,
    ContextUnitEstimate,
) {
    let effective = calibration_estimator(calibration)
        .map(|estimator| estimator.effective_request(raw))
        .unwrap_or(raw);
    let estimate = match calibration {
        AttemptCalibration::Production { .. } => effective,
        _ => raw,
    };
    (estimate, raw, effective)
}

impl PreparedProviderAttempt {
    pub(crate) fn output_limit(&self) -> Option<u32> {
        self.budget.output_limit
    }

    /// A fallback after provider compaction may only reuse the reduced request.
    pub(crate) fn rebind_route(
        &mut self,
        seed: &ContextPlanningSeed,
        route: &ModelRouteDescriptor,
        output_limit: Option<u32>,
        calibration: AttemptCalibration,
    ) -> Result<()> {
        let calibrated = calibration_estimator(calibration);
        let estimator = planning_estimator(calibration, calibrated.as_ref());
        check_required_section_caps(seed, self.request_source, estimator)?;
        let raw = CharFallbackContextUnitEstimator
            .estimate_request(&self.request, self.envelope.protocol_overhead_units);
        let estimate = estimator.effective_request(raw);
        let budget = AttemptBudgetInputs::new(seed, route, output_limit, estimate, calibration);
        self.envelope = budget.resolve_provider_request_envelope()?;
        self.budget = budget;
        self.apply_measurement(raw);
        Ok(())
    }

    pub(crate) fn selected_skill_slots(&self, seed: &ContextPlanningSeed) -> Vec<usize> {
        use zen_agent_context::prompt_sections::skill_attachment_ordinal;
        // Shadow only measures the alternate plan. The actual request uses
        // every intact skill that survived normal section pressure.
        let mut slots = match self.request_source {
            ContextPlanningRuntimeMode::Planned => self
                .shadow_trace
                .plan
                .iter()
                .flat_map(|plan| &plan.selected)
                .filter_map(|item| skill_attachment_ordinal(item.candidate_id.as_str()))
                .collect::<Vec<_>>(),
            ContextPlanningRuntimeMode::Legacy | ContextPlanningRuntimeMode::Shadow => seed
                .candidates
                .iter()
                .filter_map(|candidate| skill_attachment_ordinal(candidate.id.as_str()))
                .collect(),
        };
        slots.sort_unstable();
        slots.dedup();
        slots
    }

    /// The mask refers to the original wire messages, before an optional
    /// summary is inserted. A transport retry cannot select old history again.
    pub(crate) fn record_compacted_history(&mut self, removed: &[bool]) {
        if self.request_source == ContextPlanningRuntimeMode::Planned {
            discard_history(
                &mut self.shadow_trace,
                &self.envelope,
                removed,
                zen_agent_domain::ContextDecisionReason::BudgetExhausted,
            );
            refresh_plan_measurement(&mut self.shadow_trace, self.estimate, &self.envelope);
        }
    }

    /// Remeasure in place. The request already contains provider-visible tool
    /// names and selected sections, so rebuilding from the seed would be lossy.
    pub(crate) fn remeasure(&mut self) {
        let raw = CharFallbackContextUnitEstimator
            .estimate_request(&self.request, self.envelope.protocol_overhead_units);
        self.apply_measurement(raw);
    }

    fn apply_measurement(&mut self, raw: ContextUnitEstimate) {
        (
            self.estimate,
            self.raw_estimate,
            self.calibration_effective_estimate,
        ) = final_estimates(raw, self.budget.calibration);
        self.guard_decision = evaluate_final_hard_limit(FinalGuardInput {
            estimate: &self.estimate,
            envelope: &self.envelope,
            remaining_reducible_stage_count: self.guard_decision.remaining_reducible_stage_count,
            degraded_stage_count: self.guard_decision.degraded_stage_count,
        });
        if self.request_source == ContextPlanningRuntimeMode::Planned {
            refresh_plan_measurement(&mut self.shadow_trace, self.estimate, &self.envelope);
        }
    }
}

/// Non-content evidence for a request rejected after final measurement.
#[derive(Debug)]
pub(crate) struct RejectedAttemptMeasurement {
    pub guard: FinalGuardDecision,
    pub envelope: ContextBudgetEnvelope,
    pub raw_input_units: u32,
    pub output_limit: Option<u32>,
}

#[derive(Debug)]
pub(crate) enum ProviderAttemptPreparationError {
    Projection,
    RequiredSkillOverBudget,
    RequiredKnowledgeOverBudget,
    RequiredKnowledgeMissing,
    Envelope,
    Planning(ContextPlanningError),
    Render,
    Reduction,
    FinalGuard {
        state: &'static str,
        reason: &'static str,
        measured: Option<Box<RejectedAttemptMeasurement>>,
    },
}

impl ProviderAttemptPreparationError {
    fn protected_budget_exhausted() -> Self {
        Self::FinalGuard {
            state: FinalGuardState::ContextExhausted.canonical_name(),
            reason: zen_agent_domain::FinalGuardReason::FinalHardLimitExceeded.canonical_name(),
            measured: None,
        }
    }

    fn is_protected_budget_failure(&self, seed: &ContextPlanningSeed) -> bool {
        use zen_agent_domain::ContextDecisionReason;
        match self {
            Self::Planning(ContextPlanningError::CriticalInputExceedsBudget { .. }) => {
                seed.candidates.iter().any(|candidate| {
                    candidate.required
                        && matches!(
                            candidate.source,
                            ContextSourceKind::Replay
                                | ContextSourceKind::ActiveToolChain
                                | ContextSourceKind::SessionProjection
                        )
                })
            }
            Self::Planning(ContextPlanningError::InvalidRequiredCandidate {
                candidate_id,
                reason,
            }) => {
                seed.candidates.iter().any(|candidate| {
                    candidate.id == *candidate_id
                        && candidate.required
                        && candidate.source == ContextSourceKind::SessionProjection
                        && (matches!(
                            ContextDecisionReason::parse_canonical(reason),
                            Some(ContextDecisionReason::ExplicitByteCap | ContextDecisionReason::ExplicitUnitCap)
                        )
                        // The planner validates minimum allocation before applying unit caps.
                        || (reason == "minimum_exceeds_maximum"
                            && candidate.min_units == candidate.estimated_units
                            && candidate.max_units.is_some_and(|cap| candidate.min_units > cap)))
                })
            }
            _ => false,
        }
    }

    pub(crate) fn kind(&self) -> &'static str {
        match self {
            Self::Projection => "projection_failed",
            Self::RequiredSkillOverBudget => "skill.required_context_exceeds_budget",
            Self::RequiredKnowledgeOverBudget => "knowledge.required_context_exceeds_budget",
            Self::RequiredKnowledgeMissing => "knowledge.required_context_missing",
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
            Self::FinalGuard { state, reason, .. } => {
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
    let mut schemas = candidates_from_tools(
        &provider_request.tools,
        estimator,
        &active_tool_schema_names(&provider_visible_tail),
    )
    .map_err(|_| ProviderAttemptPreparationError::Projection)?;
    // The resumed turn still needs its original instructions and the sources
    // just checked for this owner. Optional schemas may use the remaining
    // capacity. Active tools keep their normal required allocation.
    if crate::app::services::approved_tool_continuation::APPROVED_MODEL_ROUTE
        .try_with(|_| ())
        .is_ok()
    {
        for schema in schemas.iter_mut().filter(|schema| !schema.required) {
            schema.priority = zen_agent_domain::ContextSectionPriority::Low;
        }
    }
    refreshed.candidates.extend(schemas);
    Ok(refreshed)
}

struct PlannedRenderOutput {
    plan: PromptAssemblyPlan,
    request: ChatCompletionRequest,
    shadow_trace: ContextPlanningShadowTrace,
}

/// Keep the final plan and its drop decisions aligned with the rendered
/// request. A protocol note or partial historical exchange is not a survivor.
fn remove_from_plan(
    plan: &mut PromptAssemblyPlan,
    envelope: &ContextBudgetEnvelope,
    reason: zen_agent_domain::ContextDecisionReason,
    mut remove: impl FnMut(&zen_agent_domain::PlannedContextItem) -> bool,
) {
    let mut dropped = std::collections::BTreeMap::new();
    plan.selected.retain(|item| {
        if !remove(item) {
            return true;
        }
        plan.estimated_input_units -= item.selected_units;
        plan.remaining_units += item.selected_units;
        dropped.insert(item.candidate_id.clone(), item.selected_units);
        false
    });
    if !dropped.is_empty() {
        plan.decisions
            .retain(|d| !dropped.contains_key(&d.candidate_id));
        plan.decisions
            .extend(dropped.into_iter().map(|(candidate_id, before_units)| {
                zen_agent_domain::ContextCandidateDecision {
                    candidate_id,
                    kind: zen_agent_domain::ContextDecisionKind::Dropped,
                    reason,
                    before_units,
                    after_units: 0,
                }
            }));
        plan.requires_reduction = plan.estimated_input_units > envelope.soft_trigger_units;
    }
}

/// The renderer emits selected tail messages after any system sections.
/// Keep the original IDs when a later check removes parts of that tail.
fn discard_history(
    trace: &mut ContextPlanningShadowTrace,
    envelope: &ContextBudgetEnvelope,
    removed: &[bool],
    reason: zen_agent_domain::ContextDecisionReason,
) {
    let Some(plan) = &mut trace.plan else {
        return;
    };
    if !removed.contains(&true) {
        return;
    }
    let message_count = plan
        .selected
        .iter()
        .filter(|item| item.candidate_id.as_str().starts_with("message:"))
        .count();
    let mut tail = removed
        .iter()
        .skip(removed.len().saturating_sub(message_count));
    remove_from_plan(plan, envelope, reason, |item| {
        item.candidate_id.as_str().starts_with("message:") && tail.next().copied().unwrap_or(true)
    });
}

/// Later passes only see the survivors. Preserve the most recent decision for
/// each original ID, including those no longer eligible for reconsideration.
fn carry_plan_decisions(
    previous: ContextPlanningShadowTrace,
    next: &mut ContextPlanningShadowTrace,
) {
    if let (Some(old), Some(plan)) = (previous.plan, &mut next.plan) {
        let mut decisions = std::collections::BTreeMap::new();
        for decision in old.decisions.into_iter().chain(plan.decisions.drain(..)) {
            decisions.insert(decision.candidate_id.clone(), decision);
        }
        plan.decisions = decisions.into_values().collect();
    }
    if let Some(elapsed) = previous.planning_latency_micros {
        next.planning_latency_micros =
            Some(elapsed.saturating_add(next.planning_latency_micros.unwrap_or_default()));
    }
}

fn refresh_plan_measurement(
    trace: &mut ContextPlanningShadowTrace,
    estimate: ContextUnitEstimate,
    envelope: &ContextBudgetEnvelope,
) {
    if let (Some(plan), Some(measurement)) = (&trace.plan, &mut trace.remeasurement) {
        let total = estimate.total_input_units;
        trace.shadow_estimated_input_units = Some(plan.estimated_input_units);
        trace.selected_candidate_count = u32::try_from(plan.selected.len()).unwrap_or(u32::MAX);
        measurement.planned_input_units = plan.estimated_input_units;
        measurement.estimate = estimate;
        measurement.rendered_input_units = total;
        measurement.drift_units = i64::from(total) - i64::from(measurement.planned_input_units);
        measurement.exceeds_soft_trigger = total > envelope.soft_trigger_units;
        measurement.exceeds_hard_input_limit = total > envelope.hard_input_limit_units;
        trace.requires_reduction = plan.requires_reduction || measurement.exceeds_hard_input_limit;
    }
}

/// Keep the route envelope immutable. A retry spends only the previous
/// selection's units, reduced by the measured excess down to its required floor.
#[derive(Default)]
pub(crate) struct LocalReplans {
    passes: u8,
    previous: Option<(usize, u32)>,
}

impl LocalReplans {
    fn tighten(
        &mut self,
        candidates: &mut Vec<ContextCandidate>,
        plan: &PromptAssemblyPlan,
        guard: FinalGuardDecision,
    ) -> Option<u32> {
        let used = guard.estimated_input_units;
        let excess = used.checked_sub(guard.hard_input_limit_units)?;
        if excess == 0 || self.passes >= 2 {
            return None;
        }
        let selected = plan
            .selected
            .iter()
            .map(|item| (&item.candidate_id, item))
            .collect::<std::collections::BTreeMap<_, _>>();
        if self
            .previous
            .is_some_and(|(count, units)| selected.len() >= count && used >= units)
        {
            return None;
        }
        self.previous = Some((selected.len(), used));
        let mut required = 0u32;
        let mut optional = 0u32;
        candidates.retain_mut(|candidate| {
            let Some(item) = selected.get(&candidate.id) else {
                return false;
            };
            // These units are already calibrated and include structured metadata.
            candidate.content.clone_from(&item.rendered_content);
            candidate.rendered_bytes = candidate.content.len();
            candidate.estimated_units = item.selected_units;
            if candidate.required {
                required += item.selected_units;
            } else {
                optional += item.selected_units;
            }
            true
        });
        if optional == 0 {
            return None;
        }
        self.passes += 1;
        Some(required + optional.saturating_sub(excess))
    }
}

fn plan_render_and_trace(
    seed: &ContextPlanningSeed,
    envelope: &ContextBudgetEnvelope,
    legacy_request: &ChatCompletionRequest,
    legacy_input_units: u32,
    all_candidate_ids: &[zen_agent_domain::ContextCandidateId],
    estimator: &dyn ContextUnitEstimator,
    research_prompt: Option<&str>,
) -> std::result::Result<PlannedRenderOutput, ProviderAttemptPreparationError> {
    let planning_started = Instant::now();
    let mut plan = plan_context_with_estimator(
        GlobalBudgetPlanInput {
            envelope: envelope.clone(),
            candidates: seed.candidates.clone(),
        },
        estimator,
    )
    .map_err(ProviderAttemptPreparationError::Planning)?;
    // Only this injected section depends on an advertised schema. User text
    // mentioning the same note is part of a different candidate.
    if !legacy_request.tools.is_empty()
        && !plan
            .selected
            .iter()
            .any(|item| item.source == ContextSourceKind::ToolSchema)
    {
        remove_from_plan(
            &mut plan,
            envelope,
            zen_agent_domain::ContextDecisionReason::BudgetExhausted,
            |item| item.candidate_id.as_str() == "section:tool-use-exact-name-note",
        );
    }
    let mut request = render_context_plan(&plan, &seed.tail_messages, &legacy_request.tools)
        .map_err(|_| ProviderAttemptPreparationError::Render)?;
    if let Some(prompt) = research_prompt {
        request.messages.insert(0, ModelMessage::system(prompt));
    }
    let remeasurement = remeasure_context_plan(&plan, &request, envelope, estimator);
    let mut shadow_trace = ContextPlanningShadowTrace::planned(
        plan.clone(),
        remeasurement,
        &request,
        legacy_request,
        legacy_input_units,
        all_candidate_ids,
        envelope,
    );
    // Untrimmed optional items have no separate decision in the planner.
    shadow_trace.decision_count = u32::try_from(all_candidate_ids.len()).unwrap_or(u32::MAX);
    shadow_trace.planning_latency_micros = Some(
        u64::try_from(planning_started.elapsed().as_micros())
            .unwrap_or(u64::MAX)
            .max(1),
    );
    Ok(PlannedRenderOutput {
        plan,
        request,
        shadow_trace,
    })
}

/// The planner can trim individual historical messages. At the final boundary
/// keep whole exchanges only. Never hide a missing result in the active turn:
/// asking again without it could repeat an operation that already ran.
fn check_tool_exchanges(
    messages: &mut Vec<ModelMessage>,
    active_turn: ActiveTurn,
) -> Result<Vec<bool>> {
    use zen_agent_domain::ModelMessageRole::{Assistant, Tool};

    let active = active_turn.start(messages)?;
    let mut index = 0;
    let mut removed = vec![false; messages.len()];
    while index < messages.len() {
        let message = &messages[index];
        if message.role != Tool && message.tool_calls.is_empty() {
            index += 1;
            continue;
        }
        let start = index;
        index += 1;
        let mut pending: std::collections::HashSet<_> = message
            .tool_calls
            .iter()
            .map(|call| call.tool_call_id.as_str())
            .collect();
        let mut valid = message.role == Assistant
            && pending.len() == message.tool_calls.len()
            && pending
                .iter()
                .all(|id| crate::session::workflow::tool_history::valid_tool_call_id(id));
        while index < messages.len() && messages[index].role == Tool && !pending.is_empty() {
            let id = messages[index].tool_call_id.as_deref().unwrap_or_default();
            valid &= pending.remove(id);
            index += 1;
        }
        if !valid || !pending.is_empty() {
            if start >= active {
                return Err(ProviderAttemptPreparationError::Projection.into());
            }
            removed[start..index].fill(true);
        }
    }
    let mut dropped = removed.iter().copied();
    messages.retain(|_| !dropped.next().unwrap_or(true));
    Ok(removed)
}

pub(crate) async fn prepare_provider_attempt(
    input: ProviderAttemptPreparationInput<'_>,
    reduction: &dyn ProviderAttemptReductionPort,
) -> Result<PreparedProviderAttempt> {
    prepare_with_replans(input, reduction, &mut LocalReplans::default()).await
}

pub(crate) async fn prepare_with_replans(
    input: ProviderAttemptPreparationInput<'_>,
    reduction: &dyn ProviderAttemptReductionPort,
    replans: &mut LocalReplans,
) -> Result<PreparedProviderAttempt> {
    // The two tightening passes are shared by all variants of a dispatch.
    // Monotonic progress is local to one candidate set.
    replans.previous = None;
    // No approved model-specific tokenizer is registered. Shadow calibration
    // only records a comparison and cannot affect selection or the guard.
    let raw_estimator = CharFallbackContextUnitEstimator;
    let calibrated_estimator = calibration_estimator(input.calibration);
    let estimator = planning_estimator(input.calibration, calibrated_estimator.as_ref());
    check_required_section_caps(input.seed, input.mode, estimator)?;
    let unprojected = build_legacy_model_request(input.legacy_messages, input.canonical_tools);
    let mut projected = prepare_provider_tool_request(unprojected, input.tool_name_policy)
        .map_err(|_| ProviderAttemptPreparationError::Projection)?;
    let mut seed = provider_seed(
        input.seed,
        input.legacy_messages,
        &projected.request,
        estimator,
    )?;
    // Keep this independent instruction outside optional section trimming.
    // Each fresh render restores it once at its original leading position.
    if let Some(prompt) = input.research_prompt {
        projected
            .request
            .messages
            .insert(0, ModelMessage::system(prompt));
    }
    let legacy_estimate = estimator.estimate_request(&projected.request, 128);
    // Pin the whole live exchange, including every tool batch before the
    // synthetic user. Keep message IDs and source kinds stable for rendering.
    let live_repair = if input.active_turn == ActiveTurn::AnswerRepair {
        let start = input.active_turn.start(&seed.tail_messages)?;
        let live = &seed.tail_messages[start..];
        let mut candidates = seed
            .candidates
            .iter_mut()
            .rev()
            .filter(|candidate| candidate.id.as_str().starts_with("message:"));
        for message in live.iter().rev() {
            let candidate = candidates
                .next()
                .filter(|candidate| candidate.content == message.content)
                .ok_or(ProviderAttemptPreparationError::Projection)?;
            candidate.required = true;
            candidate.min_units = candidate.estimated_units;
            candidate.trim_strategy = zen_agent_domain::ContextTrimStrategy::RejectIfOversized;
        }
        Some(live)
    } else {
        None
    };
    let budget = AttemptBudgetInputs::new(
        &seed,
        input.route,
        input.output_limit,
        legacy_estimate,
        input.calibration,
    );
    let envelope = budget.resolve_provider_request_envelope()?;

    let all_candidate_ids = if input.mode == ContextPlanningRuntimeMode::Legacy {
        Vec::new()
    } else {
        seed.candidates
            .iter()
            .map(|candidate| candidate.id.clone())
            .collect::<Vec<_>>()
    };
    let mut stage_counts = None;
    let mut shadow_trace = match input.mode {
        ContextPlanningRuntimeMode::Legacy => {
            ContextPlanningShadowTrace::disabled(legacy_estimate.total_input_units)
        }
        ContextPlanningRuntimeMode::Shadow => {
            match plan_render_and_trace(
                &seed,
                &envelope,
                &projected.request,
                legacy_estimate.total_input_units,
                &all_candidate_ids,
                estimator,
                input.research_prompt,
            ) {
                Ok(output) => output.shadow_trace,
                Err(ProviderAttemptPreparationError::Planning(error)) => {
                    ContextPlanningShadowTrace::planner_rejected(
                        legacy_estimate.total_input_units,
                        &error,
                    )
                }
                Err(_) => {
                    ContextPlanningShadowTrace::render_failed(legacy_estimate.total_input_units)
                }
            }
        }
        ContextPlanningRuntimeMode::Planned => {
            let planned = plan_render_and_trace(
                &seed,
                &envelope,
                &projected.request,
                legacy_estimate.total_input_units,
                &all_candidate_ids,
                estimator,
                input.research_prompt,
            )
            .map_err(|error| {
                if matches!(
                    error,
                    ProviderAttemptPreparationError::Planning(
                        ContextPlanningError::CriticalInputExceedsBudget { .. }
                    )
                ) && seed.candidates.iter().any(|candidate| {
                    candidate.required && candidate.source == ContextSourceKind::Skill
                }) {
                    return ProviderAttemptPreparationError::RequiredSkillOverBudget;
                }
                if error.is_protected_budget_failure(&seed) {
                    ProviderAttemptPreparationError::protected_budget_exhausted()
                } else {
                    error
                }
            })?;
            projected.request = if input.pipeline_enabled {
                let reduced = reduction
                    .reduce_planned_attempt(&planned.plan, planned.request, &envelope)
                    .await
                    .map_err(|_| ProviderAttemptPreparationError::Reduction)?;
                stage_counts = Some((
                    reduced.remaining_reducible_stage_count,
                    reduced.degraded_stage_count,
                ));
                reduced.request
            } else {
                planned.request
            };
            planned.shadow_trace
        }
    };
    let (remaining_reducible_stage_count, degraded_stage_count) =
        stage_counts.unwrap_or_else(|| reduction.stage_counts());
    loop {
        let removed = check_tool_exchanges(&mut projected.request.messages, input.active_turn)?;
        if live_repair.is_some_and(|live| !projected.request.messages.ends_with(live)) {
            return Err(ProviderAttemptPreparationError::Projection.into());
        }
        for block in input.seed.candidates.iter().filter(|candidate| {
            candidate.source == ContextSourceKind::Knowledge && candidate.required
        }) {
            if !projected.request.messages.iter().any(|message| {
                message.role == ModelMessageRole::System && message.content.contains(&block.content)
            }) {
                return Err(ProviderAttemptPreparationError::RequiredKnowledgeMissing.into());
            }
        }
        projected = projected
            .into_rendered_subset()
            .map_err(|_| ProviderAttemptPreparationError::Projection)?;
        let raw =
            raw_estimator.estimate_request(&projected.request, envelope.protocol_overhead_units);
        let (estimate, raw_estimate, calibration_effective_estimate) =
            final_estimates(raw, input.calibration);
        if input.mode == ContextPlanningRuntimeMode::Planned {
            discard_history(
                &mut shadow_trace,
                &envelope,
                &removed,
                zen_agent_domain::ContextDecisionReason::MinimumAllocationUnsatisfied,
            );
            refresh_plan_measurement(&mut shadow_trace, estimate, &envelope);
        }
        let guard_decision = evaluate_final_hard_limit(FinalGuardInput {
            estimate: &estimate,
            envelope: &envelope,
            remaining_reducible_stage_count,
            degraded_stage_count,
        });
        if guard_decision.state == FinalGuardState::Safe {
            return Ok(PreparedProviderAttempt {
                budget,
                request: projected.request,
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
            });
        }
        let capacity = shadow_trace
            .plan
            .as_ref()
            .filter(|_| input.mode == ContextPlanningRuntimeMode::Planned)
            .and_then(|plan| replans.tighten(&mut seed.candidates, plan, guard_decision))
            .ok_or_else(|| ProviderAttemptPreparationError::FinalGuard {
                state: guard_decision.state.canonical_name(),
                reason: guard_decision.reason.canonical_name(),
                measured: Some(Box::new(RejectedAttemptMeasurement {
                    guard: guard_decision,
                    envelope: envelope.clone(),
                    raw_input_units: raw.total_input_units,
                    output_limit: budget.output_limit,
                })),
            })?;
        let planned = plan_render_and_trace(
            &seed,
            &ContextBudgetEnvelope {
                candidate_capacity_units: capacity,
                ..envelope.clone()
            },
            &projected.request,
            legacy_estimate.total_input_units,
            &all_candidate_ids,
            estimator,
            input.research_prompt,
        )?;
        projected.request = planned.request;
        let mut next = planned.shadow_trace;
        carry_plan_decisions(shadow_trace, &mut next);
        shadow_trace = next;
    }
}

#[cfg(test)]
mod t5_context_orchestration_tests {
    use std::time::Duration;

    use super::{prepare_provider_attempt, ProviderAttemptPreparationInput};
    use crate::session::{
        context_planning::{
            candidate::{seed_from_prompt_sections_and_messages, ContextPlanningSeed},
            estimator::CharFallbackContextUnitEstimator,
        },
        reduction::AppliedSubmitPromptReduction,
    };
    use crate::AttemptCalibration;
    use zen_agent_domain::{
        CalibrationRuntimeDecisionReason, ContextBudgetPolicy, ContextPlanningRuntimeMode,
        EffectiveToolNamePolicy, ModelMessage, ToolInputSchema, ToolSpec,
    };
    use zen_agent_ports::ModelRouteDescriptor;

    fn make_seed(
        messages: &[ModelMessage],
        mode: ContextPlanningRuntimeMode,
        pipeline_enabled: bool,
    ) -> ContextPlanningSeed {
        let mut policy = ContextBudgetPolicy::legacy_default();
        policy.global_context_planner_shadow_enabled = mode == ContextPlanningRuntimeMode::Shadow;
        let mut seed = seed_from_prompt_sections_and_messages(
            &[],
            messages,
            &policy,
            &CharFallbackContextUnitEstimator,
        );
        seed.mode = mode;
        seed.pipeline_enabled = pipeline_enabled;
        seed
    }

    fn test_route(max_context_units: u32) -> ModelRouteDescriptor {
        ModelRouteDescriptor::from_provider_status(
            "primary",
            "test-provider",
            "test-model",
            true,
            false,
            Some(max_context_units),
            Duration::from_secs(1),
            Duration::from_secs(1),
        )
    }

    fn test_tool() -> ToolSpec {
        ToolSpec::native("native.echo", "echo", ToolInputSchema::object(Vec::new()))
    }

    #[tokio::test]
    async fn a_recovered_plan_dispatches_only_the_final_request() -> anyhow::Result<()> {
        use crate::app::services::model_completion_retry::{
            ModelCompletionReliabilityService, ModelCompletionRetryInput,
        };
        use crate::session::cancellation::TurnKey;
        use zen_agent_domain::{SessionId, TaskId, TaskLifecycleState, TaskRecord};

        let app = crate::RuntimeTestBuilder::sqlite()
            .build_memory_aware_with_max_context_units(Some(7_026))
            .await?;
        let runtime = app.architecture();
        let started = app.session().start_session().await?;
        let session_id = SessionId(uuid::Uuid::parse_str(&started.session_id)?);
        let session = runtime
            .feedback_sessions()
            .get_session(&session_id)
            .await?
            .unwrap();
        let mut sequence = app
            .session()
            .list_runtime_events_after(started.session_id.clone(), 0)
            .await?
            .last()
            .map_or(1, |event| event.sequence_no + 1);
        let now = time::OffsetDateTime::now_utc();
        let current = ModelMessage::user("x".repeat(5_272 * 4));
        let messages = vec![ModelMessage::assistant("old"), current.clone()];
        let task = TaskRecord {
            task_id: TaskId(uuid::Uuid::new_v4()),
            session_id,
            turn_id: uuid::Uuid::new_v4().to_string(),
            workspace_id: session.workspace_id.clone(),
            input_text: current.content.clone(),
            lifecycle_state: TaskLifecycleState::Executing,
            created_at: now,
            updated_at: now,
        };
        let turn = runtime.turn_cancellations.register(
            TurnKey {
                session_id: started.session_id.clone(),
                turn_id: task.turn_id.clone(),
            },
            task.task_id.0.to_string(),
        )?;
        let input = ModelCompletionRetryInput {
            active_turn: super::ActiveTurn::Prompt,
            skill_resolution: None,
            turn_context: turn.clone(),
            session,
            executing_task: task,
            context_planning_seed: make_seed(&messages, ContextPlanningRuntimeMode::Planned, true),
            messages,
            metadata: runtime.chat_model().capability_metadata(),
            tools: vec![],
            context_evidence_base: Default::default(),
        };
        let result = ModelCompletionReliabilityService::execute(
            runtime,
            input,
            &mut Vec::new(),
            &mut sequence,
        )
        .await;
        runtime.turn_cancellations.abandon(&turn);
        let accepted = result?;
        let requests = app.captured_requests_for_test();
        assert_eq!(requests.len(), 1);
        assert!(requests[0].messages == [current]);
        let events = app
            .session()
            .list_runtime_events_after(started.session_id, 0)
            .await?;
        let mut guards = events
            .iter()
            .filter(|e| e.event_kind == "ContextFinalGuardEvaluated");
        let guard: zen_agent_domain::ContextFinalGuardEvaluatedPayload =
            serde_json::from_str(&guards.next().unwrap().payload_json)?;
        assert!(guards.next().is_none());
        assert_eq!(guard.attempt_id, accepted.identity.attempt_id);
        assert!(guard.provider_call_allowed);
        assert_eq!(
            (guard.estimated_input_units, guard.hard_input_limit_units),
            (5_401, 5_401)
        );
        Ok(())
    }

    #[tokio::test]
    async fn local_replan_keeps_repair_and_research_without_replaying_reduction() {
        use std::sync::atomic::{AtomicUsize, Ordering};

        struct Counted(AtomicUsize);
        #[async_trait::async_trait]
        impl super::ProviderAttemptReductionPort for Counted {
            async fn reduce_planned_attempt(
                &self,
                _: &super::PromptAssemblyPlan,
                request: super::ChatCompletionRequest,
                _: &super::ContextBudgetEnvelope,
            ) -> anyhow::Result<super::ProviderAttemptReductionResult> {
                self.0.fetch_add(1, Ordering::Relaxed);
                Ok(super::ProviderAttemptReductionResult {
                    request,
                    remaining_reducible_stage_count: 2,
                    degraded_stage_count: 1,
                })
            }
        }

        // The latest optional replay fills the four remaining units. Dropping
        // it frees space for the older item, which must stay excluded.
        let messages = [
            ModelMessage::assistant("old"),
            ModelMessage::assistant("r".repeat(16)),
            ModelMessage::user("x".repeat(5_268 * 4)),
            ModelMessage::user("fix"),
        ];
        let mode = ContextPlanningRuntimeMode::Planned;
        let mut seed = make_seed(&messages, mode, true);
        // Use the 8,192-unit route without the legacy 8,000-unit workspace cap.
        seed.envelope_input.policy_max_context_units = None;
        let route = test_route(8_192);
        let calibration = AttemptCalibration::Cold {
            reason: CalibrationRuntimeDecisionReason::MissingState,
        };
        let reduction = Counted(AtomicUsize::new(0));
        let mut attempt = prepare_provider_attempt(
            ProviderAttemptPreparationInput {
                active_turn: super::ActiveTurn::AnswerRepair,
                research_prompt: Some("find"),
                seed: &seed,
                legacy_messages: &messages,
                canonical_tools: &[],
                route: &route,
                output_limit: Some(2_048),
                tool_name_policy: EffectiveToolNamePolicy::ProviderSafeV1,
                mode,
                pipeline_enabled: true,
                calibration,
            },
            &reduction,
        )
        .await
        .unwrap();
        assert_eq!(reduction.0.load(Ordering::Relaxed), 1);
        assert_eq!(attempt.guard_decision.remaining_reducible_stage_count, 2);
        assert_eq!(attempt.guard_decision.degraded_stage_count, 1);
        assert_eq!(attempt.estimate.total_input_units, 5_399);
        let plan = attempt.shadow_trace.plan.as_ref().unwrap();
        let dropped = plan
            .decisions
            .iter()
            .filter(|d| d.kind == zen_agent_domain::ContextDecisionKind::Dropped)
            .map(|d| &d.candidate_id)
            .collect::<std::collections::BTreeSet<_>>();
        assert_eq!(plan.selected.len(), 2);
        assert_eq!(
            dropped.len(),
            2,
            "both rounds must report their discarded history"
        );
        assert_eq!(attempt.shadow_trace.decision_count, 4);
        attempt
            .rebind_route(&seed, &route, Some(2_048), calibration)
            .unwrap();
        assert_eq!(attempt.request.messages[0], ModelMessage::system("find"));
        assert!(attempt.request.messages[1..] == messages[2..]);
    }

    #[tokio::test]
    async fn measured_rejection_retains_stage_counts_and_stops_without_progress() {
        use super::{LocalReplans, ProviderAttemptPreparationError};
        let reduction = AppliedSubmitPromptReduction {
            remaining_reducible_stage_count: 1,
            degraded_stage_count: 2,
        };
        let mode = ContextPlanningRuntimeMode::Planned;
        let messages = [ModelMessage::user("x".repeat(5_273 * 4))];
        let mut seed = make_seed(&messages, mode, false);
        seed.envelope_input.policy_max_context_units = None;
        let route = test_route(8_192);
        let error = prepare_provider_attempt(
            ProviderAttemptPreparationInput {
                active_turn: super::ActiveTurn::Prompt,
                research_prompt: None,
                seed: &seed,
                legacy_messages: &messages,
                canonical_tools: &[],
                route: &route,
                output_limit: Some(2_048),
                tool_name_policy: EffectiveToolNamePolicy::ProviderSafeV1,
                mode,
                pipeline_enabled: false,
                calibration: AttemptCalibration::Cold {
                    reason: CalibrationRuntimeDecisionReason::MissingState,
                },
            },
            &reduction,
        )
        .await
        .err()
        .expect("the empty tool array exceeds the fixed budget");
        let ProviderAttemptPreparationError::FinalGuard {
            measured: Some(measured),
            ..
        } = error.downcast::<ProviderAttemptPreparationError>().unwrap()
        else {
            panic!("expected a measured final guard error");
        };
        let budget = crate::session::context_evidence::blocked_attempt_evidence(
            measured.guard.state.canonical_name(),
            measured.guard.reason.canonical_name(),
            Some(&measured),
        )
        .budget
        .unwrap();
        assert_eq!(budget.output_limit_units, Some(2_048));
        assert_eq!(budget.output_reserve_units, Some(2_048));
        assert_eq!(budget.estimator_revision, Some(1));
        let guard = measured.guard;
        assert_eq!(
            (guard.estimated_input_units, guard.hard_input_limit_units),
            (5_402, 5_401)
        );
        assert_eq!(
            (
                guard.remaining_reducible_stage_count,
                guard.degraded_stage_count
            ),
            (1, 2)
        );

        // Feed the same measured result to the bound with a reducible selection.
        let mut candidates = make_seed(
            &[ModelMessage::assistant("old"), ModelMessage::user("ask")],
            mode,
            false,
        )
        .candidates;
        let envelope = super::super::envelope::resolve_provider_request_envelope(
            &seed,
            &route,
            &super::build_legacy_model_request(&messages, &[]),
            &CharFallbackContextUnitEstimator,
        )
        .unwrap();
        let plan = super::plan_context_with_estimator(
            super::GlobalBudgetPlanInput {
                envelope,
                candidates: candidates.clone(),
            },
            &CharFallbackContextUnitEstimator,
        )
        .unwrap();
        let mut retries = LocalReplans::default();
        assert_eq!(retries.tighten(&mut candidates, &plan, guard), Some(1));
        assert_eq!(retries.tighten(&mut candidates, &plan, guard), None);
        assert_eq!(retries.passes, 1);
        let mut retries = LocalReplans::default();
        for (excess, expected) in [(3, Some(1)), (2, Some(1)), (1, None)] {
            let mut improving = guard;
            improving.estimated_input_units = guard.hard_input_limit_units + excess;
            assert_eq!(retries.tighten(&mut candidates, &plan, improving), expected);
        }
        assert_eq!(1 + retries.passes, 3);
    }

    #[tokio::test]
    async fn estimator_revision_applied_once() {
        use super::{candidate_from_system_note, ContextUnitEstimator};
        use zen_agent_domain::{
            ContextCandidateId, ContextSourceKind, ContextTrimStrategy, ModelToolCall,
        };

        let raw = CharFallbackContextUnitEstimator;
        let mode = ContextPlanningRuntimeMode::Planned;
        let cold = AttemptCalibration::Cold {
            reason: CalibrationRuntimeDecisionReason::MissingState,
        };
        let production = AttemptCalibration::Production {
            effective_ratio_millis: 1_500,
        };
        let shadow = AttemptCalibration::Shadow {
            effective_ratio_millis: 1_500,
        };
        for (group, text) in [
            ("zh", "中文上下文".repeat(80)),
            ("en", "context ".repeat(50)),
            ("code", "let x=1;".repeat(50)),
            ("json", format!(r#"{{"id":"{}"}}"#, "a".repeat(391))),
            ("tools", "tool".repeat(100)),
        ] {
            assert_eq!(raw.estimate_text(&text), 100);
            let section_text = format!("{}\n{}", text.chars().take(399).collect::<String>(), text);
            let mut messages = vec![
                ModelMessage::system(&section_text),
                ModelMessage::assistant(&text),
                ModelMessage::user(&text),
            ];
            let mut tools = vec![];
            if group == "tools" {
                tools.push(test_tool());
                let calls = (0..8)
                    .map(|n| ModelToolCall {
                        tool_call_id: format!("id-{n}"),
                        tool_name: tools[0].name.clone(),
                        arguments_json: "{}".into(),
                    })
                    .collect();
                messages.push(ModelMessage::assistant_tool_calls(calls));
                messages.extend((0..8).map(|n| ModelMessage::tool(format!("id-{n}"), None, "ok")));
            }
            let mut seed = make_seed(&messages, mode, false);
            let mut section = candidate_from_system_note(&section_text, &raw);
            section.id = ContextCandidateId::new("section:memory").unwrap();
            section.source = ContextSourceKind::Memory;
            section.required = false;
            section.trim_strategy = ContextTrimStrategy::LowestValueFirst;
            section.min_units = 0;
            section.max_units = Some(150);
            seed.candidates.push(section);
            for (calibration, units) in [(cold, 100), (production, 150), (shadow, 100)] {
                let mut attempt = prepare_provider_attempt(
                    ProviderAttemptPreparationInput {
                        active_turn: super::ActiveTurn::Prompt,
                        research_prompt: None,
                        seed: &seed,
                        legacy_messages: &messages,
                        canonical_tools: &tools,
                        route: &test_route(8_000),
                        output_limit: None,
                        tool_name_policy: EffectiveToolNamePolicy::ProviderSafeV1,
                        mode,
                        pipeline_enabled: false,
                        calibration,
                    },
                    &AppliedSubmitPromptReduction::default(),
                )
                .await
                .unwrap();
                let plan = attempt.shadow_trace.plan.as_ref().unwrap();
                for source in [
                    ContextSourceKind::CurrentUser,
                    ContextSourceKind::Replay,
                    ContextSourceKind::Memory,
                ] {
                    let item = plan
                        .selected
                        .iter()
                        .find(|item| item.source == source)
                        .unwrap();
                    assert_eq!(item.selected_units, units, "{group} {source:?}");
                }
                let measured = raw.estimate_request(&attempt.request, 128);
                assert_eq!(attempt.raw_estimate, measured);
                assert_eq!(
                    attempt.envelope.estimator_revision,
                    measured.estimator_revision
                );
                let scale = |value: u32| {
                    if calibration == cold {
                        value
                    } else {
                        (3 * value).div_ceil(2)
                    }
                };
                let effective = attempt.calibration_effective_estimate;
                assert_eq!(effective.message_units, scale(measured.message_units));
                assert_eq!(
                    effective.tool_schema_units,
                    scale(measured.tool_schema_units)
                );
                assert_eq!(effective.protocol_overhead_units, 128);
                let expected = if calibration == production {
                    effective
                } else {
                    measured
                };
                assert_eq!(attempt.estimate, expected);
                assert_eq!(
                    attempt
                        .shadow_trace
                        .remeasurement
                        .as_ref()
                        .unwrap()
                        .estimate,
                    expected
                );
                if group == "tools" {
                    let schema = plan
                        .selected
                        .iter()
                        .find(|item| item.source == ContextSourceKind::ToolSchema)
                        .unwrap();
                    assert_eq!(schema.selected_units, expected.tool_schema_units);
                }
                attempt.remeasure();
                assert_eq!(attempt.estimate, expected);
                if calibration == production {
                    attempt
                        .rebind_route(&seed, &test_route(7_000), None, cold)
                        .unwrap();
                    assert_eq!(attempt.estimate, measured);
                }
            }
            println!("group={group} synthetic=1 valid_usage=0 underestimation_rate=unknown p95_relative_error=unknown");
        }
    }

    #[tokio::test]
    async fn reduced_route_rechecks_required_section_caps_without_restoring_history() {
        use zen_agent_context::prompt_sections::LOADED_SKILL_BLOCKS_HEADER as HEADER;
        use zen_agent_domain::ContextSourceKind::{Knowledge, SessionProjection, Skill, System};

        let messages = [
            ModelMessage::system(format!(
                "{HEADER}{}",
                "x".repeat(400 - HEADER.chars().count())
            )),
            ModelMessage::assistant("removed history"),
            ModelMessage::user("ask"),
        ];
        let mode = ContextPlanningRuntimeMode::Planned;
        let route = test_route(7_000);
        for (source, reason) in [
            (Knowledge, "knowledge.required_context_exceeds_budget"),
            (Skill, "skill.required_context_exceeds_budget"),
            (SessionProjection, "final_guard_blocked"),
            (System, "planning_failed"),
        ] {
            let mut seed = make_seed(&messages, mode, false);
            let content = messages[0].content.as_str();
            let blocks = if source == Skill {
                vec![&content[..200], &content[200..]]
            } else {
                vec![content]
            };
            for (index, text) in blocks.into_iter().enumerate() {
                let mut block =
                    super::candidate_from_system_note(text, &CharFallbackContextUnitEstimator);
                block.id =
                    zen_agent_domain::ContextCandidateId::new(format!("section:block:{index}"))
                        .unwrap();
                block.source = source;
                block.max_units = Some(120);
                seed.candidates.push(block);
            }
            let mut attempt = prepare_provider_attempt(
                ProviderAttemptPreparationInput {
                    active_turn: super::ActiveTurn::Prompt,
                    research_prompt: None,
                    seed: &seed,
                    legacy_messages: &messages,
                    canonical_tools: &[],
                    route: &test_route(8_000),
                    output_limit: None,
                    tool_name_policy: EffectiveToolNamePolicy::ProviderSafeV1,
                    mode,
                    pipeline_enabled: false,
                    calibration: AttemptCalibration::Cold {
                        reason: CalibrationRuntimeDecisionReason::MissingState,
                    },
                },
                &AppliedSubmitPromptReduction::default(),
            )
            .await
            .unwrap();
            attempt.request.messages.remove(1);
            attempt.remeasure();
            let reduced = attempt.request.clone();
            let mut rebind = |calibration| attempt.rebind_route(&seed, &route, None, calibration);
            rebind(AttemptCalibration::Shadow {
                effective_ratio_millis: 1_500,
            })
            .unwrap();
            rebind(AttemptCalibration::Production {
                effective_ratio_millis: 1_200,
            })
            .unwrap();
            let error = rebind(AttemptCalibration::Production {
                effective_ratio_millis: 1_500,
            })
            .expect_err("a 100-unit required block now costs 150, exceeding its 120-unit cap");
            assert_eq!(
                error
                    .downcast_ref::<super::ProviderAttemptPreparationError>()
                    .unwrap()
                    .kind(),
                reason
            );
            assert!(attempt.request == reduced);
        }
    }

    #[test]
    fn trimmed_tool_metadata_is_counted_before_rounding() {
        let estimator =
            super::CalibratedContextUnitEstimator::new(CharFallbackContextUnitEstimator, 1_500);
        let messages = [
            ModelMessage::tool("id", None, "aaa\nbbbbcccc"),
            ModelMessage::user("ask"),
        ];
        let seed = make_seed(&messages, ContextPlanningRuntimeMode::Planned, false);
        let mut refreshed = super::refresh_seed_for_messages(&seed, &messages, &estimator);
        let request = super::build_legacy_model_request(&messages, &[]);
        let envelope = super::super::envelope::resolve_provider_request_envelope(
            &refreshed,
            &test_route(8_000),
            &request,
            &estimator,
        )
        .unwrap();
        // 3 text + 1 ID becomes 2 text + 1 ID. Rounding the difference
        // separately would charge 4 instead of ceil(3 * 1.5) = 5.
        refreshed.candidates[0].max_units = Some(5);
        let plan = super::plan_context_with_estimator(
            super::GlobalBudgetPlanInput {
                envelope,
                candidates: refreshed.candidates,
            },
            &estimator,
        )
        .unwrap();
        assert_eq!(plan.selected[0].selected_units, 5);
    }

    #[tokio::test]
    async fn incomplete_tool_history_is_removed_before_sending_a_provider_request() {
        let call = |id: &str| zen_agent_domain::ModelToolCall {
            tool_call_id: id.into(),
            tool_name: "native.echo".into(),
            arguments_json: "{}".into(),
        };
        let messages = vec![
            ModelMessage::user("previous prompt"),
            ModelMessage::tool("orphan", None, "orphaned result"),
            ModelMessage::assistant_tool_calls(vec![call("a"), call("b")]),
            ModelMessage::tool("a", None, "partial batch"),
            ModelMessage::assistant_tool_calls(vec![call("c")]),
            ModelMessage::tool("wrong", None, "mismatch"),
            ModelMessage::assistant_tool_calls(vec![call("kept")]),
            ModelMessage::tool("kept", None, "result"),
            ModelMessage::assistant("previous answer"),
            ModelMessage::user("current prompt"),
        ];
        let messages = messages.as_slice();
        let prepare = |mode| async move {
            prepare_provider_attempt(
                ProviderAttemptPreparationInput {
                    active_turn: super::ActiveTurn::Prompt,
                    research_prompt: None,
                    seed: &make_seed(messages, mode, false),
                    legacy_messages: messages,
                    canonical_tools: &[test_tool()],
                    route: &test_route(8_000),
                    output_limit: None,
                    tool_name_policy: EffectiveToolNamePolicy::ProviderSafeV1,
                    mode,
                    pipeline_enabled: false,
                    calibration: AttemptCalibration::Cold {
                        reason: CalibrationRuntimeDecisionReason::MissingState,
                    },
                },
                &AppliedSubmitPromptReduction::default(),
            )
            .await
            .expect("safe provider history")
        };
        let attempt = prepare(ContextPlanningRuntimeMode::Legacy).await;
        let visible: Vec<_> = attempt
            .request
            .messages
            .iter()
            .filter(|m| m.role != zen_agent_domain::ModelMessageRole::System)
            .collect();
        assert_eq!(visible.len(), 5);
        assert_eq!(visible[0].content, "previous prompt");
        assert_eq!(visible[1].tool_calls[0].tool_call_id, "kept");
        assert_eq!(visible[2].tool_call_id.as_deref(), Some("kept"));
        assert_eq!(visible[3].content, "previous answer");
        assert_eq!(visible[4].content, "current prompt");

        let planned = prepare(ContextPlanningRuntimeMode::Planned).await;
        let trace = &planned.shadow_trace;
        assert_eq!(
            trace.remeasurement.as_ref().unwrap().estimate,
            planned.estimate
        );
        let plan = trace.plan.as_ref().unwrap();
        assert_eq!(trace.selected_candidate_count as usize, plan.selected.len());
        assert_eq!(
            plan.selected
                .iter()
                .filter(|item| item.candidate_id.as_str().starts_with("message:"))
                .count(),
            visible.len()
        );
    }

    #[tokio::test]
    async fn incomplete_active_tool_call_fails_closed_instead_of_repeating_the_call() {
        let messages = vec![
            ModelMessage::user("execute once"),
            ModelMessage::assistant_tool_calls(vec![zen_agent_domain::ModelToolCall {
                tool_call_id: "pending".into(),
                tool_name: "native.echo".into(),
                arguments_json: "{}".into(),
            }]),
        ];
        let mode = ContextPlanningRuntimeMode::Legacy;
        let attempt = prepare_provider_attempt(
            ProviderAttemptPreparationInput {
                active_turn: super::ActiveTurn::Prompt,
                research_prompt: None,
                seed: &make_seed(&messages, mode, false),
                legacy_messages: &messages,
                canonical_tools: &[test_tool()],
                route: &test_route(8_000),
                output_limit: None,
                tool_name_policy: EffectiveToolNamePolicy::ProviderSafeV1,
                mode,
                pipeline_enabled: false,
                calibration: AttemptCalibration::Cold {
                    reason: CalibrationRuntimeDecisionReason::MissingState,
                },
            },
            &AppliedSubmitPromptReduction::default(),
        )
        .await;
        assert!(
            attempt.is_err(),
            "a missing live result must stop the request"
        );
    }

    #[tokio::test]
    async fn shadow_and_planned_share_common_planning_and_preserve_mode_semantics() {
        let messages = vec![
            ModelMessage::system("system"),
            ModelMessage::user("old question"),
            ModelMessage::assistant("old answer".repeat(20)),
            ModelMessage::user("hello context orchestration"),
        ];
        let tools = vec![test_tool()];
        let route = test_route(8_000);
        let cold = AttemptCalibration::Cold {
            reason: CalibrationRuntimeDecisionReason::MissingState,
        };

        let legacy_seed = make_seed(&messages, ContextPlanningRuntimeMode::Legacy, false);
        let legacy = prepare_provider_attempt(
            ProviderAttemptPreparationInput {
                active_turn: super::ActiveTurn::Prompt,
                research_prompt: None,
                seed: &legacy_seed,
                legacy_messages: &messages,
                canonical_tools: &tools,
                route: &route,
                output_limit: None,
                tool_name_policy: EffectiveToolNamePolicy::ProviderSafeV1,
                mode: ContextPlanningRuntimeMode::Legacy,
                pipeline_enabled: false,
                calibration: cold,
            },
            &AppliedSubmitPromptReduction::default(),
        )
        .await
        .expect("legacy mode prepares");

        let shadow_seed = make_seed(&messages, ContextPlanningRuntimeMode::Shadow, false);
        let shadow = prepare_provider_attempt(
            ProviderAttemptPreparationInput {
                active_turn: super::ActiveTurn::Prompt,
                research_prompt: None,
                seed: &shadow_seed,
                legacy_messages: &messages,
                canonical_tools: &tools,
                route: &route,
                output_limit: None,
                tool_name_policy: EffectiveToolNamePolicy::ProviderSafeV1,
                mode: ContextPlanningRuntimeMode::Shadow,
                pipeline_enabled: false,
                calibration: cold,
            },
            &AppliedSubmitPromptReduction::default(),
        )
        .await
        .expect("shadow mode prepares");

        let planned_seed = make_seed(&messages, ContextPlanningRuntimeMode::Planned, true);
        let planned = prepare_provider_attempt(
            ProviderAttemptPreparationInput {
                active_turn: super::ActiveTurn::Prompt,
                research_prompt: None,
                seed: &planned_seed,
                legacy_messages: &messages,
                canonical_tools: &tools,
                route: &route,
                output_limit: None,
                tool_name_policy: EffectiveToolNamePolicy::ProviderSafeV1,
                mode: ContextPlanningRuntimeMode::Planned,
                pipeline_enabled: true,
                calibration: cold,
            },
            &AppliedSubmitPromptReduction::default(),
        )
        .await
        .expect("planned mode prepares");

        assert_eq!(shadow.request, legacy.request);
        assert_eq!(shadow.request_source, ContextPlanningRuntimeMode::Shadow);
        assert_eq!(planned.request_source, ContextPlanningRuntimeMode::Planned);
        assert_eq!(
            shadow.shadow_trace.plan.as_ref().map(|p| p.selected.len()),
            planned.shadow_trace.plan.as_ref().map(|p| p.selected.len())
        );
        assert_eq!(
            shadow
                .shadow_trace
                .remeasurement
                .as_ref()
                .map(|r| r.rendered_input_units),
            planned
                .shadow_trace
                .remeasurement
                .as_ref()
                .map(|r| r.rendered_input_units)
        );
        // Retrying the actual request must not rewrite the alternate render.
        let mut shadow = shadow;
        let diagnostic = shadow.shadow_trace.remeasurement.as_ref().unwrap().estimate;
        let before = shadow.estimate.total_input_units;
        shadow.request.messages.drain(1..3);
        shadow
            .rebind_route(&shadow_seed, &route, None, cold)
            .unwrap();
        assert!(shadow.estimate.total_input_units < before);
        assert_eq!(
            shadow.shadow_trace.remeasurement.as_ref().unwrap().estimate,
            diagnostic
        );
    }

    #[test]
    fn shadow_keeps_the_planner_diagnostic_for_a_protected_rule_over_budget() {
        let messages = vec![
            ModelMessage::user(format!("only change src/alpha.rs {}", "x".repeat(14_000))),
            ModelMessage::user("follow-up"),
        ];
        let seed = make_seed(&messages, ContextPlanningRuntimeMode::Shadow, false);
        let request = super::build_legacy_model_request(&messages, &[]);
        let estimator = CharFallbackContextUnitEstimator;
        let envelope = super::super::envelope::resolve_provider_request_envelope(
            &seed,
            &test_route(2_600),
            &request,
            &estimator,
        )
        .unwrap();
        let result =
            super::plan_render_and_trace(&seed, &envelope, &request, 0, &[], &estimator, None);
        assert!(matches!(
            result,
            Err(super::ProviderAttemptPreparationError::Planning(
                zen_agent_domain::ContextPlanningError::CriticalInputExceedsBudget { .. }
            ))
        ));
    }

    #[tokio::test]
    async fn protected_projection_does_not_mask_other_planning_errors_or_shadow_diagnostics() {
        use zen_agent_domain::ContextPlanningRuntimeMode::{Planned, Shadow};
        let messages = [
            ModelMessage::system("history"),
            ModelMessage::user("follow-up"),
        ];
        for (mode, malformed) in [(Planned, true), (Planned, false), (Shadow, false)] {
            let mut seed = make_seed(&messages, mode, false);
            let estimator = CharFallbackContextUnitEstimator;
            let mut projection = super::candidate_from_system_note("history", &estimator);
            projection.source = zen_agent_domain::ContextSourceKind::SessionProjection;
            if malformed {
                projection.rendered_bytes += 1;
            } else if mode == Shadow {
                projection.max_rendered_bytes = Some(1);
            } else {
                let mut other = super::candidate_from_system_note("system", &estimator);
                other.id =
                    zen_agent_domain::ContextCandidateId::new("section:other".to_owned()).unwrap();
                other.max_rendered_bytes = Some(1);
                seed.candidates.push(other);
            }
            seed.candidates.push(projection);
            let result = prepare_provider_attempt(
                ProviderAttemptPreparationInput {
                    active_turn: super::ActiveTurn::Prompt,
                    research_prompt: None,
                    seed: &seed,
                    legacy_messages: &messages,
                    canonical_tools: &[],
                    route: &test_route(8_000),
                    output_limit: None,
                    tool_name_policy: EffectiveToolNamePolicy::ProviderSafeV1,
                    mode,
                    pipeline_enabled: false,
                    calibration: AttemptCalibration::Cold {
                        reason: CalibrationRuntimeDecisionReason::MissingState,
                    },
                },
                &AppliedSubmitPromptReduction::default(),
            )
            .await;
            if mode == Shadow {
                let attempt = result.expect("shadow retains the original request");
                assert_eq!(
                    attempt.shadow_trace.state.canonical_name(),
                    "planner_rejected"
                );
            } else {
                let error = result.err().expect("invalid required candidate");
                assert_eq!(
                    error
                        .downcast_ref::<super::ProviderAttemptPreparationError>()
                        .unwrap()
                        .kind(),
                    "planning_failed"
                );
            }
        }
    }

    #[test]
    fn preparation_uses_single_shared_plan_render_orchestration_without_duplicate_shadow_recompute()
    {
        let source = include_str!("preparation.rs").replace("\r\n", "\n");
        let prod = source
            .split("#[cfg(test)]\nmod t5_context_orchestration_tests")
            .next()
            .expect("production section");

        assert!(
            prod.contains("fn plan_render_and_trace("),
            "Shadow and Planned modes must share a single plan/render/remeasure helper"
        );
        assert!(
            !prod.contains("compute_context_planning_shadow("),
            "prepare_provider_attempt must not re-run provider_seed/envelope/plan_context in Shadow mode"
        );
        let prepare_fn = prod
            .split("pub(crate) async fn prepare_provider_attempt(")
            .nth(1)
            .expect("prepare_provider_attempt body");
        let before_mode_match = prepare_fn
            .split("match input.mode")
            .next()
            .expect("code before mode match");
        assert!(
            !before_mode_match.contains("plan_context(")
                && !before_mode_match.contains("plan_context_with_estimator(")
                && !before_mode_match.contains("plan_render_and_trace("),
            "Legacy mode must not pay for unconditional plan_context before mode dispatch"
        );
    }
}
