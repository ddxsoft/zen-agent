use serde::Deserialize;
use serde_json::{json, Value};
use zen_agent_app::RecallRuntimeDecisionReason;
use zen_agent_domain::{
    AssemblyEvidenceWire, BudgetEvidenceWire, CalibrationEvidenceWire,
    ContextControlEvidenceWireV2, ContextFinalGuardEvaluatedPayload, ContextSignalEmittedPayload,
    EvidenceAuthoritySource, FrontierEvidenceWire, ModelCallStartedPayload, RecallEvidenceWire,
    ReductionEvidenceWire, RuntimeEventId, RuntimeEventKind, RuntimeEventRecord, SessionId,
};

#[derive(Debug, Deserialize)]
struct LegacyFixtureEvent {
    event_kind: String,
    payload: Value,
}

fn legacy_events() -> Vec<LegacyFixtureEvent> {
    serde_json::from_str(include_str!("fixtures/v0192_m4_legacy_context_events.json"))
        .expect("valid M4 legacy event fixture")
}

fn complete_v2_fixture(evaluated: bool) -> ContextControlEvidenceWireV2 {
    let value = ContextControlEvidenceWireV2 {
        schema_revision: 2,
        budget: Some(BudgetEvidenceWire {
            section_schema_revision: Some(1),
            pressure_state: Some("ok".into()),
            hard_input_limit_units: Some(6278),
            raw_estimated_input_units: Some(640),
            effective_estimated_input_units: Some(810),
            final_guard_evaluation: Some(
                if evaluated {
                    "evaluated"
                } else {
                    "not_evaluated"
                }
                .into(),
            ),
            final_guard_state: evaluated.then(|| "safe".into()),
            final_guard_reason: evaluated.then(|| "within_hard_limit".into()),
            provider_call_allowed: evaluated.then_some(true),
            ..Default::default()
        }),
        assembly: Some(AssemblyEvidenceWire {
            section_schema_revision: Some(1),
            request_source: Some("planned".into()),
            policy_source: Some("release_default".into()),
            candidate_count: Some(5),
            decision_count: Some(5),
            selected_candidate_count: Some(3),
            dropped_candidate_count: Some(2),
            requires_reduction: Some(false),
            estimated_input_units: Some(810),
            rendered_input_units: Some(810),
            ..Default::default()
        }),
        reduction: Some(ReductionEvidenceWire {
            section_schema_revision: Some(1),
            invocation: Some("submit_prompt".into()),
            apply_mode: Some("no_apply".into()),
            effective_units_before: Some(810),
            effective_units_after: Some(810),
            final_estimated_input_units: Some(810),
            final_guard_evaluation: Some(
                if evaluated {
                    "evaluated"
                } else {
                    "not_evaluated"
                }
                .into(),
            ),
            final_guard_state: evaluated.then(|| "safe".into()),
            final_guard_reason: evaluated.then(|| "within_hard_limit".into()),
            provider_call_allowed: evaluated.then_some(true),
            ..Default::default()
        }),
        frontier: Some(FrontierEvidenceWire {
            section_schema_revision: Some(1),
            configured_mode: Some("bounded".into()),
            effective_mode: Some("bounded".into()),
            policy_source: Some("release_default".into()),
            resolution_reason: Some("release_default_selected".into()),
            selection: Some("committed".into()),
            source_sequence_start: Some(1),
            source_sequence_end: Some(9),
            checkpoint_id: Some("checkpoint-1".into()),
            projection_through_sequence_no: Some(9),
            cas_count: Some(1),
            cas_outcome: Some("advanced".into()),
            final_guard_required: Some(true),
            semantic_fold: None,
            ..Default::default()
        }),
        recall: Some(RecallEvidenceWire {
            section_schema_revision: Some(1),
            score_revision: Some(1),
            configured_mode: Some("release_default".into()),
            production_path: Some("normalized".into()),
            runtime_reason: Some("release_default".into()),
            channel_count: Some(2),
            raw_hit_count: Some(5),
            unique_identity_count: Some(5),
            merged_candidate_count: Some(5),
            scored_count: Some(4),
            post_gate_count: Some(3),
            selected_count: Some(2),
            ..Default::default()
        }),
        calibration: Some(CalibrationEvidenceWire {
            section_schema_revision: Some(1),
            evaluation: Some(
                if evaluated {
                    "evaluated"
                } else {
                    "not_evaluated"
                }
                .into(),
            ),
            state: evaluated.then(|| "calibrated".into()),
            provider_id: evaluated.then(|| "provider-a".into()),
            model_id: evaluated.then(|| "model-a".into()),
            configured_mode: Some("release_default".into()),
            production_path: evaluated.then(|| "calibrated".into()),
            runtime_reason: evaluated.then(|| "release_default".into()),
            estimate_reason: Some("active".into()),
            raw_estimated_input_units: evaluated.then_some(640),
            effective_estimated_input_units: evaluated.then_some(810),
            ..Default::default()
        }),
    };
    zen_agent_domain::sanitize_and_validate_wire_v2(value)
        .expect("generated compatibility fixture must satisfy product wire validation")
}

#[test]
fn current_product_types_generate_the_committed_event_fixture() {
    let context_v2 = complete_v2_fixture(false);
    let attempt_v2 = complete_v2_fixture(true);
    let generated = legacy_events()
        .into_iter()
        .map(|event| {
            let payload = match event.event_kind.as_str() {
                "ContextSignalEmitted" => {
                    let mut p: ContextSignalEmittedPayload =
                        serde_json::from_value(event.payload).unwrap();
                    p.context_control_evidence_v2 = Some(context_v2.clone());
                    serde_json::to_value(p).unwrap()
                }
                "ModelCallStarted" => {
                    let mut p: ModelCallStartedPayload =
                        serde_json::from_value(event.payload).unwrap();
                    p.context_control_evidence_v2 = Some(attempt_v2.clone());
                    serde_json::to_value(p).unwrap()
                }
                "ContextFinalGuardEvaluated" => {
                    let mut p: ContextFinalGuardEvaluatedPayload =
                        serde_json::from_value(event.payload).unwrap();
                    p.context_control_evidence_v2 = Some(attempt_v2.clone());
                    serde_json::to_value(p).unwrap()
                }
                other => panic!("unexpected legacy fixture event {other}"),
            };
            json!({"event_kind": event.event_kind, "payload": payload})
        })
        .collect::<Vec<_>>();
    let contents = serde_json::to_string_pretty(&generated).unwrap() + "\n";
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../scripts/fixtures/v0192-m4-new-context-event.json");
    if std::env::var("ZEN_UPDATE_M4_COMPAT_FIXTURES").as_deref() == Ok("1") {
        std::fs::write(&path, &contents).unwrap();
    }
    // Object order depends on the workspace serde_json feature graph.
    // Preserve every field and array position in the frozen wire fixture.
    let expected: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    let actual: Value = serde_json::from_str(&contents).unwrap();
    assert_eq!(expected, actual);
}

#[test]
fn legacy_context_events_decode_without_v2() {
    let events = legacy_events();
    assert_eq!(events.len(), 3);

    for event in events {
        let encoded = match event.event_kind.as_str() {
            "ContextSignalEmitted" => {
                let payload: ContextSignalEmittedPayload =
                    serde_json::from_value(event.payload).expect("legacy context signal decodes");
                assert_eq!(payload.pressure_state, "OK");
                assert_eq!(payload.memory_recall_selected_count, Some(2));
                serde_json::to_string(&payload).expect("context signal reserializes")
            }
            "ModelCallStarted" => {
                let payload: ModelCallStartedPayload =
                    serde_json::from_value(event.payload).expect("legacy model start decodes");
                assert_eq!(payload.provider, "provider-a");
                assert_eq!(
                    payload.calibration_effective_estimated_input_units,
                    Some(810)
                );
                serde_json::to_string(&payload).expect("model start reserializes")
            }
            "ContextFinalGuardEvaluated" => {
                let payload: ContextFinalGuardEvaluatedPayload =
                    serde_json::from_value(event.payload).expect("legacy final guard decodes");
                assert!(payload.provider_call_allowed);
                assert_eq!(payload.reason, "within_hard_limit");
                serde_json::to_string(&payload).expect("final guard reserializes")
            }
            other => panic!("unexpected legacy fixture event {other}"),
        };
        assert!(!encoded.contains("\"schema_revision\":2"));
        assert!(!encoded.contains("context_control_evidence_v2"));
    }

    let recall_runtime_names = [
        RecallRuntimeDecisionReason::LegacyConfigured,
        RecallRuntimeDecisionReason::ShadowConfigured,
        RecallRuntimeDecisionReason::CanarySelected,
        RecallRuntimeDecisionReason::CanaryNotSelected,
        RecallRuntimeDecisionReason::ReleaseDefault,
        RecallRuntimeDecisionReason::KillSwitch,
    ]
    .map(|reason| serde_json::to_value(reason).expect("recall reason serializes"));
    assert_eq!(
        recall_runtime_names,
        [
            Value::String("legacy_configured".to_owned()),
            Value::String("shadow_configured".to_owned()),
            Value::String("canary_selected".to_owned()),
            Value::String("canary_not_selected".to_owned()),
            Value::String("release_default".to_owned()),
            Value::String("kill_switch".to_owned()),
        ]
    );
}

#[test]
fn runtime_events_dual_write_v2_and_legacy_from_one_typed_source() {
    let v2 = zen_agent_domain::ContextControlEvidenceWireV2 {
        schema_revision: 2,
        ..Default::default()
    };
    for event in legacy_events() {
        let encoded = match event.event_kind.as_str() {
            "ContextSignalEmitted" => {
                let mut payload: ContextSignalEmittedPayload =
                    serde_json::from_value(event.payload).expect("legacy context signal decodes");
                payload.context_control_evidence_v2 = Some(v2.clone());
                assert_eq!(payload.pressure_state, "OK");
                serde_json::to_string(&payload).expect("dual-write context signal serializes")
            }
            "ModelCallStarted" => {
                let mut payload: ModelCallStartedPayload =
                    serde_json::from_value(event.payload).expect("legacy model start decodes");
                payload.context_control_evidence_v2 = Some(v2.clone());
                assert_eq!(payload.provider, "provider-a");
                serde_json::to_string(&payload).expect("dual-write model start serializes")
            }
            "ContextFinalGuardEvaluated" => {
                let mut payload: ContextFinalGuardEvaluatedPayload =
                    serde_json::from_value(event.payload).expect("legacy final guard decodes");
                payload.context_control_evidence_v2 = Some(v2.clone());
                assert!(payload.provider_call_allowed);
                serde_json::to_string(&payload).expect("dual-write final guard serializes")
            }
            other => panic!("unexpected legacy fixture event {other}"),
        };
        let value: Value = serde_json::from_str(&encoded).expect("dual-write payload decodes");
        assert_eq!(value["context_control_evidence_v2"]["schema_revision"], 2);
    }
}

#[test]
fn diagnostics_prefers_v2_sections_and_falls_back_per_section() {
    let session_id = SessionId(uuid::Uuid::new_v4());
    let events = legacy_events()
        .into_iter()
        .enumerate()
        .map(|(index, fixture)| RuntimeEventRecord {
            event_id: RuntimeEventId(uuid::Uuid::new_v4()),
            session_id: session_id.clone(),
            sequence_no: index as i64 + 1,
            event_kind: match fixture.event_kind.as_str() {
                "ContextSignalEmitted" => RuntimeEventKind::ContextSignalEmitted,
                "ModelCallStarted" => RuntimeEventKind::ModelCallStarted,
                "ContextFinalGuardEvaluated" => RuntimeEventKind::ContextFinalGuardEvaluated,
                other => panic!("unexpected legacy fixture event {other}"),
            },
            payload_json: fixture.payload.to_string(),
            recorded_at: time::OffsetDateTime::UNIX_EPOCH,
        })
        .collect::<Vec<_>>();
    let resolved = zen_agent_app::resolve_context_evidence_for_test(&events)
        .expect("legacy diagnostics evidence");
    assert_eq!(resolved.source, EvidenceAuthoritySource::LegacyFlatFallback);
    assert!(resolved.evidence.budget.is_some());
    assert!(resolved.evidence.assembly.is_some());
    assert!(resolved.evidence.recall.is_some());
    assert!(resolved.evidence.calibration.is_some());
}
