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

#[test]
fn cli_endpoint_falls_back_to_profile_file_before_default() -> anyhow::Result<()> {
    let temp = tempfile::tempdir()?;
    let layout = zen_agent_core::initialize_workspace_local_profile(temp.path())?;
    std::fs::write(
        &layout.client_config_path,
        r#"{"service_endpoint":"http://127.0.0.1:61111"}"#,
    )?;

    let endpoint =
        zen_agent_cli::config::service_endpoint_with_profile(None, Some(layout.profile_dir))?;
    assert_eq!(endpoint, "http://127.0.0.1:61111");
    Ok(())
}

#[test]
fn knowledge_trust_cli_keeps_explicit_scope_and_old_mcp_default() {
    use clap::Parser;
    use zen_agent_cli::args::Cli;
    let cli = Cli::try_parse_from([
        "zen-agent",
        "config",
        "external-source-trust",
        "upsert",
        "--source-kind",
        "knowledge",
        "--source-id",
        "zenkb-local",
        "--transport",
        "http",
        "--credential-scope",
        "knowledge",
        "--permission",
        "read",
        "--allow-network-egress",
    ])
    .unwrap();
    let text = format!("{cli:?}");
    assert!(text.contains("knowledge"));
    assert!(text.contains("zenkb-local"));
    assert!(text.contains("allow_network_egress: true"));
    let cli = Cli::try_parse_from([
        "zen-agent",
        "config",
        "external-source-trust",
        "upsert",
        "--source-kind",
        "mcp",
        "--source-id",
        "mcp.docs",
        "--transport",
        "http",
        "--allow-network-egress",
    ])
    .unwrap();
    assert!(format!("{cli:?}").contains("credential_scope: \"mcp\""));
}
