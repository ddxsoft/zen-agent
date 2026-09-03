use anyhow::{anyhow, Result};
use sha2::{Digest, Sha256};
use zen_agent_domain::{
    ChatCompletionRequest, ContextBudgetEnvelope, ContextBudgetPolicy, FrontierBaseIdentity,
    FrontierCandidateDraft, FrontierCheckpointDelta, FrontierDecisionEvidence, FrontierFactSeed,
    FrontierPlanDecision, FrontierPlanningPolicy, FrontierProjectionInput, FrontierTerminalReason,
    MessageIndexSpan, ModelMessage, ReplayFrame, SourceSequenceRange,
};

use crate::session::context_planning::estimator::{
    CharFallbackContextUnitEstimator, ContextUnitEstimator,
};

use super::validation::{
    validate_frontier_candidate, FrontierCandidateValidationDecision,
    FrontierCandidateValidationInput,
};
use super::{
    fold_frontier_summary, request_rendered_bytes, select_frontier_prefix, FrontierFoldInput,
    FrontierSelectionDecision, FrontierSelectionInput,
};

const FRONTIER_MESSAGE_PREFIX: &str = "ZEN_AGENT_DETERMINISTIC_FRONTIER_V1\n";

#[derive(Debug, Clone)]
#[doc(hidden)]
pub struct FrontierPlanInput<'a> {
    pub base: FrontierBaseIdentity,
    pub projection: FrontierProjectionInput,
    pub frames: &'a [ReplayFrame],
    pub messages: &'a [ModelMessage],
    pub fact_seeds: &'a [FrontierFactSeed],
    pub before_request: &'a ChatCompletionRequest,
    pub envelope: &'a ContextBudgetEnvelope,
    pub context_policy: &'a ContextBudgetPolicy,
    pub frontier_policy: FrontierPlanningPolicy,
}

#[derive(Debug, Clone)]
#[doc(hidden)]
pub struct FrontierSemanticRebuildContext {
    pub base: FrontierBaseIdentity,
    pub projection: FrontierProjectionInput,
    pub selected_range: SourceSequenceRange,
    pub selected_message_span: MessageIndexSpan,
    pub selected_event_count: usize,
    pub source_messages: Vec<ModelMessage>,
    pub before_request: ChatCompletionRequest,
    pub envelope: ContextBudgetEnvelope,
    pub context_policy: ContextBudgetPolicy,
    pub frontier_policy: FrontierPlanningPolicy,
    pub protected_messages: Vec<ModelMessage>,
    pub required_system_fragments: Vec<String>,
    pub remaining_replay_units: u32,
    pub deterministic_draft_digest_sha256: String,
}

#[derive(Debug, Clone)]
#[doc(hidden)]
pub struct FrontierPlanWithRebuildContext {
    pub decision: FrontierPlanDecision,
    pub rebuild: Option<FrontierSemanticRebuildContext>,
}

#[doc(hidden)]
pub fn plan_frontier(input: FrontierPlanInput<'_>) -> Result<FrontierPlanDecision> {
    Ok(plan_frontier_with_rebuild_context(input)?.decision)
}

#[doc(hidden)]
pub fn plan_frontier_with_rebuild_context(
    input: FrontierPlanInput<'_>,
) -> Result<FrontierPlanWithRebuildContext> {
    if input.base.validate().is_err() {
        return Ok(without_rebuild(FrontierPlanDecision::Terminal {
            reason: FrontierTerminalReason::InvalidBaseIdentity,
            evidence: empty_evidence(None, 0, 0),
        }));
    }
    validate_input_alignment(&input)?;
    let persisted_frontier = input.base.persisted_frontier();
    let expected_start = input.base.next_sequence_no()?;
    let estimator = CharFallbackContextUnitEstimator;
    if input.envelope.estimator_revision != estimator.revision() {
        return Ok(without_rebuild(FrontierPlanDecision::Terminal {
            reason: FrontierTerminalReason::CandidateRerenderFailed,
            evidence: empty_evidence(persisted_frontier, 0, 0),
        }));
    }
    let before_units = estimator
        .estimate_request(input.before_request, input.envelope.protocol_overhead_units)
        .total_input_units;
    let before_bytes = request_rendered_bytes(input.before_request)?;
    let keep_recent = input
        .frontier_policy
        .keep_recent_target(input.envelope.hard_input_limit_units)?;
    let high_water = input
        .frontier_policy
        .frontier_high_water(input.envelope.hard_input_limit_units)?;
    let selection = select_frontier_prefix(FrontierSelectionInput {
        frames: input.frames,
        expected_start_sequence_no: expected_start,
        before_request_units: before_units,
        soft_trigger_units: input.envelope.soft_trigger_units,
        keep_recent_target_units: keep_recent,
        frontier_high_water_units: high_water,
    })?;
    let selected = match selection {
        FrontierSelectionDecision::Selected(selected) => selected,
        FrontierSelectionDecision::Skipped(reason) => {
            return Ok(without_rebuild(FrontierPlanDecision::Skipped {
                reason,
                evidence: empty_evidence(persisted_frontier, before_units, before_bytes),
            }));
        }
        FrontierSelectionDecision::Terminal {
            reason,
            protected_floor,
        } => {
            let mut evidence = empty_evidence(persisted_frontier, before_units, before_bytes);
            evidence.protected_floor = protected_floor;
            return Ok(without_rebuild(FrontierPlanDecision::Terminal {
                reason,
                evidence,
            }));
        }
    };

    let facts = input
        .fact_seeds
        .iter()
        .filter(|fact| {
            fact.source_range.start >= selected.selected_range.start
                && fact.source_range.end <= selected.selected_range.end
        })
        .cloned()
        .collect::<Vec<_>>();
    let selected_event_count = inclusive_count(selected.selected_range)?;
    let fold = match fold_frontier_summary(FrontierFoldInput {
        base_identity: input.base.clone(),
        base: input.projection.clone(),
        selected_range: selected.selected_range,
        selected_event_count,
        facts,
        policy: input.frontier_policy,
    }) {
        Ok(fold) => fold,
        Err(error) => {
            return Ok(without_rebuild(FrontierPlanDecision::Skipped {
                reason: error.reason,
                evidence: empty_evidence(persisted_frontier, before_units, before_bytes),
            }));
        }
    };
    if persisted_frontier.is_some_and(|frontier| selected.selected_range.end <= frontier) {
        return Ok(without_rebuild(FrontierPlanDecision::Terminal {
            reason: FrontierTerminalReason::CandidateNotMonotonic,
            evidence: empty_evidence(persisted_frontier, before_units, before_bytes),
        }));
    }
    let checkpoint_delta = FrontierCheckpointDelta {
        source_range: selected.selected_range,
        source_event_count: selected_event_count,
    };
    if checkpoint_delta
        .validate_for_candidate(selected.selected_range.end)
        .is_err()
    {
        return Ok(without_rebuild(FrontierPlanDecision::Terminal {
            reason: FrontierTerminalReason::CheckpointDeltaMismatch,
            evidence: empty_evidence(persisted_frontier, before_units, before_bytes),
        }));
    }
    let candidate_messages = replace_selected_prefix(
        input.messages,
        selected.selected_message_span,
        &fold.encoded_projection,
    )?;
    let selected_messages = input
        .messages
        .get(selected.selected_message_span.start..selected.selected_message_span.end_exclusive)
        .ok_or_else(|| anyhow!("frontier selected message span out of bounds"))?;
    let selected_input_bytes = serde_json::to_vec(selected_messages)?.len();
    let evidence = FrontierDecisionEvidence {
        policy_revision: 1,
        persisted_frontier,
        candidate_frontier: Some(selected.selected_range.end),
        selected_range: Some(selected.selected_range),
        protected_floor: selected.protected_floor,
        selected_frame_count: selected.selected_frame_count,
        selected_input_bytes,
        selected_input_units: selected.selected_units,
        before_request_bytes: before_bytes,
        before_request_units: before_units,
        after_request_bytes: None,
        after_request_units: None,
        remaining_replay_units: selected.remaining_replay_units,
        summary_bytes: fold.delta_bytes,
        summary_units: fold.delta_units,
        projection_bytes: fold.projection_bytes,
        projection_units: fold.projection_units,
    };
    let draft = FrontierCandidateDraft {
        base: input.base.clone(),
        projection_payload: fold.payload,
        encoded_projection: fold.encoded_projection,
        checkpoint_delta,
        candidate_messages,
        evidence,
    };
    draft.validate()?;
    let (protected_messages, required_system_fragments) = protected_content(
        input.frames,
        input.messages,
        selected.selected_frame_count,
        selected.selected_message_span,
    )?;
    match validate_frontier_candidate(FrontierCandidateValidationInput {
        draft,
        before_request: input.before_request,
        envelope: input.envelope,
        context_policy: input.context_policy,
        protected_messages: &protected_messages,
        required_system_fragments: &required_system_fragments,
        keep_recent_target_units: keep_recent,
    })? {
        FrontierCandidateValidationDecision::Valid(draft) => {
            let digest = deterministic_draft_digest(&draft)?;
            Ok(FrontierPlanWithRebuildContext {
                decision: FrontierPlanDecision::Candidate(draft),
                rebuild: Some(FrontierSemanticRebuildContext {
                    base: input.base,
                    projection: input.projection,
                    selected_range: selected.selected_range,
                    selected_message_span: selected.selected_message_span,
                    selected_event_count,
                    source_messages: input.messages.to_vec(),
                    before_request: input.before_request.clone(),
                    envelope: input.envelope.clone(),
                    context_policy: input.context_policy.clone(),
                    frontier_policy: input.frontier_policy,
                    protected_messages,
                    required_system_fragments,
                    remaining_replay_units: selected.remaining_replay_units,
                    deterministic_draft_digest_sha256: digest,
                }),
            })
        }
        FrontierCandidateValidationDecision::Skipped(reason, draft) => {
            Ok(without_rebuild(FrontierPlanDecision::Skipped {
                reason,
                evidence: draft.evidence,
            }))
        }
        FrontierCandidateValidationDecision::Terminal(reason, draft) => {
            Ok(without_rebuild(FrontierPlanDecision::Terminal {
                reason,
                evidence: draft.evidence,
            }))
        }
    }
}

fn without_rebuild(decision: FrontierPlanDecision) -> FrontierPlanWithRebuildContext {
    FrontierPlanWithRebuildContext {
        decision,
        rebuild: None,
    }
}

pub(crate) fn deterministic_draft_digest(draft: &FrontierCandidateDraft) -> Result<String> {
    Ok(format!("{:x}", Sha256::digest(serde_json::to_vec(draft)?)))
}

fn protected_content(
    frames: &[ReplayFrame],
    messages: &[ModelMessage],
    selected_frame_count: usize,
    selected_span: zen_agent_domain::MessageIndexSpan,
) -> Result<(Vec<ModelMessage>, Vec<String>)> {
    let mut protected_indexes = vec![false; messages.len()];
    for frame in frames.iter().skip(selected_frame_count) {
        if frame.is_frontier_eligible() && !frame.coverage.is_invocation_local() {
            continue;
        }
        let Some(span) = frame.message_span else {
            continue;
        };
        if span.end_exclusive > messages.len() {
            return Err(anyhow!("frontier protected message span out of bounds"));
        }
        for protected in &mut protected_indexes[span.start..span.end_exclusive] {
            *protected = true;
        }
    }
    let mut protected_messages = Vec::new();
    let mut required_system_fragments = Vec::new();
    for (index, message) in messages.iter().enumerate() {
        let outside_selected = index < selected_span.start || index >= selected_span.end_exclusive;
        if matches!(message.role, zen_agent_domain::ModelMessageRole::System) && outside_selected {
            required_system_fragments.push(message.content.clone());
        } else if protected_indexes[index]
            && !matches!(message.role, zen_agent_domain::ModelMessageRole::System)
        {
            protected_messages.push(message.clone());
        }
    }
    Ok((protected_messages, required_system_fragments))
}

fn validate_input_alignment(input: &FrontierPlanInput<'_>) -> Result<()> {
    if input.messages != input.before_request.messages.as_slice() {
        return Err(anyhow!("frontier request/message alignment invalid"));
    }
    for frame in input.frames {
        frame.validate()?;
        if frame
            .message_span
            .is_some_and(|span| span.end_exclusive > input.messages.len())
        {
            return Err(anyhow!("frontier frame message span out of bounds"));
        }
    }
    for fact in input.fact_seeds {
        fact.validate()?;
        if !fact_range_is_contiguously_durable(input.frames, fact.source_range) {
            return Err(anyhow!("frontier fact coverage is not durable"));
        }
    }
    let _ = input.context_policy;
    Ok(())
}

fn fact_range_is_contiguously_durable(
    frames: &[ReplayFrame],
    fact_range: zen_agent_domain::SourceSequenceRange,
) -> bool {
    let mut covered_through = None;
    for frame in frames {
        if frame.coverage.is_invocation_local() {
            continue;
        }
        let Some(range) = frame.coverage.durable_range else {
            continue;
        };
        match covered_through {
            None if fact_range.start >= range.start && fact_range.start <= range.end => {
                covered_through = Some(range.end);
            }
            Some(previous_end) if previous_end.checked_add(1) == Some(range.start) => {
                covered_through = Some(range.end);
            }
            Some(_) => return false,
            None => continue,
        }
        if covered_through.is_some_and(|end| end >= fact_range.end) {
            return true;
        }
    }
    false
}

pub(crate) fn replace_selected_prefix(
    messages: &[ModelMessage],
    selected_span: zen_agent_domain::MessageIndexSpan,
    encoded_projection: &str,
) -> Result<Vec<ModelMessage>> {
    selected_span.validate()?;
    if selected_span.end_exclusive > messages.len() {
        return Err(anyhow!("frontier selected message span out of bounds"));
    }
    let mut output = Vec::with_capacity(
        messages
            .len()
            .checked_sub(selected_span.end_exclusive - selected_span.start)
            .and_then(|length| length.checked_add(1))
            .ok_or_else(|| anyhow!("frontier candidate message capacity overflow"))?,
    );
    output.extend_from_slice(&messages[..selected_span.start]);
    output.push(ModelMessage::system(format!(
        "{FRONTIER_MESSAGE_PREFIX}{encoded_projection}"
    )));
    output.extend_from_slice(&messages[selected_span.end_exclusive..]);
    Ok(output)
}

fn inclusive_count(range: zen_agent_domain::SourceSequenceRange) -> Result<usize> {
    let count = range
        .end
        .checked_sub(range.start)
        .and_then(|distance| distance.checked_add(1))
        .ok_or_else(|| anyhow!("frontier event count overflow"))?;
    usize::try_from(count).map_err(|_| anyhow!("frontier event count conversion failed"))
}

fn empty_evidence(
    persisted_frontier: Option<i64>,
    before_request_units: u32,
    before_request_bytes: usize,
) -> FrontierDecisionEvidence {
    FrontierDecisionEvidence {
        policy_revision: 1,
        persisted_frontier,
        candidate_frontier: None,
        selected_range: None,
        protected_floor: None,
        selected_frame_count: 0,
        selected_input_bytes: 0,
        selected_input_units: 0,
        before_request_bytes,
        before_request_units,
        after_request_bytes: None,
        after_request_units: None,
        remaining_replay_units: 0,
        summary_bytes: 0,
        summary_units: 0,
        projection_bytes: 0,
        projection_units: 0,
    }
}
