use zen_agent_domain::{
    parse_persisted_wire_v2, project_context_evidence_outcome, reconcile_context_evidence,
    sanitize_and_validate_wire_v2, sanitize_context_evidence_detail, try_project_context_evidence,
    AssemblyEvidenceWire, BudgetEvidenceWire, CalibrationEvidenceWire, ContextControlEvidenceV2,
    ContextControlEvidenceWireV2, ContextEvidenceProjectionErrorKind,
    ContextEvidenceReasonCategory, EvidenceAuthoritySource, EvidenceProjectionDegradedReason,
    FrontierEvidenceWire, LegacyContextEvidenceFlat, PersistedWireEvidenceV2,
    ReductionEvidenceWire, SemanticFoldEvidenceWire, WireReason,
};

#[derive(Debug, serde::Deserialize)]
struct SafetyCase {
    input: String,
    max_bytes: usize,
    expected_output: String,
    expected_redacted: bool,
}

#[test]
fn sanitizer_optional_wire_and_unknown_reason_contract() {
    assert_eq!(
        sanitize_context_evidence_detail("a\0b\n c", 256)
            .expect("controls sanitize")
            .value,
        "a b c"
    );
    assert_eq!(
        sanitize_context_evidence_detail("api_key=sk-m4-fixture-secret", 256)
            .expect("secret redacts")
            .value,
        "redacted"
    );
    let output = sanitize_context_evidence_detail("界".repeat(100).as_str(), 256)
        .expect("multibyte truncates")
        .value;
    assert!(output.is_char_boundary(output.len()));
    assert!(output.len() <= 256);
    assert_eq!(
        WireReason::parse(
            ContextEvidenceReasonCategory::CalibrationRuntime,
            "future_reason"
        )
        .canonical_name(),
        "unknown"
    );
    assert!(
        serde_json::from_str::<ContextControlEvidenceWireV2>("{\"schema_revision\":2}").is_ok()
    );
}

#[test]
fn semantic_wire_is_optional_unknown_safe_and_section_bounded() {
    let absent: ContextControlEvidenceWireV2 =
        serde_json::from_str(r#"{"schema_revision":2,"frontier":{"section_schema_revision":1}}"#)
            .expect("legacy frontier remains readable");
    assert!(absent.frontier.expect("frontier").semantic_fold.is_none());

    let malformed: ContextControlEvidenceWireV2 = serde_json::from_str(
        r#"{"schema_revision":2,"frontier":{"section_schema_revision":1,"selection":"committed","semantic_fold":"malformed"}}"#,
    )
    .expect("malformed semantic subsection cannot invalidate its frontier");
    let malformed = sanitize_and_validate_wire_v2(malformed).expect("outer frontier remains valid");
    let malformed_frontier = malformed.frontier.expect("frontier retained");
    assert_eq!(malformed_frontier.selection.as_deref(), Some("committed"));
    assert_eq!(
        malformed_frontier
            .semantic_fold
            .and_then(|semantic| semantic.evaluation),
        Some("unknown".to_owned())
    );

    let unknown = ContextControlEvidenceWireV2 {
        schema_revision: 2,
        frontier: Some(FrontierEvidenceWire {
            section_schema_revision: Some(1),
            selection: Some("committed".to_owned()),
            semantic_fold: Some(SemanticFoldEvidenceWire {
                evaluation: Some("future_evaluation".to_owned()),
                mode: Some("future_mode".to_owned()),
                attempt_state: Some("future_attempt".to_owned()),
                fallback_reason: Some("authorization: bearer leak".to_owned()),
                outbound_digest_sha256: Some("api_key=sk-m4-fixture-secret".to_owned()),
                outbound_data_classes: vec!["raw tool output: fixture".to_owned()],
                cost_state: Some("future_cost".to_owned()),
                ..Default::default()
            }),
            ..Default::default()
        }),
        ..Default::default()
    };
    let sanitized =
        sanitize_and_validate_wire_v2(unknown).expect("unknown semantic values degrade");
    let frontier = sanitized.frontier.expect("frontier retained");
    assert_eq!(frontier.selection.as_deref(), Some("committed"));
    let semantic = frontier
        .semantic_fold
        .expect("semantic subsection retained");
    assert_eq!(semantic.evaluation.as_deref(), Some("unknown"));
    assert_eq!(semantic.mode.as_deref(), Some("unknown"));
    assert_eq!(semantic.attempt_state.as_deref(), Some("unknown"));
    assert_eq!(semantic.fallback_reason.as_deref(), Some("unknown"));
    assert_eq!(semantic.cost_state.as_deref(), Some("unknown"));
    assert_eq!(semantic.outbound_data_classes, ["unknown"]);
    assert!(semantic.outbound_digest_sha256.is_none());
    let encoded = serde_json::to_string(&semantic).expect("serialize sanitized semantic evidence");
    assert!(!encoded.contains("bearer leak"));
    assert!(!encoded.contains("sk-m4-fixture-secret"));
}

#[test]
fn complete_safety_corpus_matches_fixed_outputs() {
    let cases: Vec<SafetyCase> = serde_json::from_str(include_str!(
        "../../../scripts/fixtures/v0192-m4-context-evidence-safety-corpus.json"
    ))
    .expect("valid safety corpus");
    for case in cases {
        let actual = sanitize_context_evidence_detail(&case.input, case.max_bytes)
            .expect("fixture input sanitizes");
        assert_eq!(actual.value, case.expected_output);
        assert_eq!(actual.was_redacted, case.expected_redacted);
        assert!(actual.value.len() <= case.max_bytes);
        assert!(actual.value.is_char_boundary(actual.value.len()));
    }
}

#[test]
fn persisted_wire_is_independent_bounded_and_sanitized() {
    assert_eq!(
        parse_persisted_wire_v2(None),
        PersistedWireEvidenceV2::Missing
    );
    assert_eq!(
        parse_persisted_wire_v2(Some(&serde_json::json!({
            "schema_revision": 2,
            "calibration": {"provider_id": 7}
        }))),
        PersistedWireEvidenceV2::Malformed(ContextEvidenceProjectionErrorKind::SerializationFailed)
    );
    assert_eq!(
        parse_persisted_wire_v2(Some(&serde_json::json!({"schema_revision": 1}))),
        PersistedWireEvidenceV2::Malformed(ContextEvidenceProjectionErrorKind::InvalidRevision)
    );

    for unsafe_identifier in [
        "api_key=sk-m4-fixture-secret".to_owned(),
        "a\0b".to_owned(),
        "界".repeat(43),
    ] {
        let wire = ContextControlEvidenceWireV2 {
            schema_revision: 2,
            calibration: Some(CalibrationEvidenceWire {
                section_schema_revision: Some(1),
                provider_id: Some(unsafe_identifier),
                ..Default::default()
            }),
            ..Default::default()
        };
        let error = sanitize_and_validate_wire_v2(wire).expect_err("identifier must fail");
        assert_eq!(
            error.kind,
            ContextEvidenceProjectionErrorKind::InvalidIdentifier
        );
        assert!(!error.to_string().contains("sk-m4-fixture-secret"));
    }

    let oversized_section = ContextControlEvidenceWireV2 {
        schema_revision: 2,
        reduction: Some(ReductionEvidenceWire {
            section_schema_revision: Some(1),
            applied_stages: vec!["microcompact".to_owned(); 300],
            ..Default::default()
        }),
        ..Default::default()
    };
    assert_eq!(
        sanitize_and_validate_wire_v2(oversized_section)
            .expect_err("oversized section fails")
            .kind,
        ContextEvidenceProjectionErrorKind::SectionTooLarge
    );

    let mut budget = BudgetEvidenceWire {
        output_reserve_units: Some(512),
        ..Default::default()
    };
    let old = serde_json::to_value(&budget).unwrap();
    assert!(old.get("output_reserve_source").is_none());
    assert!(old.get("output_limit_units").is_none());
    budget.record_output_limit(Some(128));
    assert_eq!(budget.output_limit_units, Some(128));
    assert_eq!(
        budget.output_reserve_source.as_deref(),
        Some("minimum_reserve")
    );
    budget.output_reserve_source = Some("inconsistent".to_owned());
    let sanitized = sanitize_and_validate_wire_v2(ContextControlEvidenceWireV2 {
        schema_revision: 2,
        budget: Some(budget),
        ..Default::default()
    })
    .unwrap()
    .budget
    .unwrap();
    assert_eq!(sanitized.output_reserve_units, Some(512));
    assert_eq!(sanitized.output_reserve_source, None);
    assert_eq!(sanitized.output_limit_units, None);

    let partial_evaluation = ContextControlEvidenceWireV2 {
        schema_revision: 2,
        budget: Some(BudgetEvidenceWire {
            section_schema_revision: Some(1),
            final_guard_evaluation: Some("evaluated".to_owned()),
            final_guard_state: Some("safe".to_owned()),
            ..Default::default()
        }),
        ..Default::default()
    };
    assert_eq!(
        sanitize_and_validate_wire_v2(partial_evaluation)
            .expect_err("partial evaluated guard fails")
            .kind,
        ContextEvidenceProjectionErrorKind::InvalidRange
    );
}

#[test]
fn reason_categories_do_not_accept_foreign_or_future_values() {
    assert_eq!(
        WireReason::parse(
            ContextEvidenceReasonCategory::ReductionStage,
            "microcompact"
        )
        .canonical_name(),
        "microcompact"
    );
    assert_eq!(
        WireReason::parse(
            ContextEvidenceReasonCategory::ReductionStage,
            "below_soft_trigger"
        )
        .canonical_name(),
        "unknown"
    );
    assert_eq!(
        WireReason::parse(
            ContextEvidenceReasonCategory::ReductionStage,
            "future_stage"
        )
        .canonical_name(),
        "unknown"
    );
}

#[test]
fn reconciliation_prefers_v2_per_section_and_marks_conflicts() {
    let persisted = PersistedWireEvidenceV2::Valid(ContextControlEvidenceWireV2 {
        schema_revision: 2,
        budget: Some(BudgetEvidenceWire {
            section_schema_revision: Some(1),
            pressure_state: Some("ok".to_owned()),
            ..Default::default()
        }),
        ..Default::default()
    });
    let legacy = LegacyContextEvidenceFlat {
        budget: Some(BudgetEvidenceWire {
            pressure_state: Some("critical".to_owned()),
            ..Default::default()
        }),
        assembly: Some(AssemblyEvidenceWire {
            request_source: Some("planned".to_owned()),
            ..Default::default()
        }),
        ..Default::default()
    };
    let resolved = reconcile_context_evidence(persisted, legacy);
    assert_eq!(
        resolved.source,
        EvidenceAuthoritySource::MixedSectionFallback
    );
    assert_eq!(
        resolved
            .evidence
            .budget
            .as_ref()
            .and_then(|budget| budget.pressure_state.as_deref()),
        Some("ok")
    );
    assert!(resolved.evidence.assembly.is_some());
    assert_eq!(resolved.conflicts.len(), 1);
    assert_eq!(resolved.conflicts[0].reason, "evidence_contract_conflict");
    assert_eq!(resolved.conflicts[0].v2_reason, "ok");
    assert_eq!(resolved.conflicts[0].legacy_reason, "critical");
}

#[test]
fn malformed_v2_degrades_to_legacy_without_panicking() {
    let resolved = reconcile_context_evidence(
        PersistedWireEvidenceV2::Malformed(ContextEvidenceProjectionErrorKind::SerializationFailed),
        LegacyContextEvidenceFlat {
            budget: Some(BudgetEvidenceWire {
                pressure_state: Some("OK".to_owned()),
                ..Default::default()
            }),
            ..Default::default()
        },
    );
    assert_eq!(resolved.source, EvidenceAuthoritySource::LegacyFlatFallback);
    assert_eq!(
        resolved.degraded_reason,
        Some(EvidenceProjectionDegradedReason::ProjectionFailed)
    );
    assert_eq!(
        resolved
            .evidence
            .budget
            .and_then(|budget| budget.pressure_state),
        Some("ok".to_owned())
    );
}

fn domain_evidence() -> ContextControlEvidenceV2 {
    serde_json::from_value(serde_json::json!({
        "schema_revision": 2,
        "budget": {
            "section_schema_revision": 1, "estimator_revision": 1,
            "provider_window_units": 8000, "output_reserve_units": 1000,
            "protocol_overhead_units": 256, "hard_input_limit_units": 6278,
            "raw_estimated_input_units": 640, "effective_estimated_input_units": 640,
            "pressure_state": "ok", "degraded_reason": null, "final_guard": "not_evaluated"
        },
        "assembly": {
            "section_schema_revision": 1, "request_source": "Planned",
            "policy_source": "ReleaseDefault", "normalization_reason": null,
            "candidate_count": 1, "decision_count": 1,
            "selected_candidate_count": 1, "dropped_candidate_count": 0,
            "decision_reason_counts": [{"reason":"RequiredCandidate","count":1}],
            "estimated_input_units": 640, "rendered_input_units": 640,
            "estimate_drift_units": 0, "requires_reduction": false,
            "planning_latency_micros": 1
        },
        "reduction": {
            "section_schema_revision": 1, "invocation": "SubmitPrompt", "apply_mode": "NoApply",
            "effective_units_before": 640, "effective_units_after": 640,
            "applied_stages": [], "skipped_reasons": ["BelowSoftTrigger"],
            "degraded_reasons": [], "stage_remeasure_count": 0,
            "final_estimated_input_units": 640, "final_guard": "not_evaluated"
        },
        "frontier": {
            "section_schema_revision": 1, "configured_mode": "Bounded", "effective_mode": "Bounded",
            "policy_source": "ReleaseDefault", "resolution_reason": "ReleaseDefaultSelected",
            "selection": "PreFrontier", "skip_reason": "not_triggered", "terminal_reason": null,
            "source_sequence_start": null, "source_sequence_end": null, "checkpoint_id": null,
            "projection_through_sequence_no": null, "cas_count": 0,
            "cas_outcome": "not_attempted", "final_guard_required": true
        },
        "recall": {
            "section_schema_revision": 1, "score_revision": 1, "configured_mode": "release_default",
            "production_path": "normalized", "runtime_reason": "release_default",
            "channel_count": 1, "raw_hit_count": 1, "unique_identity_count": 1,
            "merged_candidate_count": 0, "scored_count": 1, "post_gate_count": 1,
            "selected_count": 1, "reason_counts": [{"reason":"selected","count":1}]
        },
        "calibration": {
            "section_schema_revision": 1, "estimator_revision": 1, "policy_revision": 1,
            "configured_mode": "release_default", "evaluation": "not_evaluated"
        }
    }))
    .expect("valid domain evidence fixture")
}

#[test]
fn projection_outcome_is_sanitized_and_fail_closed() {
    let valid = domain_evidence();
    let wire = try_project_context_evidence(&valid).expect("valid domain evidence projects");
    assert_eq!(wire.schema_revision, 2);
    assert_eq!(
        wire.calibration.and_then(|section| section.evaluation),
        Some("not_evaluated".to_owned())
    );

    let mut invalid = valid;
    invalid.schema_revision = 1;
    let error = try_project_context_evidence(&invalid).expect_err("bad revision fails");
    assert_eq!(
        error.kind,
        ContextEvidenceProjectionErrorKind::InvalidRevision
    );
    let outcome = project_context_evidence_outcome(&invalid);
    assert!(outcome.evidence.is_none());
    assert_eq!(
        outcome.degraded_reason,
        Some(EvidenceProjectionDegradedReason::ProjectionFailed)
    );
    assert_eq!(
        outcome
            .degraded_reason
            .expect("degraded reason")
            .canonical_name(),
        "context_evidence_projection_degraded"
    );
}

#[test]
fn v0201_recall_channel_names_share_the_wire_sanitizer() {
    let wire: ContextControlEvidenceWireV2 = serde_json::from_value(serde_json::json!({
        "schema_revision": 2,
        "recall": { "section_schema_revision": 2, "active_channels": ["fts", "keyword"] }
    }))
    .unwrap();
    assert_eq!(
        sanitize_and_validate_wire_v2(wire.clone())
            .unwrap()
            .recall
            .unwrap()
            .active_channels,
        vec!["fts", "keyword"]
    );
    let mut invalid = wire;
    invalid.recall.as_mut().unwrap().active_channels = vec!["api_key=sk-m5-channel-secret".into()];
    let error = sanitize_and_validate_wire_v2(invalid)
        .expect_err("channel names use the canonical reason validator");
    assert_eq!(
        error.kind,
        ContextEvidenceProjectionErrorKind::InvalidIdentifier
    );
    assert!(!error.to_string().contains("sk-m5-channel-secret"));
}

#[test]
fn root_byte_budget_rejects_combined_sections_over_8192_bytes_fail_closed() {
    let reason_40 = "a".repeat(40);
    // Keep EVERY individual section <= CONTEXT_EVIDENCE_SECTION_MAX_BYTES (2048),
    // while pushing the combined root payload over CONTEXT_EVIDENCE_ROOT_MAX_BYTES (8192).
    let wire = ContextControlEvidenceWireV2 {
        schema_revision: 2,
        budget: Some(BudgetEvidenceWire {
            section_schema_revision: Some(1),
            estimator_revision: Some(1),
            provider_window_units: Some(8000),
            output_reserve_units: Some(1000),
            output_reserve_source: None,
            output_limit_units: None,
            protocol_overhead_units: Some(256),
            hard_input_limit_units: Some(6278),
            raw_estimated_input_units: Some(640),
            effective_estimated_input_units: Some(640),
            pressure_state: Some("ok".to_owned()),
            degraded_reason: Some(reason_40.clone()),
            final_guard_evaluation: Some("evaluated".to_owned()),
            final_guard_state: Some("safe".to_owned()),
            final_guard_reason: Some("within_hard_limit".to_owned()),
            provider_call_allowed: Some(true),
        }),
        assembly: Some(AssemblyEvidenceWire {
            section_schema_revision: Some(1),
            request_source: Some("planned".to_owned()),
            policy_source: Some("release_default".to_owned()),
            decision_reason_counts: vec![
                zen_agent_domain::ContextDecisionReasonCountWire {
                    reason: Some(reason_40.clone()),
                    count: Some(1),
                };
                24
            ],
            ..Default::default()
        }),
        reduction: Some(ReductionEvidenceWire {
            section_schema_revision: Some(1),
            applied_stages: vec![reason_40.clone(); 38],
            ..Default::default()
        }),
        frontier: Some(FrontierEvidenceWire {
            section_schema_revision: Some(1),
            checkpoint_id: Some("c".repeat(120)),
            semantic_fold: Some(SemanticFoldEvidenceWire {
                evaluation: Some("evaluated".to_owned()),
                mode: Some("canary".to_owned()),
                attempt_state: Some("succeeded".to_owned()),
                outbound_data_classes: vec!["shareable_fact".to_owned(); 65],
                ..Default::default()
            }),
            ..Default::default()
        }),
        recall: Some(zen_agent_domain::RecallEvidenceWire {
            section_schema_revision: Some(2),
            reason_counts: vec![
                zen_agent_domain::RecallFusionReasonCountWire {
                    reason: Some(reason_40.clone()),
                    count: Some(1),
                };
                24
            ],
            ..Default::default()
        }),
        calibration: Some(CalibrationEvidenceWire {
            section_schema_revision: Some(1),
            evaluation: Some("evaluated".to_owned()),
            state: Some("calibrated".to_owned()),
            provider_id: Some("p".repeat(120)),
            model_id: Some("m".repeat(120)),
            configured_mode: Some("release_default".to_owned()),
            production_path: Some("calibrated".to_owned()),
            runtime_reason: Some(reason_40.clone()),
            estimate_reason: Some(reason_40.clone()),
            invalid_reason: Some(reason_40),
            raw_estimated_input_units: Some(640),
            effective_estimated_input_units: Some(640),
            effective_ratio_millis: Some(1000),
            canary_bucket: Some(12),
            estimator_revision: Some(1),
            policy_revision: Some(1),
        }),
    };
    for section_len in [
        serde_json::to_vec(&wire.budget).unwrap().len(),
        serde_json::to_vec(&wire.assembly).unwrap().len(),
        serde_json::to_vec(&wire.reduction).unwrap().len(),
        serde_json::to_vec(&wire.frontier).unwrap().len(),
        serde_json::to_vec(&wire.recall).unwrap().len(),
        serde_json::to_vec(&wire.calibration).unwrap().len(),
    ] {
        assert!(
            section_len <= zen_agent_domain::CONTEXT_EVIDENCE_SECTION_MAX_BYTES,
            "every section must stay within section cap (actual {section_len})"
        );
    }
    let encoded_root = serde_json::to_vec(&wire).expect("encode oversized root fixture");
    assert!(
        encoded_root.len() > zen_agent_domain::CONTEXT_EVIDENCE_ROOT_MAX_BYTES,
        "fixture must exceed root budget (actual {})",
        encoded_root.len()
    );
    let error = sanitize_and_validate_wire_v2(wire).expect_err("root budget must fail closed");
    assert_eq!(error.kind, ContextEvidenceProjectionErrorKind::RootTooLarge);
}

#[test]
fn domain_projection_never_bypasses_wire_identifier_and_secret_redaction() {
    for (bad_identifier, expected_kind) in [
        (
            "bearer top-secret-token".to_owned(),
            ContextEvidenceProjectionErrorKind::InvalidIdentifier,
        ),
        (
            "api_key=sk-domain-leak".to_owned(),
            ContextEvidenceProjectionErrorKind::InvalidIdentifier,
        ),
        (
            "provider\nid".to_owned(),
            ContextEvidenceProjectionErrorKind::InvalidIdentifier,
        ),
        (
            "x".repeat(zen_agent_domain::CONTEXT_EVIDENCE_IDENTIFIER_MAX_BYTES + 1),
            ContextEvidenceProjectionErrorKind::InvalidRange,
        ),
    ] {
        let mut evidence = domain_evidence();
        evidence.calibration.evaluation = zen_agent_domain::CalibrationEvaluation::Evaluated {
            state: zen_agent_domain::CalibrationAttemptState::Calibrated,
            provider_id: bad_identifier,
            model_id: "safe-model".to_owned(),
            production_path: zen_agent_domain::CalibrationProductionPath::Calibrated,
            runtime_reason: zen_agent_domain::CalibrationRuntimeDecisionReason::ReleaseDefault,
            estimate_reason: Some(zen_agent_domain::CalibrationEstimateDecisionReason::Active),
            invalid_reason: None,
            raw_estimated_input_units: 640,
            effective_estimated_input_units: 640,
            effective_ratio_millis: Some(1_000),
            canary_bucket: None,
        };
        let error = try_project_context_evidence(&evidence)
            .expect_err("domain projection must enforce wire identifier sanitization");
        assert_eq!(error.kind, expected_kind);
        assert!(!error.to_string().contains("top-secret-token"));
        assert!(!error.to_string().contains("sk-domain-leak"));

        let outcome = project_context_evidence_outcome(&evidence);
        assert!(outcome.evidence.is_none());
        assert_eq!(
            outcome.degraded_reason,
            Some(EvidenceProjectionDegradedReason::ProjectionFailed)
        );
    }
}

#[test]
fn wire_projection_is_modularized_and_uses_canonical_domain_parsers() {
    let source = include_str!("../src/context_evidence_wire.rs").replace("\r\n", "\n");
    assert!(
        source.contains("fn project_budget_wire(")
            && source.contains("fn project_frontier_wire(")
            && source.contains("fn project_calibration_wire("),
        "try_project_context_evidence must delegate pure section mapping to dedicated helpers"
    );
    assert!(
        source.contains("SemanticFoldAttemptState::parse_canonical")
            && source.contains("SemanticFoldFallbackReason::parse_canonical")
            && source.contains("SemanticCostState::parse_canonical"),
        "sanitize_semantic_fold_wire must reuse canonical domain parsers instead of handwritten allowlist arrays"
    );
}
