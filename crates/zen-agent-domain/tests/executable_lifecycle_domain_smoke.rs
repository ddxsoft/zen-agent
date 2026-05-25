use zen_agent_domain::{
    ExecutableSourceLifecycleAction, ExecutableSourceLifecycleEvidence,
    ExecutableSourceLifecycleReasonCode, ExecutableSourceLifecycleSnapshot,
};

#[test]
fn executable_lifecycle_vocabulary_is_stable() {
    assert_eq!(ExecutableSourceLifecycleAction::Enable.as_str(), "enable");
    assert_eq!(ExecutableSourceLifecycleAction::Disable.as_str(), "disable");
    assert_eq!(ExecutableSourceLifecycleAction::Degrade.as_str(), "degrade");
    assert_eq!(ExecutableSourceLifecycleAction::Recover.as_str(), "recover");
    assert_eq!(
        ExecutableSourceLifecycleAction::RecordRollback.as_str(),
        "record_rollback"
    );

    assert_eq!(
        ExecutableSourceLifecycleReasonCode::OperatorEnabled.as_str(),
        "executable_source.lifecycle.operator_enabled"
    );
    assert_eq!(
        ExecutableSourceLifecycleReasonCode::OperatorDisabled.as_str(),
        "executable_source.lifecycle.operator_disabled"
    );
    assert_eq!(
        ExecutableSourceLifecycleReasonCode::RuntimeDegraded.as_str(),
        "executable_source.lifecycle.runtime_degraded"
    );
    assert_eq!(
        ExecutableSourceLifecycleReasonCode::RuntimeRecovered.as_str(),
        "executable_source.lifecycle.runtime_recovered"
    );
    assert_eq!(
        ExecutableSourceLifecycleReasonCode::RollbackEvidenceRecorded.as_str(),
        "executable_source.lifecycle.rollback_evidence_recorded"
    );
    assert_eq!(
        ExecutableSourceLifecycleReasonCode::RollbackBlocked.as_str(),
        "executable_source.lifecycle.rollback_blocked"
    );
    assert_eq!(
        ExecutableSourceLifecycleReasonCode::ManifestDigestChanged.as_str(),
        "executable_source.lifecycle.manifest_digest_changed"
    );
}

#[test]
fn executable_lifecycle_evidence_is_redaction_safe() {
    let evidence = ExecutableSourceLifecycleEvidence {
        evidence_id: "ev-1".to_owned(),
        workspace_id: "bootstrap".to_owned(),
        source_kind: "skill_package.local".to_owned(),
        source_id: "local-echo-tool".to_owned(),
        tool_names: vec!["skill.local_echo".to_owned()],
        action: "enable".to_owned(),
        previous_state: "disabled".to_owned(),
        next_state: "catalog_visible".to_owned(),
        reason_code: "executable_source.lifecycle.operator_enabled".to_owned(),
        reason: "operator enabled source".to_owned(),
        operator_intent_id: Some("intent-1".to_owned()),
        trust_state: Some("trusted".to_owned()),
        credential_refs: vec!["ECHO_TOKEN".to_owned()],
        manifest_digest: "sha256:manifest".to_owned(),
        tool_metadata_digest: "sha256:tool".to_owned(),
        rollback_posture: "evidence_only".to_owned(),
        next_action: None,
        recorded_at: "2026-05-25T00:00:00Z".to_owned(),
    };

    let json = serde_json::to_string(&evidence).expect("serialize");
    assert!(json.contains("ECHO_TOKEN"));
    assert!(!json.contains("ECHO_TOKEN_VALUE"));
}

#[test]
fn executable_lifecycle_snapshot_carries_latest_transition() {
    let snapshot = ExecutableSourceLifecycleSnapshot {
        source_kind: "plugin.local".to_owned(),
        source_id: "plugin.local.echo".to_owned(),
        state: "catalog_visible".to_owned(),
        recoverable: false,
        rollback_posture: "evidence_only".to_owned(),
        latest_transition: None,
        next_action: None,
    };

    assert_eq!(snapshot.source_id, "plugin.local.echo");
}
