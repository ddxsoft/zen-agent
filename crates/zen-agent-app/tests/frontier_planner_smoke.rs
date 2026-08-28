use anyhow::Result;
use uuid::Uuid;
use zen_agent_app::{plan_frontier_for_test, FrontierPlanInputForTest};
use zen_agent_domain::{
    ChatCompletionRequest, ContextBudgetEnvelope, ContextBudgetPolicy, DeterministicFoldSummaryV1,
    FrontierBaseIdentity, FrontierFact, FrontierFactSection, FrontierFactSeed,
    FrontierFactSourceKind, FrontierPlanDecision, FrontierPlanningPolicy, FrontierProjectionInput,
    FrontierProjectionPayloadV1, InvocationMessageSpan, MessageIndexSpan, ModelMessage,
    ModelMessageRole, ReplayFrame, ReplayFrameCoverage, ReplayFrameKind, ReplayProtection,
    ReplayProtectionReason, SessionContextProjectionId, SessionId, SourceSequenceRange,
    FRONTIER_SUMMARY_SCHEMA_VERSION,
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
    plan_frontier_for_test(FrontierPlanInputForTest {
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
    let build_input = || FrontierPlanInputForTest {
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
    let first = plan_frontier_for_test(build_input())?;
    let second = plan_frontier_for_test(build_input())?;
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
