use std::path::Path;

#[test]
fn v0_15_2_m1_contracts_remain_additive_and_acp_handlers_absent() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let proto = std::fs::read_to_string(
        root.join("crates/zen-agent-proto/proto/zen_agent/control_plane.proto"),
    )
    .expect("read control-plane proto");
    let connection = std::fs::read_to_string(root.join("bins/zen-agent-acp/src/connection.rs"))
        .expect("read ACP connection");
    let _session_runtime =
        std::fs::read_to_string(root.join("bins/zen-agent-acp/src/session_runtime.rs"))
            .expect("read ACP session runtime");

    assert!(proto.contains("rpc CancelTurn(CancelTurnRequest) returns (CancelTurnReply)"));
    assert!(!connection.contains("request_permission("));
    assert!(!connection.contains("zen_client.cancel_turn("));
    assert!(
        root.join("bins/zen-agent-acp/tests/v0_15_2_m4_boundary_smoke.rs")
            .is_file(),
        "M4 boundary smoke must document CancellingUnsupported retirement"
    );

    assert!(root
        .join("docs/architecture/v0.15/v0.15.2/2026-07-19-zen-agent-v0.15.2-interactive-permission-turn-cancellation-design.md")
        .is_file());
    assert!(root
        .join("docs/architecture/v0.15/v0.15.2/2026-07-19-zen-agent-v0.15.2-development-milestones.md")
        .is_file());
    assert!(root
        .join("docs/plans/v0.15.2/2026-07-19-zen-agent-v0.15.2-m1-implementation-evidence.md")
        .is_file());
}
