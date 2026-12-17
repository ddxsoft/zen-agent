use anyhow::Result;
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_domain::{
    evaluate_memory_archivist_threshold, MaintenanceJobLifecycleState, MaintenanceJobRecord,
    MemoryArchivistMode, MemoryArchivistPreset, MemoryArchivistThresholdInput,
    MemoryArchivistThresholds, MemoryArchivistTrigger, MemoryDepositionCandidate,
    MemoryDepositionDecision, MemoryDepositionDegradedReason, MemoryDepositionKind,
    MemoryDepositionPolicy, MemoryDepositionSkipReason, MemoryDepositionSource,
    MemoryDepositionState, MemoryEvidenceChunk, MemoryEvidenceChunkId,
    MemoryEvidenceLifecycleState, MemoryEvidenceProvenance, MemoryEvidenceReviewState,
    MemoryEvidenceSourceKind, MemoryFailureCategory, MemoryId, MemoryImportanceRecord,
    MemoryImportanceReviewState, MemoryImportanceSignal, MemoryImportanceSource,
    MemoryImportanceTag, MemoryQualityMetrics, MemoryQualitySnapshot, MemoryRecallAdapterPath,
    MemoryRecallDegradedReason, MemoryRecallDiagnostics, MemoryRecallOutcome, MemoryRecallQuery,
    MemoryRecallReason, MemoryRecallResult, MemoryRecallScoreBreakdown,
    MemoryRecallZeroMatchBucket, MemoryRecord, MemoryRuntimeState, MemoryScope, SessionId, TaskId,
};

#[test]
fn memory_runtime_contract_exposes_stable_state_and_failure_names() {
    assert_eq!(MemoryRuntimeState::Ok.as_str(), "OK");
    assert_eq!(MemoryRuntimeState::Skipped.as_str(), "SKIPPED");
    assert_eq!(MemoryRuntimeState::Degraded.as_str(), "DEGRADED");
    assert_eq!(MemoryRuntimeState::Failed.as_str(), "FAILED");

    assert_eq!(MemoryFailureCategory::Store.as_str(), "store");
    assert_eq!(MemoryFailureCategory::Io.as_str(), "io");
    assert_eq!(MemoryFailureCategory::Validation.as_str(), "validation");
    assert_eq!(MemoryFailureCategory::Unknown.as_str(), "unknown");
}

#[test]
fn session_memory_requires_session_link_and_scope_order_is_stable() {
    assert_eq!(MemoryScope::User.as_str(), "USER");
    assert_eq!(MemoryScope::Workspace.as_str(), "WORKSPACE");
    assert_eq!(MemoryScope::Session.as_str(), "SESSION");
}

#[test]
fn session_memory_can_reference_source_task_without_becoming_task_scope() {
    let record = make_session_memory_with_task();
    assert_eq!(record.scope.as_str(), "SESSION");
    assert!(record.session_id.is_some());
    assert!(record.source_task_id.is_some());
}

#[test]
fn user_memory_is_workspace_agnostic_in_p4_m1() {
    let record = make_user_memory();
    assert_eq!(record.scope.as_str(), "USER");
    assert!(record.workspace_id.is_none());
    assert!(record.session_id.is_none());
}

#[test]
fn invalid_scope_link_combinations_are_rejected() {
    let mut record = make_user_memory();
    record.workspace_id = Some("default".to_owned());
    assert!(record.validate().is_err());
}

#[test]
fn memory_evidence_validates_provenance_lifecycle_and_content_address_inputs() {
    let provenance = make_tool_projection_provenance();
    let chunk_id = MemoryEvidenceChunkId::from_content_address(
        "normalized content",
        provenance.source_kind.as_str(),
        &provenance.source_identity,
        0,
        &provenance.normalization_version,
    );
    let chunk = MemoryEvidenceChunk::new(
        chunk_id.clone(),
        "default",
        "normalized content",
        0,
        82,
        MemoryEvidenceLifecycleState::Admitted,
        MemoryEvidenceReviewState::Accepted,
        provenance,
        OffsetDateTime::UNIX_EPOCH,
    )
    .expect("valid chunk");

    assert_eq!(chunk.chunk_id, chunk_id);
    assert_eq!(chunk.lifecycle_state.as_str(), "ADMITTED");
    assert_eq!(chunk.review_state.as_str(), "ACCEPTED");
}

#[test]
fn same_content_from_different_source_identity_does_not_collide() {
    let first = MemoryEvidenceChunkId::from_content_address(
        "same normalized text",
        "RUNTIME_EVENT",
        "runtime:event-1",
        0,
        "v0.5.3-m3-norm-v1",
    );
    let second = MemoryEvidenceChunkId::from_content_address(
        "same normalized text",
        "RUNTIME_EVENT",
        "runtime:event-2",
        0,
        "v0.5.3-m3-norm-v1",
    );
    assert_ne!(first, second);
}

#[test]
fn empty_normalized_content_is_rejected_for_memory_evidence() {
    let error = MemoryEvidenceChunk::new(
        MemoryEvidenceChunkId("mev:test".to_owned()),
        "default",
        "",
        0,
        82,
        MemoryEvidenceLifecycleState::Admitted,
        MemoryEvidenceReviewState::Accepted,
        make_tool_projection_provenance(),
        OffsetDateTime::UNIX_EPOCH,
    )
    .expect_err("empty content should fail");

    assert!(error.to_string().contains("normalized_content"));
}

#[test]
fn empty_source_identity_is_rejected_for_memory_evidence() {
    let mut provenance = make_tool_projection_provenance();
    provenance.source_identity.clear();
    let error = MemoryEvidenceChunk::new(
        MemoryEvidenceChunkId("mev:test".to_owned()),
        "default",
        "normalized content",
        0,
        82,
        MemoryEvidenceLifecycleState::Admitted,
        MemoryEvidenceReviewState::Accepted,
        provenance,
        OffsetDateTime::UNIX_EPOCH,
    )
    .expect_err("empty source identity should fail");

    assert!(error.to_string().contains("source_identity"));
}

#[test]
fn score_above_100_is_rejected_for_memory_evidence() {
    let error = MemoryEvidenceChunk::new(
        MemoryEvidenceChunkId("mev:test".to_owned()),
        "default",
        "normalized content",
        0,
        101,
        MemoryEvidenceLifecycleState::Admitted,
        MemoryEvidenceReviewState::Accepted,
        make_tool_projection_provenance(),
        OffsetDateTime::UNIX_EPOCH,
    )
    .expect_err("score above 100 should fail");

    assert!(error.to_string().contains("score"));
}

#[test]
fn memory_recall_contract_exposes_stable_reason_and_degraded_names() {
    assert_eq!(MemoryRecallReason::TitleExact.as_str(), "title_exact");
    assert_eq!(MemoryRecallReason::TitlePartial.as_str(), "title_partial");
    assert_eq!(
        MemoryRecallReason::ContentTermMatch.as_str(),
        "content_term_match"
    );
    assert_eq!(MemoryRecallReason::ScopePriority.as_str(), "scope_priority");
    assert_eq!(MemoryRecallReason::Recency.as_str(), "recency");
    assert_eq!(
        MemoryRecallReason::LegacyFallback.as_str(),
        "legacy_fallback"
    );

    assert_eq!(
        MemoryRecallDegradedReason::FtsUnavailable.as_str(),
        "fts_unavailable"
    );
    assert_eq!(
        MemoryRecallDegradedReason::KeywordFallback.as_str(),
        "keyword_fallback"
    );
    assert_eq!(
        MemoryRecallDegradedReason::EmptyQuery.as_str(),
        "empty_query"
    );
    assert_eq!(
        MemoryRecallDegradedReason::StoreErrorFallback.as_str(),
        "store_error_fallback"
    );
    assert_eq!(
        MemoryRecallDegradedReason::ScoreUnavailable.as_str(),
        "score_unavailable"
    );
}

#[test]
fn hybrid_recall_contract_serializes_stable_adapter_paths_and_degraded_reasons() {
    assert_eq!(MemoryRecallAdapterPath::Fts.as_str(), "fts");
    assert_eq!(
        MemoryRecallAdapterPath::KeywordFallback.as_str(),
        "keyword_fallback"
    );
    assert_eq!(MemoryRecallAdapterPath::Vector.as_str(), "vector");
    assert_eq!(
        MemoryRecallAdapterPath::HybridVectorFts.as_str(),
        "hybrid_vector_fts"
    );
    assert_eq!(
        MemoryRecallAdapterPath::VectorDegradedToFts.as_str(),
        "vector_degraded_to_fts"
    );
    assert_eq!(
        MemoryRecallAdapterPath::VectorDegradedToKeyword.as_str(),
        "vector_degraded_to_keyword"
    );
    assert_eq!(
        serde_json::to_string(&MemoryRecallAdapterPath::HybridVectorFts).unwrap(),
        r#""hybrid_vector_fts""#
    );

    assert_eq!(
        MemoryRecallDegradedReason::VectorPolicyDisabled.as_str(),
        "vector_policy_disabled"
    );
    assert_eq!(
        MemoryRecallDegradedReason::VectorReadinessNotMet.as_str(),
        "vector_readiness_not_met"
    );
    assert_eq!(
        MemoryRecallDegradedReason::VectorTriageMissing.as_str(),
        "vector_triage_missing"
    );
    assert_eq!(
        MemoryRecallDegradedReason::VectorIndexUnavailable.as_str(),
        "vector_index_unavailable"
    );
    assert_eq!(
        MemoryRecallDegradedReason::VectorProviderUnavailable.as_str(),
        "vector_provider_unavailable"
    );
    assert_eq!(
        MemoryRecallDegradedReason::VectorPrivacyDenied.as_str(),
        "vector_privacy_denied"
    );
    assert_eq!(
        MemoryRecallDegradedReason::VectorScoreUnavailable.as_str(),
        "vector_score_unavailable"
    );
    assert_eq!(
        serde_json::to_string(&MemoryRecallDegradedReason::VectorPrivacyDenied).unwrap(),
        r#""vector_privacy_denied""#
    );
}

#[test]
fn memory_recall_query_validates_required_budget_and_scope_fields() {
    let query = MemoryRecallQuery {
        owner_id: zen_agent_domain::UserId::local_single_user(),
        workspace_id: "default".to_owned(),
        session_id: None,
        scopes: vec![MemoryScope::User, MemoryScope::Workspace],
        external_scope: None,
        prompt: "remember concise plans".to_owned(),
        limit: 8,
        char_budget: 2048,
        min_score: Some(10),
        now: OffsetDateTime::UNIX_EPOCH,
    };
    query.validate().expect("valid recall query");

    let mut missing_workspace = query.clone();
    missing_workspace.workspace_id.clear();
    assert!(missing_workspace
        .validate()
        .expect_err("empty workspace should fail")
        .to_string()
        .contains("workspace_id"));

    let mut missing_scopes = query.clone();
    missing_scopes.scopes.clear();
    assert!(missing_scopes
        .validate()
        .expect_err("empty scopes should fail")
        .to_string()
        .contains("scopes"));

    let mut missing_limit = query.clone();
    missing_limit.limit = 0;
    assert!(missing_limit
        .validate()
        .expect_err("zero limit should fail")
        .to_string()
        .contains("limit"));

    let mut missing_budget = query;
    missing_budget.char_budget = 0;
    assert!(missing_budget
        .validate()
        .expect_err("zero char budget should fail")
        .to_string()
        .contains("char_budget"));
}

#[test]
fn memory_recall_result_carries_record_score_reason_terms_and_degraded_reason() {
    let record = make_user_memory();
    let result = MemoryRecallResult {
        record: record.clone(),
        score: 42,
        reason: MemoryRecallReason::ContentTermMatch,
        matched_terms: vec!["concise".to_owned(), "plans".to_owned()],
        degraded_reason: Some(MemoryRecallDegradedReason::KeywordFallback),
        score_breakdown: None,
    };

    assert_eq!(result.record.memory_id, record.memory_id);
    assert_eq!(result.score, 42);
    assert_eq!(result.reason.as_str(), "content_term_match");
    assert_eq!(result.matched_terms, vec!["concise", "plans"]);
    assert_eq!(
        result.degraded_reason.expect("degraded reason").as_str(),
        "keyword_fallback"
    );
}

#[test]
fn memory_recall_outcome_is_empty_safe() {
    let outcome = MemoryRecallOutcome {
        results: Vec::new(),
        diagnostics: MemoryRecallDiagnostics {
            active_channels: Vec::new(),
            execution_status: None,
            adapter_path: MemoryRecallAdapterPath::KeywordFallback,
            candidate_count: 0,
            scored_count: 0,
            post_min_score_count: 0,
            selected_count: 0,
            zero_match_bucket: Some(MemoryRecallZeroMatchBucket::StoreEmpty),
            degraded_reason: Some(MemoryRecallDegradedReason::FtsUnavailable),
        },
    };
    assert!(outcome.results.is_empty());
    assert_eq!(
        outcome.diagnostics.zero_match_bucket.unwrap().as_str(),
        "store_empty"
    );
    assert_eq!(MemoryRecallAdapterPath::Fts.as_str(), "fts");
    let breakdown = MemoryRecallScoreBreakdown::keyword_v1();
    assert_eq!(breakdown.scoring_version, 1);
    assert_eq!(breakdown.vector_score_component, None);
    assert_eq!(breakdown.normalized_score_component, None);
}

#[test]
fn memory_quality_snapshot_contract_uses_workspace_window_and_advisory_readiness() -> Result<()> {
    let snapshot = MemoryQualitySnapshot::new(
        "default".to_owned(),
        7,
        30,
        OffsetDateTime::UNIX_EPOCH,
        MemoryQualityMetrics {
            turn_sample_count: 100,
            on_demand_recall_turn_count: 10,
            recall_ok_count: 80,
            recall_skipped_count: 20,
            recall_degraded_count: 0,
            zero_match_store_empty_count: 1,
            zero_match_no_terms_count: 2,
            zero_match_below_min_score_count: 3,
            zero_match_budget_exhausted_count: 4,
            fts_count: 70,
            keyword_fallback_count: 30,
            selected_memory_counts: vec![0, 1, 2, 8, 13],
            committed_memory_count: 60,
            committed_importance_tag_count: 9,
            deposition_proposed_count: 4,
            deposition_accepted_write_count: 2,
            paraphrase_proxy_miss_count: 2,
        },
    )?;

    assert_eq!(snapshot.workspace_id, "default");
    assert_eq!(snapshot.active_window_days, 7);
    assert_eq!(snapshot.archive_window_days, 30);
    assert_eq!(
        snapshot.vector_candidate_readiness.as_str(),
        "candidate_ready"
    );
    assert!(snapshot
        .advisory_notes
        .iter()
        .any(|note| note.contains("advisory")));
    assert!(snapshot
        .advisory_notes
        .iter()
        .any(|note| note.contains("proxy")));
    Ok(())
}

#[test]
fn maintenance_jobs_are_not_bound_to_task_or_session() {
    let now = OffsetDateTime::UNIX_EPOCH;
    let job = MaintenanceJobRecord::pending(
        "memory_fts.backfill".to_owned(),
        r#"{"batch_size":100}"#.to_owned(),
        now,
    );

    assert_eq!(job.job_type, "memory_fts.backfill");
    assert_eq!(job.lifecycle_state, MaintenanceJobLifecycleState::Pending);
    assert!(job.payload_json.contains("batch_size"));
    assert!(MaintenanceJobLifecycleState::Pending
        .can_transition_to(MaintenanceJobLifecycleState::Running));
}

#[test]
fn memory_deposition_contract_exposes_stable_names_and_default_policy() {
    assert_eq!(MemoryDepositionKind::Preference.as_str(), "preference");
    assert_eq!(MemoryDepositionKind::Decision.as_str(), "decision");
    assert_eq!(MemoryDepositionKind::Commitment.as_str(), "commitment");
    assert_eq!(MemoryDepositionKind::ToolRule.as_str(), "tool_rule");
    assert_eq!(MemoryDepositionKind::ProjectFact.as_str(), "project_fact");

    assert_eq!(MemoryDepositionState::Proposed.as_str(), "proposed");
    assert_eq!(MemoryDepositionState::Accepted.as_str(), "accepted");
    assert_eq!(MemoryDepositionState::Rejected.as_str(), "rejected");
    assert_eq!(MemoryDepositionState::Skipped.as_str(), "skipped");
    assert_eq!(MemoryDepositionState::Degraded.as_str(), "degraded");

    assert_eq!(MemoryDepositionDecision::Propose.as_str(), "propose");
    assert_eq!(MemoryDepositionDecision::Accept.as_str(), "accept");
    assert_eq!(MemoryDepositionDecision::Reject.as_str(), "reject");
    assert_eq!(MemoryDepositionDecision::Skip.as_str(), "skip");
    assert_eq!(MemoryDepositionDecision::Degrade.as_str(), "degrade");

    assert_eq!(
        MemoryDepositionSource::RuntimeEventRange.as_str(),
        "runtime_event_range"
    );
    assert_eq!(MemoryDepositionSource::ToolOutcome.as_str(), "tool_outcome");
    assert_eq!(
        MemoryDepositionSource::LearningPromotion.as_str(),
        "learning_promotion"
    );
    assert_eq!(
        MemoryDepositionSource::OperatorRequest.as_str(),
        "operator_request"
    );

    assert_eq!(
        MemoryImportanceSignal::ExplicitUserEdict.as_str(),
        "explicit_user_edict"
    );
    assert_eq!(
        MemoryImportanceSignal::RepeatedToolFailure.as_str(),
        "repeated_tool_failure"
    );
    assert_eq!(
        MemoryImportanceSignal::StableWorkspaceDecision.as_str(),
        "stable_workspace_decision"
    );

    assert_eq!(
        MemoryDepositionSkipReason::PolicyDisabled.as_str(),
        "policy_disabled"
    );
    assert_eq!(
        MemoryDepositionSkipReason::LowConfidence.as_str(),
        "low_confidence"
    );
    assert_eq!(MemoryDepositionSkipReason::Duplicate.as_str(), "duplicate");
    assert_eq!(
        MemoryDepositionSkipReason::PendingLearningIntent.as_str(),
        "pending_learning_intent"
    );
    assert_eq!(
        MemoryDepositionDegradedReason::StoreUnavailable.as_str(),
        "store_unavailable"
    );
    assert_eq!(MemoryDepositionDegradedReason::Timeout.as_str(), "timeout");
    assert_eq!(
        MemoryDepositionDegradedReason::BudgetExceeded.as_str(),
        "budget_exceeded"
    );
    assert_eq!(
        MemoryDepositionDegradedReason::ReentrySuppressed.as_str(),
        "reentry_suppressed"
    );

    let policy = MemoryDepositionPolicy::default();
    assert!(!policy.enabled);
    assert_eq!(policy.archivist_mode, MemoryArchivistMode::Off);
    assert_eq!(
        policy.archivist_trigger,
        MemoryArchivistTrigger::ExplicitOnly
    );
    assert!(policy.auto_accept_kinds.is_empty());
}

#[test]
fn memory_importance_signal_has_bounded_recall_boost() {
    assert_eq!(MemoryImportanceSignal::ExplicitUserEdict.recall_boost(), 8);
    assert_eq!(
        MemoryImportanceSignal::RepeatedToolFailure.recall_boost(),
        6
    );
    assert_eq!(
        MemoryImportanceSignal::StableWorkspaceDecision.recall_boost(),
        4
    );

    let candidate = MemoryDepositionCandidate::new(
        "workspace-1".to_owned(),
        MemoryScope::Workspace,
        MemoryDepositionKind::Decision,
        MemoryDepositionSource::ToolOutcome,
        String::new(),
        "Use SQLite for deposition storage.".to_owned(),
        "Use SQLite for deposition storage.".to_owned(),
        "high".to_owned(),
        OffsetDateTime::UNIX_EPOCH,
    )
    .expect("valid candidate");
    assert_eq!(candidate.importance_signal, None);
}

#[test]
fn archivist_presets_have_stable_trigger_capabilities() {
    assert_eq!(MemoryArchivistPreset::Disabled.as_str(), "disabled");
    assert_eq!(
        MemoryArchivistPreset::ExplicitOnly.as_str(),
        "explicit_only"
    );
    assert_eq!(
        MemoryArchivistPreset::BackgroundExplicit.as_str(),
        "background_explicit"
    );
    assert_eq!(MemoryArchivistPreset::Threshold.as_str(), "threshold");

    assert!(!MemoryArchivistPreset::Disabled.allows_explicit());
    assert!(MemoryArchivistPreset::ExplicitOnly.allows_explicit());
    assert!(!MemoryArchivistPreset::ExplicitOnly.allows_background_explicit());
    assert!(MemoryArchivistPreset::BackgroundExplicit.allows_background_explicit());
    assert!(MemoryArchivistPreset::Threshold.allows_threshold());
}

#[test]
fn deposition_policy_default_is_explicit_only_but_not_enabled() {
    let policy = MemoryDepositionPolicy::default();
    assert!(!policy.enabled);
    assert_eq!(policy.preset, MemoryArchivistPreset::ExplicitOnly);
    assert!(!policy.thresholds.enabled);
    assert!(policy.validate().is_ok());
}

#[test]
fn archivist_threshold_policy_requires_explicit_valid_bounded_inputs() {
    let mut policy = MemoryDepositionPolicy {
        enabled: true,
        archivist_mode: MemoryArchivistMode::Deterministic,
        preset: MemoryArchivistPreset::Threshold,
        thresholds: MemoryArchivistThresholds {
            enabled: true,
            turn_count: 20,
            tool_call_count: 12,
            context_pressure_basis_points: 7_500,
            ..MemoryArchivistThresholds::default()
        },
        ..MemoryDepositionPolicy::default()
    };
    assert!(policy.validate().is_ok());

    policy.thresholds.turn_count = 0;
    policy.thresholds.tool_call_count = 0;
    policy.thresholds.context_pressure_basis_points = 0;
    assert!(policy.validate().is_err());

    policy.thresholds.context_pressure_basis_points = 10_001;
    assert!(policy.validate().is_err());

    policy.thresholds.context_pressure_basis_points = 7_500;
    policy.thresholds.max_candidates = 0;
    assert!(policy.validate().is_err());
}

#[test]
fn archivist_threshold_evaluation_has_stable_advisory_outcomes() {
    let policy = MemoryDepositionPolicy {
        enabled: true,
        archivist_mode: MemoryArchivistMode::Deterministic,
        preset: MemoryArchivistPreset::Threshold,
        thresholds: MemoryArchivistThresholds {
            enabled: true,
            min_token_growth: 0,
            min_tool_calls: 0,
            min_turns_between: 0,
            turn_count: 20,
            tool_call_count: 12,
            context_pressure_basis_points: 7_500,
            ..MemoryArchivistThresholds::default()
        },
        ..MemoryDepositionPolicy::default()
    };

    let below = evaluate_memory_archivist_threshold(
        &policy,
        MemoryArchivistThresholdInput {
            turn_count: 19,
            tool_call_count: 11,
            context_pressure_basis_points: Some(7_499),
            token_growth: 0,
            turns_since_last_archivist: 0,
            extraction_in_progress: false,
        },
    );
    assert_eq!(below.outcome.as_str(), "below_threshold");
    assert!(!below.fired);

    let turns = evaluate_memory_archivist_threshold(
        &policy,
        MemoryArchivistThresholdInput {
            turn_count: 20,
            tool_call_count: 0,
            context_pressure_basis_points: None,
            token_growth: 0,
            turns_since_last_archivist: 0,
            extraction_in_progress: false,
        },
    );
    assert_eq!(turns.outcome.as_str(), "turn_count");
    assert!(turns.fired);

    let unavailable = evaluate_memory_archivist_threshold(
        &MemoryDepositionPolicy {
            thresholds: MemoryArchivistThresholds {
                turn_count: 0,
                tool_call_count: 0,
                ..policy.thresholds.clone()
            },
            ..policy
        },
        MemoryArchivistThresholdInput {
            turn_count: 100,
            tool_call_count: 100,
            context_pressure_basis_points: None,
            token_growth: 0,
            turns_since_last_archivist: 0,
            extraction_in_progress: false,
        },
    );
    assert_eq!(unavailable.outcome.as_str(), "pressure_unavailable");
    assert!(!unavailable.fired);
}

#[test]
fn archivist_threshold_refinement_requires_growth_tools_turns_and_gap() {
    let policy = zen_agent_domain::MemoryDepositionPolicy {
        enabled: true,
        archivist_mode: zen_agent_domain::MemoryArchivistMode::Deterministic,
        archivist_trigger: zen_agent_domain::MemoryArchivistTrigger::Threshold,
        preset: zen_agent_domain::MemoryArchivistPreset::Threshold,
        thresholds: zen_agent_domain::MemoryArchivistThresholds {
            enabled: true,
            min_token_growth: 4_000,
            min_tool_calls: 8,
            min_turns_between: 4,
            ..zen_agent_domain::MemoryArchivistThresholds::default()
        },
        ..zen_agent_domain::MemoryDepositionPolicy::default()
    };

    let below = zen_agent_domain::evaluate_memory_archivist_threshold(
        &policy,
        zen_agent_domain::MemoryArchivistThresholdInput {
            turn_count: 12,
            tool_call_count: 8,
            context_pressure_basis_points: None,
            token_growth: 3_999,
            turns_since_last_archivist: 4,
            extraction_in_progress: false,
        },
    );
    assert!(!below.fired);
    assert_eq!(below.outcome.as_str(), "token_growth");

    let locked = zen_agent_domain::evaluate_memory_archivist_threshold(
        &policy,
        zen_agent_domain::MemoryArchivistThresholdInput {
            turn_count: 12,
            tool_call_count: 8,
            context_pressure_basis_points: None,
            token_growth: 4_000,
            turns_since_last_archivist: 4,
            extraction_in_progress: true,
        },
    );
    assert!(!locked.fired);
    assert_eq!(locked.outcome.as_str(), "extraction_in_progress");

    let fired = zen_agent_domain::evaluate_memory_archivist_threshold(
        &policy,
        zen_agent_domain::MemoryArchivistThresholdInput {
            turn_count: 12,
            tool_call_count: 8,
            context_pressure_basis_points: None,
            token_growth: 4_000,
            turns_since_last_archivist: 4,
            extraction_in_progress: false,
        },
    );
    assert!(fired.fired);
    assert_eq!(fired.outcome.as_str(), "growth_tools_turns");
}

#[test]
fn memory_importance_tag_maps_to_bounded_recall_boost() {
    assert_eq!(MemoryImportanceTag::High.recall_boost(), 8);
    assert_eq!(MemoryImportanceTag::Medium.recall_boost(), 6);
    assert_eq!(MemoryImportanceTag::Low.recall_boost(), 4);
    assert_eq!(MemoryImportanceTag::High.as_str(), "high");
}

#[test]
fn memory_importance_signal_maps_to_default_proposed_tag() {
    assert_eq!(
        MemoryImportanceTag::from_signal(MemoryImportanceSignal::ExplicitUserEdict),
        MemoryImportanceTag::High
    );
    assert_eq!(
        MemoryImportanceTag::from_signal(MemoryImportanceSignal::RepeatedToolFailure),
        MemoryImportanceTag::Medium
    );
    assert_eq!(
        MemoryImportanceTag::from_signal(MemoryImportanceSignal::StableWorkspaceDecision),
        MemoryImportanceTag::Low
    );
}

#[test]
fn memory_importance_record_validates_required_fields_and_review_state() {
    let now = OffsetDateTime::UNIX_EPOCH;
    let record = MemoryImportanceRecord::new_proposal(
        "workspace-1".to_owned(),
        MemoryId(Uuid::nil()),
        MemoryImportanceTag::High,
        MemoryImportanceSignal::ExplicitUserEdict,
        MemoryImportanceSource::HeuristicExtract,
        now,
    )
    .unwrap();

    assert_eq!(record.review_state, MemoryImportanceReviewState::Proposed);
    assert!(record.validate().is_ok());
    assert_eq!(MemoryImportanceReviewState::Committed.as_str(), "committed");
}

#[test]
fn memory_deposition_candidate_validates_scope_preview_and_duplicate_key() {
    let now = OffsetDateTime::UNIX_EPOCH;
    let candidate = MemoryDepositionCandidate::new(
        "workspace-1".to_owned(),
        MemoryScope::Workspace,
        MemoryDepositionKind::ToolRule,
        MemoryDepositionSource::ToolOutcome,
        "tool:native.fs.grep".to_owned(),
        "Use rg for repository searches.".to_owned(),
        "Repeated grep failures indicate rg is the stable search tool.".to_owned(),
        "high".to_owned(),
        now,
    )
    .expect("valid candidate");

    assert_eq!(candidate.scope, MemoryScope::Workspace);
    assert_eq!(candidate.kind.as_str(), "tool_rule");
    assert_eq!(
        candidate.rule_sub_key.as_deref(),
        Some("tool:native.fs.grep")
    );
    assert!(candidate.duplicate_key.starts_with("v2:"));
    assert!(!candidate.title_preview.contains("sk-"));
    assert!(!candidate.content_preview.contains("sk-"));

    let mut invalid = candidate.clone();
    invalid.workspace_id.clear();
    assert!(invalid
        .validate()
        .expect_err("missing workspace should fail")
        .to_string()
        .contains("workspace_id"));

    let mut invalid = candidate;
    invalid.content_preview.clear();
    assert!(invalid
        .validate()
        .expect_err("missing preview should fail")
        .to_string()
        .contains("content"));
}

#[test]
fn buffered_and_sealed_memory_evidence_state_names_are_stable() {
    assert_eq!(MemoryEvidenceLifecycleState::Buffered.as_str(), "BUFFERED");
    assert_eq!(MemoryEvidenceLifecycleState::Sealed.as_str(), "SEALED");
}

#[test]
fn dropped_memory_evidence_is_valid_but_not_prompt_eligible() {
    let chunk = MemoryEvidenceChunk::new(
        MemoryEvidenceChunkId("mev:test".to_owned()),
        "default",
        "normalized content",
        0,
        20,
        MemoryEvidenceLifecycleState::Dropped,
        MemoryEvidenceReviewState::Accepted,
        make_tool_projection_provenance(),
        OffsetDateTime::UNIX_EPOCH,
    )
    .expect("dropped chunk remains valid");

    assert!(!chunk.is_prompt_eligible());
}

fn make_user_memory() -> MemoryRecord {
    MemoryRecord::new_user(
        "user-name".to_owned(),
        "The user is ddxso.".to_owned(),
        OffsetDateTime::UNIX_EPOCH,
    )
}

fn make_session_memory_with_task() -> MemoryRecord {
    MemoryRecord::new_session(
        "default".to_owned(),
        SessionId(Uuid::nil()),
        Some(TaskId(Uuid::from_u128(1))),
        "current-focus".to_owned(),
        "Current milestone is p4-m1.".to_owned(),
        OffsetDateTime::UNIX_EPOCH,
    )
}

fn make_tool_projection_provenance() -> MemoryEvidenceProvenance {
    MemoryEvidenceProvenance {
        source_kind: MemoryEvidenceSourceKind::ToolOutputProjection,
        source_identity: "tool-output:call-1".to_owned(),
        source_session_id: Some(SessionId(Uuid::from_u128(1))),
        source_task_id: Some(TaskId(Uuid::from_u128(2))),
        source_goal_id: Some("33333333-3333-3333-3333-333333333333".to_owned()),
        source_tool_call_id: Some("call-1".to_owned()),
        source_channel_id: None,
        source_runtime_event_id: Some("event-1".to_owned()),
        captured_at: OffsetDateTime::UNIX_EPOCH,
        normalization_version: "v0.5.3-m3-norm-v1".to_owned(),
    }
}
