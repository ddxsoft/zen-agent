use anyhow::Result;
use uuid::Uuid;
use zen_agent_app::{
    assemble_semantic_candidate_for_test, plan_frontier_with_rebuild_context_for_test,
    FrontierPlanInputForTest, SemanticCandidateAssemblyForTest,
};
use zen_agent_domain::{
    ChatCompletionRequest, ContextBudgetEnvelope, ContextBudgetPolicy, FrontierBaseIdentity,
    FrontierFactSection, FrontierFactSeed, FrontierFactSourceKind, FrontierPlanDecision,
    FrontierPlanningPolicy, FrontierProjectionInput, InvocationMessageSpan, MessageIndexSpan,
    ModelMessage, ReplayFrame, ReplayFrameCoverage, ReplayFrameKind, ReplayProtection,
    ReplayProtectionReason, SanitizedFactSeed, SanitizedReferenceSeed, SemanticFoldFallbackReason,
    SemanticRenderInput, SemanticRenderOutput, SessionId, SourceSequenceRange,
};

#[test]
fn trusted_assembler_rebuilds_only_the_summary_and_preserves_authority() -> Result<()> {
    let (deterministic, rebuild) = fixture()?;
    let result = assemble_semantic_candidate_for_test(
        &rebuild,
        deterministic.clone(),
        &semantic_input(rebuild.selected_range),
        SemanticRenderOutput {
            schema_revision: 1,
            summary: "  References [fact:shareable.goal] [fact:shareable.reference]  ".into(),
        },
    )?;
    let SemanticCandidateAssemblyForTest::Accepted(candidate) = result else {
        panic!("safe semantic output must be accepted")
    };
    assert_eq!(candidate.base, deterministic.base);
    assert_eq!(candidate.checkpoint_delta, deterministic.checkpoint_delta);
    assert_eq!(
        candidate.evidence.selected_range,
        deterministic.evidence.selected_range
    );
    assert_eq!(
        candidate.evidence.candidate_frontier,
        deterministic.evidence.candidate_frontier
    );
    assert_eq!(
        candidate.projection_payload.summary.durable_references[0].stable_key,
        "semantic_fold_summary.v1"
    );
    assert_eq!(
        candidate.projection_payload.summary.durable_references[0].value,
        "References [fact:shareable.goal] [fact:shareable.reference]"
    );
    assert!(candidate
        .candidate_messages
        .iter()
        .any(|message| message.content == "current-user"));
    Ok(())
}

#[test]
fn missing_required_fact_marker_returns_exact_deterministic_draft() -> Result<()> {
    let (deterministic, rebuild) = fixture()?;
    let expected = serde_json::to_vec(&deterministic)?;
    let SemanticCandidateAssemblyForTest::Fallback {
        deterministic: returned,
        reason,
    } = assemble_semantic_candidate_for_test(
        &rebuild,
        deterministic,
        &semantic_input(rebuild.selected_range),
        SemanticRenderOutput {
            schema_revision: 1,
            summary: "References [fact:shareable.goal]".into(),
        },
    )?
    else {
        panic!("a semantic candidate missing a required marker must fall back")
    };
    assert_eq!(reason, SemanticFoldFallbackReason::CandidateInvalid);
    assert_eq!(serde_json::to_vec(&returned)?, expected);
    Ok(())
}

#[test]
fn invalid_unsafe_or_oversize_output_returns_exact_deterministic_draft() -> Result<()> {
    for (output, reason) in [
        (
            SemanticRenderOutput {
                schema_revision: 2,
                summary: "valid text".into(),
            },
            SemanticFoldFallbackReason::InvalidSchema,
        ),
        (
            SemanticRenderOutput {
                schema_revision: 1,
                summary: "  \r\n ".into(),
            },
            SemanticFoldFallbackReason::EmptySummary,
        ),
        (
            SemanticRenderOutput {
                schema_revision: 1,
                summary: "authorization: bearer secret".into(),
            },
            SemanticFoldFallbackReason::SecretLikeOutput,
        ),
        (
            SemanticRenderOutput {
                schema_revision: 1,
                summary: r#"{"raw":"payload"}"#.into(),
            },
            SemanticFoldFallbackReason::PayloadShapedOutput,
        ),
        (
            SemanticRenderOutput {
                schema_revision: 1,
                summary: "x".repeat(2_049),
            },
            SemanticFoldFallbackReason::OutputOversize,
        ),
    ] {
        let (deterministic, rebuild) = fixture()?;
        let expected = serde_json::to_vec(&deterministic)?;
        let SemanticCandidateAssemblyForTest::Fallback {
            deterministic,
            reason: actual,
        } = assemble_semantic_candidate_for_test(
            &rebuild,
            deterministic,
            &semantic_input(rebuild.selected_range),
            output,
        )?
        else {
            panic!("invalid output must fall back")
        };
        assert_eq!(actual, reason);
        assert_eq!(serde_json::to_vec(&deterministic)?, expected);
    }
    Ok(())
}

#[test]
fn tampered_authority_and_range_drift_fail_closed_to_original_draft() -> Result<()> {
    let (deterministic, mut rebuild) = fixture()?;
    let expected = serde_json::to_vec(&deterministic)?;
    rebuild.selected_range = SourceSequenceRange::new(1, 6)?;
    let SemanticCandidateAssemblyForTest::Fallback {
        deterministic: returned,
        reason,
    } = assemble_semantic_candidate_for_test(
        &rebuild,
        deterministic.clone(),
        &semantic_input(rebuild.selected_range),
        SemanticRenderOutput {
            schema_revision: 1,
            summary: "safe".into(),
        },
    )?
    else {
        panic!("tampering must fall back")
    };
    assert_eq!(reason, SemanticFoldFallbackReason::RangeDrift);
    assert_eq!(returned, deterministic);
    assert_eq!(serde_json::to_vec(&returned)?, expected);
    Ok(())
}

fn semantic_input(source_range: SourceSequenceRange) -> SemanticRenderInput {
    SemanticRenderInput {
        schema_revision: 1,
        source_range,
        goal: Some(SanitizedFactSeed {
            stable_key: "shareable.goal".into(),
            value: "deterministic goal".into(),
        }),
        constraints: vec![],
        decisions: vec![],
        completed_work: vec![],
        remaining_work: vec![],
        material_outcomes: vec![],
        errors_and_risks: vec![],
        durable_references: vec![SanitizedReferenceSeed {
            stable_key: "shareable.reference".into(),
            reference: "docs/decision.md".into(),
        }],
    }
}

fn fixture() -> Result<(
    zen_agent_domain::FrontierCandidateDraft,
    zen_agent_app::FrontierSemanticRebuildContextForTest,
)> {
    let messages = vec![
        ModelMessage::user("old-1"),
        ModelMessage::assistant("old-2"),
        ModelMessage::user("old-3"),
        ModelMessage::assistant("old-4"),
        ModelMessage::user("old-5"),
        ModelMessage::assistant("old-6"),
        ModelMessage::user("recent-user"),
        ModelMessage::assistant("recent-answer"),
        ModelMessage::user("current-user"),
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
    let facts = vec![
        FrontierFactSeed {
            section: FrontierFactSection::Goal,
            stable_key: "shareable.goal".into(),
            value: "deterministic goal".into(),
            source_range: SourceSequenceRange::new(1, 4)?,
            source_kind: FrontierFactSourceKind::RuntimeEventProjection,
        },
        FrontierFactSeed {
            section: FrontierFactSection::DurableReferences,
            stable_key: "shareable.reference".into(),
            value: "docs/decision.md".into(),
            source_range: SourceSequenceRange::new(1, 4)?,
            source_kind: FrontierFactSourceKind::RuntimeEventProjection,
        },
    ];
    let before_request = ChatCompletionRequest {
        messages: messages.clone(),
        tools: vec![],
    };
    let envelope = ContextBudgetEnvelope {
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
    };
    let context_policy = ContextBudgetPolicy::legacy_default();
    let planned = plan_frontier_with_rebuild_context_for_test(FrontierPlanInputForTest {
        base: FrontierBaseIdentity::Absent {
            session_id: SessionId(Uuid::from_u128(1)),
            workspace_id: "workspace-m5".into(),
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
    })?;
    let FrontierPlanDecision::Candidate(deterministic) = planned.decision else {
        panic!("fixture must produce a deterministic candidate")
    };
    Ok((
        deterministic,
        planned.rebuild.expect("candidate rebuild context"),
    ))
}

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
