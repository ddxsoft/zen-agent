use anyhow::Result;
use uuid::Uuid;
use zen_agent_app::{
    semantic_fold_evaluation_from_execution_result_for_test, SemanticAttemptTelemetry,
    SemanticFoldExecutionResult,
};
use zen_agent_domain::{
    DeterministicFoldSummaryV1, FrontierBaseIdentity, FrontierCandidateDraft,
    FrontierCheckpointDelta, FrontierDecisionEvidence, FrontierFact, FrontierProjectionPayloadV1,
    ModelMessage, SanitizedFactSeed, SemanticCostState, SemanticDataClass,
    SemanticFoldAttemptState, SemanticFoldEvaluation, SemanticFoldFallbackReason,
    SemanticOutboundEvidence, SemanticPolicyDecision, SemanticRenderInput, SessionId,
    SourceSequenceRange, FRONTIER_SUMMARY_SCHEMA_VERSION, SEMANTIC_RENDER_SCHEMA_REVISION,
};

#[derive(serde::Deserialize)]
struct SafetyCase {
    input: String,
}

#[test]
fn execution_result_is_the_single_source_for_not_evaluated_denied_success_and_fallback(
) -> Result<()> {
    let draft = draft()?;
    let base = |state, reason| SemanticFoldExecutionResult {
        selected_draft: draft.clone(),
        attempt_state: state,
        fallback_reason: reason,
        outbound: None,
        telemetry: None,
        semantic_provider_call_count: 0,
    };
    assert_eq!(
        semantic_fold_evaluation_from_execution_result_for_test(&base(
            SemanticFoldAttemptState::NotEvaluated,
            Some(SemanticFoldFallbackReason::Disabled),
        )),
        SemanticFoldEvaluation::NotEvaluated
    );
    assert!(matches!(
        semantic_fold_evaluation_from_execution_result_for_test(&base(
            SemanticFoldAttemptState::PreflightDenied,
            Some(SemanticFoldFallbackReason::ClassificationDenied),
        )),
        SemanticFoldEvaluation::Evaluated {
            attempt_state: SemanticFoldAttemptState::PreflightDenied,
            outbound: None,
            ..
        }
    ));

    let success = SemanticFoldExecutionResult {
        selected_draft: draft.clone(),
        attempt_state: SemanticFoldAttemptState::Succeeded,
        fallback_reason: None,
        outbound: Some(outbound("semantic source fact")?),
        telemetry: Some(SemanticAttemptTelemetry {
            input_tokens: 40,
            output_tokens: 8,
            total_tokens: 48,
            latency_micros: 100,
            estimated_cost_micros: Some(12),
            cost_state: SemanticCostState::Estimated,
            cost_currency: Some("USD".into()),
        }),
        semantic_provider_call_count: 1,
    };
    let evaluated = semantic_fold_evaluation_from_execution_result_for_test(&success);
    assert!(matches!(
        evaluated,
        SemanticFoldEvaluation::Evaluated {
            attempt_state: SemanticFoldAttemptState::Succeeded,
            total_tokens: Some(48),
            estimated_cost_micros: Some(12),
            ..
        }
    ));

    let fallback = SemanticFoldExecutionResult {
        attempt_state: SemanticFoldAttemptState::FellBack,
        fallback_reason: Some(SemanticFoldFallbackReason::ProviderFailure),
        semantic_provider_call_count: 1,
        ..base(
            SemanticFoldAttemptState::FellBack,
            Some(SemanticFoldFallbackReason::ProviderFailure),
        )
    };
    assert!(matches!(
        semantic_fold_evaluation_from_execution_result_for_test(&fallback),
        SemanticFoldEvaluation::Evaluated {
            fallback_reason: Some(SemanticFoldFallbackReason::ProviderFailure),
            ..
        }
    ));
    Ok(())
}

#[test]
fn internal_semantic_evidence_contains_only_digest_and_bounded_metadata() -> Result<()> {
    let cases: Vec<SafetyCase> = serde_json::from_str(include_str!(
        "../../../scripts/fixtures/v0192-m4-context-evidence-safety-corpus.json"
    ))?;
    for case in cases {
        let result = match outbound(&case.input) {
            Ok(outbound) => SemanticFoldExecutionResult {
                selected_draft: draft()?,
                attempt_state: SemanticFoldAttemptState::Succeeded,
                fallback_reason: None,
                outbound: Some(outbound),
                telemetry: Some(SemanticAttemptTelemetry {
                    input_tokens: 1,
                    output_tokens: 1,
                    total_tokens: 2,
                    latency_micros: 1,
                    estimated_cost_micros: None,
                    cost_state: SemanticCostState::UnknownRate,
                    cost_currency: None,
                }),
                semantic_provider_call_count: 1,
            },
            Err(_) => SemanticFoldExecutionResult {
                selected_draft: draft()?,
                attempt_state: SemanticFoldAttemptState::PreflightDenied,
                fallback_reason: Some(SemanticFoldFallbackReason::ClassificationDenied),
                outbound: None,
                telemetry: None,
                semantic_provider_call_count: 0,
            },
        };
        let dispatched = result.outbound.is_some();
        let encoded = serde_json::to_string(
            &semantic_fold_evaluation_from_execution_result_for_test(&result),
        )?;
        assert_eq!(encoded.contains("content_digest_sha256"), dispatched);
        assert!(!encoded.contains(&case.input), "leaked safety corpus input");
    }
    Ok(())
}

fn outbound(value: &str) -> Result<SemanticOutboundEvidence> {
    let input = SemanticRenderInput {
        schema_revision: SEMANTIC_RENDER_SCHEMA_REVISION,
        source_range: SourceSequenceRange::new(1, 4)?,
        goal: Some(SanitizedFactSeed {
            stable_key: "shareable.goal".into(),
            value: value.into(),
        }),
        constraints: vec![],
        decisions: vec![],
        completed_work: vec![],
        remaining_work: vec![],
        material_outcomes: vec![],
        errors_and_risks: vec![],
        durable_references: vec![],
    };
    Ok(SemanticOutboundEvidence::from_preflight(
        &input,
        &[SemanticDataClass::ShareableFact],
        SemanticPolicyDecision::Allow,
        1,
    )?)
}

fn draft() -> Result<FrontierCandidateDraft> {
    let range = SourceSequenceRange::new(1, 4)?;
    let mut summary = DeterministicFoldSummaryV1::empty();
    summary.durable_references.push(FrontierFact {
        stable_key: "semantic_fold_summary.v1".into(),
        value: "safe compact result".into(),
        source_range: range,
    });
    let payload = FrontierProjectionPayloadV1 {
        schema_version: FRONTIER_SUMMARY_SCHEMA_VERSION,
        source_first_sequence_no: 1,
        source_last_sequence_no: 4,
        source_event_count: 4,
        summary,
    };
    let encoded_projection = serde_json::to_string(&payload)?;
    let projection_bytes = encoded_projection.len();
    let draft = FrontierCandidateDraft {
        base: FrontierBaseIdentity::Absent {
            session_id: SessionId(Uuid::from_u128(1)),
            workspace_id: "workspace-m5".into(),
            bootstrap_start_sequence_no: 1,
        },
        projection_payload: payload,
        encoded_projection,
        checkpoint_delta: FrontierCheckpointDelta {
            source_range: range,
            source_event_count: 4,
        },
        candidate_messages: vec![ModelMessage::system("frontier")],
        evidence: FrontierDecisionEvidence {
            policy_revision: 1,
            persisted_frontier: None,
            candidate_frontier: Some(4),
            selected_range: Some(range),
            protected_floor: None,
            selected_frame_count: 2,
            selected_input_bytes: 1000,
            selected_input_units: 500,
            before_request_bytes: 2000,
            before_request_units: 700,
            after_request_bytes: Some(1000),
            after_request_units: Some(400),
            remaining_replay_units: 100,
            summary_bytes: 100,
            summary_units: 25,
            projection_bytes,
            projection_units: 100,
        },
    };
    draft.validate()?;
    Ok(draft)
}
