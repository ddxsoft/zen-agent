#[allow(dead_code)]
#[path = "support/v0192_m5_semantic.rs"]
mod semantic_support;

use anyhow::Result;
use async_trait::async_trait;
use time::OffsetDateTime;
use zen_agent_app::{
    evaluate_final_hard_limit_for_test, execute_semantic_fold_for_test, merge_recall_fusion_shadow,
    plan_normalized_memory_recall, semantic_fold_evaluation_from_execution_result_for_test,
    SemanticAttemptRegistry,
};
use zen_agent_domain::{
    AssemblyEvidence, BudgetEvidence, CalibrationAttemptState, CalibrationEstimateDecisionReason,
    CalibrationEvaluation, CalibrationEvidence, CalibrationProductionPath, CalibrationRolloutMode,
    CalibrationRuntimeDecisionReason, ContextBudgetEnvelope, ContextControlEvidenceV2,
    ContextDecisionReason, ContextDecisionReasonCount, ContextPlanningRuntimeMode,
    ContextPolicySource, EvidencePressureState, FinalGuardEvaluation, FinalGuardReason,
    FinalGuardState, FrontierCasOutcome, FrontierEvidence, FrontierMessageSelection,
    FrontierRuntimeMode, FrontierRuntimePolicySource, FrontierRuntimeResolutionReason,
    MemoryIdentity, MemoryRecallQuery, MemoryRecord, MemoryScope, RecallChannel,
    RecallChannelBatch, RecallChannelHit, RecallChannelRequest, RecallDecisionReason,
    RecallEvidence, RecallFusionReasonCount, RecallProductionPath, RecallRolloutMode,
    RecallRuntimeDecisionReason, RecallScoringPolicyV1, ReductionApplyMode, ReductionEvidence,
    ReductionInvocationKind, ReductionSkipReason, SemanticFoldEvaluation,
    SemanticFoldFallbackReason, SemanticFoldRuntimeConfig,
    CONTEXT_CONTROL_EVIDENCE_SCHEMA_REVISION, CONTEXT_CONTROL_EVIDENCE_SECTION_REVISION,
};
use zen_agent_ports::{
    ModelAttemptContext, ModelRouteDescriptor, SemanticRenderPortResult, SemanticRendererPort,
};

struct PanicRenderer;

#[async_trait]
impl SemanticRendererPort for PanicRenderer {
    fn route(&self) -> ModelRouteDescriptor {
        semantic_support::route()
    }

    async fn render(
        &self,
        _request: zen_agent_domain::ChatCompletionRequest,
        _expected_route: &zen_agent_domain::SemanticRouteIdentity,
        _attempt: &ModelAttemptContext,
    ) -> Result<SemanticRenderPortResult> {
        panic!("M6 integrated qualification must not dispatch a Provider request")
    }
}

#[tokio::test]
async fn offline_truth_chain_fuses_identity_and_preserves_guarded_evidence() -> Result<()> {
    let (query, fusion) = fused_recall_fixture();
    let outcome = plan_normalized_memory_recall(
        &query,
        fusion,
        &[],
        &[],
        &RecallScoringPolicyV1::release_default(),
    )?;
    assert_eq!(outcome.results.len(), 1);
    assert_eq!(
        outcome.diagnostics.adapter_path.as_str(),
        "hybrid_vector_fts"
    );
    assert_eq!(
        outcome
            .results
            .first()
            .and_then(|result| result.score_breakdown.as_ref())
            .expect("normalized score breakdown")
            .scoring_version,
        zen_agent_domain::RECALL_SCORING_REVISION_V1
    );

    let (deterministic, rebuild, facts) = semantic_support::fixture()?;
    let immutable_truth = serde_json::to_vec(&deterministic)?;
    let result = execute_semantic_fold_for_test(
        &SemanticFoldRuntimeConfig::default(),
        Some(&PanicRenderer),
        &semantic_support::SemanticTestStore::new(semantic_support::StoreMode::Normal),
        None,
        "workspace-m5",
        "m6-offline-truth-chain",
        &rebuild,
        deterministic,
        &facts,
        &mut SemanticAttemptRegistry::default(),
    )
    .await?;
    assert_eq!(serde_json::to_vec(&result.selected_draft)?, immutable_truth);
    assert_eq!(result.semantic_provider_call_count, 0);

    let guard = evaluate_final_hard_limit_for_test(640, envelope(), 0, 0);
    assert_eq!(guard.state, "safe");
    assert_eq!(guard.reason, "within_hard_limit");

    let evidence = evidence(
        SemanticFoldEvaluation::NotEvaluated,
        2,
        outcome.diagnostics.candidate_count,
        outcome.diagnostics.selected_count,
    );
    evidence.validate()?;
    assert!(evidence.frontier.final_guard_required);
    assert_eq!(evidence.frontier.cas_outcome, FrontierCasOutcome::Advanced);
    assert_eq!(evidence.frontier.projection_through_sequence_no, Some(6));
    Ok(())
}

#[tokio::test]
async fn semantic_failure_is_typed_and_keeps_deterministic_truth() -> Result<()> {
    let (deterministic, rebuild, facts) = semantic_support::fixture()?;
    let immutable_truth = serde_json::to_vec(&deterministic)?;
    let mut config = semantic_support::config(false);
    config.route_allowlist[0].data_processing_policy_id.clear();
    let result = execute_semantic_fold_for_test(
        &config,
        Some(&PanicRenderer),
        &semantic_support::SemanticTestStore::new(semantic_support::StoreMode::Normal),
        None,
        "workspace-m5",
        "m6-semantic-failure",
        &rebuild,
        deterministic,
        &facts,
        &mut SemanticAttemptRegistry::default(),
    )
    .await?;

    assert_eq!(result.semantic_provider_call_count, 0);
    assert_eq!(
        result.fallback_reason,
        Some(SemanticFoldFallbackReason::PolicyMissing)
    );
    assert_eq!(serde_json::to_vec(&result.selected_draft)?, immutable_truth);

    let semantic = semantic_fold_evaluation_from_execution_result_for_test(&result);
    assert!(matches!(
        semantic,
        SemanticFoldEvaluation::Evaluated {
            fallback_reason: Some(SemanticFoldFallbackReason::PolicyMissing),
            ..
        }
    ));
    let evidence = evidence(semantic, 2, 2, 1);
    evidence.validate()?;
    assert!(evidence.frontier.final_guard_required);
    assert_eq!(evidence.budget.final_guard, evidence.reduction.final_guard);
    Ok(())
}

fn fused_recall_fixture() -> (MemoryRecallQuery, zen_agent_app::RecallFusionShadowOutput) {
    let query = MemoryRecallQuery {
        owner_id: zen_agent_domain::UserId::local_single_user(),
        workspace_id: "workspace-m6".to_owned(),
        session_id: None,
        scopes: vec![MemoryScope::Workspace],
        external_scope: None,
        prompt: "preserve qualified decision".to_owned(),
        limit: 4,
        char_budget: 1_024,
        min_score: Some(1),
        now: OffsetDateTime::UNIX_EPOCH,
    };
    let record = MemoryRecord::new_workspace(
        query.workspace_id.clone(),
        "qualified decision".to_owned(),
        "preserve the immutable truth chain".to_owned(),
        query.now,
    );
    let identity = MemoryIdentity(record.memory_id.clone());
    let request = RecallChannelRequest::for_query(query.clone());
    let mut batches = vec![
        RecallChannelBatch {
            channel: RecallChannel::Fts,
            hits: vec![RecallChannelHit {
                identity: identity.clone(),
                score: channel_score(RecallChannel::Fts, 400_000, None),
            }],
            scanned_count: 1,
            truncated: false,
            degraded_reason: None,
        },
        RecallChannelBatch {
            channel: RecallChannel::Vector,
            hits: vec![RecallChannelHit {
                identity,
                score: channel_score(RecallChannel::Vector, 700_000, Some(1)),
            }],
            scanned_count: 1,
            truncated: false,
            degraded_reason: None,
        },
    ];
    batches[1].hits[0].score.source_digest =
        Some(zen_agent_domain::memory_vector_source_digest(&record));
    let fusion = merge_recall_fusion_shadow(zen_agent_app::RecallFusionShadowInput {
        request,
        batches,
        authoritative_records: vec![record],
        authoritative_store_degraded: false,
    });
    (query, fusion)
}

fn channel_score(
    channel: RecallChannel,
    native_score_micros: i64,
    index_revision: Option<u64>,
) -> zen_agent_domain::RecallChannelScore {
    zen_agent_domain::RecallChannelScore {
        channel,
        native_score_micros,
        score_revision: zen_agent_domain::RECALL_NATIVE_SCORE_REVISION_V1,
        matched_terms: vec!["qualified".to_owned()],
        index_revision,
        source_digest: None,
    }
}

fn envelope() -> ContextBudgetEnvelope {
    ContextBudgetEnvelope {
        provider_window_units: 8_000,
        effective_window_units: 8_000,
        requested_output_units: 1_000,
        output_reserve_units: 1_000,
        provider_input_capacity_units: 7_000,
        tool_schema_reserve_units: 0,
        protocol_overhead_units: 256,
        safety_margin_units: 0,
        hard_input_limit_units: 6_278,
        candidate_capacity_units: 6_022,
        soft_trigger_units: 5_000,
        estimator_revision: 1,
        degraded_reason: None,
    }
}

fn evidence(
    semantic_fold: SemanticFoldEvaluation,
    channel_count: u32,
    merged_candidate_count: u32,
    selected_count: u32,
) -> ContextControlEvidenceV2 {
    let guard = FinalGuardEvaluation::Evaluated {
        state: FinalGuardState::Safe,
        reason: FinalGuardReason::WithinHardLimit,
        provider_call_allowed: true,
    };
    ContextControlEvidenceV2 {
        schema_revision: CONTEXT_CONTROL_EVIDENCE_SCHEMA_REVISION,
        budget: BudgetEvidence {
            section_schema_revision: CONTEXT_CONTROL_EVIDENCE_SECTION_REVISION,
            estimator_revision: 1,
            provider_window_units: 8_000,
            output_reserve_units: 1_000,
            protocol_overhead_units: 256,
            hard_input_limit_units: 6_278,
            raw_estimated_input_units: 640,
            effective_estimated_input_units: 640,
            pressure_state: EvidencePressureState::Ok,
            degraded_reason: None,
            final_guard: guard,
        },
        assembly: AssemblyEvidence {
            section_schema_revision: CONTEXT_CONTROL_EVIDENCE_SECTION_REVISION,
            request_source: ContextPlanningRuntimeMode::Planned,
            policy_source: ContextPolicySource::ReleaseDefault,
            normalization_reason: None,
            candidate_count: 1,
            decision_count: 1,
            selected_candidate_count: 1,
            dropped_candidate_count: 0,
            decision_reason_counts: vec![ContextDecisionReasonCount {
                reason: ContextDecisionReason::RequiredCandidate,
                count: 1,
            }],
            estimated_input_units: 640,
            rendered_input_units: 640,
            estimate_drift_units: 0,
            requires_reduction: false,
            planning_latency_micros: 1,
        },
        reduction: ReductionEvidence {
            section_schema_revision: CONTEXT_CONTROL_EVIDENCE_SECTION_REVISION,
            invocation: ReductionInvocationKind::SubmitPrompt,
            apply_mode: ReductionApplyMode::NoApply,
            effective_units_before: 640,
            effective_units_after: 640,
            applied_stages: Vec::new(),
            skipped_reasons: vec![ReductionSkipReason::BelowSoftTrigger],
            degraded_reasons: Vec::new(),
            stage_remeasure_count: 0,
            final_estimated_input_units: 640,
            final_guard: guard,
        },
        frontier: FrontierEvidence {
            section_schema_revision: CONTEXT_CONTROL_EVIDENCE_SECTION_REVISION,
            configured_mode: FrontierRuntimeMode::Bounded,
            effective_mode: FrontierRuntimeMode::Bounded,
            policy_source: FrontierRuntimePolicySource::ReleaseDefault,
            resolution_reason: FrontierRuntimeResolutionReason::ReleaseDefaultSelected,
            selection: FrontierMessageSelection::Committed,
            skip_reason: None,
            terminal_reason: None,
            source_sequence_start: Some(1),
            source_sequence_end: Some(6),
            checkpoint_id: Some("checkpoint-m6".to_owned()),
            projection_through_sequence_no: Some(6),
            cas_count: 1,
            cas_outcome: FrontierCasOutcome::Advanced,
            final_guard_required: true,
            semantic_fold,
        },
        recall: RecallEvidence {
            origin: zen_agent_domain::RecallEvidenceOrigin::LegacyProjectionUnknown,
            fusion_counts_observed: false,
            active_channels: Vec::new(),
            execution_status: None,
            vector_gate: None,
            degraded_reason: None,
            shadow: None,
            section_schema_revision: CONTEXT_CONTROL_EVIDENCE_SECTION_REVISION,
            score_revision: 2,
            configured_mode: RecallRolloutMode::ReleaseDefault,
            production_path: RecallProductionPath::Normalized,
            runtime_reason: RecallRuntimeDecisionReason::ReleaseDefault,
            channel_count,
            raw_hit_count: channel_count,
            unique_identity_count: 1,
            merged_candidate_count,
            scored_count: 1,
            post_gate_count: 1,
            selected_count,
            reason_counts: vec![RecallFusionReasonCount {
                reason: RecallDecisionReason::Selected,
                count: 1,
            }],
        },
        calibration: CalibrationEvidence {
            section_schema_revision: CONTEXT_CONTROL_EVIDENCE_SECTION_REVISION,
            estimator_revision: 1,
            policy_revision: 1,
            configured_mode: CalibrationRolloutMode::ReleaseDefault,
            evaluation: CalibrationEvaluation::Evaluated {
                state: CalibrationAttemptState::Calibrated,
                provider_id: "offline-provider".to_owned(),
                model_id: "offline-model".to_owned(),
                production_path: CalibrationProductionPath::Calibrated,
                runtime_reason: CalibrationRuntimeDecisionReason::ReleaseDefault,
                estimate_reason: Some(CalibrationEstimateDecisionReason::Active),
                invalid_reason: None,
                raw_estimated_input_units: 640,
                effective_estimated_input_units: 800,
                effective_ratio_millis: Some(1_250),
                canary_bucket: None,
            },
        },
    }
}
