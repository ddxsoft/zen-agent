use serde_json::{json, Value};
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_domain::{
    ContextEvidenceSection, EvidenceAuthoritySource, EvidenceProjectionDegradedReason,
    RuntimeEventId, RuntimeEventKind, RuntimeEventRecord, SessionId,
};

fn assert_or_update_fixture(name: &str, contents: &str) {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../scripts/fixtures")
        .join(name);
    if std::env::var("ZEN_UPDATE_M4_COMPAT_FIXTURES").as_deref() == Ok("1") {
        std::fs::write(&path, contents).expect("update M4 compatibility fixture");
    }
    // Object order is not part of the JSON wire contract. Field presence,
    // values and array order remain checked against the frozen fixture.
    let expected: Value =
        serde_json::from_str(&std::fs::read_to_string(&path).expect("read M4 fixture"))
            .expect("decode M4 fixture");
    let actual: Value = serde_json::from_str(contents).expect("decode generated snapshot");
    assert_eq!(expected, actual);
}

fn event(sequence_no: i64, event_kind: RuntimeEventKind, payload: Value) -> RuntimeEventRecord {
    RuntimeEventRecord {
        event_id: RuntimeEventId(Uuid::new_v4()),
        session_id: SessionId(Uuid::new_v4()),
        sequence_no,
        event_kind,
        payload_json: payload.to_string(),
        recorded_at: OffsetDateTime::UNIX_EPOCH,
    }
}

fn legacy_model(reason: &str, v2: Option<Value>, degraded: Option<Value>) -> Value {
    let mut value = json!({
        "provider": "provider-a",
        "model": "model-a",
        "context_request_source": "planned",
        "context_policy_source": "release_default",
        "global_planner_candidate_count": 2,
        "global_planner_decision_count": 2,
        "global_planner_selected_candidate_count": 1,
        "global_planner_dropped_candidate_count": 1,
        "calibration_configured_mode": "release_default",
        "calibration_production_path": "calibrated",
        "calibration_reason": reason,
        "calibration_raw_estimated_input_units": 640,
        "calibration_effective_estimated_input_units": 810
    });
    if let Some(v2) = v2 {
        value["context_control_evidence_v2"] = v2;
    }
    if let Some(degraded) = degraded {
        value["context_evidence_projection_degraded_reason"] = degraded;
    }
    value
}

fn calibration_v2(reason: &str) -> Value {
    json!({
        "schema_revision": 2,
        "assembly": {
            "section_schema_revision": 1,
            "request_source": "planned",
            "policy_source": "release_default",
            "candidate_count": 2,
            "decision_count": 2,
            "selected_candidate_count": 1,
            "dropped_candidate_count": 1,
            "requires_reduction": false,
            "decision_reason_counts": []
        },
        "calibration": {
            "section_schema_revision": 1,
            "evaluation": "evaluated",
            "state": "calibrated",
            "provider_id": "provider-a",
            "model_id": "model-a",
            "configured_mode": "release_default",
            "production_path": "calibrated",
            "runtime_reason": reason,
            "estimate_reason": "active",
            "raw_estimated_input_units": 640,
            "effective_estimated_input_units": 810
        }
    })
}

#[test]
fn partial_v2_falls_back_per_section_and_conflicts_are_section_bounded() {
    let partial = json!({
        "schema_revision": 2,
        "budget": {
            "section_schema_revision": 1,
            "pressure_state": "ok",
            "final_guard_evaluation": "not_evaluated"
        }
    });
    let mixed = zen_agent_app::resolve_context_evidence_for_test(&[event(
        1,
        RuntimeEventKind::ModelCallStarted,
        legacy_model("release_default", Some(partial), None),
    )])
    .expect("mixed evidence");
    assert_eq!(mixed.source, EvidenceAuthoritySource::MixedSectionFallback);
    assert!(mixed.evidence.budget.is_some());
    assert!(mixed.evidence.calibration.is_some());

    let conflict = zen_agent_app::resolve_context_evidence_for_test(&[event(
        2,
        RuntimeEventKind::ModelCallStarted,
        legacy_model(
            "diagnostics_only",
            Some(calibration_v2("release_default")),
            None,
        ),
    )])
    .expect("conflicting evidence");
    assert_eq!(conflict.source, EvidenceAuthoritySource::V2Section);
    assert_eq!(conflict.conflicts.len(), 1);
    assert_eq!(
        conflict.conflicts[0].section,
        ContextEvidenceSection::Calibration
    );
    assert_eq!(conflict.conflicts[0].v2_reason, "release_default");
    assert_eq!(conflict.conflicts[0].legacy_reason, "diagnostics_only");

    let fixture = serde_json::to_string_pretty(&json!({
        "authority_source": conflict.source,
        "conflict_count": conflict.conflicts.len(),
        "conflicts": conflict.conflicts,
    }))
    .expect("serialize product conflict fixture")
        + "\n";
    assert_or_update_fixture("v0192-m4-new-diagnostics-conflict.json", &fixture);
}

#[test]
fn malformed_v2_and_control_metadata_preserve_legacy_fallback() {
    let mut secret = calibration_v2("release_default");
    secret["calibration"]["provider_id"] = json!("api_key=do-not-expose");
    let mut oversized = calibration_v2("release_default");
    oversized["calibration"]["provider_id"] =
        json!("p".repeat(zen_agent_domain::CONTEXT_EVIDENCE_IDENTIFIER_MAX_BYTES + 1));
    let cases = [
        legacy_model("release_default", Some(json!({"schema_revision": 1})), None),
        legacy_model(
            "release_default",
            Some(json!({"schema_revision": 2, "calibration": "wrong-type"})),
            None,
        ),
        legacy_model(
            "release_default",
            Some(calibration_v2("release_default")),
            Some(json!("unknown_degraded_control")),
        ),
        legacy_model(
            "release_default",
            Some(calibration_v2("release_default")),
            Some(json!("context_evidence_projection_degraded")),
        ),
        legacy_model("release_default", Some(secret), None),
        legacy_model("release_default", Some(oversized), None),
    ];
    for (index, payload) in cases.into_iter().enumerate() {
        let resolved = zen_agent_app::resolve_context_evidence_for_test(&[event(
            index as i64 + 1,
            RuntimeEventKind::ModelCallStarted,
            payload,
        )])
        .expect("legacy fallback survives malformed optional V2");
        assert_eq!(resolved.source, EvidenceAuthoritySource::LegacyFlatFallback);
        assert_eq!(
            resolved.degraded_reason,
            Some(EvidenceProjectionDegradedReason::ProjectionFailed)
        );
        assert!(resolved.evidence.calibration.is_some());
    }
}

#[test]
fn unknown_ordinary_reason_is_bounded_to_unknown_without_exposing_input() {
    let resolved = zen_agent_app::resolve_context_evidence_for_test(&[event(
        1,
        RuntimeEventKind::ModelCallStarted,
        legacy_model(
            "release_default",
            Some(calibration_v2("future_unbounded_reason")),
            None,
        ),
    )])
    .expect("unknown ordinary reason resolves");
    assert_eq!(resolved.source, EvidenceAuthoritySource::V2Section);
    assert_eq!(
        resolved
            .evidence
            .calibration
            .expect("calibration")
            .runtime_reason
            .as_deref(),
        Some("unknown")
    );
}

#[test]
fn legacy_only_history_is_not_rejected_or_promoted_to_v2_authority() {
    let resolved = zen_agent_app::resolve_context_evidence_for_test(&[event(
        1,
        RuntimeEventKind::ModelCallStarted,
        legacy_model("release_default", None, None),
    )])
    .expect("legacy evidence");
    assert_eq!(resolved.source, EvidenceAuthoritySource::LegacyFlatFallback);
    assert_eq!(resolved.degraded_reason, None);
    assert!(resolved.evidence.calibration.is_some());
}

#[tokio::test]
async fn session_diagnostics_exposes_resolved_additive_evidence_fields() -> anyhow::Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app()
        .await?;
    let started = service.session().start_session().await?;
    service
        .session()
        .submit_prompt(
            started.session_id.clone(),
            "diagnostics evidence snapshot".to_owned(),
        )
        .await?;
    let diagnostics = service
        .session()
        .inspect_session(started.session_id, 0, 100)
        .await?;
    assert_eq!(
        diagnostics.context_evidence_authority_source,
        Some(EvidenceAuthoritySource::V2Section)
    );
    assert_eq!(diagnostics.context_evidence_degraded_reason, None);
    assert!(
        diagnostics.context_evidence_conflicts.is_empty(),
        "dual-written fields from one typed source must not conflict: {:?}",
        diagnostics.context_evidence_conflicts
    );
    let evidence = diagnostics
        .context_control_evidence_v2
        .expect("resolved diagnostics V2");
    assert_eq!(evidence.schema_revision, 2);
    assert!(evidence.budget.is_some());
    assert!(evidence.assembly.is_some());
    assert!(evidence.calibration.is_some());
    Ok(())
}
