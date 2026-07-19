use std::path::Path;

#[test]
fn v0_15_2_m1_exposes_contracts_without_future_runtime_or_acp_handlers() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let proto = std::fs::read_to_string(
        root.join("crates/zen-agent-proto/proto/zen_agent/control_plane.proto"),
    )
    .expect("read control-plane proto");
    let grpc = std::fs::read_to_string(root.join("bins/zen-agent-service/src/grpc.rs"))
        .expect("read grpc");
    let connection = std::fs::read_to_string(root.join("bins/zen-agent-acp/src/connection.rs"))
        .expect("read ACP connection");
    let session_runtime =
        std::fs::read_to_string(root.join("bins/zen-agent-acp/src/session_runtime.rs"))
            .expect("read ACP session runtime");

    assert!(proto.contains("rpc CancelTurn(CancelTurnRequest) returns (CancelTurnReply)"));
    assert!(grpc.contains("session.cancel_turn.runtime_unavailable"));
    assert!(!grpc.contains("cancel_turn(request.into_inner().session_id"));
    assert!(!connection.contains("request_permission("));
    assert!(!connection.contains("zen_client.cancel_turn("));
    assert!(session_runtime.contains("CancellingUnsupported"));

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
