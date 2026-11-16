use std::path::Path;

fn root() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

#[test]
fn m2_service_exposes_real_cancel_without_interrupt_coupling() {
    let root = root();
    let grpc = std::fs::read_to_string(
        root.join("bins/zen-agent-service/src/grpc/session_skill_control.rs"),
    )
    .expect("read grpc session_skill_control");
    let service_shell =
        std::fs::read_to_string(root.join("crates/zen-agent-app/src/service_shell.rs"))
            .expect("read service shell");

    assert!(grpc.contains(".cancel_turn(zen_agent_app::CancelTurnInput"));
    assert!(!grpc.contains("session.cancel_turn.runtime_unavailable"));
    assert!(service_shell.contains("\"CancelTurn\".to_owned()"));
    let handler = grpc
        .split("async fn cancel_turn")
        .nth(1)
        .expect("cancel handler")
        .split("async fn resume_session")
        .next()
        .expect("cancel handler boundary");
    assert!(!handler.contains("interrupt_session"));
}

#[test]
fn m2_keeps_acp_cancel_out_of_scope() {
    let root = root();
    let connection = std::fs::read_to_string(root.join("bins/zen-agent-acp/src/connection.rs"))
        .expect("read ACP connection");
    let session_runtime =
        std::fs::read_to_string(root.join("bins/zen-agent-acp/src/session_runtime.rs"))
            .expect("read ACP session runtime");

    assert!(!connection.contains("zen_client.cancel_turn("));
    assert!(connection.contains("handle_cancel_notification"));
    assert!(
        !session_runtime.contains("CancellingUnsupported"),
        "M4 retires CancellingUnsupported from production ACP runtime"
    );
}

#[test]
fn m2_qualification_names_every_foreground_adapter_class() {
    let qualification = std::fs::read_to_string(
        root().join("crates/zen-agent-adapters/tests/cancellation_qualification_smoke.rs"),
    )
    .expect("read cancellation qualification");
    for adapter in [
        "OpenAiCompatibleChatModel",
        "AnthropicCompatibleChatModel",
        "NativeToolExecutor",
        "LegacyToolCompatibilityExecutor",
        "LocalSkillExecutableToolExecutor",
        "LocalPluginExecutableToolExecutor",
        "NativeAndLegacyToolExecutor",
        "McpToolExecutor",
    ] {
        assert!(qualification.contains(adapter), "missing {adapter}");
    }
}

#[test]
fn m2_design_plan_and_evidence_are_present() {
    let root = root();
    for path in [
        "docs/architecture/v0.15/v0.15.2/2026-07-19-zen-agent-v0.15.2-interactive-permission-turn-cancellation-design.md",
        "docs/plans/v0.15.2/2026-07-20-v0.15.2-m2-service-owned-cancellation-runtime.md",
        "docs/plans/v0.15.2/2026-07-20-zen-agent-v0.15.2-m2-implementation-evidence.md",
    ] {
        assert!(root.join(path).is_file(), "missing {path}");
    }
}
