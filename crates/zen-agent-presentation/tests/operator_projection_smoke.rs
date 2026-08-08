use zen_agent_client::snapshots::{
    ControlPlaneStatusSnapshot, ReadinessSnapshot, RemoteRegistrySourceOperatorSnapshot,
    RemoteRegistryStagedProposalSnapshot,
};
use zen_agent_presentation::{
    project_control_plane_status, project_readiness, PresentationBlock, ProjectionSession,
};

fn status_snapshot() -> ControlPlaneStatusSnapshot {
    ControlPlaneStatusSnapshot {
        service_name: "zen-agent-service".to_owned(),
        status: "DEGRADED".to_owned(),
        crate_version: "0.18.0".to_owned(),
        protocol_version: "v1".to_owned(),
        phase: "FOUNDATION".to_owned(),
        session_store_ready: false,
        supported_rpcs: vec!["Health".to_owned(), "Readiness".to_owned()],
        skill_packages: Vec::new(),
        remote_registries: Vec::new(),
        remote_staged_proposals: Vec::new(),
    }
}

#[test]
fn status_projection_preserves_typed_service_state_and_order() {
    let mut session = ProjectionSession::new("status-test");
    let document = project_control_plane_status(&status_snapshot(), &mut session);
    let PresentationBlock::Status(block) = &document.blocks[0] else {
        panic!("expected status block");
    };

    assert_eq!(block.category, "status");
    assert_eq!(block.state, "DEGRADED");
    assert_eq!(block.summary, "zen-agent-service");
    assert_eq!(block.fields[0].key, "service_name");
    assert_eq!(block.fields[1].key, "crate_version");
    assert_eq!(block.fields[5].key, "supported_rpc");
    assert_eq!(block.fields[6].value, "Readiness");
    assert!(block.reason_codes.is_empty());
}

#[test]
fn readiness_projection_keeps_service_state_and_reason_codes_without_recomputation() {
    let mut snapshot = ReadinessSnapshot::for_test_blocked();
    snapshot.overall_state = "service-defined-state".to_owned();
    snapshot.checks[0].reason_code = "readiness.future.reason".to_owned();
    let mut session = ProjectionSession::new("readiness-test");

    let document = project_readiness(&snapshot, &mut session);
    let PresentationBlock::Status(block) = &document.blocks[0] else {
        panic!("expected readiness status block");
    };

    assert_eq!(block.category, "readiness");
    assert_eq!(block.state, "service-defined-state");
    assert_eq!(block.reason_codes, vec!["readiness.future.reason"]);
    assert!(block
        .fields
        .iter()
        .any(|field| field.key == "next_action"));
    assert!(document.warnings.is_empty());
}

#[test]
fn repeated_status_snapshot_keeps_identity_and_revision() {
    let snapshot = status_snapshot();
    let mut session = ProjectionSession::new("status-repeat");
    let first = project_control_plane_status(&snapshot, &mut session);
    let second = project_control_plane_status(&snapshot, &mut session);
    let PresentationBlock::Status(first) = &first.blocks[0] else {
        panic!("expected first status block");
    };
    let PresentationBlock::Status(second) = &second.blocks[0] else {
        panic!("expected second status block");
    };
    assert_eq!(first.meta.id, second.meta.id);
    assert_eq!(first.meta.revision, second.meta.revision);
}

#[test]
fn status_projection_keeps_safe_registry_lines_and_omits_credentials() {
    let mut snapshot = status_snapshot();
    snapshot.remote_registries = vec![RemoteRegistrySourceOperatorSnapshot {
        registry_id: "registry-1".to_owned(),
        enabled: true,
        transport: "https".to_owned(),
        credential_ref: Some("credential-secret-sentinel".to_owned()),
        latest_refresh_reason_code: Some("registry.ready".to_owned()),
        latest_refresh_entry_count: 3,
        latest_refresh_blocked_entry_count: 1,
        next_action: Some("none".to_owned()),
        ..RemoteRegistrySourceOperatorSnapshot::default()
    }];
    snapshot.remote_staged_proposals = vec![RemoteRegistryStagedProposalSnapshot {
        proposal_id: "proposal-1".to_owned(),
        registry_id: "registry-1".to_owned(),
        entry_id: "entry-1".to_owned(),
        target_kind: "skill".to_owned(),
        state: "staged".to_owned(),
        redaction_marker: "[redacted]".to_owned(),
        ..RemoteRegistryStagedProposalSnapshot::default()
    }];
    let mut session = ProjectionSession::new("status-registry");

    let document = project_control_plane_status(&snapshot, &mut session);
    let PresentationBlock::Status(block) = &document.blocks[0] else {
        panic!("expected status block");
    };
    let debug = format!("{block:?}");
    assert!(block
        .fields
        .iter()
        .any(|field| field.key == "remote_registry"));
    assert!(block
        .fields
        .iter()
        .any(|field| field.key == "remote_staged_proposal"));
    assert!(!debug.contains("credential-secret-sentinel"));
}
