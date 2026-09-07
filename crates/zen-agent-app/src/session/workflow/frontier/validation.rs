use anyhow::Result;
use zen_agent_domain::{
    ChatCompletionRequest, ContextBudgetEnvelope, ContextBudgetPolicy, FinalGuardState,
    FrontierCandidateDraft, FrontierSkipReason, FrontierTerminalReason, GlobalBudgetPlanInput,
    ModelMessage, ModelMessageRole,
};

use crate::session::{
    context_planning::{
        candidate::{
            active_tool_schema_names, candidates_from_tools, refresh_seed_for_messages,
            seed_from_prompt_sections_and_messages,
        },
        estimator::{CharFallbackContextUnitEstimator, ContextUnitEstimator},
        planner::plan_context_with_estimator,
        renderer::{remeasure_context_plan, render_context_plan},
    },
    reduction::guard::{evaluate_final_hard_limit, FinalGuardInput},
};

use super::request_rendered_bytes;

#[derive(Debug)]
#[doc(hidden)]
pub struct FrontierCandidateValidationInput<'a> {
    pub draft: FrontierCandidateDraft,
    pub before_request: &'a ChatCompletionRequest,
    pub envelope: &'a ContextBudgetEnvelope,
    pub context_policy: &'a ContextBudgetPolicy,
    pub protected_messages: &'a [ModelMessage],
    pub required_system_fragments: &'a [String],
    pub keep_recent_target_units: u32,
}

#[doc(hidden)]
pub enum FrontierCandidateValidationDecision {
    Valid(FrontierCandidateDraft),
    Skipped(FrontierSkipReason, FrontierCandidateDraft),
    Terminal(FrontierTerminalReason, FrontierCandidateDraft),
}

#[doc(hidden)]
pub fn validate_frontier_candidate(
    input: FrontierCandidateValidationInput<'_>,
) -> Result<FrontierCandidateValidationDecision> {
    let estimator = CharFallbackContextUnitEstimator;
    validate_frontier_candidate_with_estimator(input, &estimator)
}

fn validate_frontier_candidate_with_estimator(
    mut input: FrontierCandidateValidationInput<'_>,
    estimator: &dyn ContextUnitEstimator,
) -> Result<FrontierCandidateValidationDecision> {
    if input.envelope.estimator_revision != estimator.revision() {
        return Ok(FrontierCandidateValidationDecision::Terminal(
            FrontierTerminalReason::CandidateRerenderFailed,
            input.draft,
        ));
    }
    let base_seed =
        seed_from_prompt_sections_and_messages(&[], &[], input.context_policy, estimator);
    let mut seed =
        refresh_seed_for_messages(&base_seed, &input.draft.candidate_messages, estimator);
    let tool_candidates = match candidates_from_tools(
        &input.before_request.tools,
        estimator,
        &active_tool_schema_names(&input.draft.candidate_messages),
    ) {
        Ok(candidates) => candidates,
        Err(_) => {
            return Ok(FrontierCandidateValidationDecision::Terminal(
                FrontierTerminalReason::CandidateRerenderFailed,
                input.draft,
            ));
        }
    };
    seed.candidates.extend(tool_candidates);
    let plan = match plan_context_with_estimator(
        GlobalBudgetPlanInput {
            envelope: input.envelope.clone(),
            candidates: seed.candidates,
        },
        estimator,
    ) {
        Ok(plan) => plan,
        Err(_) => {
            return Ok(FrontierCandidateValidationDecision::Terminal(
                FrontierTerminalReason::CandidateRerenderFailed,
                input.draft,
            ));
        }
    };
    let rendered =
        match render_context_plan(&plan, &seed.tail_messages, &input.before_request.tools) {
            Ok(request) => request,
            Err(_) => {
                return Ok(FrontierCandidateValidationDecision::Terminal(
                    FrontierTerminalReason::CandidateRerenderFailed,
                    input.draft,
                ));
            }
        };
    let remeasurement = remeasure_context_plan(&plan, &rendered, input.envelope, estimator);
    let guard = evaluate_final_hard_limit(FinalGuardInput {
        estimate: &remeasurement.estimate,
        envelope: input.envelope,
        remaining_reducible_stage_count: 0,
        degraded_stage_count: 0,
    });
    if guard.state != FinalGuardState::Safe {
        return Ok(FrontierCandidateValidationDecision::Terminal(
            FrontierTerminalReason::CandidateRerenderFailed,
            input.draft,
        ));
    }
    if !protected_messages_are_subsequence(input.protected_messages, &rendered.messages) {
        return Ok(FrontierCandidateValidationDecision::Terminal(
            FrontierTerminalReason::ProtectedMessageLost,
            input.draft,
        ));
    }
    let rendered_system = rendered
        .messages
        .iter()
        .filter(|message| matches!(message.role, ModelMessageRole::System))
        .map(|message| message.content.as_str())
        .collect::<String>();
    if input
        .required_system_fragments
        .iter()
        .any(|fragment| !rendered_system.contains(fragment))
    {
        return Ok(FrontierCandidateValidationDecision::Terminal(
            FrontierTerminalReason::ProtectedMessageLost,
            input.draft,
        ));
    }
    let before_units = estimator
        .estimate_request(input.before_request, input.envelope.protocol_overhead_units)
        .total_input_units;
    let after_units = remeasurement.estimate.total_input_units;
    let after_bytes = request_rendered_bytes(&rendered)?;
    let reaches_target =
        input.draft.evidence.remaining_replay_units <= input.keep_recent_target_units;
    if after_units >= before_units && !reaches_target {
        return Ok(FrontierCandidateValidationDecision::Skipped(
            FrontierSkipReason::NoMeasurableBenefit,
            input.draft,
        ));
    }
    input.draft.candidate_messages = rendered.messages;
    input.draft.evidence.before_request_units = before_units;
    input.draft.evidence.after_request_bytes = Some(after_bytes);
    input.draft.evidence.after_request_units = Some(after_units);
    input.draft.validate()?;
    Ok(FrontierCandidateValidationDecision::Valid(input.draft))
}

fn protected_messages_are_subsequence(
    protected_messages: &[ModelMessage],
    rendered_messages: &[ModelMessage],
) -> bool {
    let mut rendered = rendered_messages
        .iter()
        .filter(|message| !matches!(message.role, ModelMessageRole::System));
    protected_messages
        .iter()
        .all(|protected| rendered.by_ref().any(|candidate| candidate == protected))
}
