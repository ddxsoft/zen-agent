use zen_agent_cli::client::{
    AssemblyEvidenceV2ClientSnapshot, BudgetEvidenceV2ClientSnapshot,
    CalibrationEvidenceV2ClientSnapshot, ContextControlEvidenceV2ClientSnapshot,
    ContextEvidenceReasonCountClientSnapshot, ContextEvidenceReasonSnapshot,
    FrontierEvidenceV2ClientSnapshot, RecallEvidenceV2ClientSnapshot,
    ReductionEvidenceV2ClientSnapshot, SemanticFoldEvidenceV2ClientSnapshot,
    SessionDiagnosticsSnapshot,
};

fn known(value: &str) -> ContextEvidenceReasonSnapshot {
    ContextEvidenceReasonSnapshot::Known(value.to_owned())
}

fn full_evidence() -> ContextControlEvidenceV2ClientSnapshot {
    ContextControlEvidenceV2ClientSnapshot {
        schema_revision: 2,
        budget: Some(BudgetEvidenceV2ClientSnapshot {
            section_schema_revision: 1,
            estimator_revision: 1,
            provider_window_units: 8192,
            output_reserve_units: 1024,
            protocol_overhead_units: 890,
            hard_input_limit_units: 6278,
            raw_estimated_input_units: 640,
            effective_estimated_input_units: 810,
            pressure_state: "ok".to_owned(),
            degraded_reason: None,
            final_guard_evaluation: "evaluated".to_owned(),
            final_guard_state: Some("safe".to_owned()),
            final_guard_reason: Some(known("within_hard_limit")),
            provider_call_allowed: Some(true),
        }),
        assembly: Some(AssemblyEvidenceV2ClientSnapshot {
            section_schema_revision: 1,
            request_source: "planned".to_owned(),
            policy_source: "release_default".to_owned(),
            normalization_reason: None,
            candidate_count: 5,
            decision_count: 5,
            selected_candidate_count: 3,
            dropped_candidate_count: 2,
            decision_reason_counts: vec![
                ContextEvidenceReasonCountClientSnapshot {
                    reason: known("required_candidate"),
                    count: 3,
                },
                ContextEvidenceReasonCountClientSnapshot {
                    reason: known("lower_relevance"),
                    count: 2,
                },
            ],
            estimated_input_units: 810,
            rendered_input_units: 810,
            estimate_drift_units: 0,
            requires_reduction: false,
            planning_latency_micros: 25,
        }),
        reduction: Some(ReductionEvidenceV2ClientSnapshot {
            section_schema_revision: 1,
            invocation: "submit_prompt".to_owned(),
            apply_mode: "no_apply".to_owned(),
            effective_units_before: 810,
            effective_units_after: 810,
            applied_stages: Vec::new(),
            skipped_reasons: Vec::new(),
            degraded_reasons: Vec::new(),
            stage_remeasure_count: 0,
            final_estimated_input_units: 810,
            final_guard_evaluation: "evaluated".to_owned(),
            final_guard_state: Some("safe".to_owned()),
            final_guard_reason: Some(known("within_hard_limit")),
            provider_call_allowed: Some(true),
        }),
        frontier: Some(FrontierEvidenceV2ClientSnapshot {
            section_schema_revision: 1,
            configured_mode: "bounded".to_owned(),
            effective_mode: "bounded".to_owned(),
            policy_source: "release_default".to_owned(),
            resolution_reason: known("release_default_selected"),
            selection: "committed".to_owned(),
            skip_reason: None,
            terminal_reason: None,
            source_sequence_start: Some(1),
            source_sequence_end: Some(9),
            checkpoint_id: Some("checkpoint-1".to_owned()),
            projection_through_sequence_no: Some(9),
            cas_count: 1,
            cas_outcome: "advanced".to_owned(),
            final_guard_required: true,
            semantic_fold: Some(SemanticFoldEvidenceV2ClientSnapshot {
                evaluation: "evaluated".to_owned(),
                mode: "canary".to_owned(),
                attempt_state: "succeeded".to_owned(),
                fallback_reason: None,
                outbound_digest_sha256: Some(
                    "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef".to_owned(),
                ),
                outbound_policy_decision: Some("allow".to_owned()),
                outbound_policy_revision: 1,
                outbound_data_classes: vec!["shareable_fact".to_owned()],
                summary_bytes: Some(512),
                summary_units: Some(128),
                input_tokens: Some(256),
                output_tokens: Some(64),
                total_tokens: Some(320),
                estimated_cost_micros: Some(500),
                cost_state: "estimated".to_owned(),
                latency_micros: Some(100_000),
            }),
        }),
        recall: Some(RecallEvidenceV2ClientSnapshot {
            section_schema_revision: 1,
            score_revision: 1,
            configured_mode: "release_default".to_owned(),
            production_path: "normalized".to_owned(),
            runtime_reason: known("release_default"),
            channel_count: 2,
            raw_hit_count: 5,
            unique_identity_count: 5,
            merged_candidate_count: 5,
            scored_count: 5,
            post_gate_count: 3,
            selected_count: 2,
            reason_counts: Vec::new(),
        }),
        calibration: Some(CalibrationEvidenceV2ClientSnapshot {
            section_schema_revision: 1,
            evaluation: "evaluated".to_owned(),
            state: Some("calibrated".to_owned()),
            provider_id: Some("provider-a".to_owned()),
            model_id: Some("model-a".to_owned()),
            estimator_revision: 1,
            policy_revision: 1,
            configured_mode: "release_default".to_owned(),
            production_path: Some("calibrated".to_owned()),
            runtime_reason: Some(known("release_default")),
            estimate_reason: Some(known("active")),
            invalid_reason: None,
            raw_estimated_input_units: 640,
            effective_estimated_input_units: 810,
            effective_ratio_millis: Some(1266),
            canary_bucket: None,
        }),
    }
}

fn full_snapshot() -> SessionDiagnosticsSnapshot {
    let mut snapshot = SessionDiagnosticsSnapshot::empty_for_test();
    snapshot.context_control_evidence_v2 = Some(full_evidence());
    snapshot.context_evidence_authority_source = Some("v2_section".to_owned());
    snapshot
}

#[test]
fn human_output_appends_exact_v2_block_without_changing_legacy_prefix() {
    let legacy = SessionDiagnosticsSnapshot::empty_for_test();
    let legacy_prefix = zen_agent_cli::format_diagnostics(&legacy);
    let rendered = zen_agent_cli::format_diagnostics(&full_snapshot());
    let expected = concat!(
        "context_evidence_v2:\n",
        "  schema_revision=2 authority=v2_section conflicts=0 degraded=none\n",
        "  budget: pressure=ok effective_input=810 hard_limit=6278 guard=evaluated/safe/within_hard_limit allowed=true\n",
        "  assembly: source=planned policy=release_default candidates=5 selected=3 dropped=2 reasons=required_candidate:3,lower_relevance:2 reduction=false\n",
        "  reduction: mode=no_apply units=810/810 stages=0 degraded=0 guard=evaluated/safe/within_hard_limit allowed=true\n",
        "  frontier: configured=bounded effective=bounded selection=committed reason=release_default_selected range=1..9 cas=advanced/1\n",
        "  semantic_fold: evaluation=evaluated mode=canary state=succeeded reason=none policy_revision=1 classes=shareable_fact digest=0123456789ab summary=512/128 usage=256/64/320 cost=estimated/500 latency_us=100000\n",
        "  recall: path=normalized candidates=5 post_gate=3 selected=2 reason=release_default\n",
        "  calibration: evaluation=evaluated state=calibrated route=provider-a/model-a raw=640 effective=810 ratio=1266 reason=release_default\n"
    );

    assert!(rendered.starts_with(&legacy_prefix));
    assert_eq!(&rendered[legacy_prefix.len()..], expected);
}

#[test]
fn human_output_uses_unknown_and_omits_fake_context_stage_values() {
    let mut snapshot = SessionDiagnosticsSnapshot::empty_for_test();
    let mut evidence = full_evidence();
    evidence.frontier.as_mut().unwrap().resolution_reason = ContextEvidenceReasonSnapshot::Unknown;
    let semantic = evidence
        .frontier
        .as_mut()
        .unwrap()
        .semantic_fold
        .as_mut()
        .unwrap();
    semantic.attempt_state = "future_attempt".to_owned();
    semantic.fallback_reason = Some("future_reason".to_owned());
    evidence.budget.as_mut().unwrap().final_guard_evaluation = "not_evaluated".to_owned();
    evidence.budget.as_mut().unwrap().final_guard_state = None;
    evidence.budget.as_mut().unwrap().final_guard_reason = None;
    evidence.budget.as_mut().unwrap().provider_call_allowed = None;
    evidence
        .budget
        .as_mut()
        .unwrap()
        .effective_estimated_input_units = 0;
    evidence.budget.as_mut().unwrap().hard_input_limit_units = 0;
    let reduction = evidence.reduction.as_mut().unwrap();
    reduction.final_guard_evaluation = "not_evaluated".to_owned();
    reduction.final_guard_state = None;
    reduction.final_guard_reason = None;
    reduction.provider_call_allowed = None;
    reduction.effective_units_before = 0;
    reduction.effective_units_after = 0;
    evidence.calibration.as_mut().unwrap().evaluation = "not_evaluated".to_owned();
    evidence.calibration.as_mut().unwrap().state = None;
    evidence.calibration.as_mut().unwrap().provider_id = None;
    evidence.calibration.as_mut().unwrap().model_id = None;
    evidence.calibration.as_mut().unwrap().runtime_reason = None;
    snapshot.context_control_evidence_v2 = Some(evidence);

    let rendered = zen_agent_cli::format_diagnostics(&snapshot);
    assert!(rendered.contains("reason=unknown"));
    assert!(rendered.contains("state=future_attempt reason=future_reason"));
    assert!(rendered.contains("effective_input=unknown hard_limit=unknown guard=not_evaluated"));
    assert!(rendered.contains("units=unknown/unknown"));
    assert!(rendered.contains("calibration: evaluation=not_evaluated\n"));
    assert!(!rendered.contains("route=-/-"));

    let evidence = snapshot.context_control_evidence_v2.as_mut().unwrap();
    let reduction = evidence.reduction.as_mut().unwrap();
    reduction.apply_mode.clear();
    reduction.final_guard_evaluation = "evaluated".to_owned();
    reduction.effective_units_after = 5402;
    let budget = evidence.budget.as_mut().unwrap();
    budget.final_guard_evaluation = "evaluated".to_owned();
    budget.effective_estimated_input_units = 200;
    let rendered = zen_agent_cli::format_diagnostics(&snapshot);
    assert!(rendered.contains("units=unknown/5402"));
    assert!(rendered.contains("effective_input=200 hard_limit=unknown"));
}

#[test]
fn semantic_human_and_json_outputs_do_not_emit_unsafe_values() {
    let marker = "Bearer eyJhbGciOiJIUzI1NiJ9.secret";
    let corpus: serde_json::Value = serde_json::from_str(include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../scripts/fixtures/v0192-m4-context-evidence-safety-corpus.json"
    )))
    .unwrap();
    let corpus_inputs = corpus
        .as_array()
        .unwrap()
        .iter()
        .map(|case| case["input"].as_str().unwrap().to_owned())
        .collect::<Vec<_>>();
    let mut snapshot = full_snapshot();
    let semantic = snapshot
        .context_control_evidence_v2
        .as_mut()
        .unwrap()
        .frontier
        .as_mut()
        .unwrap()
        .semantic_fold
        .as_mut()
        .unwrap();
    semantic.attempt_state = marker.to_owned();
    semantic.fallback_reason = Some(marker.to_owned());
    semantic.outbound_digest_sha256 = Some(marker.to_owned());
    semantic.outbound_data_classes = corpus_inputs.clone();
    let human = zen_agent_cli::format_diagnostics(&snapshot);
    assert!(!human.contains(marker));
    let json = zen_agent_cli::output::session_diagnostics_json_value(snapshot).to_string();
    assert!(!json.contains(marker));
    for input in corpus_inputs {
        assert!(!human.contains(&input), "human output leaked safety input");
        assert!(!json.contains(&input), "JSON output leaked safety input");
    }
}

#[test]
fn json_output_contains_additive_typed_fields_and_no_raw_unknown_reason() {
    let json = zen_agent_cli::output::session_diagnostics_json_value(full_snapshot());

    assert_eq!(
        json["diagnostics"]["context_evidence_v2"]["schema_revision"],
        2
    );
    assert_eq!(
        json["diagnostics"]["context_evidence_authority_source"],
        "v2_section"
    );
    assert_eq!(json["diagnostics"]["context_evidence_conflict_count"], 0);
    assert!(json["diagnostics"]["context_evidence_degraded_reason"].is_null());

    let mut unknown = full_snapshot();
    unknown
        .context_control_evidence_v2
        .as_mut()
        .unwrap()
        .calibration
        .as_mut()
        .unwrap()
        .runtime_reason = Some(ContextEvidenceReasonSnapshot::Unknown);
    let encoded = zen_agent_cli::output::session_diagnostics_json_value(unknown).to_string();
    assert!(encoded.contains("unknown"));
    assert!(!encoded.contains("future_reason"));
    let corpus: serde_json::Value = serde_json::from_str(include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../scripts/fixtures/v0192-m4-context-evidence-safety-corpus.json"
    )))
    .unwrap();
    for case in corpus.as_array().unwrap() {
        if case["expected_redacted"].as_bool() == Some(true) {
            let marker = case["input"].as_str().unwrap();
            assert!(!encoded.contains(marker), "leaked safety marker: {marker}");
        }
    }
}
