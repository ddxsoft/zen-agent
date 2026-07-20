#[test]
fn m3_enables_permission_without_activating_acp_cancel_or_remembered_policy() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let connection = std::fs::read_to_string(root.join("src/connection.rs")).unwrap();
    let permission = std::fs::read_to_string(root.join("src/permission.rs")).unwrap();
    let zen_client = std::fs::read_to_string(root.join("src/zen_client.rs")).unwrap();
    assert!(connection.contains("RequestPermissionRequest"));
    assert!(permission.contains("ALLOW_ONCE_OPTION_ID"));
    assert!(permission.contains("REJECT_ONCE_OPTION_ID"));
    assert!(!permission.contains("PermissionOptionKind::AllowAlways"));
    assert!(!permission.contains("PermissionOptionKind::RejectAlways"));
    assert!(zen_client.contains("remember_for_profile: false"));
    assert!(connection.contains("mark_cancel_unsupported"));
    assert!(!connection.contains("cancel_turn("));
    assert!(!connection.contains("interrupt_session("));
}
