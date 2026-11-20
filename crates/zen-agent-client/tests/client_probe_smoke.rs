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

#[test]
fn default_endpoint_targets_local_service_shell() {
    assert_eq!(
        zen_agent_client::config::service_endpoint(None),
        "http://127.0.0.1:50051"
    );
}

#[test]
fn endpoint_prefers_explicit_override() {
    assert_eq!(
        zen_agent_client::config::service_endpoint(Some("http://127.0.0.1:61001".to_owned())),
        "http://127.0.0.1:61001"
    );
}

#[test]
fn endpoint_falls_back_to_profile_file_before_default() -> Result<(), Box<dyn std::error::Error>> {
    let temp = tempfile::tempdir()?;
    let layout = zen_agent_client::LocalProfileLayout::workspace_local(temp.path());
    std::fs::create_dir_all(&layout.profile_dir)?;
    std::fs::write(
        &layout.client_config_path,
        r#"{"service_endpoint":"http://127.0.0.1:61111"}"#,
    )?;

    let endpoint =
        zen_agent_client::config::resolve_service_endpoint(None, Some(layout.profile_dir))?;
    assert_eq!(endpoint, "http://127.0.0.1:61111");
    Ok(())
}

#[tokio::test]
async fn connect_rejects_invalid_endpoint_before_network() {
    let err = zen_agent_client::ZenAgentClient::connect("")
        .await
        .unwrap_err();
    assert!(matches!(
        err,
        zen_agent_client::ClientError::InvalidEndpoint { .. }
    ));
}

#[tokio::test]
async fn probe_times_out_on_unreachable_endpoint() {
    let err = zen_agent_client::probe_service(
        "http://127.0.0.1:1",
        std::time::Duration::from_millis(200),
    )
    .await
    .unwrap_err();

    assert!(
        matches!(
            err,
            zen_agent_client::ClientError::Timeout { .. }
                | zen_agent_client::ClientError::Unreachable { .. }
        ),
        "unexpected error: {err:?}"
    );
}
