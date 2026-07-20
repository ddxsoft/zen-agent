#[test]
fn m4_activates_only_service_owned_acp_cancel() {
    let connection = include_str!("../src/connection.rs");
    let runtime = include_str!("../src/session_runtime.rs");
    let client = include_str!("../src/zen_client.rs");
    let cancel = include_str!("../src/cancel.rs");
    assert!(connection.contains("handle_cancel_notification"));
    assert!(client.contains("zen_agent_client::cancel_turn"));
    assert!(cancel.contains("CancelRpcDisposition::AwaitTerminal"));
    assert!(!connection.contains("interrupt_session("));
    assert!(!cancel.contains("interrupt_session("));
    assert!(!runtime.contains("CancellingUnsupported"));
    assert!(!connection.contains("future.abort("));
}
