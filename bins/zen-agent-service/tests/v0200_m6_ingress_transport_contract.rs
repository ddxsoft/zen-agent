use std::{fs, path::PathBuf};

#[test]
fn submit_handler_binds_ingress_to_listener_and_transport_before_decoding() {
    let source =
        fs::read_to_string(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src/grpc.rs")).unwrap();
    let handler = source
        .split("    async fn submit_prompt(")
        .nth(1)
        .unwrap()
        .split("    async fn submit_acp_prompt(")
        .next()
        .unwrap();
    let transport = handler
        .find(".extensions()")
        .expect("read transport extension before consuming request");
    assert!(transport < handler.find("request.into_inner()").unwrap());
    assert!(handler.contains("TcpConnectInfo"));
    assert!(handler.contains("self.control_plane_listener"));
    assert!(handler.contains("remote_addr"));
    assert!(handler.contains("local_loopback_control_plane"));
    assert!(handler.contains("unclassified_control_plane"));
    assert_eq!(handler.matches("submit_prompt_with_ingress(").count(), 1);
    let helper = source
        .split("async fn submit_prompt_with_ingress(")
        .nth(1)
        .expect("shared submit helper");
    assert_eq!(helper.matches(".submit_prompt_from_ingress(").count(), 1);
    assert!(!handler.contains("request.metadata()"));
    let serve = source
        .split("async fn serve_with_listener_shutdown_config_and_test_overrides<F>(")
        .nth(1)
        .unwrap();
    assert!(serve.contains("grpc.control_plane_listener = listener.local_addr()?"));
}

#[test]
fn approval_handler_uses_the_same_transport_owned_ingress_before_decoding() {
    let source =
        fs::read_to_string(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src/grpc.rs")).unwrap();
    let handler = source
        .split("    async fn respond_approval(")
        .nth(1)
        .unwrap()
        .split("    async fn list_remembered_approvals(")
        .next()
        .unwrap();
    let transport = handler.find(".extensions()").unwrap();
    assert!(transport < handler.find("request.into_inner()").unwrap());
    assert!(handler.contains("TcpConnectInfo"));
    assert!(handler.contains("local_loopback_control_plane"));
    assert!(handler.contains("respond_approval_from_ingress"));
    assert!(!handler.contains("request.metadata()"));
}
