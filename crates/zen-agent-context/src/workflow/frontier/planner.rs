use anyhow::{anyhow, Result};
use sha2::{Digest, Sha256};
use zen_agent_domain::{
    ChatCompletionRequest, ContextBudgetEnvelope, ContextBudgetPolicy, FrontierBaseIdentity,
    FrontierCandidateDraft, FrontierCheckpointDelta, FrontierDecisionEvidence, FrontierFactSeed,
    FrontierPlanDecision, FrontierPlanningPolicy, FrontierProjectionInput, FrontierTerminalReason,
    MessageIndexSpan, ModelMessage, ReplayFrame, SourceSequenceRange,
};

use crate::context_planning::estimator::{CharFallbackContextUnitEstimator, ContextUnitEstimator};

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
    // Frozen before folding. A semantic renderer cannot introduce new seeds.
    selected_facts: Vec<FrontierFactSeed>,
}

impl FrontierSemanticRebuildContext {
    pub fn selected_facts(&self) -> &[FrontierFactSeed] {
        &self.selected_facts
    }

    pub fn verifies(&self, draft: &FrontierCandidateDraft) -> bool {
        let Ok(fold) = fold_frontier_summary(FrontierFoldInput {
            base_identity: self.base.clone(),
            base: self.projection.clone(),
            selected_range: self.selected_range,
            selected_event_count: self.selected_event_count,
            facts: self.selected_facts.clone(),
            policy: self.frontier_policy,
        }) else {
            return false;
        };
        fold.payload == draft.projection_payload
            && fold.encoded_projection == draft.encoded_projection
            && self.before_request.messages == self.source_messages
            && replace_selected_prefix(
                &self.source_messages,
                self.selected_message_span,
                &fold.encoded_projection,
            )
            .is_ok_and(|messages| messages == draft.candidate_messages)
    }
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
    plan_with_replay(input, None)
}

/// Production projects only the prefix chosen by the same planner that will
/// validate the draft. Keep those exact seeds for the optional renderer.
#[doc(hidden)]
pub fn plan_frontier_from_replay(
    input: FrontierPlanInput<'_>,
    events: &[zen_agent_domain::RuntimeEventRecord],
) -> Result<(FrontierPlanWithRebuildContext, Vec<FrontierFactSeed>)> {
    let mut seeds = Vec::new();
    let planned = plan_with_replay(input, Some((events, &mut seeds)))?;
    Ok((planned, seeds))
}

fn plan_with_replay(
    input: FrontierPlanInput<'_>,
    replay: Option<(
        &[zen_agent_domain::RuntimeEventRecord],
        &mut Vec<FrontierFactSeed>,
    )>,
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

    let seeds = if let Some((events, seeds)) = replay {
        if events
            .iter()
            .any(|event| &event.session_id != input.base.session_workspace().0)
        {
            return Err(super::SemanticFactProjectionError::InvalidRange.into());
        }
        let range = selected.selected_range;
        let mut covered = events
            .iter()
            .filter(|e| (range.start..=range.end).contains(&e.sequence_no));
        if !(range.start..=range.end).all(|n| {
            covered
                .next()
                .is_some_and(|e| e.sequence_no == n && super::semantic_facts::valid_fact_event(e))
        }) || covered.next().is_some()
        {
            return Err(super::SemanticFactProjectionError::InvalidRange.into());
        }
        *seeds = super::project_semantic_fact_seeds(events, selected.selected_range)?;
        validate_fact_alignment(input.frames, seeds)?;
        seeds.as_slice()
    } else {
        input.fact_seeds
    };
    let facts = seeds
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
        facts: facts.clone(),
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
                    selected_facts: facts,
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

pub fn deterministic_draft_digest(draft: &FrontierCandidateDraft) -> Result<String> {
    Ok(format!("{:x}", Sha256::digest(serde_json::to_vec(draft)?)))
}

fn protected_content(
    frames: &[ReplayFrame],
    messages: &[ModelMessage],
    selected_frame_count: usize,
    selected_span: zen_agent_domain::MessageIndexSpan,
) -> Result<(Vec<ModelMessage>, Vec<String>)> {
    // Production can supply only one frame. Every message outside that
    // frame, including an unframed live tool exchange, remains mandatory.
    for frame in frames.iter().skip(selected_frame_count) {
        if frame
            .message_span
            .is_some_and(|span| span.start < selected_span.end_exclusive)
        {
            return Err(anyhow!("frontier overlaps retained messages"));
        }
    }
    let mut protected_messages = Vec::new();
    let mut required_system_fragments = Vec::new();
    for (index, message) in messages.iter().enumerate() {
        let outside_selected = index < selected_span.start || index >= selected_span.end_exclusive;
        if matches!(message.role, zen_agent_domain::ModelMessageRole::System) && outside_selected {
            required_system_fragments.push(message.content.clone());
        } else if outside_selected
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
    validate_fact_alignment(input.frames, input.fact_seeds)
}

fn validate_fact_alignment(frames: &[ReplayFrame], seeds: &[FrontierFactSeed]) -> Result<()> {
    for fact in seeds {
        fact.validate()?;
        if !fact_range_is_contiguously_durable(frames, fact.source_range) {
            return Err(anyhow!("frontier fact coverage is not durable"));
        }
    }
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

pub fn replace_selected_prefix(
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

#[cfg(test)]
mod tests {
    use super::{plan_frontier, FrontierPlanInput};
    use anyhow::Result;
    use uuid::Uuid;
    use zen_agent_domain::{
        ChatCompletionRequest, ContextBudgetEnvelope, ContextBudgetPolicy,
        DeterministicFoldSummaryV1, FrontierBaseIdentity, FrontierFact, FrontierFactSection,
        FrontierFactSeed, FrontierFactSourceKind, FrontierPlanDecision, FrontierPlanningPolicy,
        FrontierProjectionInput, FrontierProjectionPayloadV1, InvocationMessageSpan,
        MessageIndexSpan, ModelMessage, ModelMessageRole, ReplayFrame, ReplayFrameCoverage,
        ReplayFrameKind, ReplayProtection, ReplayProtectionReason, SessionContextProjectionId,
        SessionId, SourceSequenceRange, FRONTIER_SUMMARY_SCHEMA_VERSION,
    };

    fn frame(
        start: i64,
        end: i64,
        message_start: usize,
        message_end: usize,
        protection: ReplayProtection,
    ) -> Result<ReplayFrame> {
        Ok(ReplayFrame {
            coverage: ReplayFrameCoverage::durable_only(SourceSequenceRange::new(start, end)?),
            kind: ReplayFrameKind::CompletedTurn,
            estimated_units: 100,
            protection,
            message_span: Some(MessageIndexSpan::new(message_start, message_end)?),
        })
    }

    fn envelope() -> ContextBudgetEnvelope {
        ContextBudgetEnvelope {
            provider_window_units: 2_000,
            effective_window_units: 2_000,
            requested_output_units: 500,
            output_reserve_units: 500,
            provider_input_capacity_units: 1_500,
            tool_schema_reserve_units: 0,
            protocol_overhead_units: 20,
            safety_margin_units: 0,
            hard_input_limit_units: 1_000,
            candidate_capacity_units: 980,
            soft_trigger_units: 500,
            estimator_revision: 1,
            degraded_reason: None,
        }
    }

    fn fact(key: &str, value: &str, start: i64, end: i64) -> Result<FrontierFactSeed> {
        Ok(FrontierFactSeed {
            section: FrontierFactSection::Goal,
            stable_key: key.to_owned(),
            value: value.to_owned(),
            source_range: SourceSequenceRange::new(start, end)?,
            source_kind: FrontierFactSourceKind::AssistantMessage,
        })
    }

    fn plan(
        base: FrontierBaseIdentity,
        projection: FrontierProjectionInput,
        frames: &[ReplayFrame],
        messages: &[ModelMessage],
        facts: &[FrontierFactSeed],
    ) -> Result<FrontierPlanDecision> {
        let before_request = ChatCompletionRequest {
            messages: messages.to_vec(),
            tools: Vec::new(),
        };
        let envelope = envelope();
        let context_policy = ContextBudgetPolicy::legacy_default();
        plan_frontier(FrontierPlanInput {
            base,
            projection,
            frames,
            messages,
            fact_seeds: facts,
            before_request: &before_request,
            envelope: &envelope,
            context_policy: &context_policy,
            frontier_policy: FrontierPlanningPolicy::v0191_default(),
        })
    }

    #[test]
    fn low_pressure_returns_before_projecting_unsafe_replay_facts() -> Result<()> {
        let session_id = SessionId(Uuid::from_u128(1));
        let events = [zen_agent_domain::RuntimeEventRecord {
            event_id: zen_agent_domain::RuntimeEventId(Uuid::from_u128(2)),
            session_id: session_id.clone(),
            sequence_no: 1,
            event_kind: zen_agent_domain::RuntimeEventKind::UserPromptSubmitted,
            payload_json: serde_json::json!({"prompt_text": "never log password=synthetic"})
                .to_string(),
            recorded_at: time::OffsetDateTime::UNIX_EPOCH,
        }];
        let before_request = ChatCompletionRequest {
            messages: vec![
                ModelMessage::user("never log password=synthetic"),
                ModelMessage::user("next"),
            ],
            tools: Vec::new(),
        };
        let mut frames = [frame(1, 1, 0, 1, ReplayProtection::Foldable)?];
        let envelope = envelope();
        let context_policy = ContextBudgetPolicy::legacy_default();
        let plan = |frames: &[ReplayFrame], events: &[zen_agent_domain::RuntimeEventRecord]| {
            super::plan_frontier_from_replay(
                FrontierPlanInput {
                    base: FrontierBaseIdentity::Absent {
                        session_id: session_id.clone(),
                        workspace_id: "workspace".to_owned(),
                        bootstrap_start_sequence_no: 1,
                    },
                    projection: FrontierProjectionInput::Absent,
                    frames,
                    messages: &before_request.messages,
                    fact_seeds: &[],
                    before_request: &before_request,
                    envelope: &envelope,
                    context_policy: &context_policy,
                    frontier_policy: FrontierPlanningPolicy::v0191_default(),
                },
                events,
            )
        };
        let (planned, seeds) = plan(&frames, &events)?;
        assert!(matches!(
            planned.decision,
            FrontierPlanDecision::Skipped {
                reason: zen_agent_domain::FrontierSkipReason::NotTriggered,
                ..
            }
        ));
        assert!(seeds.is_empty());
        frames[0].estimated_units = 301;
        let mut foreign = events.clone();
        foreign[0].session_id = SessionId(Uuid::from_u128(3));
        foreign[0].payload_json = serde_json::json!({"prompt_text":"never deploy"}).to_string();
        assert!(plan(&frames, &foreign).is_err());
        let error = plan(&frames, &events)
            .err()
            .expect("pressure must trigger projection");
        assert_eq!(
            error.downcast_ref::<super::super::SemanticFactProjectionError>(),
            Some(&super::super::SemanticFactProjectionError::UnsafeConstraint)
        );
        Ok(())
    }

    #[test]
    fn planner_returns_identical_candidate_for_identical_complete_input() -> Result<()> {
        let messages = vec![
            ModelMessage::user("old user 1"),
            ModelMessage::assistant("old answer 1"),
            ModelMessage::user("old user 2"),
            ModelMessage::assistant("old answer 2"),
            ModelMessage::user("old user 3"),
            ModelMessage::assistant("old answer 3"),
            ModelMessage::user("protected current user"),
            ModelMessage::assistant("protected recent answer"),
            ModelMessage::user("current invocation user"),
        ];
        let frames = vec![
            frame(1, 2, 0, 2, ReplayProtection::Foldable)?,
            frame(3, 4, 2, 4, ReplayProtection::Foldable)?,
            frame(5, 6, 4, 6, ReplayProtection::Foldable)?,
            frame(
                7,
                8,
                6,
                8,
                ReplayProtection::Protected(ReplayProtectionReason::RecentCompleteExchange),
            )?,
            ReplayFrame {
                coverage: ReplayFrameCoverage::invocation_only(InvocationMessageSpan::new(0, 1)?),
                kind: ReplayFrameKind::CurrentInput,
                estimated_units: 10,
                protection: ReplayProtection::Protected(ReplayProtectionReason::CurrentUser),
                message_span: Some(MessageIndexSpan::new(8, 9)?),
            },
        ];
        let facts = vec![FrontierFactSeed {
            section: FrontierFactSection::Goal,
            stable_key: "goal".to_owned(),
            value: "ship deterministic frontier".to_owned(),
            source_range: SourceSequenceRange::new(1, 4)?,
            source_kind: FrontierFactSourceKind::AssistantMessage,
        }];
        let before_request = ChatCompletionRequest {
            messages: messages.clone(),
            tools: Vec::new(),
        };
        let envelope = envelope();
        let context_policy = ContextBudgetPolicy::legacy_default();
        let build_input = || FrontierPlanInput {
            base: FrontierBaseIdentity::Absent {
                session_id: SessionId(Uuid::from_u128(1)),
                workspace_id: "workspace-m2".to_owned(),
                bootstrap_start_sequence_no: 1,
            },
            projection: FrontierProjectionInput::Absent,
            frames: &frames,
            messages: &messages,
            fact_seeds: &facts,
            before_request: &before_request,
            envelope: &envelope,
            context_policy: &context_policy,
            frontier_policy: FrontierPlanningPolicy::v0191_default(),
        };
        let first = plan_frontier(build_input())?;
        let second = plan_frontier(build_input())?;
        assert_eq!(first, second);
        let FrontierPlanDecision::Candidate(candidate) = first else {
            panic!("expected deterministic candidate");
        };
        assert_eq!(candidate.projection_payload.source_last_sequence_no, 4);
        assert_eq!(
            candidate.checkpoint_delta.source_range,
            SourceSequenceRange::new(1, 4)?
        );
        assert_eq!(
            candidate.candidate_messages.first().unwrap().role,
            ModelMessageRole::System
        );
        assert!(candidate
            .candidate_messages
            .iter()
            .any(|message| message.content == "protected current user"));
        Ok(())
    }

    #[test]
    fn present_base_advances_exactly_and_keeps_cumulative_coverage() -> Result<()> {
        let mut summary = DeterministicFoldSummaryV1::empty();
        summary.goal.push(FrontierFact {
            stable_key: "base".to_owned(),
            value: "persisted".to_owned(),
            source_range: SourceSequenceRange::new(1, 2)?,
        });
        let payload = FrontierProjectionPayloadV1 {
            schema_version: FRONTIER_SUMMARY_SCHEMA_VERSION,
            source_first_sequence_no: 1,
            source_last_sequence_no: 2,
            source_event_count: 2,
            summary,
        };
        let base = FrontierBaseIdentity::Present {
            session_id: SessionId(Uuid::from_u128(1)),
            workspace_id: "workspace-m2".to_owned(),
            projection_id: SessionContextProjectionId(Uuid::from_u128(2)),
            through_sequence_no: 2,
            source_first_sequence_no: 1,
            source_event_count: 2,
        };
        let messages = (0..8)
            .map(|index| ModelMessage::user(format!("message-{index}")))
            .collect::<Vec<_>>();
        let frames = vec![
            frame(3, 4, 0, 2, ReplayProtection::Foldable)?,
            frame(5, 6, 2, 4, ReplayProtection::Foldable)?,
            frame(7, 8, 4, 6, ReplayProtection::Foldable)?,
            frame(
                9,
                10,
                6,
                8,
                ReplayProtection::Protected(ReplayProtectionReason::RecentCompleteExchange),
            )?,
        ];
        let FrontierPlanDecision::Candidate(candidate) = plan(
            base,
            FrontierProjectionInput::DeterministicV1(payload),
            &frames,
            &messages,
            &[fact("next", "advance", 3, 6)?],
        )?
        else {
            panic!("expected candidate");
        };
        assert_eq!(candidate.projection_payload.source_first_sequence_no, 1);
        assert_eq!(candidate.projection_payload.source_last_sequence_no, 6);
        assert_eq!(candidate.projection_payload.source_event_count, 6);
        assert_eq!(candidate.checkpoint_delta.source_event_count, 4);
        assert_eq!(candidate.evidence.persisted_frontier, Some(2));
        Ok(())
    }

    #[test]
    fn facts_beyond_prefix_are_excluded_and_protected_messages_stay_exact() -> Result<()> {
        let messages = vec![
            ModelMessage::user("old-1"),
            ModelMessage::assistant("old-2"),
            ModelMessage::user("old-3"),
            ModelMessage::assistant("old-4"),
            ModelMessage::user("older-protected-1"),
            ModelMessage::assistant("older-protected-2"),
            ModelMessage::user("protected-current"),
            ModelMessage::assistant("protected-answer"),
            ModelMessage::user("current-invocation"),
        ];
        let frames = vec![
            frame(1, 2, 0, 2, ReplayProtection::Foldable)?,
            frame(3, 4, 2, 4, ReplayProtection::Foldable)?,
            frame(5, 6, 4, 6, ReplayProtection::Foldable)?,
            frame(
                7,
                8,
                6,
                8,
                ReplayProtection::Protected(ReplayProtectionReason::RecentCompleteExchange),
            )?,
            ReplayFrame {
                coverage: ReplayFrameCoverage::invocation_only(InvocationMessageSpan::new(0, 1)?),
                kind: ReplayFrameKind::CurrentInput,
                estimated_units: 10,
                protection: ReplayProtection::Protected(ReplayProtectionReason::CurrentUser),
                message_span: Some(MessageIndexSpan::new(8, 9)?),
            },
        ];
        let FrontierPlanDecision::Candidate(candidate) = plan(
            FrontierBaseIdentity::Absent {
                session_id: SessionId(Uuid::from_u128(1)),
                workspace_id: "workspace-m2".to_owned(),
                bootstrap_start_sequence_no: 1,
            },
            FrontierProjectionInput::Absent,
            &frames,
            &messages,
            &[
                fact("selected", "included", 1, 4)?,
                fact("future", "must-not-enter", 5, 6)?,
            ],
        )?
        else {
            panic!("expected candidate");
        };
        assert!(candidate.encoded_projection.contains("included"));
        assert!(!candidate.encoded_projection.contains("must-not-enter"));
        assert_eq!(&candidate.candidate_messages[1..], &messages[4..]);
        let evidence = serde_json::to_string(&candidate.evidence)?;
        for forbidden in ["included", "protected-current", "must-not-enter"] {
            assert!(!evidence.contains(forbidden));
        }
        Ok(())
    }

    #[test]
    fn canonical_fact_permutations_produce_identical_candidate() -> Result<()> {
        let messages = (0..8)
            .map(|index| ModelMessage::user(format!("message-{index}")))
            .collect::<Vec<_>>();
        let frames = vec![
            frame(1, 2, 0, 2, ReplayProtection::Foldable)?,
            frame(3, 4, 2, 4, ReplayProtection::Foldable)?,
            frame(5, 6, 4, 6, ReplayProtection::Foldable)?,
            frame(
                7,
                8,
                6,
                8,
                ReplayProtection::Protected(ReplayProtectionReason::RecentCompleteExchange),
            )?,
        ];
        let base = || FrontierBaseIdentity::Absent {
            session_id: SessionId(Uuid::from_u128(1)),
            workspace_id: "workspace-m2".to_owned(),
            bootstrap_start_sequence_no: 1,
        };
        let first_facts = vec![fact("zeta", "last", 1, 2)?, fact("alpha", "first", 3, 4)?];
        let second_facts = vec![first_facts[1].clone(), first_facts[0].clone()];
        assert_eq!(
            plan(
                base(),
                FrontierProjectionInput::Absent,
                &frames,
                &messages,
                &first_facts,
            )?,
            plan(
                base(),
                FrontierProjectionInput::Absent,
                &frames,
                &messages,
                &second_facts,
            )?
        );
        Ok(())
    }

    #[test]
    fn invalid_message_alignment_and_out_of_bounds_spans_fail_closed() -> Result<()> {
        let messages = vec![ModelMessage::user("one"), ModelMessage::assistant("two")];
        let frames = vec![frame(1, 2, 0, 3, ReplayProtection::Foldable)?];
        let result = plan(
            FrontierBaseIdentity::Absent {
                session_id: SessionId(Uuid::from_u128(1)),
                workspace_id: "workspace-m2".to_owned(),
                bootstrap_start_sequence_no: 1,
            },
            FrontierProjectionInput::Absent,
            &frames,
            &messages,
            &[fact("goal", "safe", 1, 2)?],
        );
        assert!(result.is_err());

        let gap_messages = vec![
            ModelMessage::user("one"),
            ModelMessage::assistant("two"),
            ModelMessage::user("three"),
            ModelMessage::assistant("four"),
        ];
        let gap_frames = vec![
            frame(1, 2, 0, 2, ReplayProtection::Foldable)?,
            frame(4, 5, 2, 4, ReplayProtection::Foldable)?,
        ];
        let gap_result = plan(
            FrontierBaseIdentity::Absent {
                session_id: SessionId(Uuid::from_u128(1)),
                workspace_id: "workspace-m2".to_owned(),
                bootstrap_start_sequence_no: 1,
            },
            FrontierProjectionInput::Absent,
            &gap_frames,
            &gap_messages,
            &[fact("gap", "must reject", 1, 5)?],
        );
        assert!(gap_result.is_err());
        Ok(())
    }
}
