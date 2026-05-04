#[test]
fn cli_default_endpoint_targets_local_service_shell() {
    assert_eq!(
        zen_agent_cli::config::service_endpoint(None),
        "http://127.0.0.1:50051"
    );
}

#[test]
fn cli_endpoint_prefers_explicit_override() {
    assert_eq!(
        zen_agent_cli::config::service_endpoint(Some("http://127.0.0.1:61001".to_owned())),
        "http://127.0.0.1:61001"
    );
}
