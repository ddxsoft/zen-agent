#[test]
fn m3_permission_policy_remains_single_use_after_m4_cancel_wiring() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let connection = std::fs::read_to_string(root.join("src/connection.rs")).unwrap();
    let permission = std::fs::read_to_string(root.join("src/permission.rs")).unwrap();
    let zen_client = std::fs::read_to_string(root.join("src/zen_client.rs")).unwrap();
    assert!(connection.contains("RequestPermissionRequest"));
    assert!(permission.contains("ALLOW_ONCE_OPTION_ID"));
    assert!(permission.contains("REJECT_ONCE_OPTION_ID"));
    assert!(!permission.contains("PermissionOptionKind::AllowAlways"));
    assert!(!permission.contains("PermissionOptionKind::RejectAlways"));
    assert!(zen_client.contains("respond_approval_scoped"));
    assert!(zen_client.contains("ApprovalScopeSnapshot::Once"));
    assert!(!zen_client.contains("remember_for_profile: true"));
    assert!(connection.contains("handle_cancel_notification"));
    assert!(zen_client.contains("cancel_turn"));
    assert!(!connection.contains("interrupt_session("));
}
