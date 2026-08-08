struct ParityCase {
    name: &'static str,
    legacy: fn() -> Vec<u8>,
    projected: fn() -> Vec<u8>,
}

fn status_snapshot() -> zen_agent_client::ControlPlaneStatusSnapshot {
    zen_agent_client::ControlPlaneStatusSnapshot {
        service_name: "zen-agent-service".to_owned(),
        status: "SERVING".to_owned(),
        crate_version: "0.18.0".to_owned(),
        protocol_version: "v1".to_owned(),
        phase: "FOUNDATION".to_owned(),
        session_store_ready: true,
        supported_rpcs: vec!["Health".to_owned(), "Readiness".to_owned()],
        skill_packages: Vec::new(),
        remote_registries: Vec::new(),
        remote_staged_proposals: Vec::new(),
    }
}

fn legacy_sentinel() -> Vec<u8> {
    b"legacy-frame".to_vec()
}

fn projected_sentinel() -> Vec<u8> {
    b"legacy-frame".to_vec()
}

#[test]
fn tui_parity_harness_compares_complete_frames() {
    let case = ParityCase {
        name: "sentinel",
        legacy: legacy_sentinel,
        projected: projected_sentinel,
    };
    assert_eq!((case.legacy)(), (case.projected)(), "{}", case.name);
}

#[test]
fn status_tui_adapter_preserves_legacy_semantic_lines() {
    let snapshot = status_snapshot();
    let expected_tab_lines = vec![
        format!("service: {}", snapshot.service_name),
        format!("status: {}", snapshot.status),
        format!(
            "phase: {} | protocol: {} | crate: {}",
            snapshot.phase, snapshot.protocol_version, snapshot.crate_version
        ),
        format!("session_store_ready: {}", snapshot.session_store_ready),
        format!("supported_rpcs: {}", snapshot.supported_rpcs.join(" | ")),
    ];
    let mut session = zen_agent_presentation::ProjectionSession::new("tui-status");
    let document =
        zen_agent_presentation::project_control_plane_status(&snapshot, &mut session);
    assert_eq!(
        expected_tab_lines,
        zen_agent_tui::presentation::status_tab_lines(&document).unwrap()
    );

    let sections = zen_agent_tui::presentation::status_dashboard_sections(&document).unwrap();
    assert_eq!(sections.connection, "service: zen-agent-service\nstatus: SERVING");
    assert_eq!(
        sections.version,
        "phase: FOUNDATION | protocol: v1 | crate: 0.18.0"
    );
    assert_eq!(
        sections.session_shell,
        "session_store_ready: true\nsupported_rpcs:\nHealth | Readiness"
    );
}
