#[test]
fn client_package_smoke_compiles() {
    assert_eq!(zen_agent_client::crate_name(), "zen-agent-client");
    assert_eq!(
        zen_agent_client::DEFAULT_PROBE_TIMEOUT,
        std::time::Duration::from_millis(200)
    );
}

#[test]
fn invalid_endpoint_is_classified() {
    let err = zen_agent_client::error::validate_endpoint("").unwrap_err();
    assert!(matches!(
        err,
        zen_agent_client::error::ClientError::InvalidEndpoint { .. }
    ));

    let formatted = zen_agent_client::error::format_client_error(&err);
    assert!(formatted.contains("invalid endpoint"));
    assert!(!formatted.contains("Bearer"));
}

#[test]
fn format_client_error_redacts_bearer_like_tokens() {
    let err = zen_agent_client::error::ClientError::RpcFailed {
        code: "INTERNAL".to_owned(),
        message: "failed with Bearer abc.def.ghi".to_owned(),
    };
    let formatted = zen_agent_client::error::format_client_error(&err);
    assert!(!formatted.contains("abc.def.ghi"));
    assert!(formatted.contains("[REDACTED]") || formatted.contains("RPC failed"));
}
