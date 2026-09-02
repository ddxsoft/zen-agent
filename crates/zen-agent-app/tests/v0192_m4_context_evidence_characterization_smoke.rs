use serde::Deserialize;
use serde_json::Value;
use zen_agent_app::RecallRuntimeDecisionReason;
use zen_agent_domain::{
    ContextFinalGuardEvaluatedPayload, ContextSignalEmittedPayload, EvidenceAuthoritySource,
    ModelCallStartedPayload, RuntimeEventId, RuntimeEventKind, RuntimeEventRecord, SessionId,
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
